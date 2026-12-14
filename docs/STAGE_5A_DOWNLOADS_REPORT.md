# Harmonia Stage 5A — Permanent Offline Downloads & Download Quality Report

**Date:** 2026-12-08  
**Workspace:** `F:\Harmonia`  
**Backup:** `F:\Harmonia\backuped_01.12\stage5a_downloads_20261208_123720` (`20` backed-up files + `SHA256_MANIFEST.txt`, `SHA256_MISMATCH=0`)

---

## 1. Architecture Decisions

- **Permanent Downloads vs. Cache Separation:** Permanent downloads in Android Full are stored in `<app_data_dir>/downloads/` (`files/`, `tmp/*.part`, `index.json`), completely isolated from `app_cache_dir` (`LocalCache` 64 MiB LRU artwork/snapshot cache), SAF local folders, and server `music/` files.
- **Edition Isolation:** All download UI (`!root.is-lite`) and Rust download services (`#[cfg(not(feature = "lite"))]`) are excluded from Harmonia Android Lite (`dev.harmonia.android.lite`).
- **Server-Verified Quality Profiles:** Android Full queries `GET /api/v1/downloads/capabilities` to display only profiles verified by the server (`original` plus verified `mp3_320`, `mp3_256`, `mp3_192`, `mp3_128` when `ffmpeg` with `libmp3lame` is available). Requests for unavailable MP3 profiles return `501 Not Implemented` with an explicit JSON error rather than silently falling back to `original`.

---

## 2. Download API Changes (`F:\Harmonia\server`)

- **`GET /api/v1/downloads/capabilities`** (`server/src/api/mod.rs`):
  - Protected by `auth_check` (operator and paired `AuthIdentity::Device` allowed; `401 Unauthorized` otherwise).
  - Returns `{ "ffmpeg_available": bool, "profiles": [...] }`.
  - Dynamically probes `ffmpeg -hide_banner -encoders` for `libmp3lame`. Always includes `original`; includes `mp3_320`, `mp3_256`, `mp3_192`, `mp3_128` only when `libmp3lame` is verified available. Supports `DownloadProbeOverride` Axum extension for isolated testing.
- **`GET /api/v1/tracks/{id}/download?quality=...`** (`server/src/api/mod.rs`):
  - Protected by `auth_check` (`401 Unauthorized` without valid Bearer token).
  - Defaults to `original` when `quality` is omitted; returns `400 Bad Request` on invalid quality ID, `404 Not Found` on missing track/file, and `501 Not Implemented` JSON error if an `mp3_*` profile is requested when FFmpeg/`libmp3lame` is unavailable.
  - Streams both `original` and transcoded `.mp3` files via `streaming::stream_file_with_options` with `Content-Disposition: attachment`, `Accept-Ranges: bytes`, `ETag`, `200`/`206 Partial Content`, `Content-Range`, and `416` handling without loading entire files into RAM.

---

## 3. Authentication Behavior

- Existing `auth_check` middleware (`Authorization: Bearer <token>`) is enforced on both `/api/v1/downloads/capabilities` and `/api/v1/tracks/{id}/download`.
- Unauthorized or unauthenticated requests receive `401 Unauthorized`.
- Paired `AuthIdentity::Device` tokens are permitted to query capabilities and download tracks without weakening device authorization or exposing filesystem paths.

---

## 4. Supported Quality Profiles & FFmpeg/Transcoding Findings

- **Host FFmpeg Verification:** `D:\AI\tools\ffmpeg-master-latest-win64-gpl\bin\ffmpeg.exe` (`N-128889-g88c46fce27-20261113`) is installed on `PATH` with `--enable-libmp3lame`.
- **Verified Profiles:**
  - `original` — source file without transcoding
  - `mp3_320` — MP3 320 kbps (`libmp3lame`)
  - `mp3_256` — MP3 256 kbps (`libmp3lame`)
  - `mp3_192` — MP3 192 kbps (`libmp3lame`)
  - `mp3_128` — MP3 128 kbps (`libmp3lame`)
- **Transcode Pipeline (`server/src/audio/transcode.rs`):**
  - Bounded transcode concurrency (`tokio::sync::Semaphore(2)`).
  - Per-key in-flight coalescing (`<track_id>_<quality>_<mtime>_<size>.mp3`).
  - `tokio::process::Command` with `kill_on_drop(true)` and `PartCleanupGuard` to terminate FFmpeg and clean up incomplete `.part` files on cancellation.
  - Atomic `.part` -> `.mp3` rename in `<cache_dir>/downloads/` with bounded cache pruning (`512 MiB` / `200` files). Source `music/` files are never modified.

