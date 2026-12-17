//! Posts kept in the vault with their files, so they're still there when the
//! site isn't.
//!
//! The vault itself is one sealed database, rewritten whole on every save; a
//! few hundred videos in it would make each save a rewrite of gigabytes. So a
//! kept file is sealed on its own, in the `media` folder beside the vault:
//!
//!   "BSM1" | nonce 24 | ciphertext
//!
//! XChaCha20-Poly1305 under a random key made for that one file. The key, the
//! file's random name and the address it stands in for are rows in the vault,
//! so without the PIN the folder is nameless noise, and changing the PIN
//! re-seals nothing here.
//!
//! Reading goes through `fetch` and `stream`: a kept address is opened from
//! the folder, anything else is asked of the site. A post is written before
//! its rows are, so a crash leaves at worst a file no row names, which `sweep`
//! deletes.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{AeadInPlace, KeyInit, OsRng};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::{Error, Post, Result, Site, Store};

const MAGIC: &[u8; 4] = b"BSM1";
const NONCE: usize = 24;

/// The folder of sealed files beside a vault.
#[derive(Clone)]
pub struct Media {
	dir: PathBuf,
}

fn io(what: &str, e: std::io::Error) -> Error {
	Error::Query(format!("{what}: {e}"))
}

fn lock(store: &Mutex<Store>) -> std::sync::MutexGuard<'_, Store> {
	store.lock().unwrap_or_else(|e| e.into_inner())
}

impl Media {
	/// The `media` folder in the vault's own folder.
	pub fn beside_vault(dir: &Path) -> Media {
		Media { dir: dir.join("media") }
	}

	/// Seals `plain` into a new file: its name and the key that opens it.
	fn put(&self, mut plain: Vec<u8>) -> Result<(String, Zeroizing<[u8; 32]>)> {
		let mut key = Zeroizing::new([0u8; 32]);
		OsRng.fill_bytes(key.as_mut());
		let (mut nonce, mut name) = ([0u8; NONCE], [0u8; 16]);
		OsRng.fill_bytes(&mut nonce);
		OsRng.fill_bytes(&mut name);
		let name: String = name.iter().map(|b| format!("{b:02x}")).collect();
		XChaCha20Poly1305::new(key.as_ref().into())
			.encrypt_in_place(XNonce::from_slice(&nonce), MAGIC, &mut plain)
			.map_err(|e| Error::Query(format!("couldn't seal the file: {e}")))?;
		make_private_dir(&self.dir).map_err(|e| io("couldn't make the media folder", e))?;
		let path = self.dir.join(&name);
		let written = (|| {
			let mut f = open_private(&path)?;
			f.write_all(MAGIC)?;
			f.write_all(&nonce)?;
			f.write_all(&plain)?;
			f.sync_all()
		})();
		if let Err(e) = written {
			let _ = std::fs::remove_file(&path);
			return Err(io("couldn't write the file", e));
		}
		Ok((name, key))
	}

	fn get(&self, name: &str, key: &[u8]) -> Result<Vec<u8>> {
		let damaged = || Error::Query("a file kept in the vault is damaged or missing".into());
		// Names come from the vault, but never let one walk out of the folder.
		if name.is_empty() || !name.bytes().all(|b| b.is_ascii_hexdigit()) || key.len() != 32 {
			return Err(damaged());
		}
		let mut file = std::fs::read(self.dir.join(name)).map_err(|_| damaged())?;
		if file.len() < MAGIC.len() + NONCE || &file[..4] != MAGIC {
			return Err(damaged());
		}
		let mut body = file.split_off(MAGIC.len() + NONCE);
		let nonce = XNonce::from_slice(&file[MAGIC.len()..]);
		XChaCha20Poly1305::new(key.into()).decrypt_in_place(nonce, MAGIC, &mut body).map_err(|_| damaged())?;
		Ok(body)
	}

	/// The file kept for `url`, if there is one that opens.
	pub fn kept(&self, store: &Mutex<Store>, url: &str) -> Option<Vec<u8>> {
		let (name, key) = lock(store).vault_media(url).ok()??;
		self.get(&name, &key).ok()
	}

