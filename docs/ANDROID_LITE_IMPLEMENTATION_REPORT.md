# Harmonia — Android Lite Implementation Report (Part 3)

**Date:** 2026-12-08  
**Workspace:** `F:\Harmonia`  
**Output Directory:** `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android`  
**Backup Directory:** `F:\Harmonia\backuped_01.12\android_lite_20261208_103115`  

---

## 1. Architecture & Application ID

- **Coexistence / Edition Isolation:** Added `flavorDimensions += "edition"` in `F:\Harmonia\android\app\build.gradle.kts` with:
  - `full`: `applicationId = "dev.harmonia.android"`, `BuildConfig.IS_LITE = false`, `src/full/jniLibs`, Cargo features `android-app`
  - `lite`: `applicationId = "dev.harmonia.android.lite"`, `app_name = "Harmonia Lite"`, `BuildConfig.IS_LITE = true`, `src/lite/jniLibs`, Cargo features `android-app,lite`
  - Both flavors retain `namespace = "dev.harmonia.android"` so Kotlin packages and JNI bindings (`Java_dev_harmonia_android_HarmoniaBridge_*`) are shared without code duplication.
- **Rust Feature Isolation (`android/Cargo.toml`):** Added `[features] lite = []`. Under `#[cfg(feature = "lite")]`, `android_main` sets `enable_sync: false` and skips Keystore credential loading, pairing poll loops, LAN server discovery, and `WsSyncHandle`.

---

## 2. Server-Only Functionality Removed

- **Manifest (`app/src/lite/AndroidManifest.xml`):** Removes `INTERNET`, `ACCESS_NETWORK_STATE`, `CAMERA`, `QrScannerActivity`, `PortraitCaptureActivity`, and the `harmonia://pair` deep-link intent filter via `tools:node="remove"`, while retaining `WAKE_LOCK`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, and `POST_NOTIFICATIONS`.
- **UI (`android/ui/` via `is-lite: bool`):**
  - `bottom_nav.slint` & `mobile_app.slint`: hide `Devices` tab (`tab 3`), `DevicesView`, `PairingSheet`, and top-bar `connection-badge`.
  - `home_view.slint`: removes `offline-cached` banner and `home_connect_cta`, showing a **Select Music Folder** CTA when the local library is empty.
  - `settings_view.slint`: removes the Server Connection card (`server-url`, `test-connection`, `discover-servers`, `open-pairing`, `disconnect`) and adds the **Music Folder** card (`lite-folder-label`, `lite-scan-status`, Select Folder, Rescan).
  - `library_view.slint` & `search_view.slint`: enable playlist CRUD and local search when `root.is-lite || root.connected`.

---

## 3. SAF Implementation, Persisted URI Permissions & Local Scanning

- **Folder Picker (`SafMusicScanner.kt`, `HarmoniaActivity.kt`, `HarmoniaBridge.kt`):**
  - Launches `Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)` with `FLAG_GRANT_READ_URI_PERMISSION | FLAG_GRANT_PERSISTABLE_URI_PERMISSION`.
  - Calls `contentResolver.takePersistableUriPermission(treeUri, FLAG_GRANT_READ_URI_PERMISSION)` and persists `treeUri` + folder display name in isolated `SharedPreferences` (`harmonia_lite_prefs`).
  - On app restart, `restoreSafFolder()` restores the persisted tree URI and handles revoked permissions (`SecurityException`) or removed folders gracefully via `nativeOnSafScanError` without crashing or altering user files.
- **Recursive Scanning:**
  - `SafMusicScanner.kt` traverses child documents recursively off the main thread using `DocumentsContract.buildChildDocumentsUriUsingTree` + `ContentResolver.query` (no broad storage permission requested, no filesystem path assumptions, and zero modification/deletion of user files).

---

## 4. Metadata, Artwork, Local Persistence & Playback

- **Metadata & Artwork:**
  - `SafMusicScanner.kt` extracts `title`, `artist`, `album`, `albumArtist`, `genre`, `year`, `trackNumber`, `discNumber`, `durationMs`, `size`, `mimeType`, and embedded artwork via `MediaMetadataRetriever` (plus external folder covers `cover`/`folder`/`front`), writing cover thumbnails into `context.cacheDir/lite_art/`.
  - `android/src/lite_library.rs` deserializes SAF track metadata, assigns deterministic UUIDs (`deterministic_uuid`), splits multi-artist credits (`split_artists`), builds `LiteCatalog`, and stores `<=320px` RGBA thumbnails in `LocalCache` off the UI thread.
- **Local Persistence (`<app_data_dir>/lite/`):**
  - `catalog.json`, `folder.json`, `playlists.json` (full create/rename/delete/add/remove/reorder/play/queue persistence across restarts), and `recently_played.json`.
  - Storage separation preserved: SAF user music files are read-only; cache clearing only touches `app_cache_dir`.
- **`AudioService`, `MediaSession` & `content://` Playback:**
  - `HarmoniaPlaybackController.kt` accepts `content://` alongside `http://` in `startStream()`.
  - `HarmoniaAudioService.kt` streams `content://` URIs via `MediaPlayer.setDataSource(applicationContext, Uri.parse(url))` (no HTTP headers, no full-file RAM buffering), preserving `AudioFocusRequest`, `MediaSession`, lock-screen/notification controls, background playback, and `seekTo`.
  - `HarmoniaAudioService.kt::loadArtworkAsync` extracts embedded art for `content://` URIs via `MediaMetadataRetriever` or bounded `BitmapFactory` decoding for local cached paths.
  - `android/src/playback.rs` (`dispatch_platform_play`) passes `track.file_path` (`content://...`) directly when `cfg!(feature = "lite")`.