---

## 5. Android Download Storage, Resume & Recovery (`F:\Harmonia\android\src\downloads.rs`)

- **Directory Layout (`<app_data_dir>/downloads/`):**
  - `files/` — committed permanent audio files (safe, collision-free track-ID-based filenames).
  - `tmp/` — in-progress `.part` files.
  - `index.json` — atomic `.tmp` + `sync_all()` + `rename` metadata index (`track_id`, `quality_id`, `format`, `bitrate_kbps`, `file_name`, `file_size`, `expected_size`, `etag`, `downloaded_bytes`, `state`, `error_message`).
- **Concurrency & Deduplication:** `Semaphore(2)` limits concurrent downloads; duplicate requests for the same `track_id` are deduplicated to prevent concurrent writes.
- **Range Resume & Atomic Commit:**
  - Existing `.part` files send `Range: bytes=<offset>-`.
  - `206 Partial Content`: verifies `Content-Range` start offset and `ETag` match before appending.
  - `200 OK` or `ETag` mismatch: truncates `.part` and restarts cleanly from byte `0`.
  - `416 Range Not Satisfiable`: verifies or resets `.part`.
  - On completion: `flush()` + `sync_all()`, verifies expected size, atomically renames `.part` -> `files/`, and updates `index.json`.
- **Startup Recovery:** On startup, any persisted `queued` or `downloading` records in `index.json` transition to `failed` (incomplete `.part` files are never marked `downloaded`), and completed entries are verified against disk.

---

## 6. Offline Playback Source Selection (`playback.rs`, `lib.rs`, Kotlin)

- `playback.rs::resolve_platform_play_target` checks `downloads.rs` for a completed local file first and resolves to `file://<path>` (empty auth token) before falling back to the server stream URL.
- `lib.rs::AppController::dispatch_play` uses `playback::is_local_file_target` to allow `file://` local targets offline without network/token validation.
- `HarmoniaPlaybackController.kt::startStream` and `HarmoniaAudioService.kt::prepareStream` accept `file://` URIs and call `MediaPlayer.setDataSource(filePath)` without HTTP headers, preserving `AudioFocusRequest`, `MediaSession`, notification/lock-screen controls, queue, shuffle/repeat, and seeking.

---

## 7. UI Changes (`F:\Harmonia\android\ui\`, `android\src\i18n.rs`)

- `types.slint`: Added `download_state`, `download_progress`, and `download_quality` to `TrackItem`, plus `DownloadQualityOption`.
- `components/icons.slint`: Added `IconDownload` and `IconCheck`.
- `components/media_cards.slint`: Added `!is-lite` compact download status icon and thin bottom progress bar on `MobileTrackRow`.
- `components/glass_overlay.slint`: Added `!is-lite` Download / Retry / Cancel / Remove Download rows, error message display, and server-verified per-track quality selector (`Default` + verified profiles) in `TrackActionSheet`.
- `views/settings_view.slint`: Added `!is-lite` Offline Downloads card with **Download Quality / Качество загрузки** (`AppPreferences.download_quality`), downloaded tracks/size summary, and Remove All Downloads action.
- `views/home_view.slint`, `views/search_view.slint`, `views/library_view.slint`, `mobile_app.slint`: Propagated `is-lite` and wired download callbacks.

---

## 8. Android Lite Isolation Verification

- All download module compilation, handlers, and callbacks in `android/src/lib.rs` are gated with `#[cfg(not(feature = "lite"))]`.
- All download UI elements in `media_cards.slint`, `glass_overlay.slint`, and `settings_view.slint` are gated with `!root.is-lite`.
- `cargo test --manifest-path F:\Harmonia\android\Cargo.toml --locked --offline --features lite --lib --test lite_integration_tests --test android_ui_listview_tests` passed (`22 passed, 0 failed`), and `:app:testLiteDebugUnitTest` passed (`20 passed, 0 failed`).
- Android Lite application ID (`dev.harmonia.android.lite`) and existing APK (`Harmonia Android Lite\Android\harmonia-android-lite-debug.apk`) remain untouched.

---

## 9. Files Changed

