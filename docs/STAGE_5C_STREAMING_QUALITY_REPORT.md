# Harmonia Stage 5C — Adaptive Streaming Quality & Network-Based Profiles Report

**Date:** 2026-12-09  
**Workspace:** `F:\Harmonia`  
**Backup:** `F:\Harmonia\backuped_01.12\stage5c_stream_quality_20261209_194246` (`18` backed-up files + `10` protected baselines in `SHA256_MANIFEST.txt`, `SHA256_MISMATCH=0`)

---

## 1. Initial Architecture Findings

- **Server (`server/src/api/mod.rs`, `server/src/audio/transcode.rs`):** Stage 5A already implemented FFmpeg `libmp3lame` transcoding (`Semaphore(2)` bounded concurrency, per-key coalescing, `kill_on_drop(true)` + cleanup guard, atomic `.part` -> `.mp3` cache in `<cache_dir>/downloads/`), while `stream_track` (`GET /api/v1/stream/{track_id}`) served only the unmodified source file without a `quality` parameter.
- **Android (`android/src/stream_cache.rs`, `playback.rs`, `HarmoniaAudioService.kt`):** Stage 5B already implemented `256 KiB` block caching (`<app_cache_dir>/stream_cache/`) and `HarmoniaMediaDataSource` (`MediaDataSource`), with `ACCESS_NETWORK_STATE` already declared in `AndroidManifest.xml` (and stripped in `lite`).

---

## 2. Supported Actual Quality Profiles & FFmpeg Capabilities

- **FFmpeg Installation:** `D:\AI\tools\ffmpeg-master-latest-win64-gpl\bin\ffmpeg.exe` (`N-128889-g88c46fce27-20261113`, `--enable-libmp3lame`).
- **Capability Discovery:** `GET /api/v1/stream/capabilities` (and `/api/v1/downloads/capabilities`) dynamically probes `ffmpeg -hide_banner -encoders` for `libmp3lame`.
  - When available: `original`, `mp3_320` (320 kbps), `mp3_256` (256 kbps), `mp3_192` (192 kbps), `mp3_128` (128 kbps).
  - When unavailable: `original` only (`ffmpeg_available: false`); requesting `mp3_*` returns `501 Not Implemented` without silently substituting `original`.

---

## 3. Server API Changes & Transcoding Strategy (`F:\Harmonia\server\src\api\mod.rs`)

- **Added `GET /api/v1/stream/capabilities`** behind `auth_check` (`AuthIdentity::Device` allowed).
- **Extended `GET /api/v1/stream/{track_id}?quality=...`** behind `auth_check`:
  - Defaults to `original` when `quality` is omitted (100% backwards-compatible with Desktop Server and Desktop Client).
  - Returns `400 Bad Request` on invalid quality ID, `404 Not Found` on missing track/file, and `501 Not Implemented` if `mp3_*` is requested when FFmpeg/`libmp3lame` is unavailable.
  - **Already-MP3 Skip Optimization:** If the source file is already MP3 and its bitrate is `<=` the requested MP3 target bitrate, `stream_track` serves the source file directly without transcoding (`X-Harmonia-Stream-Quality: original`, `X-Harmonia-Stream-Format: mp3`).
  - **Seekable Transcoded Variants:** Reuses `transcode::ensure_mp3_transcode` (bounded `Semaphore(2)`, per-key coalescing, `kill_on_drop(true)` + `.part` cleanup, bounded `<cache_dir>/downloads/` cache) and serves the completed file via `streaming::stream_file_with_options` with `200`/`206` Range, `ETag`, `X-Harmonia-Stream-Quality`, and `X-Harmonia-Stream-Format`. Original `music/` files are never modified.

---

## 4. Network Classification, Wi-Fi/Mobile Profiles & VPN/Tailscale Behavior

