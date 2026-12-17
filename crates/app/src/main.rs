// BetterSearch: a desktop booru search with real boolean searches and links
// between tags. The engine lives in bettersearch-core; this is the window.
// Everything it keeps is in an encrypted vault, opened with a PIN (lock.rs).

mod api_server;
mod cache;
mod cookies;
mod groups;
mod lock;
mod login;
mod media;
mod settings;
mod share;
mod tags_panel;
mod translations;
mod vault;
mod worker;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};


use bettersearch_core::store::RelationState;
use bettersearch_core::taggraph::{ItemLink, ItemTag, LinkSuggestion};
use bettersearch_core::offline::Media;
use bettersearch_core::{Post, Rating, Site, Store, TagSuggestion, taste};
use eframe::egui::{self, Color32, RichText, Sense, TextureHandle, Vec2};
use zeroize::Zeroize;

use groups::Groups;
use lock::{Root, Saver};
use settings::{CustomSite, Family, Settings};
use tags_panel::TagsPanel;
use translations::Translations;
use worker::{Job, Msg, Worker};

/// A site's name and its answer to "Check logins": who, or why not.
type LoginCheck = (String, Result<String, String>);

/// Matching posts asked for per page.
const PAGE: usize = 60;
const THUMB: f32 = 150.0;
/// Loaded textures kept before ones not drawn lately are let go.
const MAX_TEXTURES: usize = 300;
/// How many frames a texture may go undrawn before it can be let go.
const TEXTURE_IDLE_FRAMES: u64 = 30;

fn main() -> eframe::Result {
	let options = eframe::NativeOptions {
		// OpenGL starts on more machines than wgpu's Vulkan path, which can hang at adapter setup.
		renderer: eframe::Renderer::Glow,
		viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 820.0]).with_title("BetterSearch"),
		..Default::default()
	};
	eframe::run_native(
		"BetterSearch",
		options,
		Box::new(|cc| {
			if let Some(gl) = &cc.gl {
				use eframe::glow::HasContext;
				// SAFETY: a plain query on the context eframe has just made current.
				let _ = RENDERER.set(unsafe { gl.get_parameter_string(eframe::glow::RENDERER) });
			}
			// Whether videos can decode on the graphics card, found out before the first one.
			std::thread::spawn(media::hw_decoder);
			Ok(Box::new(Root::new(cc.egui_ctx.clone())))
		}),
	)
}

/// The graphics card and driver the window is drawn with, as OpenGL names them.
static RENDERER: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The GIF or video in the large view.
enum Playing {
	Loading(String),
	Anim {
		url: String,
		frames: Vec<(TextureHandle, u32)>,
		total: u32,
		clock: std::time::Instant,
		/// Where it was paused, in milliseconds into the loop.
		paused: Option<u32>,
	},
	Video {
		url: String,
		video: Box<media::Video>,
		tex: Option<TextureHandle>,
		seen: u64,
	},
	Failed(String, String),
}

impl Playing {
	fn url(&self) -> &str {
		match self {
			Playing::Loading(u) | Playing::Failed(u, _) | Playing::Anim { url: u, .. } | Playing::Video { url: u, .. } => u,
		}
	}
}

enum Tex {
	Loading,
	Ready(TextureHandle),
	Failed,
}

/// The selected post's tags and links from the graph, reloaded after each edit.
struct Detail {
	key: String,
	mine: Vec<ItemTag>,
	links: Vec<ItemLink>,
	link_names: Vec<String>,
	/// Links made before that fit this post, when they aren't filled in on their own.
	offered: Vec<LinkSuggestion>,
	kind: String,
	picked: BTreeSet<String>,
	new_tag: String,
	new_link_name: String,
	error: Option<String>,
}

enum Action {
	ToggleFavorite(usize),
	/// Keeps a post in the vault with its file, there offline; or takes it out.
	ToggleVault(usize),
	/// Keeps every ticked post in the vault, or (false) takes them out.
	VaultTicked(bool),
	/// What's kept in the vault, on every site.
	ShowVault,
	/// Pauses or plays the GIF or video in the large view.
	TogglePlay,
	ToggleMute,
	/// Sets how loud videos play, 0 to 1.
	SetVolume(f32),
	/// Jumps the video to this many seconds in.
	Seek(f64),
	/// Posts like this one: by shared tags, or (true) other versions of the picture.
	Similar(usize, bool),
	/// Your favorites, on every site.
	ShowFavorites,
	/// Shows a post large.
	View(usize),
	/// Writes the post's real file to the downloads folder.
	Save(usize),
	/// Ticks a post, or unticks it.
	Tick(usize),
	TickAll,
	ClearTicks,
	/// Saves every ticked post's file, no questions asked.
	DownloadTicked,
	/// Adds every ticked post to favorites, or (false) takes them out.
	FavoriteTicked(bool),
	/// Hands the ticked posts' files to the share box.
	ShareTicked,
	/// Hands one post's file to the share box.
	Share(usize),
	CloseViewer,
	/// Moves to the post this many places on (the one shown large, or selected).
	Step(i64),
	/// Keep, reject or put back one relation in the index: dog eat bone.
	SetRelation { subject: String, verb: String, object: String, state: RelationState },
	RunSaved(i64),
	DeleteSaved(i64),
	OpenSave,
	/// Opens Groups & relations, with a tag ready to put in a group.
	OpenGroups(Option<String>),
	KeepLink(i64),
	RejectLink(i64),
	AddOffered(String, Vec<String>),
	Search,
	More,
	Select(usize),
	/// Adds a tag to the search, or takes it out if it's in already.
	Include(String),
	/// Leaves a tag out of the search, or stops leaving it out.
	Exclude(String),
	SetSearch(String),
	Accept(String),
	VoteTag(String, i8),
	AddLink,
	RemoveLink(i64),
	AddLinkName,
	Open(String),
	Translate(String),
}

#[derive(Default)]
struct SiteForm {
	open: bool,
	base: String,
	name: String,
	family: Option<Family>,
	user: String,
	key: String,
	note: Option<String>,
}

/// The save-as window: where the file goes, and what it's called.
struct SaveDialog {
	i: usize,
	dir: std::path::PathBuf,
	name: String,
	error: Option<String>,
}

struct App {
	settings: Settings,
	settings_open: bool,
	translations: Translations,
	groups: Groups,
	sites: Vec<Arc<dyn Site>>,
	site_form: SiteForm,
	server: Option<api_server::Server>,
	api_note: Option<String>,
	api_started: bool,
	taste_brief: String,
	taste_note: Option<String>,
	file_note: Option<String>,
	/// Posts ticked in the grid, by key, for doing one thing to all of them.
	ticked: HashSet<String>,
	/// How the last thing done to the ticked posts went.
	tick_note: Option<String>,
	/// The folder the last file was saved to, where ticked posts go too.
	save_dir: Option<std::path::PathBuf>,
	/// The FerroOS share box; without one, no Share button.
	share_tool: Option<std::path::PathBuf>,
	brief_calls: Vec<std::time::Instant>,
	save_dialog: Option<SaveDialog>,
	models_asked: bool,
	login: Option<login::Login>,
	/// The last query the guide proposed, to vet if it finds nothing.
	ai_query: Option<String>,
	/// Thumbnails allowed to start this frame, so a whole page doesn't decode
	/// and upload in one go.
	thumb_budget: usize,
	chat: Vec<(bool, String)>,
	chat_input: String,
	models: Vec<String>,
	chat_note: Option<String>,
	cookie_host: String,
	cookie_text: String,
	store: Arc<Mutex<Store>>,
	worker: Worker,
	query: String,
	generation: u64,
	/// A search has run, so an empty grid means "nothing matched".
	searched: bool,
	posts: Vec<Post>,
	busy: bool,
	done: bool,
	checked: usize,
	error: Option<String>,
	queries: Vec<String>,
	notes: Vec<String>,
	textures: HashMap<String, Tex>,
	/// The frame each texture was last asked for, for `evict_textures`.
	texture_used: HashMap<String, u64>,
	frame: u64,
	suggestions: Vec<TagSuggestion>,
	suggest_word: String,
	selected: Option<usize>,
	detail: Option<Detail>,
	tags: TagsPanel,
	/// The saved search the results came from, and the newest post per site
	/// its last run saw; newer posts get a NEW mark.
	/// A relation asked about with `relation`, and what the index gave for it.
	asked: Option<bettersearch_core::search::AskedHere>,
	running_saved: Option<i64>,
	new_after: HashMap<String, u64>,
	save_open: bool,
	save_name: String,
	save_note: Option<String>,
	/// The tag under the mouse in the tags panel; posts without it are dimmed.
	hover_tag: Option<String>,
	saver: Saver,
	/// Something of yours changed, so the vault is saved soon rather than later.
	urgent: bool,
	/// Settings asked to lock; the PIN screen takes over after this frame.
	pub lock_requested: bool,
	new_pin: String,
	new_pin_again: String,
	pin_note: Option<String>,
	/// Answers from "Check logins", one line per site, filled in as they come.
	login_checks: Arc<Mutex<Vec<LoginCheck>>>,
	/// Keys of your favorites (kept in the vault), to mark them.
	favorites: HashSet<String>,
	/// Keys of posts kept in the vault with their files, to mark them.
	vaulted: HashSet<String>,
	/// Keys on their way into the vault: downloading.
	keeping: HashSet<String>,
	/// The post shown large, if any; whether as the original file, and at full size.
	viewer: Option<usize>,
	viewer_original: bool,
	viewer_actual: bool,
	/// Thumbnails per row, for moving with ↑ ↓, and rows that fit on screen.
	grid_cols: usize,
	grid_rows: usize,
	/// Pages fetched on their own to fill the screen, since the last search.
	auto_loads: u8,
	scroll_to_selected: bool,
	/// Big images (post panel, viewer) in the order they were shown; only the
	/// last few are kept in memory.
	big_textures: std::collections::VecDeque<String>,
	/// What the grid shows when it isn't your search: "Posts like #123".
	showing: Option<String>,
	/// The GIF or video playing in the large view.
	playing: Option<Playing>,
	ctx: egui::Context,
}


/// The word being typed at the end of the search, without `-`, `~`, `(` or `kind[`.
fn typing_word(query: &str) -> Option<(usize, &str)> {
	if query.ends_with(char::is_whitespace) {
		return None;
	}
	let start = query.rfind(char::is_whitespace).map_or(0, |i| i + 1);
	let mut w = &query[start..];
	let mut at = start;
	if let Some(open) = w.find('[') {
		at += open + 1;
		w = &w[open + 1..];
	}
	let trimmed = w.trim_start_matches(['-', '~', '(']);
	at += w.len() - trimmed.len();
	(trimmed.chars().count() >= 2 && !trimmed.contains(':') && !trimmed.contains(['(', ')', ']'])).then_some((at, trimmed))
}

impl App {
	fn new(ctx: egui::Context, mut store: Store, saver: Saver) -> App {
		let settings = Settings::load(&store);
		store.auto_links = settings.auto_links;
		let store = Arc::new(Mutex::new(store));
		let favorites = store.lock().unwrap().favorite_keys().unwrap_or_default();
		let vaulted = store.lock().unwrap().vault_keys().unwrap_or_default();
		let media = Media::beside_vault(saver.vault().path().parent().unwrap_or(std::path::Path::new(".")));
		// Files a crash left that no row names.
		let _ = media.sweep(&store);
		let taste_brief = store.lock().unwrap().value("taste_brief").ok().flatten().unwrap_or_default();
		for (host, header, ua, _) in store.lock().unwrap().cookies().unwrap_or_default() {
			match ua.as_str() {
				"" => bettersearch_core::sites::set_cookie(&host, &header),
				ua => bettersearch_core::sites::set_cookie_as(&host, &header, ua),
			}
		}
		let worker = Worker::spawn(ctx.clone(), store.clone(), media);
		App {
			sites: settings::make_sites(&settings),
			site_form: SiteForm::default(),
			server: None,
			api_note: None,
			api_started: false,
			taste_brief,
			taste_note: None,
			file_note: None,
			ticked: HashSet::new(),
			tick_note: None,
			save_dir: None,
			share_tool: share::tool(),
			brief_calls: Vec::new(),
			save_dialog: None,
			models_asked: false,
			login: None,
			ai_query: None,
			thumb_budget: 16,
			chat: Vec::new(),
			chat_input: String::new(),
			models: Vec::new(),
			chat_note: None,
			cookie_host: String::new(),
			cookie_text: String::new(),
			query: settings.last_search.clone(),
			settings,
			settings_open: false,
			translations: Translations::default(),
			groups: Groups::default(),
			store,
			worker,
			generation: 0,
			searched: false,
			posts: Vec::new(),
			busy: false,
			done: true,
			checked: 0,
			error: None,
			queries: Vec::new(),
			notes: Vec::new(),
			textures: HashMap::new(),
			texture_used: HashMap::new(),
			frame: 0,
			suggestions: Vec::new(),
			suggest_word: String::new(),
			selected: None,
			detail: None,
			tags: TagsPanel::default(),
			asked: None,
			running_saved: None,
			new_after: HashMap::new(),
			save_open: false,
			save_name: String::new(),
			save_note: None,
			hover_tag: None,
			saver,
			urgent: false,
			lock_requested: false,
			new_pin: String::new(),
			new_pin_again: String::new(),
			pin_note: None,
			login_checks: Arc::new(Mutex::new(Vec::new())),
			favorites,
			vaulted,
			keeping: HashSet::new(),
			viewer: None,
			viewer_original: false,
			viewer_actual: false,
			grid_cols: 1,
			grid_rows: 1,
			auto_loads: 0,
			scroll_to_selected: false,
			big_textures: std::collections::VecDeque::new(),
			showing: None,
			playing: None,
			ctx: ctx.clone(),
		}
	}

	fn save_settings(&mut self) {
		let mut s = self.store.lock().unwrap();
		s.auto_links = self.settings.auto_links;
		self.settings.save(&s);
		self.urgent = true;
	}

	/// A search the guide proposed found nothing: drop the tags no ticked site
	/// has, say which, and try once more. Groups, links and metatags are kept.
	fn vet_ai_query(&mut self) {
		let Some(mut asked) = self.ai_query.take() else { return };
		let sites = self.current_sites();
		if sites.is_empty() {
			return;
		}
		// A rating none of the sites carry matches nothing there, which reads
		// as "no results" for the whole search.
		let allowed: Vec<Rating> = match sites.iter().find_map(|s| s.only_ratings()) {
			None => Rating::ALL.to_vec(),
			Some(_) => sites.iter().filter_map(|s| s.only_ratings()).flatten().copied().collect(),
		};
		let words: Vec<String> = asked.split_whitespace().map(str::to_string).collect();
		let kept: Vec<String> = words
			.iter()
			.filter(|w| match w.strip_prefix("rating:").and_then(Rating::from_name) {
				Some(r) => allowed.contains(&r),
				None => true,
			})
			.cloned()
			.collect();
		if kept.len() != words.len() {
			asked = kept.join(" ");
		}
		let Ok(expr) = bettersearch_core::parse(&asked) else { return };
		let mut tags: Vec<String> = Vec::new();
		expr.walk(&mut |e| {
			if let bettersearch_core::Expr::Tag(t) = e
				&& !t.starts_with('@')
				&& !t.contains(['*', '['])
				&& !tags.contains(t)
			{
				tags.push(t.clone());
			}
		});
		if tags.is_empty() {
			return;
		}
		let dead: Vec<String> = tags
			.iter()
			.filter(|tag| {
				sites.iter().all(|site| {
					let known = self.store.lock().unwrap().cached_count(site.id(), tag);
					let count = match known {
						Some(c) => Some(c),
						None => site.tag_counts(&[(*tag).clone()]).ok().and_then(|m| m.get(*tag).copied()),
					};
					count == Some(0)
				})
			})
			.cloned()
			.collect();
		if dead.is_empty() && asked.split_whitespace().count() == words.len() {
			return;
		}
		let trimmed: Vec<&str> = asked.split_whitespace().filter(|w| !dead.iter().any(|d| d == w)).collect();
		if trimmed.is_empty() {
			return;
		}
		self.chat.push((false, format!("Nothing had {} — dropped {} and tried again.", dead.join(", "), dead.join(", "))));
		self.query = trimmed.join(" ");
		self.search();
	}

	/// Sends the typed chat line to the guide.
	fn send_chat(&mut self) {
		let text = self.chat_input.trim().to_string();
		if text.is_empty() {
			return;
		}
		if self.settings.taste.model.trim().is_empty() {
			self.chat_note = Some("Pick a model first (↻ lists them).".into());
			return;
		}
		self.chat_input.clear();
		self.chat.push((true, text.clone()));
		let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
		let profile = {
			let store = self.store.lock().unwrap();
			taste::build(&store, &self.settings.ratings, now, self.settings.taste.dial_override).ok()
		};
		let tags: Vec<String> = profile.as_ref().map(|p| p.tags.iter().take(30).map(|t| t.tag.clone()).collect()).unwrap_or_default();
		let (groups, link_names) = {
			let store = self.store.lock().unwrap();
			let groups = store
				.groups()
				.unwrap_or_default()
				.into_iter()
				.map(|(name, members)| format!("@{name} = {}", members.join(" ")))
				.collect::<Vec<_>>();
			(groups, store.graph().link_names().unwrap_or_default())
		};
		let where_ = self
			.current_sites()
			.iter()
			.map(|s| match s.only_ratings() {
				Some(only) => format!("{} ({}) — only {}", s.name(), s.id(), only.iter().map(|r| r.label()).collect::<Vec<_>>().join("/")),
				None => format!("{} ({})", s.name(), s.id()),
			})
			.collect::<Vec<_>>()
			.join("; ");
		let recent: Vec<String> = self
			.store
			.lock()
			.map(|s| s.history(12).unwrap_or_default().into_iter().map(|(q, _)| q).collect())
			.unwrap_or_default();
		let system = format!(
			"You guide someone through booru searching. Sites in use: [{}]. Never use a rating a site doesn't carry. \
			 Their taste, from their own favorites and searches: {}. Their brief: {}. \
			 Their own groups, written as `@name = member member`: [{}]. When a group fits, use `@name` as the tag. \
			 Link kinds they use: [{}]. A link is written `kind[tag tag]` and matches posts whose tags are linked that way. \
			 Their recent searches, newest first: [{}]. Don't send them on a search they've already run unless they ask for it again. \
			 Answer briefly, in plain prose. If a search would help, end with one last line exactly `SEARCH: <query>` using boolean \
			 syntax (tags ANDed by spaces, `~a ~b` for either, `-tag`, `rating:s|q|e`, `order:score`). Only real tag names.",
			where_,
			if tags.is_empty() { "not known yet".to_string() } else { tags.join(", ") },
			if self.taste_brief.is_empty() { "none yet".to_string() } else { self.taste_brief.clone() },
			groups.join("; "),
			link_names.join(", "),
			recent.join("; "),
		);
		let t = &self.settings.taste;
		self.worker.chat(t.endpoint.clone(), t.api_key.clone(), t.model.clone(), system, text);
	}