- **Server (`F:\Harmonia\server\`):**
  - `src/audio/transcode.rs` (new)
  - `src/audio/mod.rs`
  - `src/audio/streaming.rs`
  - `src/api/mod.rs`
  - `tests/stage5a_download_tests.rs` (new)
- **Android Rust & Slint (`F:\Harmonia\android\`):**
  - `src/downloads.rs` (new)
  - `src/playback.rs`
  - `src/i18n.rs`
  - `src/lib.rs`
  - `tests/stage5a_download_tests.rs` (new)
  - `ui/types.slint`, `ui/strings.slint`, `ui/mobile_app.slint`, `ui/components/icons.slint`, `ui/components/media_cards.slint`, `ui/components/glass_overlay.slint`, `ui/views/settings_view.slint`, `ui/views/library_view.slint`, `ui/views/home_view.slint`, `ui/views/search_view.slint`
- **Android Kotlin (`F:\Harmonia\android\app\src\`):**
  - `main/java/dev/harmonia/android/HarmoniaPlaybackController.kt`
  - `main/java/dev/harmonia/android/HarmoniaAudioService.kt`
  - `test/java/dev/harmonia/android/HarmoniaPlaybackControllerTest.kt`

---

## 10. Tests & Results

- **Server (`cargo test --manifest-path F:\Harmonia\server\Cargo.toml ... --locked --offline`):**
  - `stage5a_download_tests`: **4 passed, 0 failed** (`auth_and_device_token_enforcement`, `capabilities_reflect_probe_override_and_real_ffmpeg`, `original_download_range_resume_and_error_cases`, `mp3_transcode_cache_range_resume_and_coalescing`)
  - `integration_tests`: **29 passed, 0 failed**
- **Android Rust (`cargo test --manifest-path F:\Harmonia\android\Cargo.toml ... --locked --offline`):**
  - Full: **35 passed, 0 failed** (`11` unit, `17` `android_core_tests`, `2` `android_ui_listview_tests`, `5` `stage5a_download_tests`)
  - Lite (`--features lite --lib --test lite_integration_tests --test android_ui_listview_tests`): **22 passed, 0 failed** (`15` unit, `2` `android_ui_listview_tests`, `5` `lite_integration_tests`)
- **Android Kotlin (`:app:testFullDebugUnitTest :app:testLiteDebugUnitTest -Pharmonia.skipCargoNdk=true --offline --rerun-tasks`):**
  - `testFullDebugUnitTest`: **20 passed, 0 failed, 0 skipped** (`13` `HarmoniaPlaybackControllerTest`, `2` `HarmoniaWindowInsetsHelperTest`, `5` `SafMusicScannerTest`)
  - `testLiteDebugUnitTest`: **20 passed, 0 failed, 0 skipped**

---

## 11. Build Outputs & Protected Baseline SHA-256 Verification

- **Stage 5A Android Full APK (`:app:assembleFullDebug --offline`):**
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5A\app-full-debug.apk` (`76,033,568` bytes, SHA-256 `944E6ECCF1E383F0746D0C734A8E248809FC48B678D63DD441458DB5F8F7839A`; contains `lib/arm64-v8a/libharmonia_android.so` `73,476,808` bytes)
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5A\output-metadata.json` (`413` bytes, SHA-256 `AC053A7BE77E6F84ECEFA773574D5DD1F71C39CE62F6EA31206A4AA4371788A3`)
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5A\SHA256_MANIFEST.txt`
- **Stage 5A Server Binary:**
  - `F:\Harmonia\builded_by_gemi_08.12\Server\Stage5A\harmonia.exe` (`20,464,711` bytes, SHA-256 `975B0DB9D599EC1B4E441F6A45D575655AA018452B9A254D871D7692C97EA56C`)
- **Protected Baselines (`BASELINE_MISMATCH=0`):**
  - `Harmonia Android Full\Android\harmonia-android-debug.apk`: `E175252D939EA34933914F6E30AAA95DDBF41E663196628E5055ED334C566F37`
  - `Harmonia Android Lite\Android\harmonia-android-lite-debug.apk`: `D203E2825F247709E62D881B25923B6676D3601A993528134F28C266ECE6C440`
  - `Harmonia Desktop Server\Desktop\harmonia-desktop.exe`: `3410A6F6BF9A5626012459E4A2F402623265B3F97DECDB3074CBE393B0BEF67D`
  - `target-staged\debug\harmonia.exe`: `E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C`
  - `data\harmonia.db`: `90209BD99747492878225321B8B7297002538AB05641E5849A35279D39072330`
  - `server\config.toml`: `5F5B6BB5A31527546946BFD6ECECB96B4178F9BDCFC22DA25F72CD07385EC037`

---

## 12. Known Limitations & Remaining Work (Stages 5B–5D)

- **Physical Device Installation:** In accordance with project safety constraints, the Stage 5A APK and server binary were not deployed or installed onto a physical Android device or production server.
- **Stage 5B (Deferred):** Temporary streaming cache.
- **Stage 5C (Deferred):** Streaming quality selector and Wi-Fi/mobile streaming profiles.
- **Stage 5D (Deferred):** Full Storage Management screen.
