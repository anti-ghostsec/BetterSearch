// What the Android app does with the core, kept apart from JNI so it can be
// tested on the desktop: the vault, settings, sites, searches, favorites.
//
// One `Session` exists while the vault is open. Searches, thumbnails and
// autocomplete each take only the locks they need, so a slow site never
// holds up the pictures already on screen.

use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

use bettersearch_core::sites::{Danbooru, E621, Gelbooru, Moebooru, Realbooru, Site, user_agent};
use bettersearch_core::offline::Media;
use bettersearch_core::{MultiSearch, Post, Rating, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::vault::{Key, MIN_PIN, Vault, VaultError};

/// Rounds of site requests one page may take, as on the desktop.
const ROUNDS: usize = 5;

pub type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
	e.to_string()
}

/// The fields this app reads from the settings the desktop keeps in the
/// vault. Everything else in that JSON is kept as it is, so a vault copied
/// between the two loses nothing.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Logins {
	contact: String,
	e621_user: String,
	e621_key: String,
	e6ai_user: String,
	e6ai_key: String,
	danbooru_user: String,
	danbooru_key: String,
	gelbooru_user: String,
	gelbooru_key: String,
	auto_links: Option<bool>,
	custom_sites: Vec<CustomSite>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Family {
	#[default]
	Gelbooru,
	Danbooru,
	E621,
	Moebooru,
}

#[derive(Debug, Clone, Deserialize)]
struct CustomSite {
	id: String,
	name: String,
	base: String,
	#[serde(default)]
	family: Family,
	#[serde(default)]
	user: String,
	#[serde(default)]
	key: String,
}