	/// The guide, in the side panel: chat, brief and picks.
	fn guide(&mut self, ui: &mut egui::Ui) {
		if !self.models_asked && self.models.is_empty() && !self.settings.taste.endpoint.is_empty() {
			self.models_asked = true;
			let t = &self.settings.taste;
			self.worker.models(t.endpoint.clone(), t.api_key.clone());
		}
		let mut clear = false;
		egui::CollapsingHeader::new("Guide").default_open(true).show(ui, |ui| {
			// Scrolls, so a short window can still reach the bottom of it.
			egui::ScrollArea::vertical().max_height(330.0).auto_shrink([false, true]).show(ui, |ui| {
				ui.horizontal_wrapped(|ui| {
					let current = if self.settings.taste.model.is_empty() { "pick a model".to_string() } else { self.settings.taste.model.clone() };
					egui::ComboBox::from_id_salt("taste-model").selected_text(current).width(ui.available_width() - 30.0).show_ui(ui, |ui| {
						for m in self.models.clone() {
							if ui.selectable_label(self.settings.taste.model == m, &m).clicked() {
								self.settings.taste.model = m;
								self.save_settings();
							}
						}
					});
					if ui.small_button("↻").on_hover_text("Ask the endpoint for its model list").clicked() {
						let t = &self.settings.taste;
						self.chat_note = Some("Asking…".into());
						self.worker.models(t.endpoint.clone(), t.api_key.clone());
					}
				});
				ui.horizontal_wrapped(|ui| {
					if ui.small_button("Picks").on_hover_text("Searches built from your own tags, no model involved").clicked() {
						self.refresh_picks();
					}
					if ui.small_button("New brief").clicked() {
						self.write_brief();
					}
					if ui.small_button("Clear").on_hover_text("Empty this conversation").clicked() {
						clear = true;
					}
				});
				if let Some(n) = &self.chat_note {
					ui.label(RichText::new(n).weak().small());
				}
				if !self.taste_brief.is_empty() {
					ui.group(|ui| ui.label(RichText::new(&self.taste_brief).italics().small()));
				}
				if self.chat.is_empty() {
					ui.label(
						RichText::new("Say what you're after — “wolves at night”, “less comic”, “use @animal” — and it points a search at it.")
							.weak()
							.small(),
					);
				}
				for (mine, line) in &self.chat {
					ui.horizontal_wrapped(|ui| {
						ui.label(RichText::new(if *mine { "you" } else { "guide" }).weak().small());
						ui.label(line);
					});
				}
				ui.add_space(2.0);
				let send = ui.add(
					egui::TextEdit::singleline(&mut self.chat_input)
						.hint_text("tell it what you want")
						.desired_width(f32::INFINITY),
				);
				let enter = send.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
				if enter || (ui.button("Send").clicked()) {
					self.send_chat();
					send.request_focus();
				}
			});
		});
		if clear {
			self.chat.clear();
			self.chat_note = None;
		}
	}

	/// Where files go: the folder saved to last, or Downloads/BetterSearch.
	fn download_dir(&self) -> std::path::PathBuf {
		self.save_dir.clone().unwrap_or_else(|| dirs::download_dir().or_else(dirs::picture_dir).unwrap_or_else(settings::data_dir).join("BetterSearch"))
	}

	/// Opens the save dialog for a post, suggesting a name and folder.
	fn save_post(&mut self, i: usize) {
		let Some(post) = self.posts.get(i) else { return };
		self.save_dialog = Some(SaveDialog { i, dir: self.download_dir(), name: share::file_name(post, None), error: None });
	}

	/// Opens the share box with one post's file, straight from memory.
	fn share_post(&mut self, site: Arc<dyn Site>, post: Post, tool: std::path::PathBuf) {
		self.tick_note = Some(format!("Fetching #{} to share…", post.id));
		self.worker.share(site, post, tool);
	}

	/// The ticked posts in grid order, with their sites.
	fn ticked_posts(&self) -> Vec<(Arc<dyn Site>, Post)> {
		self.posts
			.iter()
			.filter(|p| self.ticked.contains(&p.key()))
			.filter_map(|p| self.site_by_id(&p.site).map(|s| (s, p.clone())))
			.collect()
	}

	/// Writes the chosen file where the dialog says.
	fn save_now(&mut self) {
		let Some(d) = self.save_dialog.take() else { return };
		let Some(post) = self.posts.get(d.i).cloned() else { return };
		let Some(site) = self.site_by_id(&post.site) else {
			self.file_note = Some(format!("{} isn't loaded", post.site));
			return;
		};
		if let Err(e) = std::fs::create_dir_all(&d.dir) {
			self.file_note = Some(e.to_string());
			return;
		}
		let name = if d.name.trim().is_empty() { share::file_name(&post, None) } else { d.name.trim().to_string() };
		self.file_note = Some(format!("Saving {}…", name));
		self.save_dir = Some(d.dir.clone());
		self.worker.save(site, post, d.dir.join(name));
	}

	/// Runs the kind of searches the profile points at, together.
	fn refresh_picks(&mut self) {
		let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
		let built = {
			let store = self.store.lock().unwrap();
			taste::build(&store, &self.settings.ratings, now, self.settings.taste.dial_override)
		};
		let Ok(profile) = built else {
			self.taste_note = Some("Couldn't read your taste.".into());
			return;
		};
		if profile.tags.is_empty() {
			self.taste_note = Some("Nothing to go on yet: favorite a few posts, or make a group.".into());
			return;
		}
		let Ok(queries) = taste::queries(&profile, &self.settings.ratings, 4) else {
			self.taste_note = Some("Couldn't build searches.".into());
			return;
		};
		if queries.is_empty() {
			self.taste_note = Some("Nothing to search for yet.".into());
			return;
		}
		self.taste_note = None;
		self.query = queries.iter().map(|q| format!("({q})")).collect::<Vec<_>>().join(" | ");
		self.search();
	}

	/// Asks the model for a new brief from the current profile, on a thread.
	fn write_brief(&mut self) {
		let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
		// The hourly limit, over the last hour of this run.
		let hour = std::time::Duration::from_secs(3600);
		self.brief_calls.retain(|t| t.elapsed() < hour);
		if self.brief_calls.len() >= self.settings.taste.max_calls_per_hour.max(1) as usize {
			self.taste_note = Some(format!("Limit reached: {} briefs an hour (Settings → Taste).", self.settings.taste.max_calls_per_hour));
			return;
		}
		let built = {
			let store = self.store.lock().unwrap();
			taste::build(&store, &self.settings.ratings, now, self.settings.taste.dial_override)
		};
		let profile = match built {
			Ok(p) if !p.tags.is_empty() => p,
			_ => {
				self.taste_note = Some("Nothing to describe yet.".into());
				return;
			}
		};
		let tags: Vec<String> = profile.tags.iter().take(40).map(|t| t.tag.clone()).collect();
		let ratings = if self.settings.taste.send_ratings { self.settings.ratings.clone() } else { Vec::new() };
		let t = &self.settings.taste;
		self.brief_calls.push(std::time::Instant::now());
		self.worker.brief(t.endpoint.clone(), t.api_key.clone(), t.model.clone(), tags, ratings, profile.dial);
		self.taste_note = Some("Asking the model…".into());
	}

	/// Starts, restarts or stops the local API to match the settings.
	fn sync_api(&mut self) {
		self.server = None;
		if !self.settings.api.enabled {
			return;
		}
		if self.settings.api.token.trim().is_empty() {
			self.settings.api.token = api_server::new_token();
		}
		match api_server::Server::start(&self.settings.api, self.store.clone()) {
			Ok(server) => {
				self.api_note = None;
				self.server = Some(server);
			}
			Err(e) => self.api_note = Some(e.to_string()),
		}
	}

	/// Writes the vault one last time; called on lock and exit.
	fn shutdown(&mut self) {
		bettersearch_core::sites::clear_cookies();
		self.server = None;
		self.save_settings();
		self.saver.flush(&self.store);
		// Live copies of keys and tokens, the vault key and the cookie jar are
		// all wiped; the database's own memory is zeroed as SQLite frees it.
		self.settings.wipe();
		self.taste_brief.zeroize();
		self.query.zeroize();
		self.cookie_text.zeroize();
	}

	/// The sites ticked, in menu order; the first if none are.
	fn current_sites(&self) -> Vec<Arc<dyn Site>> {
		let picked: Vec<_> = self.sites.iter().filter(|s| self.settings.sites.iter().any(|id| id == s.id())).cloned().collect();
		if picked.is_empty() { self.sites.first().cloned().into_iter().collect() } else { picked }
	}

	fn site_by_id(&self, id: &str) -> Option<Arc<dyn Site>> {
		self.sites.iter().find(|s| s.id() == id).cloned()
	}

	fn search(&mut self) {
		let sites = self.current_sites();
		self.search_on(sites);
	}

	/// Copies fresh clearance cookies out of the browser for these sites, at
	/// most every ten minutes each.
	fn refresh_cookies(&mut self, sites: &[Arc<dyn Site>]) {
		if !self.settings.browser_cookies {
			return;
		}
		let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
		let known: std::collections::HashMap<String, i64> = {
			let store = self.store.lock().unwrap();
			store.cookies().unwrap_or_default().into_iter().map(|(h, _, _, at)| (h, at)).collect()
		};
		let hosts: Vec<String> = sites
			.iter()
			.map(|s| cookies::host_of(s.base()))
			.filter(|h| !h.is_empty())
			.filter(|h| now - known.get(h).copied().unwrap_or(0) > 600)
			.collect();
		if hosts.is_empty() {
			return;
		}
		// On a thread: opening cookie databases can take a moment, and the
		// search shouldn't wait for it.
		self.worker.harvest(hosts, self.store.clone(), self.ctx.clone());
	}

	fn search_on(&mut self, sites: Vec<Arc<dyn Site>>) {
		if sites.is_empty() {
			return;
		}
		self.refresh_cookies(&sites);
		self.new_results();
		self.settings.last_search = self.query.clone();
		self.save_settings();
		if let Ok(s) = self.store.lock() {
			let ids: Vec<String> = sites.iter().map(|s| s.id().to_string()).collect();
			let _ = s.add_history(&self.query, &ids);
		}
		self.worker.send(Job::Start {
			sites,
			text: self.query.clone(),
			ratings: self.settings.ratings.clone(),
			generation: self.generation,
			want: PAGE,
		});
	}

	/// Posts like the selected one, by shared telling tags or (`versions`) other
	/// versions of the picture. They replace the results; the search box stays.
	fn similar(&mut self, i: usize, versions: bool) {
		let Some(post) = self.posts.get(i).cloned() else { return };
		let Some(site) = self.site_by_id(&post.site) else { return };
		self.new_results();
		self.showing = Some(if versions { format!("Other versions of #{}", post.id) } else { format!("Posts like #{}", post.id) });
		self.worker.send(Job::Similar {
			site,
			post: Box::new(post),
			ratings: self.settings.ratings.clone(),
			generation: self.generation,
			versions,
		});
	}

	/// Clears the results for a new search (or similar posts).
	fn new_results(&mut self) {
		self.generation += 1;
		self.playing = None;
		self.auto_loads = 0;
		self.viewer = None;
		self.showing = None;
		self.running_saved = None;
		self.new_after.clear();
		self.asked = None;
		self.posts.clear();
		self.ticked.clear();
		self.tick_note = None;
		self.selected = None;
		self.detail = None;
		self.error = None;
		self.queries.clear();
		self.notes.clear();
		self.suggestions.clear();
		self.busy = true;
		self.done = false;
		self.checked = 0;
		self.searched = true;
	}

	fn more(&mut self) {
		if !self.busy && !self.done {
			self.busy = true;
			self.worker.send(Job::More { generation: self.generation, want: PAGE });
		}
	}

	fn receive(&mut self, ctx: &egui::Context) {
		while let Ok(msg) = self.worker.msgs.try_recv() {
			match msg {
				Msg::Planned { generation, queries, notes, asked } if generation == self.generation => {
					self.asked = asked;
					self.queries = queries;
					self.notes = notes;
				}
				Msg::Posts { generation, posts, done, checked, more } if generation == self.generation => {
					let came_back_empty = done && posts.is_empty() && self.posts.is_empty();
					if let Some(id) = self.running_saved {
						let mut newest: HashMap<String, u64> = HashMap::new();
						for p in &posts {
							let n = newest.entry(p.site.clone()).or_insert(0);
							*n = (*n).max(p.id);
						}
						let _ = self.store.lock().unwrap().mark_seen(id, &newest);
						self.urgent = true;
					}
					self.posts.extend(posts);
					self.done = done;
					self.checked = checked;
					self.busy = more;
					if came_back_empty && self.ai_query.as_deref() == Some(self.query.trim()) {
						self.vet_ai_query();
					}
					// Still room on screen once this page is in: fetch more, a few times.
					let shown = (0..self.posts.len()).filter(|&i| self.visible(i)).count();
					if !more && !done && shown < self.grid_cols * self.grid_rows && self.auto_loads < 3 {
						self.auto_loads += 1;
						self.more();
					}
				}
				Msg::Failed { generation, error } if generation == self.generation => {
					self.error = Some(error);
					self.busy = false;
					self.done = true;
				}
				Msg::Suggestions { word, list } => {
					if typing_word(&self.query).is_some_and(|(_, w)| w == word) {
						self.suggestions = list;
					}
				}
				Msg::Animation { url, frames } => {
					if self.playing.as_ref().is_some_and(|p| p.url() == url) {
						self.playing = Some(match frames {
							Ok(frames) => {
								let total = frames.iter().map(|(_, ms)| ms).sum::<u32>().max(1);
								let frames = frames
									.into_iter()
									.enumerate()
									.map(|(i, (img, ms))| (ctx.load_texture(format!("{url}#{i}"), img, egui::TextureOptions::LINEAR), ms))
									.collect();
								Playing::Anim { url, frames, total, clock: std::time::Instant::now(), paused: None }
							}
							Err(e) => Playing::Failed(url, e),
						});
					}
				}
				Msg::Video { url, video } => {
					if self.playing.as_ref().is_some_and(|p| p.url() == url) {
						self.playing = Some(match video {
							Ok(mut video) => {
								video.volume = self.settings.volume;
								video.play_from(0.0, ctx);
								Playing::Video { url, video, tex: None, seen: 0 }
							}
							Err(e) => Playing::Failed(url, e),
						});
					}
				}
				Msg::Models(got) => match got {
					Ok(list) => {
						self.models = list;
						self.chat_note = None;
					}
					Err(e) => self.chat_note = Some(e),
				},
				Msg::Chat(got) => match got {
					Ok(text) => {
						self.chat.push((false, text.clone()));
						// A last line `SEARCH: …` is a search to run.
						if let Some(q) = text.lines().rev().find_map(|l| l.trim().strip_prefix("SEARCH:")) {
							self.query = q.trim().trim_matches('`').to_string();
							self.ai_query = Some(self.query.clone());
							self.search();
						}
					}
					Err(e) => self.chat.push((false, format!("({e})"))),
				},
				Msg::Brief(got) => {
					match got {
						Ok(text) => {
							self.taste_brief = text.clone();
							if let Ok(store) = self.store.lock() {
								let _ = store.set_value("taste_brief", &text);
							}
							self.taste_note = None;
						}
						Err(e) => self.taste_note = Some(e),
					}
				}
				Msg::Saved { site, id, path, error } => {
					self.file_note = Some(match error {
						Some(e) => format!("{site} {id}: {e}"),
						None => format!("Saved {path}"),
					});
				}
				Msg::Ticked(note) => self.tick_note = Some(note),
				Msg::Kept { key, on, error } => {
					self.keeping.remove(&key);
					match error {
						Some(e) => self.file_note = Some(format!("Not kept in the vault: {e}")),
						None if on => {
							self.vaulted.insert(key);
							self.file_note = Some("Kept in the vault: it's here without the site now.".into());
						}
						None => {
							self.vaulted.remove(&key);
							self.file_note = Some("Taken out of the vault; its file is deleted.".into());
						}
					}
					// The rows that open the file go to disk now, not at the next quiet moment.
					self.urgent = true;
				}
				Msg::Image { url, image } => {
					let tex = match image {
						Ok(img) => Tex::Ready(ctx.load_texture(&url, img, egui::TextureOptions::LINEAR)),
						Err(_) => Tex::Failed,
					};
					self.textures.insert(url, tex);
				}
				_ => {}
			}
		}
	}

	/// An image's texture, fetched with the client of the site it's from.
	fn texture(&mut self, site: &str, url: &str) -> Option<&TextureHandle> {
		match self.texture_used.get_mut(url) {
			Some(at) => *at = self.frame,
			None => {
				self.texture_used.insert(url.to_string(), self.frame);
			}
		}
		if !self.textures.contains_key(url) {
			if self.thumb_budget > 0
				&& let Some(site) = self.site_by_id(site)
			{
				self.thumb_budget -= 1;
				self.textures.insert(url.to_string(), Tex::Loading);
				self.worker.image(site, url.to_string());
			}
			return None;
		}
		match self.textures.get(url) {
			Some(Tex::Ready(t)) => Some(t),
			_ => None,
		}
	}