- **`HarmoniaNetworkMonitor.kt` & `HarmoniaNetworkClassifier`:**
  - Uses `ConnectivityManager.registerDefaultNetworkCallback` + `NetworkCapabilities` (zero polling) in Android Full; never started in Android Lite (`HarmoniaBridge.isLiteBuild()`).
  - Unregistered cleanly in `HarmoniaActivity.onDestroy()`.
  - Classifies `wifi`, `ethernet`, `cellular`, `other`, and `offline`.
  - **VPN / Tailscale Handling:** If `TRANSPORT_VPN` is present without direct `WIFI`/`ETHERNET`/`CELLULAR` flags on the active network, inspects non-VPN `NET_CAPABILITY_INTERNET` networks on `ConnectivityManager.allNetworks` so a Tailscale/VPN overlay over Wi-Fi is classified as `wifi` rather than `cellular`; if underlying transport cannot be determined, falls back safely to `other`.
- **Independent Quality Settings (`android/src/i18n.rs`, `playback.rs`, `lib.rs`):**
  - `AppPreferences`: `stream_auto_network` (master toggle), `stream_quality_global`, `stream_quality_wifi`, `stream_quality_mobile` — completely independent from `download_quality` and Stage 5A permanent downloads.
  - `playback::network_effective_quality`: returns `stream_quality_global` when automatic mode is disabled; when enabled, maps `wifi`/`ethernet` -> `stream_quality_wifi`, `cellular` -> `stream_quality_mobile`, and `other`/`offline` -> `stream_quality_global`.

---

## 5. Stage 5B Cache Variant Integration (`android/src/stream_cache.rs`)

- Added `stream_cache_key(track_id, quality_id)`: returns `track_id` for `original` (preserving Stage 5B cache entries) and `"{track_id}@{quality_id}"` for `mp3_*` variants.
- Added `quality_id` and `format` metadata fields (`#[serde(default)]`) to `StreamCacheEntry`, populated from `X-Harmonia-Stream-Quality` and `X-Harmonia-Stream-Format` headers.
- Original and MP3 bitrates use completely separate cache entries and never share incompatible byte ranges; switching quality preserves valid cache entries for other qualities.

---

## 6. Mid-Playback Switching & Failure/Fallback Behavior

- **`HarmoniaPlaybackController.kt` & `HarmoniaAudioService.kt` (`ACTION_SWITCH_QUALITY` / `prepareStreamSwitch`):**
  - Selecting a new quality while playing a permanent Stage 5A `file://` download keeps the local file playing unchanged and displays `stream_local_download_note`.
  - For remote streams, `prepareStreamSwitch` opens and prepares the candidate `MediaPlayer` + `HarmoniaMediaDataSource` **while keeping the old `MediaPlayer` playing**.
  - On `onPrepared(gen)`, `HarmoniaAudioService` swaps to the new player, closes the old player/datasource, seeks to the preserved position (`pendingSeekMs`), and continues playback.
  - On `prepareStreamSwitch` failure or async `onError(gen)` during a pending switch, `restoreAfterFailedQualitySwitch()` restores the previous `activeGen`, keeps the existing stream playing undisturbed, and emits `"quality_switch_failed"` (`stream_quality_error` in UI).
- **Note on Seamlessness:** `MediaPlayer` swap at `onPrepared` + `seekTo(pos)` may produce a brief transition pause depending on container seek granularity; existing playback is never aborted before the new source is ready.

---

## 7. Performance Measurements

- **Stage 5C Variant Switch & Cache Benchmark (`stage5c_stream_quality_tests::stream_cache_separates_quality_variants_and_preserves_entries_on_switch`):**
  - Switch from `original` to `mp3_192` (cold first block): `9,134 µs` (`9.13 ms`)
  - Total HTTP requests before returning to `original`: `3` (`0` additional HTTP requests when switching back to cached `original`; `cache_bytes = 692,224` B).

---

## 8. Files Changed