	/// An image, video or thumbnail: from the vault when it's kept, else from the site.
	pub fn fetch(&self, store: &Mutex<Store>, site: &dyn Site, url: &str) -> Result<Vec<u8>> {
		match self.kept(store, url) {
			Some(bytes) => Ok(bytes),
			None => site.fetch_bytes(url),
		}
	}

	/// `fetch`, handed over as it arrives.
	pub fn stream(&self, store: &Mutex<Store>, site: &dyn Site, url: &str) -> Result<Box<dyn Read + Send>> {
		match self.kept(store, url) {
			Some(bytes) => Ok(Box::new(std::io::Cursor::new(bytes))),
			None => site.fetch_stream(url),
		}
	}

	/// Keeps a post in the vault with its file and thumbnail, downloaded now.
	/// Returns the bytes kept. The store isn't held while downloading.
	pub fn keep(&self, store: &Mutex<Store>, site: &dyn Site, post: &Post) -> Result<u64> {
		let file_url = post.file_url.as_ref().or(post.sample_url.as_ref()).ok_or_else(|| Error::Query("the site sent no file for this post".into()))?;
		if lock(store).is_vaulted(&post.key())? && self.kept(store, file_url).is_some() {
			return Ok(0);
		}
		let file = site.fetch_bytes(file_url)?;
		// A thumbnail that won't come isn't a reason to keep nothing.
		let thumb = post.preview_url.as_ref().filter(|u| *u != file_url).and_then(|u| site.fetch_bytes(u).ok().map(|b| (u, b)));
		let mut size = file.len() as u64;
		let mut rows = Vec::new();
		let (name, key) = self.put(file)?;
		rows.push((file_url.clone(), name.clone(), key.clone(), size));
		// A picture is usually shown from the site's smaller sample: offline, the
		// file stands in for it. A video's sample is a still, not the video.
		let video = matches!(post.ext.as_str(), "webm" | "mp4" | "swf");
		if let Some(sample) = post.sample_url.as_ref().filter(|u| !video && *u != file_url) {
			rows.push((sample.clone(), name.clone(), key.clone(), 0));
		}
		match thumb {
			Some((url, bytes)) => {
				let len = bytes.len() as u64;
				match self.put(bytes) {
					Ok((name, key)) => {
						size += len;
						rows.push((url.clone(), name, key, len));
					}
					Err(e) => {
						self.remove(&[name]);
						return Err(e);
					}
				}
			}
			// No thumbnail of its own: a picture can be its own.
			None => {
				if let Some(url) = post.preview_url.as_ref().filter(|u| !video && *u != file_url) {
					rows.push((url.clone(), name.clone(), key.clone(), 0));
				}
			}
		}
		let done = (|| {
			let s = lock(store);
			// Kept again (the file had gone): the old rows and files go first.
			let old = s.forget_vault_media(&post.key())?;
			s.set_vaulted(post, true)?;
			for (url, name, key, size) in &rows {
				s.add_vault_media(url, &post.key(), name, key.as_ref(), *size)?;
			}
			Ok::<_, Error>(old)
		})();
		match done {
			Ok(old) => {
				self.remove(&old);
				Ok(size)
			}
			Err(e) => {
				self.remove(&rows.iter().map(|r| r.1.clone()).collect::<Vec<_>>());
				Err(e)
			}
		}
	}

	/// Takes a post out of the vault and deletes its files.
	pub fn discard(&self, store: &Mutex<Store>, post: &Post) -> Result<()> {
		let gone = {
			let s = lock(store);
			s.set_vaulted(post, false)?;
			s.forget_vault_media(&post.key())?
		};
		self.remove(&gone);
		Ok(())
	}

	fn remove(&self, names: &[String]) {
		for name in names {
			if name.bytes().all(|b| b.is_ascii_hexdigit()) {
				let _ = std::fs::remove_file(self.dir.join(name));
			}
		}
	}

	/// Deletes files no row in the vault names: what a crash between writing a
	/// file and saving the vault leaves behind. Returns how many went.
	pub fn sweep(&self, store: &Mutex<Store>) -> Result<usize> {
		let named: HashSet<String> = lock(store).vault_media_names()?;
		let Ok(entries) = std::fs::read_dir(&self.dir) else { return Ok(0) };
		let mut gone = 0;
		for entry in entries.flatten() {
			let name = entry.file_name().to_string_lossy().into_owned();
			if !named.contains(&name) && std::fs::remove_file(entry.path()).is_ok() {
				gone += 1;
			}
		}
		Ok(gone)
	}