	/// Lets go of loaded textures not drawn for a while, once there are more
	/// than `MAX_TEXTURES`: scrolling through a long search otherwise keeps
	/// every thumbnail since unlock in graphics memory.
	fn evict_textures(&mut self) {
		self.frame += 1;
		if self.textures.len() <= MAX_TEXTURES {
			return;
		}
		let cutoff = self.frame.saturating_sub(TEXTURE_IDLE_FRAMES);
		let (used, big) = (&self.texture_used, &self.big_textures);
		self.textures.retain(|url, t| !matches!(t, Tex::Ready(_)) || used.get(url).is_some_and(|at| *at >= cutoff) || big.contains(url));
		let textures = &self.textures;
		self.texture_used.retain(|url, _| textures.contains_key(url));
	}

	/// A big image's texture; only the last few big ones stay in memory.
	fn big_texture(&mut self, site: &str, url: &str) -> Option<TextureHandle> {
		if !self.big_textures.iter().any(|u| u == url) {
			self.big_textures.push_back(url.to_string());
			while self.big_textures.len() > 6 {
				if let Some(old) = self.big_textures.pop_front() {
					self.textures.remove(&old);
				}
			}
		}
		self.texture(site, url).cloned()
	}

	/// Whether a site lets this app load its images (only if it needs a referer, like gelbooru.com).
	fn site_shows(&self, id: &str) -> bool {
		self.site_by_id(id).is_none_or(|s| s.shows_images())
	}

	/// Whether a post shows in the grid (posts without images can be hidden).
	fn visible(&self, i: usize) -> bool {
		self.posts.get(i).is_some_and(|p| self.settings.show_imageless || !imageless(p))
	}

	/// Moves the selection (and the large view) `by` visible posts, loading more at the end.
	fn step(&mut self, by: i64) {
		let Some(mut i) = self.viewer.or(self.selected) else {
			if let Some(first) = (0..self.posts.len()).find(|&i| self.visible(i)) {
				self.select(first);
			}
			return;
		};
		for _ in 0..by.unsigned_abs() {
			let next = if by > 0 {
				(i + 1..self.posts.len()).find(|&j| self.visible(j))
			} else {
				(0..i).rev().find(|&j| self.visible(j))
			};
			match next {
				Some(j) => i = j,
				None => {
					if by > 0 {
						self.more();
					}
					break;
				}
			}
		}
		self.select(i);
	}

	fn select(&mut self, i: usize) {
		self.selected = Some(i);
		self.scroll_to_selected = true;
		if self.viewer.is_some() {
			self.viewer = Some(i);
		}
		self.load_detail(None);
	}

	/// Keys, when no text field is being typed in: ← → ↑ ↓ move, Enter shows
	/// large, Esc closes or deselects, F favorites, Z switches fit and full size.
	fn keys(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
		if ctx.egui_wants_keyboard_input() || self.settings_open {
			return;
		}
		use egui::Key;
		let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
		let row = self.grid_cols.max(1) as i64;
		if pressed(Key::ArrowRight) {
			actions.push(Action::Step(1));
		}
		if pressed(Key::ArrowLeft) {
			actions.push(Action::Step(-1));
		}
		if self.viewer.is_none() {
			if pressed(Key::ArrowDown) {
				actions.push(Action::Step(row));
			}
			if pressed(Key::ArrowUp) {
				actions.push(Action::Step(-row));
			}
		}
		// Enter in the search box searches; it isn't also "show large".
		if pressed(Key::Enter)
			&& !actions.iter().any(|a| matches!(a, Action::Search))
			&& let Some(i) = self.selected
		{
			actions.push(Action::View(i));
		}
		if pressed(Key::Escape) {
			if self.viewer.is_some() {
				actions.push(Action::CloseViewer);
			} else {
				self.selected = None;
				self.detail = None;
			}
		}
		if pressed(Key::F)
			&& let Some(i) = self.viewer.or(self.selected)
		{
			actions.push(Action::ToggleFavorite(i));
		}
		if pressed(Key::Z) && self.viewer.is_some() {
			self.viewer_actual = !self.viewer_actual;
		}
		if self.viewer.is_some() && self.playing.is_some() {
			// A focused button already answers Space itself; taking it too would
			// toggle twice (there are two players now, viewer and panel).
			if pressed(Key::Space) && self.ctx.memory(|m| m.focused().is_none()) {
				actions.push(Action::TogglePlay);
			}
			if pressed(Key::M) {
				actions.push(Action::ToggleMute);
			}
		}
	}

	fn load_detail(&mut self, keep: Option<Detail>) {
		let Some(post) = self.selected.and_then(|i| self.posts.get(i)) else {
			self.detail = None;
			return;
		};
		let key = post.key();
		let store = self.store.lock().unwrap();
		// Links made since this post loaded fill in now; with that off, they're offered.
		let _ = store.auto_link(std::slice::from_ref(post));
		let offered = if store.auto_links { Vec::new() } else { store.suggest_links(post).unwrap_or_default() };
		let g = store.graph();
		let mut d = Detail {
			offered,
			mine: g.item_tags(&key, &store.actor).unwrap_or_default(),
			links: g.item_links(&key, &store.actor).unwrap_or_default(),
			link_names: g.link_names().unwrap_or_default(),
			kind: "relation".into(),
			picked: BTreeSet::new(),
			new_tag: String::new(),
			new_link_name: String::new(),
			error: None,
			key,
		};
		if let Some(old) = keep.filter(|o| o.key == d.key) {
			d.kind = old.kind;
			d.error = old.error;
		}
		if !d.link_names.contains(&d.kind) {
			d.kind = d.link_names.get(1).or(d.link_names.first()).cloned().unwrap_or_default();
		}
		self.detail = Some(d);
	}

	fn apply(&mut self, actions: Vec<Action>) {
		for a in actions {
			match a {
				Action::Search => self.search(),
				Action::ToggleFavorite(i) => {
					if let Some(post) = self.posts.get(i).cloned() {
						let key = post.key();
						let on = !self.favorites.contains(&key);
						match self.store.lock().unwrap().set_favorite(&post, on) {
							Ok(()) if on => {
								self.favorites.insert(key);
							}
							Ok(()) => {
								self.favorites.remove(&key);
							}
							Err(e) => self.error = Some(e.to_string()),
						}
						self.urgent = true;
					}
				}
				Action::ToggleVault(i) => {
					if let Some(post) = self.posts.get(i).cloned()
						&& let Some(site) = self.site_by_id(&post.site)
					{
						let key = post.key();
						let on = !self.vaulted.contains(&key);
						if self.keeping.insert(key) {
							self.file_note = Some(if on { format!("Keeping #{} in the vault…", post.id) } else { format!("Taking #{} out of the vault…", post.id) });
							self.worker.keep(vec![(site, post)], on);
						}
					}
				}
				Action::VaultTicked(on) => {
					let posts: Vec<_> = self.ticked_posts().into_iter().filter(|(_, p)| self.vaulted.contains(&p.key()) != on && !self.keeping.contains(&p.key())).collect();
					if !posts.is_empty() {
						self.file_note = Some(format!("{} {} {}…", if on { "Keeping" } else { "Taking out" }, posts.len(), if posts.len() == 1 { "post" } else { "posts" }));
						self.keeping.extend(posts.iter().map(|(_, p)| p.key()));
						self.worker.keep(posts, on);
					}
				}
				Action::ShowVault => {
					self.query = "vault:yes".into();
					let all = self.sites.clone();
					self.search_on(all);
				}
				Action::ShowFavorites => {
					self.query = "favorited:yes".into();
					let all = self.sites.clone();
					self.search_on(all);
				}
				Action::View(i) => {
					self.viewer = Some(i);
					self.viewer_original = false;
					self.select(i);
				}
				Action::CloseViewer => {
					self.viewer = None;
					self.playing = None;
					self.scroll_to_selected = true;
				}
				Action::Step(by) => self.step(by),
				Action::TogglePlay => match &mut self.playing {
					Some(Playing::Anim { clock, total, paused, .. }) => match paused.take() {
						Some(at) => *clock = std::time::Instant::now() - std::time::Duration::from_millis(at as u64),
						None => *paused = Some((clock.elapsed().as_millis() as u64 % *total as u64) as u32),
					},
					Some(Playing::Video { video, .. }) => video.toggle_pause(&self.ctx),
					_ => {}
				},
				Action::ToggleMute => {
					if let Some(Playing::Video { video, .. }) = &mut self.playing {
						video.toggle_mute(&self.ctx);
					}
				}
				Action::SetVolume(v) => {
					self.settings.volume = v;
					self.save_settings();
					if let Some(Playing::Video { video, .. }) = &mut self.playing {
						video.set_volume(v, &self.ctx);
					}
				}
				Action::Seek(at) => {
					if let Some(Playing::Video { video, .. }) = &mut self.playing {
						video.play_from(at, &self.ctx);
					}
				}
				Action::Similar(i, versions) => self.similar(i, versions),
				Action::SetRelation { subject, verb, object, state } => {
					if let Err(e) = self.store.lock().unwrap().set_relation(&subject, &verb, &object, state) {
						self.error = Some(e.to_string());
					}
					self.urgent = true;
				}
				Action::RunSaved(id) => {
					let saved = self.store.lock().unwrap().saved_searches().unwrap_or_default().into_iter().find(|s| s.id == id);
					if let Some(s) = saved {
						self.query = s.query;
						if s.sites.iter().any(|id| self.sites.iter().any(|x| x.id() == id)) {
							self.settings.sites = s.sites;
						}
						if !s.ratings.is_empty() {
							self.settings.ratings = s.ratings;
						}
						self.search();
						self.running_saved = Some(id);
						self.new_after = s.seen;
					}
				}
				Action::DeleteSaved(id) => {
					let _ = self.store.lock().unwrap().delete_search(id);
					if self.running_saved == Some(id) {
						self.running_saved = None;
						self.new_after.clear();
					}
					self.urgent = true;
				}
				Action::OpenSave => {
					self.save_open = true;
					self.save_note = None;
					self.save_name = self.query.chars().take(40).collect();
				}
				Action::More => self.more(),
				Action::Select(i) => {
					self.selected = Some(i);
					self.load_detail(None);
				}
				// Clicking a tag again takes it back out, so it's never added twice.
				Action::Include(t) => {
					let on = tags_panel::search_tags(&self.query).into_iter().find(|(n, _)| *n == t).map(|(_, on)| on);
					self.query = tags_panel::set_tag(&self.query, &t, if on == Some(true) { None } else { Some(true) });
				}
				Action::Exclude(t) => {
					let on = tags_panel::search_tags(&self.query).into_iter().find(|(n, _)| *n == t).map(|(_, on)| on);
					self.query = tags_panel::set_tag(&self.query, &t, if on == Some(false) { None } else { Some(false) });
				}
				Action::SetSearch(q) => {
					self.query = q;
					self.search();
				}
				Action::Accept(name) => {
					if let Some((at, _)) = typing_word(&self.query) {
						self.query.truncate(at);
						self.query.push_str(&name);
						self.query.push(' ');
					}
					self.suggestions.clear();
				}
				Action::OpenGroups(tag) => {
					self.groups.open = true;
					if let Some(t) = tag {
						self.groups.tag = t;
					}
				}
				Action::Translate(tag) => {
					self.translations.open = true;
					self.translations.tag = tag;
				}
				// Only web links from site data go to the browser: no files, no other schemes,
				// nothing that could read as an option.
				Action::Open(url) => {
					if url.starts_with("https://") || url.starts_with("http://") {
						let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
					}
				}
				Action::Save(i) => self.save_post(i),
				Action::Tick(i) => {
					if let Some(key) = self.posts.get(i).map(Post::key)
						&& !self.ticked.remove(&key)
					{
						self.ticked.insert(key);
					}
				}
				Action::TickAll => self.ticked = (0..self.posts.len()).filter(|&i| self.visible(i)).map(|i| self.posts[i].key()).collect(),
				Action::ClearTicks => {
					self.ticked.clear();
					self.tick_note = None;
				}
				Action::DownloadTicked => {
					let posts = self.ticked_posts();
					self.tick_note = Some(format!("Saving {} files…", posts.len()));
					self.worker.download(posts, self.download_dir(), None);
				}
				Action::FavoriteTicked(on) => {
					for (_, post) in self.ticked_posts() {
						let key = post.key();
						if self.favorites.contains(&key) == on {
							continue;
						}
						match self.store.lock().unwrap().set_favorite(&post, on) {
							Ok(()) if on => {
								self.favorites.insert(key);
							}
							Ok(()) => {
								self.favorites.remove(&key);
							}
							Err(e) => self.error = Some(e.to_string()),
						}
					}
					self.urgent = true;
				}
				Action::ShareTicked => {
					let Some(tool) = self.share_tool.clone() else { continue };
					let mut posts = self.ticked_posts();
					// One file goes straight from memory. The box takes several only
					// as files, so those are saved first, as Download would.
					if posts.len() == 1 {
						let (site, post) = posts.remove(0);
						self.share_post(site, post, tool);
					} else if !posts.is_empty() {
						self.tick_note = Some(format!("Saving {} files to share…", posts.len()));
						self.worker.download(posts, self.download_dir(), Some(tool));
					}
				}
				Action::Share(i) => {
					if let Some(tool) = self.share_tool.clone()
						&& let Some(post) = self.posts.get(i).cloned()
						&& let Some(site) = self.site_by_id(&post.site)
					{
						self.share_post(site, post, tool);
					}
				}
				Action::VoteTag(..)
				| Action::AddLink
				| Action::RemoveLink(_)
				| Action::AddLinkName
				| Action::KeepLink(_)
				| Action::RejectLink(_)
				| Action::AddOffered(..) => self.edit_graph(a),
			}
		}
	}

	fn edit_graph(&mut self, a: Action) {
		let Some(mut d) = self.detail.take() else {
			return;
		};
		let site_tags: Vec<String> = self.selected.and_then(|i| self.posts.get(i)).map(|p| p.tags.clone()).unwrap_or_default();
		let result = {
			let store = self.store.lock().unwrap();
			let g = store.graph();
			let actor = store.actor.as_str();
			match a {
				Action::VoteTag(name, vote) => g.vote_tag(&d.key, &name, actor, vote),
				Action::AddLink => {
					let members: Vec<String> = d.picked.iter().cloned().collect();
					let mut on_item = site_tags;
					on_item.extend(d.mine.iter().map(|t| t.name.clone()));
					g.add_link(&d.key, &d.kind, &members, actor, &on_item).map(|_| ())
				}
				Action::RemoveLink(id) => g.remove_link(id, actor),
				Action::KeepLink(id) => g.vote_link(id, actor, 1),
				Action::RejectLink(id) => g.vote_link(id, actor, -1),
				Action::AddOffered(kind, members) => {
					let mut on_item = site_tags;
					on_item.extend(d.mine.iter().map(|t| t.name.clone()));
					g.add_link(&d.key, &kind, &members, actor, &on_item).map(|_| ())
				}
				Action::AddLinkName => g.add_link_name(&d.new_link_name, actor).map(|_| d.kind = g.normalize(&d.new_link_name)),
				_ => Ok(()),
			}
		};
		d.error = result.err().map(|e| e.to_string());
		self.urgent = true;
		self.load_detail(Some(d));
	}