- **Server (`F:\Harmonia\server\`):**
  - `src/api/mod.rs` (`/api/v1/stream/capabilities`, `stream_track` quality + already-MP3 skip + headers)
  - `tests/stage5c_stream_quality_tests.rs` (new)
- **Android Rust & Slint (`F:\Harmonia\android\`):**
  - `src/i18n.rs`, `src/stream_cache.rs`, `src/playback.rs`, `src/bridge.rs`, `src/lib.rs`
  - `tests/stage5c_stream_quality_tests.rs` (new)
  - `ui/strings.slint`, `ui/views/settings_view.slint`, `ui/views/player_sheet.slint`, `ui/mobile_app.slint`
- **Android Kotlin (`F:\Harmonia\android\app\src\`):**
  - `main/java/dev/harmonia/android/HarmoniaNetworkMonitor.kt` (new)
  - `main/java/dev/harmonia/android/HarmoniaActivity.kt`
  - `main/java/dev/harmonia/android/HarmoniaBridge.kt`
  - `main/java/dev/harmonia/android/HarmoniaPlaybackController.kt`
  - `main/java/dev/harmonia/android/HarmoniaAudioService.kt`
  - `test/java/dev/harmonia/android/HarmoniaPlaybackControllerTest.kt`

---

## 9. Tests & Results

- **Server Rust Tests (`--locked --offline`):**
  - `integration_tests`: **30 passed, 0 failed**
  - `stage5c_stream_quality_tests`: **2 passed, 0 failed** (`stream_capabilities_and_auth_enforced`, `stream_quality_transcodes_with_range_and_skips_redundant_mp3`)
- **Desktop Rust Tests (`+stable-x86_64-pc-windows-msvc --locked --offline`):**
  - `streaming::tests`: **9 passed, 0 failed**
- **Android Rust Tests (`--locked --offline`):**
  - Full: **46 passed, 0 failed** (`lib` 11, `android_core_tests` 17, `android_ui_listview_tests` 2, `stage5a_download_tests` 5, `stage5b_stream_cache_tests` 9, `stage5c_stream_quality_tests` 2)
  - Lite (`--features lite --lib --test lite_integration_tests --test android_ui_listview_tests`): **22 passed, 0 failed** (`lib` 15, `android_ui_listview_tests` 2, `lite_integration_tests` 5)
- **Android Kotlin Unit Tests (`:app:testFullDebugUnitTest :app:testLiteDebugUnitTest "-Pharmonia.skipCargoNdk=true" --offline --rerun-tasks`):**
  - `testFullDebugUnitTest`: **24 passed, 0 failed, 0 skipped** (`HarmoniaPlaybackControllerTest` 17, `HarmoniaWindowInsetsHelperTest` 2, `SafMusicScannerTest` 5)
  - `testLiteDebugUnitTest`: **24 passed, 0 failed, 0 skipped**

---

## 10. Build Outputs & Protected Baseline Verification

- **Stage 5C Android Full APK (`:app:assembleFullDebug --offline`):**
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5C\app-full-debug.apk` (`150,868,568` bytes, SHA-256 `102ABC71B31FD79F0729723BEA5AB55F20F24150016DB35D9B9EA3F84698CCF4`; contains `lib/arm64-v8a/libharmonia_android.so` `74,832,232` bytes)
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5C\output-metadata.json` (`413` bytes, SHA-256 `AC053A7BE77E6F84ECEFA773574D5DD1F71C39CE62F6EA31206A4AA4371788A3`)
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5C\SHA256_MANIFEST.txt`
- **Stage 5C Server Binary (`cargo build --release --locked --offline`):**
  - `F:\Harmonia\builded_by_gemi_08.12\Server\Stage5C\harmonia.exe` (`20,484,598` bytes, SHA-256 `0EB6131BD2E493497BB0D1937293C4D8D18EC837BE99820D24E17081C76DBF73`)
- **Protected Baselines (`BASELINE_MISMATCH=0`):**
  - All 10 protected baselines (`target-staged\debug\harmonia.exe`, `data\harmonia.db`, `server\config.toml`, `Harmonia Desktop Server\Desktop\harmonia-desktop.exe`, `Harmonia Android Lite\Android\harmonia-android-lite-debug.apk`, `Harmonia Android Full\Android\harmonia-android-debug.apk`, `Stage5A`/`Stage5B` APKs and server binaries) verified unchanged.

---

## 11. Known Limitations & Remaining Work (Stage 5D)

- **Physical Device Installation:** In accordance with project safety constraints, the Stage 5C APK and server binary were not deployed or installed onto a physical Android device or production server.
- **Stage 5D (Deferred):** Full Storage Management UI screen.
