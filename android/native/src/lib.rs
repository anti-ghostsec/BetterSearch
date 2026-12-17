//! JNI bridge for BetterSearch on Android: `app.bettersearch.Native`.
//!
//! Calls are blocking and speak JSON strings; the app makes them off the main
//! thread. Errors become `java.io.IOException` with a message meant for
//! people. The open vault lives here, in memory, between `unlock` and `lock`.

mod session;
// The desktop app's vault format, copied unchanged so a vault moves between the two.
#[allow(dead_code)]
mod vault;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use jni::JNIEnv;
use jni::objects::{JClass, JObject, JString};
use jni::sys::{jboolean, jbyteArray, jint, jlong, jstring};
use zeroize::Zeroizing;

pub use session::Session;

/// Where the vault lives: the app's private files folder.
static DIR: OnceLock<PathBuf> = OnceLock::new();
static OPEN: RwLock<Option<Arc<Session>>> = RwLock::new(None);

fn dir() -> Result<PathBuf, String> {
	DIR.get().cloned().ok_or_else(|| "not started".to_string())
}

fn open() -> Result<Arc<Session>, String> {
	OPEN.read().unwrap_or_else(|e| e.into_inner()).clone().ok_or_else(|| "The vault is locked.".to_string())
}

/// Runs `f`, turning an error or a panic into an `IOException` and `fallback`.
fn guard<T>(env: &mut JNIEnv, fallback: T, f: impl FnOnce(&mut JNIEnv) -> Result<T, String>) -> T {
	match catch_unwind(AssertUnwindSafe(|| f(env))) {
		Ok(Ok(v)) => v,
		Ok(Err(msg)) => {
			let _ = env.throw_new("java/io/IOException", msg);
			fallback
		}
		Err(_) => {
			let _ = env.throw_new("java/io/IOException", "BetterSearch hit an internal error.");
			fallback
		}
	}
}

fn text(env: &mut JNIEnv, s: &JString) -> Result<String, String> {
	env.get_string(s).map(String::from).map_err(|e| e.to_string())
}

/// A PIN, held in memory that's wiped when dropped.
fn secret(env: &mut JNIEnv, s: &JString) -> Result<Zeroizing<String>, String> {
	text(env, s).map(Zeroizing::new)
}

fn jstr(env: &mut JNIEnv, s: String) -> Result<jstring, String> {
	env.new_string(s).map(|s| s.into_raw()).map_err(|e| e.to_string())
}

/// Tells the TLS verifier where the app is, so certificates are checked
/// against Android's own trust store.
#[cfg(target_os = "android")]
fn init_tls(env: &mut JNIEnv, context: &JObject) -> Result<(), String> {
	let vm = env.get_java_vm().map_err(|e| e.to_string())?;
	let global = env.new_global_ref(context).map_err(|e| e.to_string())?;
	let raw_vm = vm.get_java_vm_pointer();
	let raw_ctx = global.as_obj().as_raw();
	// SAFETY: the same JavaVM, seen through jni 0.22's types; the context is a
	// global reference kept alive for the life of the process below.
	let vm22 = unsafe { jni22::JavaVM::from_raw(raw_vm.cast()) };
	let done = vm22.attach_current_thread(|env22| -> Result<(), jni22::errors::Error> {
		let ctx = unsafe { jni22::objects::JObject::from_raw(env22, raw_ctx.cast()) };
		rustls_platform_verifier::android::init_with_env(env22, ctx)
	});
	std::mem::forget(global);
	done.map_err(|e| format!("TLS setup failed: {e}"))
}