	/// Deletes every kept file, for starting the vault over.
	pub fn erase(&self) {
		let _ = std::fs::remove_dir_all(&self.dir);
	}
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
	let mut b = std::fs::DirBuilder::new();
	b.recursive(true);
	#[cfg(unix)]
	std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
	b.create(dir)
}

/// A new file only this user can read.
fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
	let mut opts = std::fs::OpenOptions::new();
	opts.write(true).create_new(true);
	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
	opts.open(path)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::sites::{Capabilities, Cursor, Page, TagSuggestion};
	use crate::{Rating, Search};
	use std::collections::{BTreeMap, HashMap};
	use std::sync::Arc;
	use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

	/// A site that serves each address's own text as its file, until it's "down".
	#[derive(Default)]
	struct Fake {
		down: AtomicBool,
		asked: AtomicUsize,
	}

	impl Site for Fake {
		fn id(&self) -> &str {
			"fake"
		}
		fn name(&self) -> &str {
			"Fake"
		}
		fn base(&self) -> &str {
			"https://example.invalid"
		}
		fn caps(&self) -> Capabilities {
			Capabilities { max_tags: 10, tilde_or: true, max_wildcards: 1, metas: &["rating"], free_metas: &[], page_size: 3 }
		}
		fn search(&self, _: &str, _: Option<Cursor>, _: usize) -> Result<Page> {
			Err(Error::Query("the site is down".into()))
		}
		fn tag_counts(&self, _: &[String]) -> Result<HashMap<String, u64>> {
			Err(Error::Query("the site is down".into()))
		}
		fn aliases(&self, _: &[String]) -> Result<HashMap<String, String>> {
			Err(Error::Query("the site is down".into()))
		}
		fn autocomplete(&self, _: &str) -> Result<Vec<TagSuggestion>> {
			Ok(Vec::new())
		}
		fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>> {
			self.asked.fetch_add(1, Ordering::Relaxed);
			if self.down.load(Ordering::Relaxed) {
				return Err(Error::Query("the site is down".into()));
			}
			Ok(format!("the bytes of {url}").into_bytes())
		}
	}

	fn post(id: u64, ext: &str) -> Post {
		Post {
			site: "fake".into(),
			id,
			tags: vec!["fox".into()],
			categories: BTreeMap::new(),
			rating: Rating::Safe,
			score: 0,
			fav_count: 0,
			width: 10,
			height: 10,
			ext: ext.into(),
			md5: None,
			file_url: Some(format!("https://x/{id}.{ext}")),
			sample_url: Some(format!("https://x/sample/{id}.jpg")),
			preview_url: Some(format!("https://x/preview/{id}.jpg")),
			page_url: String::new(),
			sources: Vec::new(),
			created_at: String::new(),
		}
	}

	fn folder(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("bs-media-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		dir
	}

	fn files_in(media: &Media) -> usize {
		std::fs::read_dir(&media.dir).map(|d| d.count()).unwrap_or(0)
	}

	#[test]
	fn a_kept_post_outlives_the_site() {
		let dir = folder("keep");
		let media = Media::beside_vault(&dir);
		let store = Mutex::new(Store::in_memory().unwrap());
		let site = Fake::default();
		let (pic, clip) = (post(1, "png"), post(2, "webm"));
		assert!(media.keep(&store, &site, &pic).unwrap() > 0);
		media.keep(&store, &site, &clip).unwrap();
		// Keeping it twice downloads nothing more.
		let asked = site.asked.load(Ordering::Relaxed);
		assert_eq!(media.keep(&store, &site, &pic).unwrap(), 0);
		assert_eq!(site.asked.load(Ordering::Relaxed), asked);
		// Nothing readable on disk: not the address, not the bytes.
		for entry in std::fs::read_dir(&media.dir).unwrap() {
			let raw = std::fs::read(entry.unwrap().path()).unwrap();
			assert!(!raw.windows(9).any(|w| w == b"the bytes"));
		}

		site.down.store(true, Ordering::Relaxed);
		assert_eq!(media.fetch(&store, &site, "https://x/1.png").unwrap(), b"the bytes of https://x/1.png");
		// The picture stands in for its sample; the thumbnail is its own file.
		assert_eq!(media.fetch(&store, &site, "https://x/sample/1.jpg").unwrap(), b"the bytes of https://x/1.png");
		assert_eq!(media.fetch(&store, &site, "https://x/preview/1.jpg").unwrap(), b"the bytes of https://x/preview/1.jpg");
		let mut streamed = Vec::new();
		media.stream(&store, &site, "https://x/2.webm").unwrap().read_to_end(&mut streamed).unwrap();
		assert_eq!(streamed, b"the bytes of https://x/2.webm");
		// A video's sample is a still, which wasn't kept.
		assert!(media.fetch(&store, &site, "https://x/sample/2.jpg").is_err());
		assert!(media.fetch(&store, &site, "https://x/3.png").is_err());

		// `vault:yes` lists them without the site, and they survive a prune.
		let store = Arc::new(store);
		let site: Arc<dyn Site> = Arc::new(site);
		let mut s = Search::start(site.clone(), "vault:yes", &Rating::ALL, &store).unwrap();
		let found = s.next(10, &store).unwrap();
		assert_eq!(found.iter().map(|p| p.id).collect::<Vec<_>>(), vec![2, 1]);
		let mut s = Search::start(site.clone(), "vault:yes type:webm", &Rating::ALL, &store).unwrap();
		assert_eq!(s.next(10, &store).unwrap().len(), 1);
		// A tag narrows them, with the site still down.
		let mut s = Search::start(site.clone(), "vault:yes fox", &Rating::ALL, &store).unwrap();
		assert_eq!(s.next(10, &store).unwrap().len(), 2);
		let mut s = Search::start(site.clone(), "vault:yes wolf", &Rating::ALL, &store).unwrap();
		assert!(s.next(10, &store).unwrap().is_empty());

		// The vault closed and opened again still opens the files.
		let bytes = store.lock().unwrap().to_bytes().unwrap();
		let again = Mutex::new(Store::from_bytes(&bytes).unwrap());
		assert_eq!(media.sweep(&again).unwrap(), 0);
		assert!(media.kept(&again, "https://x/1.png").is_some());

		// Discarding one deletes its files and leaves the other's.
		assert_eq!(files_in(&media), 4);
		media.discard(&again, &pic).unwrap();
		assert_eq!(files_in(&media), 2);
		assert!(media.kept(&again, "https://x/1.png").is_none());
		assert!(media.kept(&again, "https://x/2.webm").is_some());
		assert_eq!(again.lock().unwrap().vault_keys().unwrap().len(), 1);
		media.erase();
		assert!(!media.dir.exists());
	}

	#[test]
	fn damage_and_strays() {
		let dir = folder("damage");
		let media = Media::beside_vault(&dir);
		let store = Mutex::new(Store::in_memory().unwrap());
		let site = Fake::default();
		media.keep(&store, &site, &post(1, "png")).unwrap();
		// A file no row names goes; the named ones stay.
		std::fs::write(media.dir.join("00ff"), b"left by a crash").unwrap();
		assert_eq!(media.sweep(&store).unwrap(), 1);
		assert_eq!(files_in(&media), 2);
		// A changed byte fails the seal, and the site is asked instead.
		let (name, _) = store.lock().unwrap().vault_media("https://x/1.png").unwrap().unwrap();
		let path = media.dir.join(name);
		let mut raw = std::fs::read(&path).unwrap();
		let last = raw.len() - 1;
		raw[last] ^= 1;
		std::fs::write(&path, raw).unwrap();
		assert!(media.kept(&store, "https://x/1.png").is_none());
		let asked = site.asked.load(Ordering::Relaxed);
		assert!(media.fetch(&store, &site, "https://x/1.png").is_ok());
		assert_eq!(site.asked.load(Ordering::Relaxed), asked + 1);
		// Keeping it again replaces the damaged file.
		assert!(media.keep(&store, &site, &post(1, "png")).unwrap() > 0);
		assert!(media.kept(&store, "https://x/1.png").is_some());
		assert_eq!(files_in(&media), 2);
		media.erase();
	}
}