---

## 5. Performance Considerations

- Recursive SAF scanning and `MediaMetadataRetriever` extraction run on a background Kotlin executor.
- Rust deserialization, thumbnail resizing (`<=320px`), and `catalog.json`/`playlists.json` I/O run off the UI thread, preserving `ListView` virtualization and avoiding eager full-resolution artwork loading.

---

## 6. Files Changed & Created

- **Gradle / Manifest / Kotlin (`F:\Harmonia\android\app\`):**
  - `app/build.gradle.kts`
  - `app/src/lite/AndroidManifest.xml` *(new)*
  - `app/src/main/java/dev/harmonia/android/SafMusicScanner.kt` *(new)*
  - `app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt`
  - `app/src/main/java/dev/harmonia/android/HarmoniaAudioService.kt`
  - `app/src/main/java/dev/harmonia/android/HarmoniaPlaybackController.kt`
  - `app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt`
  - `app/src/test/java/dev/harmonia/android/SafMusicScannerTest.kt` *(new)*
- **Rust (`F:\Harmonia\android\`):**
  - `Cargo.toml`, `src/lite_library.rs` *(new)*, `src/bridge.rs`, `src/playback.rs`, `src/lib.rs`, `src/i18n.rs`, `tests/lite_integration_tests.rs` *(new)*
- **Slint UI (`F:\Harmonia\android\ui\`):**
  - `mobile_app.slint`, `strings.slint`, `components/bottom_nav.slint`, `views/home_view.slint`, `views/settings_view.slint`, `views/library_view.slint`, `views/search_view.slint`

---

## 7. Backup & SHA-256 Manifest

- **Backup Directory:** `F:\Harmonia\backuped_01.12\android_lite_20261208_103115` (`18` files + `SHA256_MANIFEST.txt`, `SHA256_MISMATCH=0`).
- **Untouched Production / Full Baseline Verification:**
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\harmonia-android-debug.apk`: `E175252D939EA34933914F6E30AAA95DDBF41E663196628E5055ED334C566F37` (`154,446,263` bytes, untouched)
  - `F:\Harmonia\android\app\build\outputs\apk\debug\app-debug.apk`: `94E148F510764C505E09AAA405F5295E9CE252F2F0F3D9F7B792FA32AD72521A` (untouched)
  - `F:\Harmonia\target-staged\debug\harmonia.exe`: `E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C` (untouched)
  - `F:\Harmonia\server\config.toml`: `5F5B6BB5A31527546946BFD6ECECB96B4178F9BDCFC22DA25F72CD07385EC037` (untouched)

---

## 8. Tests & Results

1. **Android Full Rust Suite (`cargo test --manifest-path F:\Harmonia\android\Cargo.toml --locked --offline`):**
   - **30 passed; 0 failed** (`11` unit + `17` `android_core_tests` + `2` `android_ui_listview_tests`).
2. **Android Lite Rust Suite (`cargo test --manifest-path F:\Harmonia\android\Cargo.toml --locked --offline --features lite --lib --test lite_integration_tests --test android_ui_listview_tests`):**
   - **22 passed; 0 failed** (`15` unit incl. `4` `lite_library::tests` + `2` `android_ui_listview_tests` + `5` `lite_integration_tests`).
3. **Kotlin JUnit Suites (`gradle.bat -p F:\Harmonia\android :app:testFullDebugUnitTest :app:testLiteDebugUnitTest --offline`):**
   - `testFullDebugUnitTest`: **19 passed; 0 failed** (`12` `HarmoniaPlaybackControllerTest`, `2` `HarmoniaWindowInsetsHelperTest`, `5` `SafMusicScannerTest`).
   - `testLiteDebugUnitTest`: **19 passed; 0 failed**.

---

## 9. APK Output, Limitations & Installation Instructions

- **Staged Output Directory:** `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android`
  - `harmonia-android-lite-debug.apk` (`156,484,683` bytes, SHA-256 `D203E2825F247709E62D881B25923B6676D3601A993528134F28C266ECE6C440`, `applicationId = dev.harmonia.android.lite`, containing `lib/arm64-v8a/libharmonia_android.so` `71,112,616` bytes and `lib/x86_64/libharmonia_android.so` `82,805,248` bytes)
  - `output-metadata.json`
  - `SHA256_MANIFEST.txt`
- **Known Limitations:** Physical Android device installation (`adb install`) and live on-device SAF picker UI interaction were not executed here because no deployment/device install was performed per safety rules; SAF scanning, `content://` URI playback, and UI/persistence paths are verified via unit and integration suites.
- **Installation:**
  ```powershell
  adb install F:\Harmonia\builded_by_gemi_08.12\Harmonia` Android` Lite\Android\harmonia-android-lite-debug.apk
  ```
  Installs alongside **Harmonia Android Full** (`dev.harmonia.android`) as **Harmonia Lite** (`dev.harmonia.android.lite`).