#[cfg(not(target_os = "android"))]
fn init_tls(_env: &mut JNIEnv, _context: &JObject) -> Result<(), String> {
	Ok(())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_init(mut env: JNIEnv, _: JClass, context: JObject, data_dir: JString) {
	guard(&mut env, (), |env| {
		let d = PathBuf::from(text(env, &data_dir)?);
		std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
		let _ = DIR.set(d);
		init_tls(env, &context)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_vaultExists(mut env: JNIEnv, _: JClass) -> jboolean {
	guard(&mut env, 0, |_| Ok(session::vault_exists(&dir()?) as jboolean))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_create(mut env: JNIEnv, _: JClass, pin: JString) {
	guard(&mut env, (), |env| {
		let pin = secret(env, &pin)?;
		let s = Session::create(&dir()?, &pin)?;
		*OPEN.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(s));
		Ok(())
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_unlock(mut env: JNIEnv, _: JClass, pin: JString) {
	guard(&mut env, (), |env| {
		let pin = secret(env, &pin)?;
		let s = Session::unlock(&dir()?, &pin)?;
		*OPEN.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(s));
		Ok(())
	})
}

/// Saves and closes. Calls still running finish on their own copy, then it's gone.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_lock(mut env: JNIEnv, _: JClass) {
	guard(&mut env, (), |_| {
		let taken = OPEN.write().unwrap_or_else(|e| e.into_inner()).take();
		match taken {
			None => Ok(()),
			Some(s) => match Arc::try_unwrap(s) {
				Ok(s) => s.close(),
				// Something is still using it: save now; it drops when that ends.
				Err(s) => {
					bettersearch_core::sites::clear_cookies();
					s.save().map(|_| ())
				}
			},
		}
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_isOpen(_: JNIEnv, _: JClass) -> jboolean {
	OPEN.read().unwrap_or_else(|e| e.into_inner()).is_some() as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_save(mut env: JNIEnv, _: JClass) {
	guard(&mut env, (), |_| open()?.save().map(|_| ()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_erase(mut env: JNIEnv, _: JClass) {
	guard(&mut env, (), |_| {
		OPEN.write().unwrap_or_else(|e| e.into_inner()).take();
		bettersearch_core::sites::clear_cookies();
		session::erase(&dir()?)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_changePin(mut env: JNIEnv, _: JClass, old: JString, new: JString) {
	guard(&mut env, (), |env| {
		let (old, new) = (secret(env, &old)?, secret(env, &new)?);
		open()?.change_pin(&old, &new)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_settings(mut env: JNIEnv, _: JClass) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let s = open()?.settings();
		jstr(env, s)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_setSettings(mut env: JNIEnv, _: JClass, json: JString) {
	guard(&mut env, (), |env| {
		let json = Zeroizing::new(text(env, &json)?);
		open()?.set_settings(&json)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_sites(mut env: JNIEnv, _: JClass) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let s = open()?.sites_json();
		jstr(env, s)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_start(mut env: JNIEnv, _: JClass, query: JString, sites: JString, ratings: JString) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let (q, s, r) = (text(env, &query)?, text(env, &sites)?, text(env, &ratings)?);
		let out = open()?.start(&q, &session::strings(&s)?, &session::ratings(&r)?)?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_next(mut env: JNIEnv, _: JClass, want: jint) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let out = open()?.next(want.clamp(1, 320) as usize)?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_similar(mut env: JNIEnv, _: JClass, post: JString, ratings: JString, versions: jboolean) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let (p, r) = (text(env, &post)?, text(env, &ratings)?);
		let out = open()?.similar(&p, &session::ratings(&r)?, versions != 0)?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_categorize(mut env: JNIEnv, _: JClass, post: JString) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let p = text(env, &post)?;
		let out = open()?.categorize(&p)?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_suggest(mut env: JNIEnv, _: JClass, site: JString, word: JString) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let (s, w) = (text(env, &site)?, text(env, &word)?);
		let out = open()?.suggest(&s, &w)?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_fetch(mut env: JNIEnv, _: JClass, site: JString, url: JString) -> jbyteArray {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let (s, u) = (text(env, &site)?, text(env, &url)?);
		let bytes = open()?.fetch(&s, &u)?;
		env.byte_array_from_slice(&bytes).map(|a| a.into_raw()).map_err(|e| e.to_string())
	})
}

/// Downloads in progress, by the number `streamOpen` gave out.
type Stream = Arc<Mutex<Box<dyn Read + Send>>>;
static STREAMS: Mutex<Option<HashMap<i64, Stream>>> = Mutex::new(None);
static NEXT_STREAM: AtomicI64 = AtomicI64::new(1);

fn streams<T>(f: impl FnOnce(&mut HashMap<i64, Stream>) -> T) -> T {
	f(STREAMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// Starts a download that's read a piece at a time with `streamRead`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_streamOpen(mut env: JNIEnv, _: JClass, site: JString, url: JString) -> jlong {
	guard(&mut env, 0, |env| {
		let (s, u) = (text(env, &site)?, text(env, &url)?);
		let body = open()?.stream(&s, &u)?;
		let id = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
		streams(|m| m.insert(id, Arc::new(Mutex::new(body))));
		Ok(id)
	})
}

/// Fills `into` with what has arrived; the count, or -1 at the end.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_streamRead(mut env: JNIEnv, _: JClass, id: jlong, into: jni::objects::JByteArray) -> jint {
	guard(&mut env, -1, |env| {
		let stream = streams(|m| m.get(&id).cloned()).ok_or("The download was closed.")?;
		let len = env.get_array_length(&into).map_err(|e| e.to_string())? as usize;
		let mut buf = vec![0u8; len];
		let n = stream.lock().unwrap_or_else(|e| e.into_inner()).read(&mut buf).map_err(|e| format!("download stopped: {e}"))?;
		if n == 0 {
			return Ok(-1);
		}
		// SAFETY: u8 and i8 have the same layout.
		let signed = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<i8>(), n) };
		env.set_byte_array_region(&into, 0, signed).map_err(|e| e.to_string())?;
		Ok(n as jint)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_streamClose(mut env: JNIEnv, _: JClass, id: jlong) {
	guard(&mut env, (), |_| {
		streams(|m| m.remove(&id));
		Ok(())
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_setFavorite(mut env: JNIEnv, _: JClass, post: JString, on: jboolean) {
	guard(&mut env, (), |env| {
		let p = text(env, &post)?;
		open()?.set_favorite(&p, on != 0)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_setVaulted(mut env: JNIEnv, _: JClass, post: JString, on: jboolean) {
	guard(&mut env, (), |env| {
		let p = text(env, &post)?;
		open()?.set_vaulted(&p, on != 0)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_vaultKeys(mut env: JNIEnv, _: JClass) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let out = open()?.vault_keys()?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_favoriteKeys(mut env: JNIEnv, _: JClass) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let out = open()?.favorite_keys()?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_history(mut env: JNIEnv, _: JClass, limit: jint) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let out = open()?.history(limit.clamp(1, 500) as usize)?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_clearHistory(mut env: JNIEnv, _: JClass) {
	guard(&mut env, (), |_| open()?.clear_history())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_savedSearches(mut env: JNIEnv, _: JClass) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let out = open()?.saved_searches()?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_saveSearch(mut env: JNIEnv, _: JClass, name: JString, query: JString, sites: JString, ratings: JString) {
	guard(&mut env, (), |env| {
		let (n, q, s, r) = (text(env, &name)?, text(env, &query)?, text(env, &sites)?, text(env, &ratings)?);
		open()?.save_search(&n, &q, &session::strings(&s)?, &session::ratings(&r)?)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_deleteSearch(mut env: JNIEnv, _: JClass, id: jlong) {
	guard(&mut env, (), |_| open()?.delete_search(id))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_setCookie(mut env: JNIEnv, _: JClass, host: JString, header: JString, ua: JString) {
	guard(&mut env, (), |env| {
		let (h, c, u) = (text(env, &host)?, Zeroizing::new(text(env, &header)?), text(env, &ua)?);
		open()?.set_cookie(&h, &c, &u)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_cookies(mut env: JNIEnv, _: JClass) -> jstring {
	guard(&mut env, std::ptr::null_mut(), |env| {
		let out = open()?.cookies()?;
		jstr(env, out)
	})
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bettersearch_Native_deleteCookie(mut env: JNIEnv, _: JClass, host: JString) {
	guard(&mut env, (), |env| {
		let h = text(env, &host)?;
		open()?.delete_cookie(&h)
	})
}