	fn top_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
		let mut toggled_tags = false;
		ui.add_space(4.0);
		ui.horizontal(|ui| {
			if ui.selectable_label(self.settings.show_tags, "☰ Tags").on_hover_text("Show the tags panel").clicked() {
				self.settings.show_tags = !self.settings.show_tags;
				toggled_tags = true;
			}
			let names: Vec<(String, String)> = self.sites.iter().map(|s| (s.id().to_string(), s.name().to_string())).collect();
			let picked: Vec<String> = self.current_sites().iter().map(|s| s.name().to_string()).collect();
			let current = match picked.as_slice() {
				[] => "pick a site".to_string(),
				[one] => one.clone(),
				many => format!("{} sites", many.len()),
			};
			egui::ComboBox::from_id_salt("site")
				.selected_text(current)
				.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
				.show_ui(ui, |ui| {
					ui.label(RichText::new("Tick several to search them together").weak());
					for (id, name) in &names {
						let mut on = self.settings.sites.contains(id);
						if ui.checkbox(&mut on, name).changed() {
							self.settings.sites.retain(|s| s != id);
							if on {
								self.settings.sites.push(id.clone());
							}
							self.save_settings();
						}
					}
					ui.separator();
					if ui.button("Tag translations…").clicked() {
						self.translations.open = true;
						ui.close();
					}
				});
			// Laid out from the right, so Settings and the buttons always fit and
			// the search box takes whatever width is left.
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				if ui.button("⚙").on_hover_text("Settings").clicked() {
					self.settings_open = true;
				}
				let rated = |r: Rating| self.settings.ratings.contains(&r);
				let summary = match Rating::ALL.iter().filter(|r| rated(**r)).count() {
					3 => "All ratings".to_string(),
					0 => "No rating".to_string(),
					_ => Rating::ALL.iter().filter(|r| rated(**r)).map(|r| r.label()).collect::<Vec<_>>().join(" + "),
				};
				egui::ComboBox::from_id_salt("ratings")
					.selected_text(summary)
					.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
					.show_ui(ui, |ui| {
						for r in Rating::ALL {
							let mut on = self.settings.ratings.contains(&r);
							if ui.checkbox(&mut on, r.label()).changed() {
								self.settings.ratings.retain(|x| *x != r);
								if on {
									self.settings.ratings.push(r);
									self.settings.ratings.sort();
								}
								self.save_settings();
							}
						}
					});
				if ui.button("♥").on_hover_text("Your favorites (kept on this computer)").clicked() {
					actions.push(Action::ShowFavorites);
				}
				if ui.button("Vault").on_hover_text("Posts kept with their files, sealed on this computer: here when the site isn't").clicked() {
					actions.push(Action::ShowVault);
				}
				if self.settings.taste.enabled
					&& !self.settings.show_tags
					&& ui.button("Guide").on_hover_text("The AI guide lives in the left panel").clicked()
				{
					self.settings.show_tags = true;
					self.save_settings();
				}

				if ui.add_enabled(!self.query.trim().is_empty(), egui::Button::new("☆ Save")).on_hover_text("Save this search").clicked() {
					actions.push(Action::OpenSave);
				}
				let search_clicked = ui.button("Search").clicked();
				let edit = egui::TextEdit::singleline(&mut self.query)
					.hint_text("fox (smile | grin) -sketch   ·   dog eat")
					.desired_width(ui.available_width());
				let response = ui.add(edit);
				if response.changed() {
					match typing_word(&self.query) {
						Some((_, w)) if w != self.suggest_word => {
							self.suggest_word = w.to_string();
							if let Some(site) = self.current_sites().into_iter().next() {
								self.worker.suggest(site, w.to_string());
							}
						}
						None => {
							self.suggest_word.clear();
							self.suggestions.clear();
						}
						_ => {}
					}
				}
				let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
				let tab = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Tab));
				if tab && let Some(first) = self.suggestions.first() {
					actions.push(Action::Accept(first.name.clone()));
					response.request_focus();
				}
				if search_clicked || enter {
					actions.push(Action::Search);
				}
			});
		});
		if !self.suggestions.is_empty() && typing_word(&self.query).is_some() {
			ui.horizontal_wrapped(|ui| {
				ui.label(RichText::new("Tab ⇥").weak());
				for s in self.suggestions.iter().take(10) {
					let label = match &s.alias {
						Some(a) => format!("{a} → {} ({})", s.name, short_count(s.count)),
						None => format!("{} ({})", s.name, short_count(s.count)),
					};
					if ui.button(RichText::new(label).color(category_color(&s.category))).clicked() {
						actions.push(Action::Accept(s.name.clone()));
					}
				}
			});
		}
		if !self.queries.is_empty() || !self.notes.is_empty() {
			egui::CollapsingHeader::new(RichText::new("How this search runs").weak()).id_salt("plan").show(ui, |ui| {
				for q in &self.queries {
					ui.monospace(if q.is_empty() { "(newest posts)" } else { q });
				}
				for n in &self.notes {
					ui.label(RichText::new(n).weak());
				}
			});
		}
		ui.add_space(2.0);
		if toggled_tags {
			self.save_settings();
		}
	}

	fn grid(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
		if let Some(what) = &self.showing {
			ui.horizontal(|ui| {
				ui.strong(what);
				if ui.button("Back to search").on_hover_text("Run the search in the box again").clicked() {
					actions.push(Action::Search);
				}
			});
		}
		if let Some(e) = &self.error {
			ui.colored_label(Color32::from_rgb(220, 90, 90), e);
		}
		if self.posts.is_empty() {
			ui.centered_and_justified(|ui| {
				ui.label(if self.busy {
					"Searching…".to_string()
				} else if let Some(why) = self.notes.first().filter(|_| self.showing.is_some() && self.error.is_none()) {
					why.clone()
				} else if self.searched && self.error.is_none() {
					format!("Nothing matched (checked {} posts).", self.checked)
				} else if self.error.is_some() {
					"Change the search and press Enter.".to_string()
				} else {
					"Type a search and press Enter.".to_string()
				});
			});
			return;
		}
		if !self.ticked.is_empty() || self.tick_note.is_some() {
			self.ticked_bar(ui, actions);
		}
		egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
			self.grid_cols = ((ui.available_width() + 6.0) / (THUMB + 6.0)).floor().max(1.0) as usize;
			self.grid_rows = (ui.available_height() / (THUMB + 6.0)).ceil().max(1.0) as usize;
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing = Vec2::splat(6.0);
				for i in 0..self.posts.len() {
					if !self.settings.show_imageless && imageless(&self.posts[i]) {
						continue;
					}
					let site = self.posts[i].site.clone();
					// Gelbooru refuses apps its images; don't ask for them.
					let url = self.posts[i].preview_url.clone().filter(|_| self.site_shows(&site));
					let (rect, response) = ui.allocate_exact_size(Vec2::splat(THUMB), Sense::click());
					// Only thumbnails on screen (or a couple of rows off it) are fetched
					// and kept; the rest are let go once there are many.
					let near = ui.is_rect_visible(rect.expand(2.0 * THUMB));
					let tex = url.as_deref().filter(|_| near).and_then(|u| self.texture(&site, u)).cloned();
					let failed = url.as_deref().is_some_and(|u| matches!(self.textures.get(u), Some(Tex::Failed)));
					let painter = ui.painter_at(rect);
					painter.rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
					match &tex {
						Some(t) => {
							let size = t.size_vec2();
							let scale = (THUMB / size.x).min(THUMB / size.y);
							let img = egui::Rect::from_center_size(rect.center(), size * scale);
							painter.image(
								t.id(),
								img,
								egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
								Color32::WHITE,
							);
						}
						None => {
							let p = &self.posts[i];
							let text = if imageless(p) {
								format!("{} sent this\nwithout an address", p.site)
							} else if !self.site_shows(&p.site) {
								format!("{} only shows\nits images on\nits own website", p.site)
							} else if failed {
								"couldn't load".to_string()
							} else if p.preview_url.is_none() {
								format!("{} · no preview", p.ext)
							} else {
								"…".into()
							};
							painter.text(
								rect.center(),
								egui::Align2::CENTER_CENTER,
								text,
								egui::FontId::proportional(13.0),
								ui.visuals().weak_text_color(),
							);
						}
					}
					let p = &self.posts[i];
					if matches!(p.ext.as_str(), "webm" | "mp4" | "swf" | "gif") {
						painter.text(
							rect.left_top() + Vec2::new(6.0, 4.0),
							egui::Align2::LEFT_TOP,
							p.ext.to_uppercase(),
							egui::FontId::monospace(11.0),
							Color32::YELLOW,
						);
					}
					if let Some(t) = &self.hover_tag
						&& !p.has_tag(t)
					{
						painter.rect_filled(rect, 4.0, Color32::from_black_alpha(190));
					}
					if self.new_after.get(&p.site).is_some_and(|seen| p.id > *seen) {
						// Left of the tick box.
						let badge = egui::Rect::from_min_size(rect.right_top() + Vec2::new(-72.0, 8.0), Vec2::new(38.0, 18.0));
						painter.rect_filled(badge, 4.0, Color32::from_rgb(220, 70, 90));
						painter.text(badge.center(), egui::Align2::CENTER_CENTER, "NEW", egui::FontId::proportional(11.0), Color32::WHITE);
					}
					if self.settings.sites.len() > 1 {
						painter.text(
							rect.right_bottom() - Vec2::new(6.0, 4.0),
							egui::Align2::RIGHT_BOTTOM,
							&p.site,
							egui::FontId::proportional(11.0),
							Color32::from_white_alpha(200),
						);
					}
					if self.favorites.contains(&p.key()) {
						painter.text(rect.left_bottom() + Vec2::new(6.0, -4.0), egui::Align2::LEFT_BOTTOM, "♥", egui::FontId::proportional(16.0), Color32::from_rgb(230, 90, 120));
					}
					if self.vaulted.contains(&p.key()) {
						painter.text(rect.left_bottom() + Vec2::new(26.0, -4.0), egui::Align2::LEFT_BOTTOM, "⬇", egui::FontId::proportional(15.0), Color32::from_rgb(110, 190, 255));
					}
					// The tick box, top right, over the thumbnail so its clicks come first.
					let key = p.key();
					let ticked = self.ticked.contains(&key);
					let tick_rect = egui::Rect::from_min_size(rect.right_top() + Vec2::new(-28.0, 6.0), Vec2::splat(22.0));
					let tick = ui.interact(tick_rect, ui.scope_id().with(("tick", &key)), Sense::click()).on_hover_text(if self.share_tool.is_some() {
						"Tick, to download, favorite or share several at once"
					} else {
						"Tick, to download or favorite several at once"
					});
					let (fill, line) = if ticked {
						(ui.visuals().selection.bg_fill, Color32::WHITE)
					} else if tick.hovered() {
						(Color32::from_black_alpha(170), Color32::WHITE)
					} else {
						(Color32::from_black_alpha(110), Color32::from_white_alpha(170))
					};
					painter.rect_filled(tick_rect, 4.0, fill);
					painter.rect_stroke(tick_rect, 4.0, egui::Stroke::new(1.5, line), egui::StrokeKind::Inside);
					if ticked {
						painter.text(tick_rect.center(), egui::Align2::CENTER_CENTER, "✓", egui::FontId::proportional(16.0), Color32::WHITE);
					}
					if tick.clicked() {
						actions.push(Action::Tick(i));
					}
					if self.selected == Some(i) {
						if self.scroll_to_selected {
							ui.scroll_to_rect(rect, None);
							self.scroll_to_selected = false;
						}
						painter.rect_stroke(rect, 4.0, egui::Stroke::new(3.0, ui.visuals().selection.bg_fill), egui::StrokeKind::Inside);
					} else if response.hovered() {
						painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, ui.visuals().weak_text_color()), egui::StrokeKind::Inside);
					}
					let response = response.on_hover_text(format!("#{} · score {} · {}×{}", p.id, p.score, p.width, p.height));
					if response.double_clicked() {
						actions.push(Action::View(i));
					} else if response.clicked() && ui.input(|i| i.modifiers.command) {
						actions.push(Action::Tick(i));
					} else if response.clicked() {
						actions.push(Action::Select(i));
					}
					response.context_menu(|ui| self.post_menu(ui, i, true, actions));
				}
			});
			ui.add_space(12.0);
			ui.horizontal(|ui| {
				let hidden = if self.settings.show_imageless { 0 } else { self.posts.iter().filter(|p| imageless(p)).count() };
				ui.label(RichText::new(format!("{} shown · {} checked", self.posts.len() - hidden, self.checked)).weak());
				if hidden > 0 {
					let sites: BTreeSet<&str> = self.posts.iter().filter(|p| imageless(p)).map(|p| p.site.as_str()).collect();
					let sites = sites.into_iter().collect::<Vec<_>>().join(", ");
					ui.label(RichText::new(format!("· {hidden} hidden (no addresses from {sites})"))
						.color(Color32::from_rgb(230, 170, 60)))
						.on_hover_text("These came without image addresses. Some sites need a login; some (TBIB) never send them and only give the file name.");
				}
				if self.running_saved.is_some() {
					let new = self.posts.iter().filter(|p| self.new_after.get(&p.site).is_some_and(|seen| p.id > *seen)).count();
					ui.label(RichText::new(format!("· {new} new since last time")).color(Color32::from_rgb(220, 70, 90)));
				}
				if self.busy {
					ui.spinner();
				} else if !self.done && ui.button("Load more").clicked() {
					actions.push(Action::More);
				}
			});
			ui.add_space(12.0);
		});
	}

	/// What can be done to all the ticked posts at once, and how the last of it went.
	/// A post's right-click menu, the same wherever the post is shown.
	fn post_menu(&self, ui: &mut egui::Ui, i: usize, view_large: bool, actions: &mut Vec<Action>) {
		let Some(post) = self.posts.get(i) else { return };
		if ui.button("Save file…").on_hover_text("The full file, not the thumbnail or sample").clicked() {
			actions.push(Action::Save(i));
		}
		let kept = self.vaulted.contains(&post.key());
		if ui
			.button(if kept { "Remove from vault" } else { "Save in vault" })
			.on_hover_text(if kept { "Deletes the copy kept here" } else { "Keeps the post and its file sealed on this computer, so it's here when the site isn't" })
			.clicked()
		{
			actions.push(Action::ToggleVault(i));
		}
		if self.share_tool.is_some() && ui.button("Share").on_hover_text("Opens the share box with this file").clicked() {
			actions.push(Action::Share(i));
		}
		if view_large && ui.button("View large").clicked() {
			actions.push(Action::View(i));
		}
		if ui.button("Open page").clicked() {
			actions.push(Action::Open(post.page_url.clone()));
		}
		if ui.button(if self.favorites.contains(&post.key()) { "Remove from favorites" } else { "Add to favorites" }).clicked() {
			actions.push(Action::ToggleFavorite(i));
		}
	}

	fn ticked_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
		let n = self.ticked.len();
		let dir = self.download_dir();
		ui.horizontal_wrapped(|ui| {
			if n > 0 {
				ui.strong(format!("{n} ticked"));
				if ui.button("↓ Download").on_hover_text(format!("Saves each one's full file to {}", dir.display())).clicked() {
					actions.push(Action::DownloadTicked);
				}
				let all_favorites = self.posts.iter().filter(|p| self.ticked.contains(&p.key())).all(|p| self.favorites.contains(&p.key()));
				let (label, hover) = if all_favorites { ("♡ Unfavorite", "Takes them out of your favorites") } else { ("♥ Favorite", "Adds them to your favorites") };
				if ui.button(label).on_hover_text(hover).clicked() {
					actions.push(Action::FavoriteTicked(!all_favorites));
				}
				let all_kept = self.posts.iter().filter(|p| self.ticked.contains(&p.key())).all(|p| self.vaulted.contains(&p.key()));
				let (label, hover) = if all_kept {
					("Remove from vault", "Deletes the copies kept here")
				} else {
					("⬇ Save in vault", "Keeps them and their files sealed on this computer, so they're here when the site isn't")
				};
				if ui.button(label).on_hover_text(hover).clicked() {
					actions.push(Action::VaultTicked(!all_kept));
				}
				if self.share_tool.is_some() {
					let hover = if n == 1 {
						"Opens the share box with this file".to_string()
					} else {
						format!("Saves them to {}, then opens the share box with all of them", dir.display())
					};
					if ui.button("Share").on_hover_text(hover).clicked() {
						actions.push(Action::ShareTicked);
					}
				}
				if ui.button("Tick all").clicked() {
					actions.push(Action::TickAll);
				}
				if ui.button("Clear").on_hover_text("Untick them all").clicked() {
					actions.push(Action::ClearTicks);
				}
			}
			if let Some(note) = &self.tick_note {
				ui.label(RichText::new(note).weak());
			}
		});
		ui.separator();
	}

	fn detail(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
		let Some(post) = self.selected.and_then(|i| self.posts.get(i)).cloned() else {
			return;
		};
		let query = self.query.clone();
		egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
			let video = matches!(post.ext.as_str(), "webm" | "mp4" | "swf");
			let animated = video || post.ext == "gif";
			let url = post.file_url.clone().or(post.sample_url.clone()).or(post.preview_url.clone());
			if !self.site_shows(&post.site) {
				ui.label(
					RichText::new(format!(
						"{} only lets its own website show its images (hotlink protection), so it can't be shown here. Open page shows it in your browser.",
						post.site
					))
					.weak(),
				);
			} else if animated && media_ok(video) && let Some(file) = post.file_url.clone() {
				if self.playing.as_ref().is_none_or(|p| p.url() != file) {
					if let Some(site) = self.site_by_id(&post.site) {
						self.worker.media(site, file.clone(), video);
					}
					self.playing = Some(Playing::Loading(file));
				}
				self.play(ui, self.selected, true, actions);
			} else if let Some(t) = url.as_deref().and_then(|u| self.big_texture(&post.site, u)) {
				let w = ui.available_width();
				let size = t.size_vec2();
				let pic = ui.add(egui::Image::from_texture(&t).fit_to_exact_size(Vec2::new(w, size.y * w / size.x)).sense(Sense::click()));
				if let Some(i) = self.selected {
					pic.context_menu(|ui| self.post_menu(ui, i, true, actions));
				}
			} else if url.is_some() {
				ui.spinner();
			}
			ui.horizontal(|ui| {
				ui.strong(format!("#{}", post.id));
				ui.label(format!(
					"{} · score {} · ♥ {} · {}×{} {}",
					post.rating.label(),
					post.score,
					post.fav_count,
					post.width,
					post.height,
					post.ext
				));
			});
			ui.horizontal_wrapped(|ui| {
				let fav = self.favorites.contains(&post.key());
				let heart = RichText::new(if fav { "♥ Favorite" } else { "♡ Favorite" });
				let heart = if fav { heart.color(Color32::from_rgb(230, 90, 120)) } else { heart };
				if ui.button(heart).on_hover_text("Kept on this computer, encrypted (F)").clicked()
					&& let Some(i) = self.selected
				{
					actions.push(Action::ToggleFavorite(i));
				}
				let key = post.key();
				let (label, hover) = if self.keeping.contains(&key) {
					("Vault…", "Working on it")
				} else if self.vaulted.contains(&key) {
					("⬇ In vault", "Kept with its file, here without the site. Click to take it out and delete the copy")
				} else {
					("Save in vault", "Keeps the post and its file sealed on this computer, so it's here when the site isn't")
				};
				if ui.button(label).on_hover_text(hover).clicked()
					&& let Some(i) = self.selected
				{
					actions.push(Action::ToggleVault(i));
				}
				if ui.button("View large").on_hover_text("Or double-click it · Enter").clicked()
					&& let Some(i) = self.selected
				{
					actions.push(Action::View(i));
				}
				if ui.button("Open page").clicked() {
					actions.push(Action::Open(post.page_url.clone()));
				}
				if let Some(f) = &post.file_url
					&& ui.button("Open file").clicked()
				{
					actions.push(Action::Open(f.clone()));
				}
			});
			let info = ui.group(|ui| {
				ui.horizontal(|ui| {
					ui.label(RichText::new("Site").weak());
					ui.strong(&post.site);
					ui.label(RichText::new(format!("· #{}{}", post.id, if post.ext.is_empty() { "" } else { " · " })).weak());
					if !post.ext.is_empty() {
						ui.label(RichText::new(&post.ext).weak());
					}
				});
				ui.horizontal(|ui| {
					ui.label(RichText::new("File").weak());
					match &post.file_url {
						Some(f) => {
							let r = ui
								.add(egui::Label::new(RichText::new(f).monospace().small()).truncate().sense(Sense::click()))
								.on_hover_text("Click to copy the address");
							if r.clicked() {
								ui.ctx().copy_text(f.clone());
							}
						}
						None => {
							ui.label(RichText::new("the site sent no file").weak());
						}
					}
				});
				if !post.sources.is_empty() {
					ui.horizontal(|ui| {
						ui.label(RichText::new("Source").weak());
						for (n, src) in post.sources.iter().take(2).enumerate() {
							if n > 0 {
								ui.label("·");
							}
							if ui
								.add(egui::Label::new(RichText::new(src).small()).truncate().sense(Sense::click()))
								.on_hover_text("Click to open")
								.clicked()
							{
								actions.push(Action::Open(src.clone()));
							}
						}
					});
				}
				ui.horizontal(|ui| {
					ui.label(RichText::new(format!("{}·{}·{} · {}", post.width, post.height, post.rating.label(), post.created_at)).weak().small());
				});
			});
			if let Some(i) = self.selected {
				info.response.context_menu(|ui| self.post_menu(ui, i, true, actions));
			}
			if let Some(note) = &self.file_note {
				ui.label(RichText::new(note).weak().small());
			}
			ui.horizontal(|ui| {
				if ui.button("Find similar").on_hover_text("The same artist drawing the same characters; when there's nothing else, posts sharing its most telling tags").clicked()
					&& let Some(i) = self.selected
				{
					actions.push(Action::Similar(i, false));
				}
				// e621's picture search is open without an account; Danbooru's isn't.
				if matches!(post.site.as_str(), "e621" | "e926")
					&& ui.button("Other versions").on_hover_text("Its parent and children on e621 (edits, variants), and copies e621's picture search finds").clicked()
					&& let Some(i) = self.selected
				{
					actions.push(Action::Similar(i, true));
				}
			});
			let Some(d) = self.detail.as_mut() else { return };
			if let Some(e) = &d.error {
				ui.colored_label(Color32::from_rgb(220, 90, 90), e);
			}

			ui.separator();
			ui.heading("Links");
			let shown: Vec<&ItemLink> = d.links.iter().filter(|l| l.score > 0).collect();
			if shown.is_empty() && d.offered.is_empty() {
				ui.label(
					RichText::new(
						"Tick tags below, then link them: e.g. relation: rabbit · eat · carrot. Posts with the same tags get the link filled in.",
					)
					.weak(),
				);
			}
			for l in shown {
				ui.horizontal(|ui| {
					let text = format!("{}: {}", l.kind, l.members.join(" · "));
					if ui.link(&text).on_hover_text("Search for this link").clicked() {
						actions.push(Action::SetSearch(format!("{}[{}]", l.kind, l.members.join(" "))));
					}
					if l.mine == 0 {
						// Filled in from a link made before: keep it, or turn it down for this post.
						ui.label(RichText::new("filled in").small().italics().color(Color32::from_rgb(150, 150, 220)));
						if ui.small_button("✓").on_hover_text("Keep it").clicked() {
							actions.push(Action::KeepLink(l.id));
						}
						if ui.small_button("✕").on_hover_text("Not on this post").clicked() {
							actions.push(Action::RejectLink(l.id));
						}
					} else if ui.small_button("✕").on_hover_text("Remove link").clicked() {
						actions.push(Action::RemoveLink(l.id));
					}
				});
			}
			for s in &d.offered {
				ui.horizontal(|ui| {
					if ui.small_button("+").on_hover_text(format!("You've made this link on {} other posts", s.uses)).clicked() {
						actions.push(Action::AddOffered(s.kind.clone(), s.members.clone()));
					}
					ui.label(RichText::new(format!("{}: {}", s.kind, s.members.join(" · "))).weak().italics());
				});
			}
			ui.horizontal(|ui| {
				egui::ComboBox::from_id_salt("kind").selected_text(&d.kind).show_ui(ui, |ui| {
					for n in &d.link_names {
						ui.selectable_value(&mut d.kind, n.clone(), n);
					}
				});
				let label = format!("Link {} ticked", d.picked.len());
				if ui.add_enabled(d.picked.len() >= 2, egui::Button::new(label)).clicked() {
					actions.push(Action::AddLink);
				}
			});
			ui.horizontal(|ui| {
				ui.add(egui::TextEdit::singleline(&mut d.new_link_name).hint_text("new link name").desired_width(140.0));
				if ui.add_enabled(!d.new_link_name.trim().is_empty(), egui::Button::new("Add name")).clicked() {
					actions.push(Action::AddLinkName);
				}
			});

			ui.separator();
			ui.heading("Your tags");
			for t in &d.mine {
				ui.horizontal(|ui| {
					let mut on = d.picked.contains(&t.name);
					if ui.checkbox(&mut on, "").changed() {
						toggle(&mut d.picked, &t.name, on);
					}
					tag_button(ui, &t.name, Color32::from_rgb(120, 200, 140), &query, actions);
					if ui.small_button("✕").on_hover_text("Remove your tag").clicked() {
						actions.push(Action::VoteTag(t.name.clone(), 0));
					}
				});
			}
			ui.horizontal(|ui| {
				let r = ui.add(egui::TextEdit::singleline(&mut d.new_tag).hint_text("add a tag of your own").desired_width(160.0));
				let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
				if (ui.button("Add").clicked() || enter) && !d.new_tag.trim().is_empty() {
					actions.push(Action::VoteTag(std::mem::take(&mut d.new_tag), 1));
				}
			});

			ui.separator();
			ui.heading("Site tags");
			ui.label(RichText::new("Click to add to the search, right-click for more.").weak());
			for (cat, tags) in &post.categories {
				ui.label(RichText::new(cat).strong().color(category_color(cat)));
				for t in tags {
					ui.horizontal(|ui| {
						let mut on = d.picked.contains(t);
						if ui.checkbox(&mut on, "").changed() {
							toggle(&mut d.picked, t, on);
						}
						tag_button(ui, t, category_color(cat), &query, actions);
					});
				}
			}
		});
	}

	/// One post large, with ◀ ▶ (← →) through the results, fit or full size
	/// (Z), the original file, and ♥ (F). Esc goes back to the grid.
	fn viewer(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
		let Some(i) = self.viewer else { return };
		let Some(post) = self.posts.get(i).cloned() else {
			self.viewer = None;
			return;
		};
		let shown: Vec<usize> = (0..self.posts.len()).filter(|&j| self.visible(j)).collect();
		let at = shown.iter().position(|&j| j == i).map_or(0, |p| p + 1);
		let video = matches!(post.ext.as_str(), "webm" | "mp4" | "swf");
		let bar = ui.horizontal(|ui| {
			if ui.button("◀").on_hover_text("Previous (←)").clicked() {
				actions.push(Action::Step(-1));
			}
			if ui.button("▶").on_hover_text("Next (→)").clicked() {
				actions.push(Action::Step(1));
			}
			ui.label(format!("{at} of {}{}", shown.len(), if self.done { "" } else { "+" }));
			ui.separator();
			ui.label(RichText::new(format!("#{} · {} · {}×{} {}", post.id, post.site, post.width, post.height, post.ext)).weak());
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				if ui.button("✕").on_hover_text("Back to the results (Esc)").clicked() {
					actions.push(Action::CloseViewer);
				}
				let size_label = if self.viewer_actual { "Full size" } else { "Fit" };
				if ui.button(size_label).on_hover_text("Fit to the window or full size (Z)").clicked() {
					self.viewer_actual = !self.viewer_actual;
				}
				if post.file_url.is_some() && !video {
					ui.checkbox(&mut self.viewer_original, "Original").on_hover_text("The full file instead of the site's sample");
				}
				let fav = self.favorites.contains(&post.key());
				if ui.button(RichText::new(if fav { "♥" } else { "♡" }).color(Color32::from_rgb(230, 90, 120))).on_hover_text("Favorite (F)").clicked() {
					actions.push(Action::ToggleFavorite(i));
				}
				if ui.button("Open page").clicked() {
					actions.push(Action::Open(post.page_url.clone()));
				}
				if (video || post.ext == "gif")
					&& let Some(f) = &post.file_url
					&& ui.button("Open file").on_hover_text("In your own player or browser").clicked()
				{
					actions.push(Action::Open(f.clone()));
				}
			});
		});
		bar.response.context_menu(|ui| self.post_menu(ui, i, false, actions));
		ui.separator();
		if !self.site_shows(&post.site) {
			ui.centered_and_justified(|ui| {
				ui.label(format!(
					"{} only lets its own website show its images (hotlink protection). “Open page” shows it in your browser.",
					post.site
				))
			});
			return;
		}
		// GIFs and videos play here: the file, downloaded into memory.
		if (video || post.ext == "gif") && media_ok(video)
			&& let Some(file) = post.file_url.clone()
		{
			if self.playing.as_ref().is_none_or(|p| p.url() != file) {
				if let Some(site) = self.site_by_id(&post.site) {
					self.worker.media(site, file.clone(), video);
				}
				self.playing = Some(Playing::Loading(file));
			}
			self.play(ui, Some(i), false, actions);
			return;
		}
		let url = if video {
			post.sample_url.clone().or(post.preview_url.clone())
		} else if self.viewer_original {
			post.file_url.clone().or(post.sample_url.clone())
		} else {
			post.sample_url.clone().or(post.file_url.clone())
		}
		.or(post.preview_url.clone());
		let Some(url) = url else {
			ui.centered_and_justified(|ui| ui.label(format!("{} sent no image for this post.", post.site)));
			return;
		};
		match self.big_texture(&post.site, &url) {
			Some(t) => {
				let size = t.size_vec2();
				let pic = if self.viewer_actual {
					egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
						ui.add(egui::Image::from_texture(&t).fit_to_exact_size(size)).interact(Sense::click())
					}).inner
				} else {
					let room = ui.available_size();
					let scale = (room.x / size.x).min(room.y / size.y).min(3.0);
					ui.centered_and_justified(|ui| {
						ui.add(egui::Image::from_texture(&t).fit_to_exact_size(size * scale)).interact(Sense::click())
					}).inner
				};
				pic.context_menu(|ui| self.post_menu(ui, i, false, actions));
			}
			None => {
				ui.centered_and_justified(|ui| ui.spinner());
			}
		}
	}

	/// Draws the GIF or video in the large view, with its controls.
	/// `i` is the post playing, for its right-click menu (`view_large` adds View large to it).
	fn play(&mut self, ui: &mut egui::Ui, i: Option<usize>, view_large: bool, actions: &mut Vec<Action>) {
		let actual = self.viewer_actual;
		let show = |ui: &mut egui::Ui, t: &TextureHandle, room: Vec2| -> egui::Response {
			let size = t.size_vec2();
			if actual {
				egui::ScrollArea::both()
					.auto_shrink(false)
					.show(ui, |ui| ui.add(egui::Image::from_texture(t).fit_to_exact_size(size).sense(Sense::click())))
					.inner
			} else {
				let scale = (room.x / size.x).min(room.y / size.y).min(3.0);
				ui.allocate_ui(room, |ui| {
					ui.centered_and_justified(|ui| ui.add(egui::Image::from_texture(t).fit_to_exact_size(size * scale).sense(Sense::click()))).inner
				})
				.inner
			}
		};
		let ctx = ui.ctx().clone();
		let mut pic = None;
		match &mut self.playing {
			None => {}
			Some(Playing::Loading(_)) => {
				ui.centered_and_justified(|ui| {
					ui.horizontal(|ui| {
						ui.spinner();
						ui.label("Loading…");
					});
				});
			}
			Some(Playing::Failed(_, e)) => {
				ui.centered_and_justified(|ui| ui.label(format!("Couldn't play this here: {e}. “Open file” plays it elsewhere.")));
			}
			Some(Playing::Anim { frames, total, clock, paused, .. }) => {
				let at = paused.unwrap_or((clock.elapsed().as_millis() as u64 % *total as u64) as u32);
				let mut acc = 0;
				let mut shown = 0;
				for (i, (_, ms)) in frames.iter().enumerate() {
					if at < acc + ms {
						shown = i;
						break;
					}
					acc += ms;
				}
				let tex = frames[shown].0.clone();
				let room = room_for(ui, tex.size_vec2(), 28.0);
				pic = Some(show(ui, &tex, room));
				ui.horizontal(|ui| {
					if ui.button(if paused.is_some() { "▶" } else { "⏸" }).on_hover_text("Play or pause (Space)").clicked() {
						actions.push(Action::TogglePlay);
					}
					ui.label(RichText::new(format!("frame {} of {}", shown + 1, frames.len())).weak());
				});
				if paused.is_none() && frames.len() > 1 {
					ctx.request_repaint_after(std::time::Duration::from_millis((acc + frames[shown].1).saturating_sub(at).max(10) as u64));
				}
			}
			Some(Playing::Video { video, tex, seen, .. }) => {
				// One that can't be decoded isn't restarted on every repaint.
				if video.broken() {
					ui.label(RichText::new("ffmpeg keeps stopping before the first frame, so it isn't started again. “Open file” plays it elsewhere.").weak());
				} else if video.ended() && !video.paused {
					// The end loops to the start; a stop while it's still downloading
					// (the network stalled) picks up where it was.
					let at = if video.loaded() { 0.0 } else { video.position() };
					video.play_from(at, &ctx);
					*seen = 0;
				}
				if let Some((n, img)) = video.frame_after(*seen) {
					*seen = n;
					match tex {
						// Each frame is written over the last, not given a new texture.
						Some(t) if t.size() == img.size => t.set_partial([0, 0], img, egui::TextureOptions::LINEAR),
						Some(t) => t.set(img, egui::TextureOptions::LINEAR),
						None => *tex = Some(ctx.load_texture("video", img, egui::TextureOptions::LINEAR)),
					}
				}
				match tex {
					Some(t) => {
						let room = room_for(ui, t.size_vec2(), 32.0);
						pic = Some(show(ui, t, room));
					}
					None => {
						let room = room_for(ui, Vec2::new(16.0, 9.0), 32.0);
						ui.allocate_ui(room, |ui| ui.centered_and_justified(|ui| ui.spinner()));
					}
				}
				ui.horizontal(|ui| {
					if ui.button(if video.paused { "▶" } else { "⏸" }).on_hover_text("Play or pause (Space)").clicked() {
						actions.push(Action::TogglePlay);
					}
					// Laid out from the right, the seek bar last, so it takes only what the
					// others leave. Sized from the panel's width instead, a row too wide for
					// the side panel widened it, which widened the bar, until it filled the window.
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						if video.has_audio {
							// The level shows as it's dragged; ffmpeg takes it when let go.
							ui.spacing_mut().slider_width = 90.0;
							let r = ui.add(egui::Slider::new(&mut video.volume, 0.0..=1.0).show_value(false));
							let r = r.on_hover_text(format!("Volume {:.0}%", video.volume * 100.0));
							if r.drag_stopped() || (r.changed() && !r.dragged()) {
								actions.push(Action::SetVolume(video.volume));
							}
							if ui.button(if video.muted { "🔇" } else { "🔊" }).on_hover_text("Sound on or off (M)").clicked() {
								actions.push(Action::ToggleMute);
							}
						} else {
							ui.label(RichText::new("no sound").weak());
						}
						if !video.loaded() {
							ui.label(RichText::new("downloading…").weak());
						}
						ui.label(format!("{} / {}", media::clock(video.position()), media::clock(video.duration)));
						let mut at = video.position();
						if video.duration > 0.0 {
							ui.spacing_mut().slider_width = (ui.available_width() - ui.spacing().item_spacing.x).max(40.0);
							let r = ui
								.add_enabled(video.loaded(), egui::Slider::new(&mut at, 0.0..=video.duration).show_value(false))
								.on_disabled_hover_text("Still downloading: seeking works once it's all here");
							if r.drag_stopped() || (r.changed() && !r.dragged()) {
								actions.push(Action::Seek(at));
							}
						}
					});
				});
				// No timer: each new frame asks for the repaint that shows it, so
				// the window redraws at the video's own rate.
			}
		}
		if let (Some(pic), Some(i)) = (pic, i) {
			pic.context_menu(|ui| self.post_menu(ui, i, view_large, actions));
		}
	}

	fn save_window(&mut self, ctx: &egui::Context) {
		if !self.save_open {
			return;
		}
		let mut open = true;
		let mut save = false;
		egui::Window::new("Save search").open(&mut open).resizable(false).collapsible(false).show(ctx, |ui| {
			ui.monospace(&self.query);
			ui.label(RichText::new(format!("on {} · {}", self.current_sites().iter().map(|s| s.name()).collect::<Vec<_>>().join(", "), self.settings.ratings.iter().map(|r| r.label()).collect::<Vec<_>>().join(", "))).weak());
			let r = ui.add(egui::TextEdit::singleline(&mut self.save_name).hint_text("name").desired_width(260.0));
			save = ui.button("Save").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
			ui.label(RichText::new("Kept encrypted in your vault. Next time it marks what's new.").weak());
			if let Some(n) = &self.save_note {
				ui.colored_label(Color32::from_rgb(220, 90, 90), n);
			}
		});
		if save {
			let ids: Vec<String> = self.current_sites().iter().map(|s| s.id().to_string()).collect();
			let saved = self.store.lock().unwrap().save_search(&self.save_name, &self.query, &ids, &self.settings.ratings);
			match saved {
				Ok(id) => {
					self.save_open = false;
					self.running_saved = Some(id);
					// What's showing now counts as seen.
					let mut newest: HashMap<String, u64> = HashMap::new();
					for p in &self.posts {
						let n = newest.entry(p.site.clone()).or_insert(0);
						*n = (*n).max(p.id);
					}
					let _ = self.store.lock().unwrap().mark_seen(id, &newest);
					self.urgent = true;
				}
				Err(e) => self.save_note = Some(e.to_string()),
			}
		}
		self.save_open &= open;
	}

	fn save_as_window(&mut self, ctx: &egui::Context) {
		let Some(d) = self.save_dialog.as_mut() else { return };
		let mut save = false;
		let mut cancel = false;
		egui::Window::new("Save file").collapsible(false).resizable(true).default_width(560.0).show(ctx, |ui| {
			ui.label(RichText::new(d.dir.display().to_string()).monospace().small());
			ui.horizontal(|ui| {
				if ui.button("Up").clicked()
					&& let Some(parent) = d.dir.parent()
				{
					d.dir = parent.to_path_buf();
				}
				if ui.button("Downloads").clicked() {
					d.dir = dirs::download_dir().unwrap_or_else(settings::data_dir).join("BetterSearch");
				}
				if ui.button("Pictures").clicked() {
					d.dir = dirs::picture_dir().unwrap_or_else(settings::data_dir).join("BetterSearch");
				}
			});
			ui.horizontal(|ui| {
				ui.label("Name");
				ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY));
			});
			egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
				let mut dirs: Vec<_> = std::fs::read_dir(&d.dir)
					.into_iter()
					.flatten()
					.flatten()
					.filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
					.map(|e| e.file_name().to_string_lossy().into_owned())
					.collect();
				dirs.sort();
				dirs.truncate(300);
				for name in dirs {
					if ui.selectable_label(false, format!("{name}/")).clicked() {
						d.dir = d.dir.join(&name);
					}
				}
			});
			ui.horizontal(|ui| {
				save = ui.button("Save").clicked();
				cancel = ui.button("Cancel").clicked();
			});
			if let Some(e) = &d.error {
				ui.colored_label(Color32::from_rgb(220, 90, 90), e);
			}
		});
		if save {
			self.save_now();
		} else if cancel {
			self.save_dialog = None;
		}
	}

	fn settings_window(&mut self, ctx: &egui::Context) {
		let mut open = self.settings_open;
		let mut changed = false;
		let (mut lock, mut clear_history, mut change_pin, mut check_logins) = (false, false, false, false);
		egui::Window::new("Settings").open(&mut open).resizable(true).default_height(640.0).max_height(720.0).show(ctx, |ui| {
			egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
			ui.label("Your name or e621 username, sent in the User-Agent as the site asks:");
			changed |= ui.text_edit_singleline(&mut self.settings.contact).changed();
			ui.add_space(8.0);
			ui.label("Optional e621 login (API key from your account settings). e621 leaves images out for logged-out users on some posts; logged in, you see them:");
			ui.horizontal(|ui| {
				ui.label("Username");
				changed |= ui.text_edit_singleline(&mut self.settings.e621_user).changed();
			});
			ui.horizontal(|ui| {
				ui.label("API key ");
				changed |= ui.add(egui::TextEdit::singleline(&mut self.settings.e621_key).password(true)).changed();
			});
			ui.add_space(8.0);
			ui.label("Optional Danbooru login (API key from your profile); Gold and up can search more than 2 tags:");
			ui.horizontal(|ui| {
				ui.label("Username");
				changed |= ui.text_edit_singleline(&mut self.settings.danbooru_user).changed();
			});
			ui.horizontal(|ui| {
				ui.label("API key ");
				changed |= ui.add(egui::TextEdit::singleline(&mut self.settings.danbooru_key).password(true)).changed();
			});
			ui.add_space(8.0);
			ui.label("gelbooru.com login (user id and API key from its account options page); its API needs one:");
			ui.horizontal(|ui| {
				ui.label("User id ");
				changed |= ui.text_edit_singleline(&mut self.settings.gelbooru_user).changed();
			});
			ui.horizontal(|ui| {
				ui.label("API key ");
				changed |= ui.add(egui::TextEdit::singleline(&mut self.settings.gelbooru_key).password(true)).changed();
			});
			ui.add_space(8.0);
			ui.label("Optional e6ai login (e621's API, but its own accounts; AI-made furry art):");
			ui.horizontal(|ui| {
				ui.label("Username");
				changed |= ui.text_edit_singleline(&mut self.settings.e6ai_user).changed();
			});
			ui.horizontal(|ui| {
				ui.label("API key ");
				changed |= ui.add(egui::TextEdit::singleline(&mut self.settings.e6ai_key).password(true)).changed();
			});
			ui.add_space(8.0);
			ui.separator();
			ui.strong("Custom boorus");
			ui.label(
				RichText::new("Any booru speaking the Gelbooru, Danbooru, e621 or Moebooru API. https only; the address is the site root.")
					.weak(),
			);
			let mut remove: Option<String> = None;
			for c in &self.settings.custom_sites {
				ui.horizontal(|ui| {
					ui.label(format!("{} — {} ({})", c.name, c.base, c.family.label()));
					if ui.small_button("Remove").clicked() {
						remove = Some(c.id.clone());
					}
				});
			}
			if let Some(id) = remove {
				self.settings.custom_sites.retain(|c| c.id != id);
				self.settings.sites.retain(|s| s != &id);
				self.sites = settings::make_sites(&self.settings);
				self.save_settings();
			}
			if ui.button("Add a booru…").clicked() {
				self.site_form.open = true;
			}
			if self.site_form.open {
				ui.add_space(4.0);
				ui.horizontal(|ui| {
					ui.label("Address https://");
					ui.text_edit_singleline(&mut self.site_form.base);
				});
				ui.horizontal(|ui| {
					ui.label("Name");
					ui.text_edit_singleline(&mut self.site_form.name);
				});
				ui.horizontal(|ui| {
					ui.label("API");
					let mut family = self.site_form.family.unwrap_or_default();
					egui::ComboBox::from_id_salt("site-family").selected_text(family.label()).show_ui(ui, |ui| {
						for f in [Family::Gelbooru, Family::Danbooru, Family::E621, Family::Moebooru] {
							ui.selectable_value(&mut family, f, f.label());
						}
					});
					self.site_form.family = Some(family);
				});
				ui.horizontal(|ui| {
					ui.label("Login (optional)");
					ui.text_edit_singleline(&mut self.site_form.user);
					ui.add(egui::TextEdit::singleline(&mut self.site_form.key).password(true).hint_text("API key"));
				});
				ui.horizontal(|ui| {
					if ui.button("Add").clicked() {
						let mut base = std::mem::take(&mut self.site_form.base);
						base = base.trim().to_string();
						if !base.starts_with("https://") {
							base = format!("https://{base}");
						}
						let draft = CustomSite {
							id: String::new(),
							name: std::mem::take(&mut self.site_form.name),
							base,
							family: self.site_form.family.unwrap_or_default(),
							user: std::mem::take(&mut self.site_form.user),
							key: std::mem::take(&mut self.site_form.key),
						};
						let mut cleaned = settings::clean_custom(vec![draft]);
						match cleaned.pop() {
							None => self.site_form.note = Some("That isn't an https address.".into()),
							Some(c) if self.settings.custom_sites.iter().any(|x| x.id == c.id) => {
								self.site_form.note = Some(format!("{} is already added.", c.id));
							}
							Some(c) => {
								let id = c.id.clone();
								self.settings.custom_sites.push(c);
								self.settings.sites.push(id);
								self.sites = settings::make_sites(&self.settings);
								self.save_settings();
								self.site_form = SiteForm::default();
							}
						}
					}
					if ui.button("Cancel").clicked() {
						self.site_form = SiteForm::default();
					}
				});
				if let Some(n) = &self.site_form.note {
					ui.colored_label(Color32::from_rgb(220, 90, 90), n);
				}
			}
			ui.add_space(4.0);
			if ui.button("Check logins").on_hover_text("Ask each site whether it accepts the login above").clicked() {
				check_logins = true;
			}
			ui.add_space(8.0);
			ui.separator();
			ui.strong("Blocked sites");
			ui.label(
				RichText::new(
					"Some boorus challenge anything that isn't a browser. Open the site once in LibreWolf or Firefox, then copy its cookie here: \
					the app reads it out of that profile, keeps it in the vault and sends it, so searches work.",
				)
				.weak(),
			);
			let mut borrow = self.settings.browser_cookies;
			if ui.checkbox(&mut borrow, "Read my browser's cookies automatically").on_hover_text("Off by default, so the app opens no browser files unless you ask").changed() {
				self.settings.browser_cookies = borrow;
				self.save_settings();
			}
			ui.horizontal(|ui| {
				ui.label("Or paste for");
				ui.add(egui::TextEdit::singleline(&mut self.cookie_host).hint_text("booru.example").desired_width(160.0));
			});
			ui.horizontal(|ui| {
				ui.add(egui::TextEdit::singleline(&mut self.cookie_text).hint_text("cf_clearance=…; other=…").desired_width(280.0));
				if ui.small_button("Keep").clicked() {
					let host = self.cookie_host.trim().trim_start_matches('.').to_lowercase();
					let header = self.cookie_text.trim().to_string();
					if host.is_empty() || header.is_empty() {
						self.api_note = Some("Needs a host and a Cookie header.".into());
					} else {
						bettersearch_core::sites::set_cookie(&host, &header);
						if let Ok(store) = self.store.lock() {
							let _ = store.set_cookie(&host, &header, bettersearch_core::sites::firefox_ua());
						}
						self.cookie_text.clear();
					}
				}
			});
			if ui.button("Sign in…").on_hover_text("Opens a browser window for this host, so you can pass its check or log in").clicked() {
				let host = self.cookie_host.trim().trim_start_matches('.').to_lowercase();
				if host.is_empty() {
					self.api_note = Some("Type the host above first.".into());
				} else {
					self.login = login::open(&host);
					if self.login.is_none() {
						self.api_note = Some("Couldn't open a window; paste the cookie instead.".into());
					}
				}
			}
			if ui.button("Copy cookies now").on_hover_text("Works whether or not the box above is ticked; needs a Firefox/LibreWolf profile or Wisp's persistent profile").clicked() {
				let hosts: Vec<String> = self.current_sites().iter().map(|s| cookies::host_of(s.base())).filter(|h| !h.is_empty()).collect();
				let mut got = 0;
				for (host, header, ua, _) in cookies::harvest(&hosts) {
					bettersearch_core::sites::set_cookie_as(&host, &header, &ua);
					if let Ok(store) = self.store.lock() {
						let _ = store.set_cookie(&host, &header, &ua);
					}
					got += 1;
				}
				self.api_note = Some(if got == 0 {
					"None found. Turn on Wisp's persistent profile and reload the site, or use Firefox/LibreWolf; or paste below.".into()
				} else {
					format!("Copied cookies for {got} site(s).")
				});
			}
			let hosts = bettersearch_core::sites::cookie_hosts();
			if hosts.is_empty() {
				ui.label(RichText::new("No cookies held.").weak());
			} else {
				ui.label(RichText::new(format!("Holding cookies for: {}", hosts.join(", "))).weak());
				if ui.small_button("Forget them").clicked() {
					bettersearch_core::sites::clear_cookies();
					if let Ok(store) = self.store.lock() {
						for h in &hosts {
							let _ = store.delete_cookie(h);
						}
					}
				}
			}
			for (site, answer) in self.login_checks.lock().unwrap().iter() {
				match answer {
					Ok(who) => ui.label(RichText::new(format!("{site}: logged in as {who} ✓")).color(Color32::from_rgb(110, 200, 120))),
					Err(e) => ui.colored_label(Color32::from_rgb(230, 120, 90), format!("{site}: {e}")),
				};
			}
			ui.add_space(8.0);
			ui.separator();
			ui.strong("Links");
			changed |= ui.checkbox(&mut self.settings.auto_links, "Fill in links I've made before on posts with the same tags").changed();
			changed |= ui
				.checkbox(&mut self.settings.show_imageless, "Show posts the site sent without images")
				.on_hover_text("e621 leaves the images out for logged-out users on posts with tags from its default blacklist. Logging in above shows them.")
				.changed();
			ui.add_space(8.0);
			ui.separator();
			ui.strong("Taste");
			ui.label(RichText::new("Reads your favorites, searches and groups, and searches for more of the same. The model only writes the description; the numbers stay in charge.").weak());
			let mut taste_on = self.settings.taste.enabled;
			if ui.checkbox(&mut taste_on, "Show the ✨ picks button").changed() {
				self.settings.taste.enabled = taste_on;
				self.save_settings();
			}
			if self.settings.taste.enabled {
				if !self.taste_brief.is_empty() {
					ui.group(|ui| {
						ui.label(RichText::new(&self.taste_brief).italics());
					});
				}
				ui.horizontal(|ui| {
					ui.label("Model address");
					changed |= ui.text_edit_singleline(&mut self.settings.taste.endpoint).changed();
					if ui.small_button("Venice").clicked() {
						self.settings.taste.endpoint = "https://api.venice.ai/api/v1".into();
						self.settings.taste.provider = settings::Provider::Venice;
						changed = true;
					}
				});
				ui.horizontal(|ui| {
					ui.label("API key ");
					changed |= ui.add(egui::TextEdit::singleline(&mut self.settings.taste.api_key).password(true)).changed();
				});
				ui.horizontal(|ui| {
					ui.label("Model");
					changed |= ui.text_edit_singleline(&mut self.settings.taste.model).changed();
				});
				ui.horizontal(|ui| {
					let mut mine = self.settings.taste.dial_override.is_some();
					if ui.checkbox(&mut mine, "Set how far it leans").changed() {
						self.settings.taste.dial_override = mine.then_some(5.0);
						changed = true;
					}
					if let Some(dial) = self.settings.taste.dial_override.as_mut() {
						changed |= ui.add(egui::Slider::new(dial, 0.0..=10.0).show_value(false)).changed();
					}
				});
				ui.horizontal(|ui| {
					changed |= ui.checkbox(&mut self.settings.taste.send_ratings, "Send the ratings I tick").changed();
					ui.label(RichText::new("· briefs a").weak());
					let mut cap = self.settings.taste.max_calls_per_hour;
					changed |= ui.add(egui::DragValue::new(&mut cap).range(1..=1000)).changed();
					self.settings.taste.max_calls_per_hour = cap;
					ui.label(RichText::new("hour").weak());
				});
				ui.label(
					RichText::new("Only the top tags (and the ratings, if ticked) are sent — no pictures, ids or history.")
						.weak()
						.small(),
				);
				ui.horizontal(|ui| {
					if ui.button("Write brief").clicked() {
						self.write_brief();
					}
					if ui.button("Find picks").clicked() {
						self.refresh_picks();
					}
				});
				if let Some(n) = &self.taste_note {
					ui.label(RichText::new(n).weak());
				}
			}
			ui.add_space(8.0);
			ui.separator();
			ui.strong("Local API");
			ui.label(
				RichText::new("A program on this computer can search and fetch pictures with a token. Nothing else is exposed.")
					.weak(),
			);
			let mut api_on = self.settings.api.enabled;
			if ui.checkbox(&mut api_on, "Answer other programs").changed() {
				self.settings.api.enabled = api_on;
				self.save_settings();
				self.sync_api();
			}
			if self.settings.api.enabled {
				ui.horizontal(|ui| {
					ui.label("Port (0 picks a free one)");
					let mut port = self.settings.api.port;
					// 0 has to be in range: egui pulls a value outside it in on sight,
					// which turned the default 0 into 1024 the first time this showed.
					if ui.add(egui::DragValue::new(&mut port).range(0..=65535)).changed() {
						// Ports below 1024 need root.
						self.settings.api.port = if port == 0 { 0 } else { port.max(1024) };
						self.save_settings();
						self.sync_api();
					}
				});
				ui.horizontal(|ui| {
					ui.label("Token");
					ui.add(egui::Label::new(RichText::new(&self.settings.api.token).monospace()).truncate());
					if ui.small_button("Copy").clicked() {
						ui.ctx().copy_text(self.settings.api.token.clone());
					}
					if ui.small_button("New").clicked() {
						self.settings.api.token = api_server::new_token();
						self.save_settings();
						self.sync_api();
					}
				});
				let mut lan = self.settings.api.lan;
				if ui.checkbox(&mut lan, "Also from the local network").changed() {
					self.settings.api.lan = lan;
					self.save_settings();
					self.sync_api();
				}
				let mut ro = self.settings.api.read_only;
				if ui.checkbox(&mut ro, "Read-only (no favorites or feedback)").changed() {
					self.settings.api.read_only = ro;
					self.save_settings();
					self.sync_api();
				}
				ui.horizontal(|ui| {
					ui.label("Calls a minute");
					let mut rate = self.settings.api.per_minute;
					if ui.add(egui::DragValue::new(&mut rate).range(1..=600)).changed() {
						self.settings.api.per_minute = rate;
						self.save_settings();
						self.sync_api();
					}
				});
				let info = self.server.as_ref().map(|s| (s.port(), s.busy(), s.log()));
				let mut restart = false;
				match info {
					Some((port, busy, log)) => {
						ui.label(
							RichText::new(format!("Listening on {port} ({busy} calls now)"))
								.color(Color32::from_rgb(110, 200, 120)),
						);
						if ui.small_button("Clear log").clicked() {
							restart = true;
						}
						for (status, line, ms) in log.into_iter().take(8) {
							ui.label(RichText::new(format!("{status} {line} {ms}ms")).weak().monospace());
						}
					}
					None => {
						if let Some(n) = &self.api_note {
							ui.colored_label(Color32::from_rgb(230, 120, 90), format!("Not running: {n}"));
						} else {
							ui.label(RichText::new("Not running.").weak());
						}
					}
				}
				if restart {
					self.sync_api();
				}
				ui.label(RichText::new(format!("Port and token are in {}", settings::data_dir().join("api.json").display())).weak());
			}
			let video = media::hw_decoder_known();
			if RENDERER.get().is_some() || video.is_some() {
				ui.add_space(8.0);
				ui.separator();
				ui.strong("Graphics");
			}
			if let Some(gpu) = RENDERER.get() {
				ui.label(RichText::new(format!("Drawn on {gpu}")).weak());
				if gpu.contains("llvmpipe") || gpu.contains("softpipe") {
					ui.label(RichText::new("That's the processor, not a graphics card: OpenGL found no card it could use.").weak());
				}
			}
			match video {
				Some(Some(node)) => {
					ui.label(RichText::new(format!("Videos decode on the graphics card (VA-API, {node})")).weak());
				}
				Some(None) => {
					ui.label(RichText::new("Videos decode on the processor: ffmpeg can't use a graphics card's video decoder (VA-API) here.").weak());
				}
				None => {}
			}
			ui.add_space(8.0);
			ui.separator();
			ui.strong("Privacy");
			ui.label(
				RichText::new(format!(
					"Settings, search history, links and posts seen are kept encrypted in {}, and only unlocked in memory while the app is open.",
					self.saver.vault().path().display()
				))
				.weak(),
			);
			if let Some(e) = self.saver.error.lock().unwrap().as_ref() {
				ui.colored_label(Color32::from_rgb(220, 90, 90), format!("Last save failed: {e}"));
			}
			ui.horizontal(|ui| {
				if ui.button("Lock now").clicked() {
					lock = true;
				}
				if ui.button("Clear search history").clicked() {
					clear_history = true;
				}
			});
			ui.add_space(4.0);
			ui.label("Change PIN:");
			ui.horizontal(|ui| {
				ui.add(egui::TextEdit::singleline(&mut self.new_pin).password(true).hint_text("new PIN").desired_width(100.0));
				ui.add(egui::TextEdit::singleline(&mut self.new_pin_again).password(true).hint_text("again").desired_width(100.0));
				if ui.button("Change").clicked() {
					change_pin = true;
				}
			});
			if let Some(n) = &self.pin_note {
				ui.label(RichText::new(n).weak());
			}
			});
		});
		if lock {
			self.lock_requested = true;
		}
		if check_logins {
			self.login_checks.lock().unwrap().clear();
			for site in self.sites.clone() {
				let (out, ctx) = (self.login_checks.clone(), ctx.clone());
				std::thread::spawn(move || {
					let answer = match site.check_login() {
						None => Err("no login set".to_string()),
						Some(Ok(who)) => Ok(who),
						Some(Err(e)) => Err(format!("refused: {e}")),
					};
					out.lock().unwrap().push((site.name().to_string(), answer));
					ctx.request_repaint();
				});
			}
		}
		if clear_history {
			let _ = self.store.lock().unwrap().clear_history();
			self.urgent = true;
		}
		if change_pin {
			self.pin_note = Some(if self.new_pin.chars().count() < vault::MIN_PIN {
				format!("Use at least {} characters.", vault::MIN_PIN)
			} else if self.new_pin != self.new_pin_again {
				"The two don't match.".into()
			} else {
				match vault::Key::new(&self.new_pin) {
					Ok(key) => {
						self.saver.change_key(key, &self.store);
						"PIN changed.".into()
					}
					Err(e) => e.to_string(),
				}
			});
			self.new_pin.zeroize();
			self.new_pin_again.zeroize();
		}
		if changed {
			self.save_settings();
			self.sites = settings::make_sites(&self.settings);
		}
		self.settings_open = open;
	}
}

