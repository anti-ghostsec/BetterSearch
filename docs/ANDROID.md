# BetterSearch on Android

The Android app is the same engine as the desktop one: `bettersearch-core`,
unchanged, behind a small JNI bridge (`android/native`), with a Jetpack Compose
window on top (`android/app`).

## What it has

- Searching every built-in site, alone or mixed, with the same search language,
  planner and "How this search runs" notes as the desktop
- Autocomplete from the first ticked site
- A grid that loads more as you scroll, and a post view you swipe through:
  pictures (double-tap to zoom), GIFs and WebM/MP4 videos, tags by category
  (tap to search with one, hold to leave it out), Find similar and, on
  e621/e926, Other versions
- Favorites (hold a thumbnail, or ♥ on the post), saved searches and recent
  searches under **Saved**
- **Save in vault** (the save arrow on a post): the picture or video is
  downloaded and sealed on the phone, and the **Vault** chip shows what's kept
  with no network at all, for when a site is down
- Download to `Download/BetterSearch`, and Share through Android's share sheet
- Logins for e621, e6ai, Danbooru and Gelbooru, and **Sign in** for sites behind
  a browser check

Not yet: the tags panel, links and groups editing, tag translations, custom
boorus, the Guide and the local API. Searches still use groups, links,
relations and translations that are already in the vault.

## Privacy

- The vault is the desktop's format (`BSV1`: Argon2id 192 MiB, 3 passes, and
  XChaCha20-Poly1305), written to the app's no-backup folder and left out of
  Android backups and device transfers. A `vault.bin` copied from the desktop
  opens with its PIN; settings the phone doesn't use are kept as they are.
- Files saved in the vault are each sealed under their own random key in a
  `media` folder beside `vault.bin`, with the keys inside the vault; see
  [DETAILS.md](DETAILS.md#the-vault-posts-kept-with-their-files). Copy both to
  move a vault.
- Thumbnails, pictures and videos stay in memory. Videos play from memory as they download,
  through `MediaDataSource`; Share hands the other app a file served from
  memory, so nothing is written for it.
- Screenshots are blocked while the app is open (release builds), and it saves
  and locks itself after 5 minutes in the background.
- Sign in uses Android's WebView. WebView keeps its own cookie and cache files
  while it's open; they're wiped when you press Done or leave, so the only copy
  kept is the one in the vault.
- The only permission is the internet. Downloads go through MediaStore, which
  needs none.

## Building

Needs the Android SDK with NDK 29.0.14206865, a JDK 17 or newer, and Rust with
the two Android targets:

```bash
rustup target add aarch64-linux-android x86_64-linux-android
cd android
echo "sdk.dir=$HOME/Android/Sdk" > local.properties
./gradlew assembleDebug
```

Gradle runs cargo for both ABIs (arm64 for phones, x86_64 for emulators); pass
`-PcargoJobs=N` to change how many jobs cargo gets (4 by default). The bridge's
tests run on the desktop:

```bash
cargo test --manifest-path android/native/Cargo.toml
```

Release signing reads `BETTERSEARCH_STORE_FILE`, `BETTERSEARCH_STORE_PASSWORD`,
`BETTERSEARCH_KEY_ALIAS` and `BETTERSEARCH_KEY_PASSWORD` from your user-level
`~/.gradle/gradle.properties`, never from the repository.

## Releases

Each tagged release has the APK attached, next to the desktop binary, as
`bettersearch-<tag>-android.apk`. The version is the desktop crate's, so one tag
covers both. GitHub builds it unsigned in a job with no secrets, then signs it
in a second job where none of the project's code runs, and refuses to publish
unless the signature is this certificate (SHA-256):

```
73910d1a785229db0abeafd911f7a56434fc22038aa155ff5a00d0610ee03d2e
```

`apksigner verify --print-certs` on a download shows the same digest.

TLS is rustls, as on the desktop, checking certificates against Android's own
trust store through `rustls-platform-verifier`. Its small Java part comes from
the maven repository its authors publish on GitHub, at the version
`android/native/Cargo.lock` names.

## Layout

```
android/native   bettersearch-jni: the bridge (its own cargo workspace)
  session.rs       the open vault, settings, sites, searches, favorites
  vault.rs         a copy of crates/app/src/vault.rs; keep the two in step
  lib.rs           the JNI calls, JSON in and out
android/app      the Compose app
  Native.kt        the bridge's calls
  AppState.kt      what the screens show, and the calls behind them
  Images.kt        thumbnails and pictures, in memory only
  ui/              lock, search, post, settings and sign-in screens
```