/// The sites, built like the desktop's `make_sites` so ids match its vault.
fn make_sites(settings: &Value) -> Vec<Arc<dyn Site>> {
	let s: Logins = serde_json::from_value(settings.clone()).unwrap_or_default();
	// Your name goes only to e621/e926, which ask for it; other sites get the plain app name.
	let ua = user_agent(&s.contact);
	let anon = user_agent("");
	let e621_user = if s.e621_user.trim().is_empty() { &s.contact } else { &s.e621_user };
	let mut out: Vec<Arc<dyn Site>> = Vec::new();
	let mut push = |site: Option<Arc<dyn Site>>| out.extend(site);
	push(E621::e926(&ua).ok().map(|x| Arc::new(x.with_login(e621_user, &s.e621_key)) as Arc<dyn Site>));
	push(E621::e621(&ua).ok().map(|x| Arc::new(x.with_login(e621_user, &s.e621_key)) as Arc<dyn Site>));
	push(E621::e6ai(&ua).ok().map(|x| Arc::new(x.with_login(&s.e6ai_user, &s.e6ai_key)) as Arc<dyn Site>));
	push(Danbooru::danbooru(&anon).ok().map(|x| Arc::new(x.with_login(&s.danbooru_user, &s.danbooru_key)) as Arc<dyn Site>));
	push(Danbooru::new("aibooru", "aibooru (AI art)", "https://aibooru.online", &anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Gelbooru::safebooru(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Gelbooru::gelbooru(&anon).ok().map(|x| Arc::new(x.with_login(&s.gelbooru_user, &s.gelbooru_key)) as Arc<dyn Site>));
	push(Gelbooru::xbooru(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Gelbooru::tbib(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Gelbooru::hypnohub(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Realbooru::new(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Moebooru::yande_re(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Moebooru::konachan(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Moebooru::konachan_net(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	push(Moebooru::sakugabooru(&anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>));
	for c in &s.custom_sites {
		push(match c.family {
			Family::Gelbooru => Gelbooru::custom(&c.id, &c.name, &c.base, &anon).ok().map(|x| Arc::new(x.with_login(&c.user, &c.key)) as Arc<dyn Site>),
			Family::Danbooru => Danbooru::new(&c.id, &c.name, &c.base, &anon).ok().map(|x| Arc::new(x.with_login(&c.user, &c.key)) as Arc<dyn Site>),
			Family::E621 => E621::new(&c.id, &c.name, &c.base, &anon).ok().map(|x| Arc::new(x.with_login(&c.user, &c.key)) as Arc<dyn Site>),
			Family::Moebooru => Moebooru::new(&c.id, &c.name, &c.base, &anon).ok().map(|x| Arc::new(x) as Arc<dyn Site>),
		});
	}
	out
}

/// Settings for a vault made on the phone, the same defaults as the desktop's.
fn default_settings() -> Value {
	json!({ "sites": ["e926"], "ratings": ["Safe"], "auto_links": true, "show_imageless": false })
}

pub struct Session {
	vault: Vault,
	key: Mutex<Key>,
	store: Mutex<Store>,
	/// `Store::changes` at the last save.
	saved: Mutex<u64>,
	settings: Mutex<Value>,
	sites: RwLock<Vec<Arc<dyn Site>>>,
	search: Mutex<Option<MultiSearch>>,
	/// The sealed files of posts kept in the vault, beside it.
	media: Media,
}

#[derive(Serialize)]
struct SiteInfo {
	id: String,
	name: String,
	/// The only ratings it has, when it doesn't have all three.
	only: Option<Vec<Rating>>,
	shows_images: bool,
}

#[derive(Serialize)]
struct Planned {
	queries: Vec<String>,
	notes: Vec<String>,
}

#[derive(Serialize)]
struct Page {
	posts: Vec<Post>,
	done: bool,
	checked: usize,
	notes: Vec<String>,
}

/// A PIN that may be chosen for a new vault, or why not.
pub fn check_new_pin(pin: &str) -> Res<()> {
	if pin.chars().count() < MIN_PIN { Err(format!("Use at least {MIN_PIN} characters.")) } else { Ok(()) }
}

impl Session {
	/// A new vault with this PIN. Refuses to replace one that's there.
	pub fn create(dir: &Path, pin: &str) -> Res<Session> {
		check_new_pin(pin)?;
		let vault = Vault::in_dir(dir);
		if vault.exists() {
			return Err("There's a vault here already.".into());
		}
		let key = Key::new(pin).map_err(err)?;
		let mut store = Store::in_memory().map_err(err)?;
		store.set_value("settings", &default_settings().to_string()).map_err(err)?;
		let bytes = store.to_bytes().map_err(err)?;
		vault.write(&key, &bytes).map_err(err)?;
		Self::with(vault, key, store)
	}

	/// Opens the vault. A wrong PIN says just that.
	pub fn unlock(dir: &Path, pin: &str) -> Res<Session> {
		let vault = Vault::in_dir(dir);
		let (key, bytes) = vault.unlock(pin).map_err(err)?;
		let store = Store::from_bytes(&bytes).map_err(|e| format!("The vault opened but its database didn't: {e}"))?;
		Self::with(vault, key, store)
	}

	fn with(vault: Vault, key: Key, mut store: Store) -> Res<Session> {
		let settings = store
			.value("settings")
			.ok()
			.flatten()
			.map(Zeroizing::new)
			.and_then(|s| serde_json::from_str::<Value>(&s).ok())
			.filter(Value::is_object)
			.unwrap_or_else(default_settings);
		let logins: Logins = serde_json::from_value(settings.clone()).unwrap_or_default();
		store.auto_links = logins.auto_links.unwrap_or(true);
		bettersearch_core::sites::clear_cookies();
		for (host, header, ua, _) in store.cookies().unwrap_or_default() {
			bettersearch_core::sites::set_cookie_as(&host, &header, &ua);
		}
		let sites = make_sites(&settings);
		let saved = store.changes();
		let media = Media::beside_vault(vault.path().parent().unwrap_or(Path::new(".")));
		let store = Mutex::new(store);
		// Files a crash left that no row names.
		let _ = media.sweep(&store);
		Ok(Session {
			vault,
			key: Mutex::new(key),
			store,
			media,
			saved: Mutex::new(saved),
			settings: Mutex::new(settings),
			sites: RwLock::new(sites),
			search: Mutex::new(None),
		})
	}

	fn store(&self) -> std::sync::MutexGuard<'_, Store> {
		self.store.lock().unwrap_or_else(|e| e.into_inner())
	}

	/// Writes the vault if anything changed since the last write.
	pub fn save(&self) -> Res<bool> {
		let mut saved = self.saved.lock().unwrap_or_else(|e| e.into_inner());
		let bytes = {
			let mut store = self.store();
			if store.changes() == *saved {
				return Ok(false);
			}
			let _ = store.prune_posts();
			*saved = store.changes();
			store.to_bytes().map_err(err)?
		};
		let key = self.key.lock().unwrap_or_else(|e| e.into_inner());
		self.vault.write(&key, &bytes).map_err(err)?;
		Ok(true)
	}

	/// Seals the vault with a new PIN from now on. The old one must be right.
	pub fn change_pin(&self, old: &str, new: &str) -> Res<()> {
		check_new_pin(new)?;
		match self.vault.unlock(old) {
			Ok(_) => {}
			Err(VaultError::WrongPin) => return Err("The current PIN is wrong.".into()),
			Err(e) => return Err(e.to_string()),
		}
		let key = Key::new(new).map_err(err)?;
		let bytes = self.store().to_bytes().map_err(err)?;
		self.vault.write(&key, &bytes).map_err(err)?;
		*self.key.lock().unwrap_or_else(|e| e.into_inner()) = key;
		Ok(())
	}

	pub fn settings(&self) -> String {
		self.settings.lock().unwrap_or_else(|e| e.into_inner()).to_string()
	}

	/// Takes the fields given and keeps the rest; rebuilds the sites, since
	/// logins live here.
	pub fn set_settings(&self, json: &str) -> Res<()> {
		let given: Value = serde_json::from_str(json).map_err(err)?;
		let Value::Object(given) = given else { return Err("settings must be an object".into()) };
		let merged = {
			let mut s = self.settings.lock().unwrap_or_else(|e| e.into_inner());
			if !s.is_object() {
				*s = default_settings();
			}
			let obj = s.as_object_mut().unwrap();
			for (k, v) in given {
				obj.insert(k, v);
			}
			s.clone()
		};
		let logins: Logins = serde_json::from_value(merged.clone()).unwrap_or_default();
		{
			let mut store = self.store();
			store.auto_links = logins.auto_links.unwrap_or(true);
			store.set_value("settings", &merged.to_string()).map_err(err)?;
		}
		*self.sites.write().unwrap_or_else(|e| e.into_inner()) = make_sites(&merged);
		Ok(())
	}

	pub fn sites_json(&self) -> String {
		let sites = self.sites.read().unwrap_or_else(|e| e.into_inner());
		let list: Vec<SiteInfo> = sites
			.iter()
			.map(|s| SiteInfo { id: s.id().into(), name: s.name().into(), only: s.only_ratings().map(<[Rating]>::to_vec), shows_images: s.shows_images() })
			.collect();
		serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
	}

	fn site(&self, id: &str) -> Res<Arc<dyn Site>> {
		let sites = self.sites.read().unwrap_or_else(|e| e.into_inner());
		sites.iter().find(|s| s.id() == id).cloned().ok_or_else(|| format!("No site called {id}."))
	}

	/// Plans a search on these sites; posts then come from `next`.
	pub fn start(&self, text: &str, site_ids: &[String], ratings: &[Rating]) -> Res<String> {
		let sites: Vec<Arc<dyn Site>> = {
			let all = self.sites.read().unwrap_or_else(|e| e.into_inner());
			site_ids.iter().filter_map(|id| all.iter().find(|s| s.id() == id).cloned()).collect()
		};
		let mut search = self.search.lock().unwrap_or_else(|e| e.into_inner());
		*search = None;
		let started = MultiSearch::start(&sites, text, ratings, &self.store).map_err(err)?;
		if !text.trim().is_empty() {
			let _ = self.store().add_history(text.trim(), site_ids);
		}
		let planned = Planned { queries: started.queries(), notes: started.notes() };
		*search = Some(started);
		serde_json::to_string(&planned).map_err(err)
	}

	/// About `want` more posts of the search started last.
	pub fn next(&self, want: usize) -> Res<String> {
		let mut guard = self.search.lock().unwrap_or_else(|e| e.into_inner());
		let Some(search) = guard.as_mut() else { return Err("No search is running.".into()) };
		let mut posts = Vec::new();
		// When most posts are dropped here (tags checked locally), one round
		// finds few; keep going a few rounds.
		for _ in 0..ROUNDS {
			let got = search.next(want.saturating_sub(posts.len()).max(1), &self.store).map_err(err)?;
			posts.extend(got);
			if search.done() || posts.len() >= want {
				break;
			}
		}
		let page = Page { posts, done: search.done(), checked: search.checked(), notes: search.notes() };
		serde_json::to_string(&page).map_err(err)
	}

	/// Posts like this one (by telling tags), or other versions of its picture.
	pub fn similar(&self, post_json: &str, ratings: &[Rating], versions: bool) -> Res<String> {
		let post: Post = serde_json::from_str(post_json).map_err(err)?;
		let site = self.site(&post.site)?;
		*self.search.lock().unwrap_or_else(|e| e.into_inner()) = None;
		let (query, note, posts) = if versions {
			match site.other_versions(post.id).map_err(err)? {
				None => return Err(format!("{} has no picture search this app can use.", site.name())),
				Some(found) => {
					let posts: Vec<Post> = found.into_iter().filter(|p| ratings.contains(&p.rating)).collect();
					let note = if posts.is_empty() {
						format!("No other versions of #{} on {}.", post.id, site.name())
					} else {
						format!("Other versions of #{} on {}: its parent and the parent's other children, then copies its picture search found.", post.id, site.name())
					};
					(format!("picture search: #{}", post.id), note, posts)
				}
			}
		} else {
			let found = bettersearch_core::similar::find(site.as_ref(), &post, ratings, 60).map_err(err)?;
			let tags = found.tags.iter().map(|t| t.trim_start_matches('~')).collect::<Vec<_>>().join(", ");
			let note = if tags.is_empty() { format!("Posts like #{}: {}.", post.id, found.by) } else { format!("Posts like #{}: {} ({tags}).", post.id, found.by) };
			(found.query, note, found.posts)
		};
		let _ = self.store().save_posts(&posts);
		let checked = posts.len();
		serde_json::to_string(&json!({
			"queries": [query],
			"notes": [note],
			"posts": posts,
			"done": true,
			"checked": checked,
		}))
		.map_err(err)
	}

	/// The post with its tags sorted into artist, character, species…, for
	/// sites whose search answers leave that out (e621 since late 2026).
	pub fn categorize(&self, post_json: &str) -> Res<String> {
		let mut post: Post = serde_json::from_str(post_json).map_err(err)?;
		self.site(&post.site)?.categorize(&mut post).map_err(err)?;
		serde_json::to_string(&post).map_err(err)
	}

	pub fn suggest(&self, site: &str, word: &str) -> Res<String> {
		let list = self.site(site)?.autocomplete(word).map_err(err)?;
		let out: Vec<Value> = list.into_iter().map(|t| json!({ "name": t.name, "category": t.category, "count": t.count, "alias": t.alias })).collect();
		serde_json::to_string(&out).map_err(err)
	}

	/// An image, video or thumbnail, with the site's own client (its cookies,
	/// its referer, https only, size-capped). Never written to disk here.
	pub fn fetch(&self, site: &str, url: &str) -> Res<Vec<u8>> {
		self.media.fetch(&self.store, self.site(site)?.as_ref(), url).map_err(err)
	}

	/// `fetch`, handed over as it arrives, so a video starts before it's all here.
	pub fn stream(&self, site: &str, url: &str) -> Res<Box<dyn std::io::Read + Send>> {
		self.media.stream(&self.store, self.site(site)?.as_ref(), url).map_err(err)
	}

	pub fn set_favorite(&self, post_json: &str, on: bool) -> Res<()> {
		let post: Post = serde_json::from_str(post_json).map_err(err)?;
		let store = self.store();
		if on {
			store.save_posts(std::slice::from_ref(&post)).map_err(err)?;
		}
		store.set_favorite(&post, on).map_err(err)
	}

	/// Keeps a post in the vault with its file and thumbnail, downloaded now,
	/// so it's there when the site isn't; or takes it out and deletes them.
	/// The vault is written straight away: its rows are what open the files.
	pub fn set_vaulted(&self, post_json: &str, on: bool) -> Res<()> {
		let post: Post = serde_json::from_str(post_json).map_err(err)?;
		if on {
			self.media.keep(&self.store, self.site(&post.site)?.as_ref(), &post).map_err(err)?;
		} else {
			self.media.discard(&self.store, &post).map_err(err)?;
		}
		self.save().map(|_| ())
	}

	/// Keys of the posts kept in the vault, with how many there are and the bytes they take.
	pub fn vault_keys(&self) -> Res<String> {
		let store = self.store();
		let keys: Vec<String> = store.vault_keys().map_err(err)?.into_iter().collect();
		let (posts, bytes) = store.vault_size().map_err(err)?;
		Ok(json!({ "keys": keys, "posts": posts, "bytes": bytes }).to_string())
	}

	pub fn favorite_keys(&self) -> Res<String> {
		let keys: Vec<String> = self.store().favorite_keys().map_err(err)?.into_iter().collect();
		serde_json::to_string(&keys).map_err(err)
	}

	pub fn history(&self, limit: usize) -> Res<String> {
		let list: Vec<String> = self.store().history(limit).map_err(err)?.into_iter().map(|(q, _)| q).collect();
		serde_json::to_string(&list).map_err(err)
	}

	pub fn clear_history(&self) -> Res<()> {
		self.store().clear_history().map_err(err)
	}

	pub fn saved_searches(&self) -> Res<String> {
		let list: Vec<Value> = self
			.store()
			.saved_searches()
			.map_err(err)?
			.into_iter()
			.map(|s| json!({ "id": s.id, "name": s.name, "query": s.query, "sites": s.sites, "ratings": s.ratings }))
			.collect();
		serde_json::to_string(&list).map_err(err)
	}

	pub fn save_search(&self, name: &str, query: &str, sites: &[String], ratings: &[Rating]) -> Res<()> {
		self.store().save_search(name, query, sites, ratings).map(|_| ()).map_err(err)
	}

	pub fn delete_search(&self, id: i64) -> Res<()> {
		self.store().delete_search(id).map_err(err)
	}

	/// A clearance cookie for a host that challenges plain clients, with the
	/// User-Agent that earned it (the WebView's own, from the sign-in screen).
	pub fn set_cookie(&self, host: &str, header: &str, ua: &str) -> Res<()> {
		bettersearch_core::sites::set_cookie_as(host, header, ua);
		self.store().set_cookie(host, header, ua).map_err(err)
	}

	pub fn cookies(&self) -> Res<String> {
		let list: Vec<Value> = self.store().cookies().map_err(err)?.into_iter().map(|(h, _, _, at)| json!({ "host": h, "at": at })).collect();
		serde_json::to_string(&list).map_err(err)
	}

	pub fn delete_cookie(&self, host: &str) -> Res<()> {
		self.store().delete_cookie(host).map_err(err)?;
		bettersearch_core::sites::clear_cookies();
		for (host, header, ua, _) in self.store().cookies().unwrap_or_default() {
			bettersearch_core::sites::set_cookie_as(&host, &header, &ua);
		}
		Ok(())
	}

	/// Saves, then lets go of everything; the cookie jar is emptied too.
	pub fn close(self) -> Res<()> {
		let saved = self.save();
		bettersearch_core::sites::clear_cookies();
		saved.map(|_| ())
	}
}

/// Whether there's a vault to unlock, or one has to be made.
pub fn vault_exists(dir: &Path) -> bool {
	Vault::in_dir(dir).exists()
}

/// Deletes the vault, for starting over after a forgotten PIN.
pub fn erase(dir: &Path) -> Res<()> {
	let vault = Vault::in_dir(dir);
	if vault.exists() {
		vault.erase().map_err(err)?;
	}
	// The files kept beside it are sealed with keys that just went.
	Media::beside_vault(dir).erase();
	Ok(())
}

/// Ratings from the app's JSON list: `["Safe","Explicit"]`.
pub fn ratings(json: &str) -> Res<Vec<Rating>> {
	serde_json::from_str(json).map_err(err)
}

pub fn strings(json: &str) -> Res<Vec<String>> {
	serde_json::from_str(json).map_err(err)
}

/// Calls come from several Kotlin threads at once.
#[allow(dead_code)]
fn session_is_shared() {
	fn is<T: Send + Sync>() {}
	is::<Session>();
}

#[cfg(test)]
mod tests {
	use super::*;

	fn dir(name: &str) -> std::path::PathBuf {
		let d = std::env::temp_dir().join(format!("bs-android-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		d
	}

	#[test]
	fn creates_unlocks_and_keeps_settings() {
		let d = dir("vault");
		assert!(!vault_exists(&d));
		assert!(Session::create(&d, "12345").is_err(), "short PIN");
		let s = Session::create(&d, "123456").unwrap();
		assert!(vault_exists(&d));
		assert!(Session::create(&d, "123456").is_err(), "won't replace");
		// Unknown desktop fields survive a change made here.
		s.set_settings(r#"{"taste":{"enabled":false},"contact":"me"}"#).unwrap();
		s.set_settings(r#"{"contact":"you"}"#).unwrap();
		s.close().unwrap();

		assert_eq!(Session::unlock(&d, "654321").err().as_deref(), Some("Wrong PIN."));
		let s = Session::unlock(&d, "123456").unwrap();
		let v: Value = serde_json::from_str(&s.settings()).unwrap();
		assert_eq!(v["contact"], "you");
		assert_eq!(v["taste"]["enabled"], false);
		assert_eq!(v["sites"][0], "e926");

		s.change_pin("123456", "abcdefg").unwrap();
		s.close().unwrap();
		assert!(Session::unlock(&d, "123456").is_err());
		Session::unlock(&d, "abcdefg").unwrap().close().unwrap();
		erase(&d).unwrap();
		assert!(!vault_exists(&d));
	}

	#[test]
	fn lists_sites_and_keeps_favorites() {
		let d = dir("fav");
		let s = Session::create(&d, "123456").unwrap();
		let sites: Value = serde_json::from_str(&s.sites_json()).unwrap();
		assert_eq!(sites[0]["id"], "e926");
		assert_eq!(sites[0]["only"][0], "Safe");
		let post = json!({
			"site": "e926", "id": 7, "tags": ["fox"], "categories": {}, "rating": "Safe", "score": 1,
			"fav_count": 0, "width": 1, "height": 1, "ext": "png", "md5": null, "file_url": null,
			"sample_url": null, "preview_url": null, "page_url": "https://e926.net/posts/7", "sources": [],
			"created_at": ""
		})
		.to_string();
		s.set_favorite(&post, true).unwrap();
		assert_eq!(s.favorite_keys().unwrap(), r#"["e926:post/7"]"#);
		// Favorites are searched from the vault, without asking the site.
		s.start("favorited:yes", &["e926".into()], &[Rating::Safe]).unwrap();
		let page: Value = serde_json::from_str(&s.next(20).unwrap()).unwrap();
		assert_eq!(page["posts"][0]["id"], 7);
		// The vault starts empty; a post with no file can't be kept in it.
		let info: Value = serde_json::from_str(&s.vault_keys().unwrap()).unwrap();
		assert_eq!((info["posts"].as_u64(), info["bytes"].as_u64()), (Some(0), Some(0)));
		assert!(s.set_vaulted(&post, true).unwrap_err().contains("no file"));
		s.set_vaulted(&post, false).unwrap();
		s.start("vault:yes", &["e926".into()], &[Rating::Safe]).unwrap();
		let page: Value = serde_json::from_str(&s.next(20).unwrap()).unwrap();
		assert_eq!(page["posts"].as_array().map(Vec::len), Some(0));
		s.save_search("foxes", "fox", &["e926".into()], &[Rating::Safe]).unwrap();
		assert!(s.saved_searches().unwrap().contains("foxes"));
		s.close().unwrap();
		std::fs::remove_dir_all(&d).unwrap();
	}
}