/// Whether this kind can play here: GIFs always, videos when ffmpeg is installed.
fn media_ok(video: bool) -> bool {
	static FFMPEG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	!video || *FFMPEG.get_or_init(media::can_play_video)
}

/// A post the site sent with no image at all: e621 does that for logged-out
/// users on posts with tags from its default blacklist; logging in shows them.
fn imageless(p: &Post) -> bool {
	p.file_url.is_none() && p.preview_url.is_none() && p.sample_url.is_none()
}

fn toggle(set: &mut BTreeSet<String>, name: &str, on: bool) {
	if on {
		set.insert(name.to_string());
	} else {
		set.remove(name);
	}
}

/// A tag in the post panel: click to add it to the search (again to take it
/// out), − to leave it out; ✓ and ⊘ show what the search does with it now.
/// The space a playing picture gets: what's left above its controls. In the
/// side panel, which scrolls and so has no height of its own, the height that
/// fits the panel's width.
fn room_for(ui: &egui::Ui, size: Vec2, controls: f32) -> Vec2 {
	let room = ui.available_size();
	if room.y.is_finite() {
		room - Vec2::new(0.0, controls)
	} else {
		Vec2::new(room.x, size.y * room.x / size.x.max(1.0))
	}
}

fn tag_button(ui: &mut egui::Ui, name: &str, color: Color32, query: &str, actions: &mut Vec<Action>) {
	let state = tags_panel::search_tags(query).into_iter().find(|(n, _)| n == name).map(|(_, on)| on);
	let text = match state {
		Some(true) => RichText::new(format!("✓ {name}")).color(color).strong(),
		Some(false) => RichText::new(format!("⊘ {name}")).color(color).strikethrough(),
		None => RichText::new(name).color(color),
	};
	let r = ui.add(egui::Label::new(text).sense(Sense::click())).on_hover_text(match state {
		Some(true) => "In the search · click to take it out",
		_ => "Click to add to the search",
	});
	if r.clicked() {
		actions.push(Action::Include(name.to_string()));
	}
	let minus = ui.small_button(if state == Some(false) { "+" } else { "−" }).on_hover_text(if state == Some(false) {
		"Stop leaving it out"
	} else {
		"Leave it out of the search"
	});
	if minus.clicked() {
		actions.push(Action::Exclude(name.to_string()));
	}
	r.context_menu(|ui| {
		if ui.button("Search only this").clicked() {
			actions.push(Action::SetSearch(name.to_string()));
		}
		if ui.button("Posts where it's linked").clicked() {
			actions.push(Action::SetSearch(format!("[{name}]")));
		}
		if ui.button("Add to a group…").clicked() {
			actions.push(Action::OpenGroups(Some(name.to_string())));
		}
		if ui.button("Translate for other sites…").clicked() {
			actions.push(Action::Translate(name.to_string()));
		}
	});
}

fn category_color(cat: &str) -> Color32 {
	match cat {
		"artist" => Color32::from_rgb(242, 172, 8),
		"copyright" => Color32::from_rgb(221, 0, 221),
		"character" => Color32::from_rgb(0, 170, 0),
		"species" => Color32::from_rgb(237, 93, 31),
		"meta" => Color32::from_rgb(170, 170, 170),
		"lore" => Color32::from_rgb(34, 136, 34),
		"invalid" => Color32::from_rgb(255, 61, 61),
		_ => Color32::from_rgb(120, 170, 255),
	}
}

fn short_count(n: u64) -> String {
	match n {
		0..1_000 => n.to_string(),
		1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
		_ => format!("{:.1}M", n as f64 / 1e6),
	}
}

impl App {
	fn ui(&mut self, ui: &mut egui::Ui) {
		if !self.api_started {
			self.api_started = true;
			self.sync_api();
		}
		self.thumb_budget = 16;
		self.evict_textures();
		// A GIF or video still downloading for a post left behind stops.
		self.worker.want_media(match &self.playing {
			Some(Playing::Loading(url)) => Some(url.as_str()),
			_ => None,
		});
		if let Some(window) = &self.login {
			match window.poll() {
				login::Outcome::Pending => {}
				login::Outcome::Done(cookie, ua) => {
					let host = window.host.clone();
					bettersearch_core::sites::set_cookie_as(&host, &cookie, &ua);
					if let Ok(store) = self.store.lock() {
						let _ = store.set_cookie(&host, &cookie, &ua);
					}
					self.api_note = Some(format!("Cookies kept for {host}."));
					self.login = None;
				}
				login::Outcome::Failed(e) => {
					self.api_note = Some(e);
					self.login = None;
				}
			}
		}

		let ctx = ui.ctx().clone();
		self.receive(&ctx);
		let mut actions = Vec::new();
		egui::Panel::top("top").show(ui, |ui| self.top_bar(ui, &mut actions));
		self.hover_tag = None;
		self.keys(&ctx, &mut actions);
		if self.viewer.is_some() {
			egui::CentralPanel::default().show(ui, |ui| self.viewer(ui, &mut actions));
		} else {
		if self.settings.show_tags {
			egui::Panel::left("tags").resizable(true).default_size(250.0).min_size(180.0).max_size(420.0).show(ui, |ui| {
				if self.settings.taste.enabled {
					self.guide(ui);
					ui.separator();
				}
				self.hover_tag = self.tags.show(ui, &self.query, &self.posts, self.asked.as_ref(), self.generation, &self.store, &mut actions);
			});
		}
		if self.selected.is_some() {
			egui::Panel::right("detail").resizable(true).default_size(380.0).min_size(260.0).max_size((ui.available_width() * 0.7).max(260.0)).show(ui, |ui| self.detail(ui, &mut actions));
		}
		egui::CentralPanel::default().show(ui, |ui| self.grid(ui, &mut actions));
		}
		self.settings_window(&ctx);
		self.save_as_window(&ctx);
		self.urgent |= self.translations.show(&ctx, &self.store, &self.sites);
		self.save_window(&ctx);
		if self.groups.show(&ctx, &self.store) {
			self.urgent = true;
			// A new relation fills in on what's loaded now, not only on the next search.
			let _ = self.store.lock().unwrap().auto_link(&self.posts);
			if let Some(d) = self.detail.take() {
				self.load_detail(Some(d));
			}
		}
		self.apply(actions);
		if self.saver.tick(&self.store, self.urgent) {
			self.urgent = false;
		} else {
			ctx.request_repaint_after(std::time::Duration::from_secs(1));
		}
	}
}

#[cfg(test)]
mod tests {
	use super::typing_word;
	use eframe::egui;

	#[test]
	fn finds_the_word_being_typed() {
		assert_eq!(typing_word("fox wo"), Some((4, "wo")));
		assert_eq!(typing_word("fox -(wo"), Some((6, "wo")));
		assert_eq!(typing_word("relation[rab"), Some((9, "rab")));
		assert_eq!(typing_word("fox "), None);
		assert_eq!(typing_word("score:>1"), None);
		assert_eq!(typing_word("f"), None);
	}

	/// Every text drawn in one frame of the window at this width, with where it ended up.
	fn texts(app: &mut super::App, ctx: &egui::Context, width: f32) -> Vec<(String, egui::Rect)> {
		texts_with(app, ctx, width, Vec::new())
	}

	fn texts_with(app: &mut super::App, ctx: &egui::Context, width: f32, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
		let input = egui::RawInput {
			events,
			screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0))),
			focused: true,
			..Default::default()
		};
		let mut out = ctx.run_ui(input, |ui| app.ui(ui));
		out.textures_delta.clear();
		let mut found = Vec::new();
		for clipped in &out.shapes {
			if let egui::epaint::Shape::Text(t) = &clipped.shape {
				found.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
			}
		}
		found
	}

	/// The top bar used to push the ratings and Settings off the right edge when
	/// several sites were picked; they must stay in the window at any width.
	#[test]
	fn top_bar_fits_narrow_windows() {
		let dir = std::env::temp_dir().join(format!("bs-topbar-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let store = bettersearch_core::Store::in_memory().unwrap();
		let saver = super::Saver::new(super::vault::Vault::in_dir(&dir), std::sync::Arc::new(super::vault::Key::for_tests()), store.changes());
		let ctx = egui::Context::default();
		let mut app = super::App::new(ctx.clone(), store, saver);
		app.settings.sites = app.sites.iter().map(|s| s.id().to_string()).collect();
		app.query = "dog eat link".into();
		for width in [900.0, 1300.0] {
			let mut seen = Vec::new();
			for _ in 0..3 {
				seen = texts(&mut app, &ctx, width);
			}
			let many = format!("{} sites", app.sites.len());
			for want in ["⚙", "Safe", "☆ Save", "Search", many.as_str()] {
				let Some((_, rect)) = seen.iter().find(|(t, _)| t == want) else {
					panic!("“{want}” not drawn at width {width}: {:?}", seen.iter().map(|(t, _)| t).collect::<Vec<_>>())
				};
				assert!(rect.max.x <= width, "“{want}” ends at {} in a {width} wide window", rect.max.x);
			}
		}
		std::fs::remove_dir_all(&dir).unwrap();
	}


	/// `rabbit eat relation`: the panel lists the index's objects with keep and
	/// reject; rejecting crosses one out, and it's left out of the next search.
	#[test]
	fn relation_panel_keeps_and_rejects() {
		use bettersearch_core::store::RelationState;
		let dir = std::env::temp_dir().join(format!("bs-asked-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let store = bettersearch_core::Store::in_memory().unwrap();
		let learned = [
			bettersearch_core::learn::Learned { object: "carrot".into(), score: 9.0 },
			bettersearch_core::learn::Learned { object: "police_uniform".into(), score: 2.0 },
		];
		store.remember_learned("rabbit", "eat", "e926", &learned).unwrap();
		let entries = store.relations("rabbit", "eat", false).unwrap();
		let saver = super::Saver::new(super::vault::Vault::in_dir(&dir), std::sync::Arc::new(super::vault::Key::for_tests()), store.changes());
		let ctx = egui::Context::default();
		let mut app = super::App::new(ctx.clone(), store, saver);
		app.query = "rabbit eat relation".into();
		app.asked = Some(bettersearch_core::search::AskedHere {
			subject: "rabbit".into(),
			verb: "eat".into(),
			verb_tag: "eating".into(),
			pairs: vec![("rabbit".into(), entries)],
		});
		let mut seen = Vec::new();
		for _ in 0..3 {
			seen = texts(&mut app, &ctx, 1300.0);
		}
		let has = |seen: &[(String, egui::Rect)], t: &str| seen.iter().any(|(s, _)| s == t);
		assert!(has(&seen, "RABBIT EAT → RELATION"), "{:?}", seen.iter().map(|(t, _)| t).collect::<Vec<_>>());
		assert!(has(&seen, "carrot") && has(&seen, "police_uniform") && has(&seen, "✕"));

		let set = |object: &str, state| super::Action::SetRelation { subject: "rabbit".into(), verb: "eat".into(), object: object.into(), state };
		app.apply(vec![set("police_uniform", RelationState::Rejected), set("carrot", RelationState::Kept)]);
		assert_eq!(app.error, None);
		for _ in 0..2 {
			seen = texts(&mut app, &ctx, 1300.0);
		}
		assert!(has(&seen, "✓ kept") && has(&seen, "undo"));
		let left: Vec<String> = app.store.lock().unwrap().relations("rabbit", "eat", false).unwrap().into_iter().map(|e| e.object).collect();
		assert_eq!(left, vec!["carrot"]);
		std::fs::remove_dir_all(&dir).unwrap();
	}


	/// e621 sends some posts without images to logged-out users. They're left
	/// out of the grid, counted under it with why, and shown again on request.
	#[test]
	fn imageless_posts_are_skipped_and_counted() {
		let dir = std::env::temp_dir().join(format!("bs-imageless-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let store = bettersearch_core::Store::in_memory().unwrap();
		let saver = super::Saver::new(super::vault::Vault::in_dir(&dir), std::sync::Arc::new(super::vault::Key::for_tests()), store.changes());
		let ctx = egui::Context::default();
		let mut app = super::App::new(ctx.clone(), store, saver);
		let post = |id: u64, url: Option<&str>| bettersearch_core::Post {
			site: "e621".into(),
			id,
			tags: vec!["fox".into()],
			categories: Default::default(),
			rating: bettersearch_core::Rating::Explicit,
			score: 0,
			fav_count: 0,
			width: 1,
			height: 1,
			ext: "png".into(),
			md5: Some("ab".into()),
			file_url: url.map(String::from),
			sample_url: None,
			preview_url: url.map(String::from),
			page_url: String::new(),
			sources: Vec::new(),
			created_at: String::new(),
		};
		app.posts = vec![post(1, Some("https://example.invalid/1.jpg")), post(2, None)];
		app.searched = true;
		let has = |seen: &[(String, egui::Rect)], t: &str| seen.iter().any(|(s, _)| s.contains(t));
		let mut seen = Vec::new();
		for _ in 0..2 {
			seen = texts(&mut app, &ctx, 1300.0);
		}
		assert!(has(&seen, "1 shown") && has(&seen, "1 hidden (no addresses from e621)"), "{:?}", seen.iter().map(|(t, _)| t).collect::<Vec<_>>());
		assert!(!has(&seen, "hides this"));
		app.settings.show_imageless = true;
		for _ in 0..2 {
			seen = texts(&mut app, &ctx, 1300.0);
		}
		assert!(has(&seen, "2 shown") && has(&seen, "e621 sent this") && !has(&seen, "hidden (no addresses"));
		std::fs::remove_dir_all(&dir).unwrap();
	}


	fn key(k: egui::Key) -> egui::Event {
		egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
	}

	fn app_with_posts(name: &str, n: u64) -> (super::App, egui::Context, std::path::PathBuf) {
		let dir = std::env::temp_dir().join(format!("bs-{name}-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let store = bettersearch_core::Store::in_memory().unwrap();
		let saver = super::Saver::new(super::vault::Vault::in_dir(&dir), std::sync::Arc::new(super::vault::Key::for_tests()), store.changes());
		let ctx = egui::Context::default();
		let mut app = super::App::new(ctx.clone(), store, saver);
		app.posts = (1..=n)
			.map(|id| bettersearch_core::Post {
				site: "e926".into(),
				id,
				tags: vec!["fox".into(), "smile".into()],
				categories: Default::default(),
				rating: bettersearch_core::Rating::Safe,
				score: 0,
				fav_count: 0,
				width: 1,
				height: 1,
				ext: "png".into(),
				md5: None,
				file_url: Some(format!("https://example.invalid/{id}.png")),
				sample_url: None,
				preview_url: Some(format!("https://example.invalid/p{id}.png")),
				page_url: String::new(),
				sources: Vec::new(),
				created_at: String::new(),
			})
			.collect();
		app.searched = true;
		app.done = true;
		(app, ctx, dir)
	}

	/// Clicking a tag in the post panel again takes it back out, and − leaves it out.
	#[test]
	fn post_panel_tags_toggle() {
		let (mut app, _ctx, dir) = app_with_posts("toggle", 1);
		app.query = "wolf".into();
		app.apply(vec![super::Action::Include("fox".into())]);
		assert_eq!(app.query, "wolf fox");
		app.apply(vec![super::Action::Include("fox".into())]);
		assert_eq!(app.query, "wolf");
		app.apply(vec![super::Action::Exclude("fox".into())]);
		assert_eq!(app.query, "wolf -fox");
		app.apply(vec![super::Action::Include("fox".into())]);
		assert_eq!(app.query, "wolf fox");
		app.apply(vec![super::Action::Exclude("fox".into()), super::Action::Exclude("fox".into())]);
		assert_eq!(app.query, "wolf");
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// ♥ keeps a post in the vault's favorites, and again takes it out.
	#[test]
	fn favorites_toggle_and_persist() {
		let (mut app, _ctx, dir) = app_with_posts("fav", 2);
		let key = app.posts[1].key();
		app.apply(vec![super::Action::ToggleFavorite(1)]);
		assert!(app.favorites.contains(&key) && app.store.lock().unwrap().is_favorite(&key).unwrap());
		assert_eq!(app.store.lock().unwrap().favorite_posts("e926").unwrap().len(), 1);
		app.apply(vec![super::Action::ToggleFavorite(1)]);
		assert!(!app.favorites.contains(&key) && !app.store.lock().unwrap().is_favorite(&key).unwrap());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Stands in for e926: every file is a few bytes of PNG.
	struct Files;

	impl bettersearch_core::Site for Files {
		fn id(&self) -> &str {
			"e926"
		}
		fn base(&self) -> &str {
			"https://example.invalid"
		}
		fn name(&self) -> &str {
			"e926"
		}
		fn caps(&self) -> bettersearch_core::sites::Capabilities {
			bettersearch_core::sites::Capabilities { max_tags: 6, tilde_or: true, max_wildcards: 1, metas: &[], free_metas: &[], page_size: 60 }
		}
		fn search(&self, _: &str, _: Option<bettersearch_core::sites::Cursor>, _: usize) -> bettersearch_core::Result<bettersearch_core::sites::Page> {
			Ok(bettersearch_core::sites::Page { posts: Vec::new(), next: None })
		}
		fn tag_counts(&self, _: &[String]) -> bettersearch_core::Result<std::collections::HashMap<String, u64>> {
			Ok(Default::default())
		}
		fn aliases(&self, _: &[String]) -> bettersearch_core::Result<std::collections::HashMap<String, String>> {
			Ok(Default::default())
		}
		fn autocomplete(&self, _: &str) -> bettersearch_core::Result<Vec<bettersearch_core::TagSuggestion>> {
			Ok(Vec::new())
		}
		fn fetch_bytes(&self, url: &str) -> bettersearch_core::Result<Vec<u8>> {
			Ok([b"\x89PNG\r\n\x1a\n".as_slice(), url.as_bytes()].concat())
		}
	}

	/// Save in vault keeps a post and its file; taking it out deletes the file.
	#[test]
	fn the_vault_keeps_posts_with_their_files() {
		let (mut app, ctx, dir) = app_with_posts("keepvault", 3);
		app.sites = vec![std::sync::Arc::new(Files)];
		let settle = |app: &mut super::App| {
			for _ in 0..200 {
				texts(app, &ctx, 1300.0);
				if app.keeping.is_empty() {
					return;
				}
				std::thread::sleep(std::time::Duration::from_millis(20));
			}
			panic!("still keeping {:?}", app.keeping);
		};
		app.apply(vec![super::Action::ToggleVault(1)]);
		settle(&mut app);
		let key = app.posts[1].key();
		assert!(app.vaulted.contains(&key) && app.store.lock().unwrap().is_vaulted(&key).unwrap());
		// The file and its thumbnail, sealed: no PNG to be seen in the folder.
		let files: Vec<_> = std::fs::read_dir(dir.join("media")).unwrap().map(|e| e.unwrap().path()).collect();
		assert_eq!(files.len(), 2);
		assert!(files.iter().all(|f| !std::fs::read(f).unwrap().windows(3).any(|w| w == b"PNG")));
		let media = super::Media::beside_vault(&dir);
		assert!(media.kept(&app.store, "https://example.invalid/2.png").unwrap().starts_with(b"\x89PNG"));

		// The ticked ones go in together, and out again.
		app.apply(vec![super::Action::Tick(0), super::Action::Tick(1), super::Action::VaultTicked(true)]);
		settle(&mut app);
		assert_eq!(app.vaulted.len(), 2);
		app.apply(vec![super::Action::VaultTicked(false)]);
		settle(&mut app);
		assert!(app.vaulted.is_empty());
		assert_eq!(std::fs::read_dir(dir.join("media")).unwrap().count(), 0);
		let _ = std::fs::remove_dir_all(&dir);
	}

	/// Frames until the ticked posts' note says it's finished.
	fn tick_note(app: &mut super::App, ctx: &egui::Context) -> String {
		for _ in 0..200 {
			texts(app, ctx, 1300.0);
			if let Some(n) = app.tick_note.clone().filter(|n| !n.ends_with('…')) {
				return n;
			}
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		panic!("still {:?}", app.tick_note);
	}

	fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
		egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
	}

	/// The box on a thumbnail ticks it without selecting it; ticked posts get a
	/// bar, with Share only where the share box is.
	#[test]
	fn ticking_posts() {
		let (mut app, ctx, dir) = app_with_posts("tick", 4);
		app.share_tool = None;
		let shown = |app: &mut super::App| texts(app, &ctx, 1300.0).into_iter().map(|(t, _)| t).collect::<Vec<_>>();
		let seen = texts(&mut app, &ctx, 1300.0);
		assert!(!seen.iter().any(|(t, _)| t.ends_with("ticked")));
		// The first thumbnail's "…" sits at its middle; its box is at the top right.
		let middle = seen.iter().find(|(t, _)| t == "…").unwrap().1.center();
		let corner = middle + egui::vec2(super::THUMB / 2.0 - 17.0, -super::THUMB / 2.0 + 17.0);
		texts_with(&mut app, &ctx, 1300.0, vec![egui::Event::PointerMoved(corner)]);
		texts_with(&mut app, &ctx, 1300.0, vec![pointer(corner, true)]);
		texts_with(&mut app, &ctx, 1300.0, vec![pointer(corner, false)]);
		assert!(app.ticked.contains(&app.posts[0].key()), "{:?}", app.ticked);
		assert_eq!(app.selected, None);
		app.apply(vec![super::Action::Tick(2)]);
		let bar = shown(&mut app);
		for want in ["2 ticked", "↓ Download", "♥ Favorite", "Tick all", "Clear"] {
			assert!(bar.iter().any(|t| t == want), "{want} missing from {bar:?}");
		}
		assert!(!bar.iter().any(|t| t == "Share"));
		app.share_tool = Some(dir.join("ferro-share"));
		assert!(shown(&mut app).iter().any(|t| t == "Share"));
		// Favorite all, then the button takes them back out.
		app.apply(vec![super::Action::FavoriteTicked(true)]);
		assert!(app.favorites.contains(&app.posts[0].key()) && app.favorites.contains(&app.posts[2].key()));
		assert_eq!(app.store.lock().unwrap().favorite_posts("e926").unwrap().len(), 2);
		assert!(shown(&mut app).iter().any(|t| t == "♡ Unfavorite"));
		app.apply(vec![super::Action::FavoriteTicked(false)]);
		assert!(app.favorites.is_empty());
		app.apply(vec![super::Action::TickAll]);
		assert_eq!(app.ticked.len(), 4);
		app.apply(vec![super::Action::ClearTicks]);
		assert!(app.ticked.is_empty() && !shown(&mut app).iter().any(|t| t.ends_with("ticked")));
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Download writes every ticked file; Share hands one over from memory and
	/// several as the saved files, all in one box.
	#[test]
	fn ticked_posts_download_and_share() {
		let (mut app, ctx, dir) = app_with_posts("tickfiles", 3);
		app.sites = vec![std::sync::Arc::new(Files)];
		let out = dir.join("out");
		app.save_dir = Some(out.clone());
		app.apply(vec![super::Action::Tick(0), super::Action::Tick(2), super::Action::DownloadTicked]);
		assert_eq!(tick_note(&mut app, &ctx), format!("Saved 2 files to {}.", out.display()));
		assert!(std::fs::read(out.join("e926_1.png")).unwrap().starts_with(b"\x89PNG"));
		assert!(out.join("e926_3.png").exists() && !out.join("e926_2.png").exists());

		let tool = super::share::fake_tool(&dir);
		app.share_tool = Some(tool);
		app.apply(vec![super::Action::ShareTicked]);
		assert!(tick_note(&mut app, &ctx).ends_with("The share box has them."));
		assert_eq!(super::share::wait_for(&dir.join("args")), format!("--\n{0}/e926_1.png\n{0}/e926_3.png\n", out.display()));
		std::fs::remove_file(dir.join("args")).unwrap();
		std::fs::remove_file(dir.join("stdin")).unwrap();

		app.apply(vec![super::Action::Tick(0)]);
		app.apply(vec![super::Action::ShareTicked]);
		assert_eq!(tick_note(&mut app, &ctx), "The share box has e926_3.png.");
		assert_eq!(super::share::wait_for(&dir.join("args")), "--stdin\ne926_3.png\n");
		assert!(super::share::wait_for(&dir.join("stdin")).ends_with("PNG\r\n\u{1a}\nhttps://example.invalid/3.png"));
		std::fs::remove_file(dir.join("args")).unwrap();
		std::fs::remove_file(dir.join("stdin")).unwrap();

		// Share in a right-click menu: that one post, ticked or not.
		app.apply(vec![super::Action::Share(1)]);
		assert_eq!(tick_note(&mut app, &ctx), "The share box has e926_2.png.");
		assert_eq!(super::share::wait_for(&dir.join("args")), "--stdin\ne926_2.png\n");
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Right-clicking a thumbnail offers Share only where there's a share box.
	#[test]
	fn share_in_the_right_click_menu() {
		let (mut app, ctx, dir) = app_with_posts("menu", 2);
		app.share_tool = Some(dir.join("ferro-share"));
		let shown = |app: &mut super::App| texts(app, &ctx, 1300.0).into_iter().map(|(t, _)| t).collect::<Vec<_>>();
		let middle = texts(&mut app, &ctx, 1300.0).into_iter().find(|(t, _)| t == "…").unwrap().1.center();
		let right = |pressed| egui::Event::PointerButton { pos: middle, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
		texts_with(&mut app, &ctx, 1300.0, vec![egui::Event::PointerMoved(middle)]);
		texts_with(&mut app, &ctx, 1300.0, vec![right(true)]);
		texts_with(&mut app, &ctx, 1300.0, vec![right(false)]);
		let menu = shown(&mut app);
		assert!(menu.iter().any(|t| t == "Save file…") && menu.iter().any(|t| t == "Share"), "{menu:?}");
		app.share_tool = None;
		let menu = shown(&mut app);
		assert!(menu.iter().any(|t| t == "Save file…") && !menu.iter().any(|t| t == "Share"), "{menu:?}");
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Find similar or Other versions finding nothing says why, not just "nothing matched".
	#[test]
	fn empty_similar_results_say_why() {
		let (mut app, ctx, dir) = app_with_posts("why", 0);
		app.showing = Some("Other versions of #5".into());
		app.notes = vec!["No other versions of #5 on e926: it has no parent or children there you can see.".into()];
		app.busy = false;
		let seen = texts(&mut app, &ctx, 1300.0);
		assert!(seen.iter().any(|(t, _)| t.starts_with("No other versions of #5")), "{seen:?}");
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// The volume is kept for the next video.
	#[test]
	fn volume_is_remembered() {
		let (mut app, _ctx, dir) = app_with_posts("volume", 1);
		assert_eq!(app.settings.volume, 1.0);
		app.apply(vec![super::Action::SetVolume(0.4)]);
		assert_eq!(app.settings.volume, 0.4);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Showing Settings leaves the API port at 0 ("pick a free one"): egui used
	/// to pull it up to the bottom of the field's range, 1024, on sight.
	#[test]
	fn the_api_port_can_stay_free() {
		let (mut app, ctx, dir) = app_with_posts("port", 1);
		app.settings.api.enabled = true;
		app.settings_open = true;
		texts(&mut app, &ctx, 1300.0);
		assert_eq!(app.settings.api.port, 0);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Keys move through the grid and the large view; Esc goes back.
	#[test]
	fn keys_and_viewer() {
		let (mut app, ctx, dir) = app_with_posts("keys", 5);
		let frame = |app: &mut super::App, events| {
			texts_with(app, &ctx, 1300.0, events);
		};
		frame(&mut app, vec![]);
		// → selects the first post, → again the next; ↓ jumps a row.
		frame(&mut app, vec![key(egui::Key::ArrowRight)]);
		assert_eq!(app.selected, Some(0));
		frame(&mut app, vec![key(egui::Key::ArrowRight)]);
		assert_eq!(app.selected, Some(1));
		assert!(app.grid_cols >= 3, "{}", app.grid_cols);
		frame(&mut app, vec![key(egui::Key::ArrowLeft)]);
		assert_eq!(app.selected, Some(0));
		// Enter shows it large; → moves the large view; F favorites it; Esc returns.
		frame(&mut app, vec![key(egui::Key::Enter)]);
		assert_eq!(app.viewer, Some(0));
		let seen = texts(&mut app, &ctx, 1300.0);
		assert!(seen.iter().any(|(t, _)| t == "1 of 5"), "{:?}", seen.iter().map(|(t, _)| t).collect::<Vec<_>>());
		frame(&mut app, vec![key(egui::Key::ArrowRight)]);
		assert_eq!((app.viewer, app.selected), (Some(1), Some(1)));
		frame(&mut app, vec![key(egui::Key::F)]);
		assert!(app.favorites.contains(&app.posts[1].key()));
		frame(&mut app, vec![key(egui::Key::Escape)]);
		assert_eq!((app.viewer, app.selected), (None, Some(1)));
		// At the last post, → stays put (nothing more to load).
		app.apply(vec![super::Action::View(4)]);
		frame(&mut app, vec![key(egui::Key::ArrowRight)]);
		assert_eq!(app.viewer, Some(4));
		std::fs::remove_dir_all(&dir).unwrap();
	}


	/// The hourly brief limit is enforced before any network call.
	#[test]
	fn briefs_stop_at_the_hourly_limit() {
		let (mut app, _ctx, dir) = app_with_posts("png", 1);
		app.settings.taste.enabled = true;
		app.settings.taste.max_calls_per_hour = 1;
		app.brief_calls.push(std::time::Instant::now());
		app.write_brief();
		assert!(app.taste_note.as_deref().is_some_and(|n| n.contains("Limit reached")), "{:?}", app.taste_note);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// Points the post at an http:// address, which is never downloaded, so the
	/// viewer's own fetch fails at once, without the network.
	fn unfetchable(app: &mut super::App) -> String {
		let url = "http://example.invalid/1.file".to_string();
		app.posts[0].file_url = Some(url.clone());
		url
	}

	/// Frames until the viewer's own fetch has failed, so it can't land after,
	/// and undo, the file a test hands over.
	fn until_fetch_fails(app: &mut super::App, ctx: &egui::Context) {
		for _ in 0..200 {
			texts(app, ctx, 1300.0);
			if matches!(app.playing, Some(super::Playing::Failed(..))) {
				return;
			}
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		panic!("the viewer's fetch never came back");
	}

	/// A GIF post plays in the large view: all frames, Space pauses.
	#[test]
	fn gif_plays_in_the_viewer() {
		let (mut app, ctx, dir) = app_with_posts("gif", 1);
		app.posts[0].ext = "gif".into();
		let url = unfetchable(&mut app);
		app.apply(vec![super::Action::View(0)]);
		texts(&mut app, &ctx, 1300.0);
		assert!(matches!(app.playing, Some(super::Playing::Loading(ref u)) if *u == url));
		until_fetch_fails(&mut app, &ctx);
		let frame = |shade: u8| (egui::ColorImage::new([4, 4], vec![egui::Color32::from_gray(shade); 16]), 100);
		app.worker.inject(super::worker::Msg::Animation { url: url.clone(), frames: Ok(vec![frame(0), frame(255)]) });
		let seen = texts(&mut app, &ctx, 1300.0);
		assert!(seen.iter().any(|(t, _)| t.starts_with("frame ") && t.ends_with(" of 2")), "{:?}", seen.iter().map(|(t, _)| t).collect::<Vec<_>>());
		texts_with(&mut app, &ctx, 1300.0, vec![key(egui::Key::Space)]);
		assert!(matches!(app.playing, Some(super::Playing::Anim { paused: Some(_), .. })));
		// Leaving the large view stops it.
		texts_with(&mut app, &ctx, 1300.0, vec![key(egui::Key::Escape)]);
		assert!(app.playing.is_none());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	/// A video plays in the large view, from memory, with its controls.
	/// Skipped where ffmpeg isn't installed.
	#[test]
	fn video_plays_in_the_viewer() {
		if !super::media::can_play_video() {
			return;
		}
		let made = std::process::Command::new("ffmpeg")
			.args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=2"])
			.args(["-f", "webm", "-c:v", "libvpx", "pipe:1"])
			.stdin(std::process::Stdio::null())
			.output()
			.unwrap();
		let (mut app, ctx, dir) = app_with_posts("video", 1);
		app.posts[0].ext = "webm".into();
		let url = unfetchable(&mut app);
		app.apply(vec![super::Action::View(0)]);
		texts(&mut app, &ctx, 1300.0);
		until_fetch_fails(&mut app, &ctx);
		let video = super::media::Video::stream(Box::new(std::io::Cursor::new(made.stdout))).map(Box::new);
		app.worker.inject(super::worker::Msg::Video { url, video });
		let mut seen = Vec::new();
		for _ in 0..40 {
			seen = texts(&mut app, &ctx, 1300.0);
			if matches!(app.playing, Some(super::Playing::Video { seen: n, .. }) if n > 2) {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(50));
		}
		assert!(matches!(app.playing, Some(super::Playing::Video { seen: n, .. }) if n > 2), "no frames shown");
		assert!(seen.iter().any(|(t, _)| t == "⏸") && seen.iter().any(|(t, _)| t == "no sound"));
		texts_with(&mut app, &ctx, 1300.0, vec![key(egui::Key::Space)]);
		assert!(matches!(app.playing, Some(super::Playing::Video { ref video, .. }) if video.paused));
		app.apply(vec![super::Action::CloseViewer]);
		assert!(app.playing.is_none());
		std::fs::remove_dir_all(&dir).unwrap();
	}

}
