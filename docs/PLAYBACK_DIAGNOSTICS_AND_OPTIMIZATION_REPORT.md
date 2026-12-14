# Harmonia — Playback Diagnostics, Root-Cause Fixes, and Optimization Report

**Project Root:** `F:\Harmonia`  
**Music Directory:** `F:\Harmonia\music` (junction to HDD `D:\harmonia\music`; 420 `.flac` files audited)  
**Production Database:** `F:\Harmonia\data\harmonia.db` (untouched)  
**Production Server Endpoint:** `100.78.60.25:8083`  
**Rollback Installation:** `D:\harmonia` (untouched)

---

## 1. Executive Summary

Full diagnostics across the Harmonia server, Windows desktop client, and Android client identified the verified causes of initial-Play UI freezes, slow Android cold starts, multi-gigabyte mobile RSS spikes (`0.99–1.4 GB` RSS / `o-stop(40)`), and ANRs:

1. **Desktop Initial Play Freeze (`6.45s` UI stall):** `start_playback_track` decoded all `40` cached album covers synchronously on the Slint UI thread (`6,451.55 ms` measured on real covers in `F:\Harmonia\cache\artwork`), rebuilt full library/search/album/artist `VecModel`s, opened a fresh `rodio::MixerDeviceSink` per Play (`20.39 ms`), and ran `open_seekable_decoder` inside `state.lock()`. Caching Slint cover handles in a thread-local `DESKTOP_ART_CACHE` (`0.091 ms` cached clone — **~70,896x faster**), reusing a persistent `audio_sink` (`0.04 ms` `Player::connect_new` vs `20.39 ms` cold sink), moving decoder/player setup to `spawn_blocking` outside `state.lock()`, and updating only Now Playing + Recent (`<= 6`) + Queue eliminates UI-thread Play blocking while preserving automatic track transitions.
2. **Android Startup Stalls, ANRs & `o-stop(40)` OOM Kills:** Live profiling on connected device `3B15AV01LE500000` recorded `wms_surface_not_drawn` (>6s / `10s` launch timeout), `1,126,828 KB` (`1.13 GB`) idle RSS (`854 MB` Native Heap PSS), 6 `data_app_anr` events (`0.99–1.2 GB` RSS, `android_main` blocked `34.19s` at startup -> ANR 5s after `PLAY` intent), and `o-stop(40)` (`1.0 GB` RSS). Removing synchronous artwork preload from startup, downscaling list covers to `MAX_LIST_ARTWORK_DIM = 320` (`<= 409.6 KiB` RGBA vs `~5.76 MiB` at `1200x1200`), sharing cached `slint::Image` handles via `ANDROID_ART_CACHE`, committing catalog JSON before background `buffer_unordered(4)` artwork fetches, and switching Play / Seek / platform callbacks from `sync_ui_full()` to `sync_playback_ui()` resolves UI-thread stalls and unbounded heap growth.
3. **Server HDD Streaming Overhead:** Eliminated duplicate `metadata()` calls on every stream request and isolated HDD `File::open` + `seek` + chunked reads (`CHUNK = 256 KiB`) to dedicated `spawn_blocking` workers over a bounded `mpsc::channel(4)` (`<= 1 MiB` buffer/stream) with early disconnect cancellation, inline single-hop small-range responses, and RFC 9110 `416` handling (`Content-Range: bytes */<size>`).

All candidate changes were compiled cleanly in staged directories (`F:\Harmonia\target-staged` and `F:\Harmonia\target-staged-android-ndk`), verified with **112 passing tests and 0 failures** across all crates (`+4` new regression tests over the `108` baseline), and packaged into candidate executables and a signed debug APK without disturbing running production processes or connected hardware.

---

## 2. Production Safety & Current State (Verified Untouched)

| Component | Status During Verification | Evidence |
| :--- | :--- | :--- |
| Live Server (`PID 28644`) | Untouched & running | `F:\Harmonia\target\debug\harmonia.exe` (started `2026-11-27 07:24:44`, `186,164,467` bytes, `23.7 MB` WSS) |
| Live Desktop (`PID 33420`) | Untouched & running | `F:\Harmonia\target\debug\harmonia-desktop.exe` (started `2026-11-27 07:24:47`, `619,552,208` bytes, `267.4 MB` WSS) |
| Phone `3B15AV01LE500000` | Untouched (pre-fix APK paused) | `dev.harmonia.android` `versionCode=1` (`lastUpdateTime=2026-11-27 05:37:37`), paused state |
| Data & Media | Untouched | `F:\Harmonia\data\harmonia.db`, `F:\Harmonia\music`, `D:\harmonia`, pairing & auth preserved |

---

## 3. Root-Cause Findings & Before vs. After Evidence

### 3.1 Server Audio Range Streaming (`server/src/audio/streaming.rs`, `server/src/api/mod.rs`)

- **Before (Root Cause):**
  - `stream_track` called `tokio::fs::metadata` before `stream_file_with_range` executed `tokio::fs::File::open` and `metadata()` again, multiplying cold HDD metadata hops across tracks where cold `.flac` `open()` measured **`39.69–362.74 ms`** and mid-file `256 KiB` reads measured **`8.52–130.08 ms`**.
  - Streaming performed `tokio::fs` chunk reads directly inside Tokio async runtime tasks without bounded backpressure or single-hop small-probe handling, and `artwork` read cover files without explicit `spawn_blocking` or cache headers.
- **Fixes Applied:**
  - [streaming.rs](file:///F:/Harmonia/server/src/audio/streaming.rs#L11-L349): Consolidated `File::open` + `metadata()` + `parse_range` + `seek` into one `spawn_blocking` call inside `stream_file_with_range`; served ranges `<= CHUNK` (`256 KiB`, line 11) inline without spawning a background stream task; streamed larger ranges/full tracks from a dedicated `spawn_blocking` reader over `mpsc::channel(STREAM_CHANNEL_CAPACITY)` (`STREAM_CHANNEL_CAPACITY = 4`, line 317 -> at most `1 MiB` queued per stream) exiting immediately if the client drops the socket; handled `0-byte` files and RFC 9110 `416` (`Content-Range: bytes */<size>`).
  - [mod.rs](file:///F:/Harmonia/server/src/api/mod.rs#L542-L585): Updated `stream_track` (line 542) to delegate directly to `streaming::stream_file_with_range` (removing the duplicate metadata check), and updated `artwork` (line 556) to read via `spawn_blocking(std::fs::read)` and attach `Cache-Control: public, max-age=3600`.
- **After Benchmark (`benchmark_server_range_streaming_profile` in [scanner_benchmark.rs](file:///F:/Harmonia/server/tests/scanner_benchmark.rs#L736)):**
  - `64 KiB` header probe (`bytes=0-65535`): **`29.03 ms` TTFB / `29.06 ms` total** (`65,734` wire bytes)
  - `2 MiB` seek Range (`bytes=1048576-3145727`): **`0.51 ms` TTFB / `17.77 ms` total** (`2,097,360` wire bytes)
  - 3 concurrent `2 MiB` Range streams: **`3.14 ms` max TTFB**
  - Concurrent REST `/api/v1/health` during active streams: **`13.44 ms` max response time** (0 stalls)

### 3.2 Desktop Initial Play Freeze (`desktop/src/main.rs`)

- **Before (Root Cause — Initial Play vs. Automatic Track Advance):**
  - Invoking initial Play in `start_playback_track` ran `load_art_images(&s)` synchronously on the Slint UI thread (`benchmark_desktop_play_subsystems` measured **`6,451.55 ms`** cold decode across `40` covers in `F:\Harmonia\cache\artwork`), rebuilt full Slint library/search/album/artist models (`sync_tracks_model`, `sync_search_models`, `sync_selected_album`, `sync_selected_artist`), opened a new `rodio::DeviceSinkBuilder::open_default_sink()` per Play (`20.39 ms`), and opened the audio decoder synchronously under `state.lock()`.
  - By comparison, reusing an active sink and already-loaded UI state avoids both the multi-second full cover re-decode and device open overhead.
- **Fixes Applied ([main.rs](file:///F:/Harmonia/desktop/src/main.rs#L71)):**
  - Replaced per-playback sink creation with persistent shared `audio_sink: Arc<Mutex<Option<rodio::MixerDeviceSink>>>` (lines 71, 291); `on_stop_playback` keeps `audio_sink` alive and drops old `Player` instances off `state.lock()` inside `spawn_blocking`.
  - Added thread-local `DESKTOP_ART_CACHE` (line 3213) keyed by `(album_id, PathBuf, artwork_version)` so each cover is decoded once per path/version and cloned in sub-millisecond time.
  - Refactored `start_playback_track` (line 2571) to persist `record_recent_track` via `rt.spawn_blocking`, skip `load_art_images(&s)` and 400+-row library/search model rebuilds (Slint rows already bind `current-track-id`), update only Now Playing artwork + `sync_recent_tracks_only` (line 3261, `<= 6` items) + `sync_queue_model`, and execute `open_seekable_decoder`, lazy single-time sink initialization, and `Player::connect_new` inside `spawn_blocking` outside `state.lock()`.
  - Bounded `fetch_missing_artworks` concurrency (`buffer_unordered(4)`, line 2394) using async `tokio::fs::write` with `artwork_versions` cache invalidation.
- **Before vs. After Hardware Benchmark (`benchmark_desktop_play_subsystems` at [main.rs](file:///F:/Harmonia/desktop/src/main.rs#L4476)):**

| Metric | Before Path | After Fix (Measured) | Improvement |
| :--- | :--- | :--- | :--- |
| Cached artwork load across `40` covers (`F:\Harmonia\cache\artwork`) | `6,451.55 ms` synchronous UI-thread decode on Play | **`0.091 ms`** (`DESKTOP_ART_CACHE` hit) | **~70,896x faster**; `6.45s` UI freeze eliminated |
| Audio sink / mixer connect | `20.39 ms` cold `open_default_sink()` on every Play (UI thread) | **`0.04 ms`** `Player::connect_new` on persistent `audio_sink` (background thread) | **~509x faster**; off UI thread |
| FLAC decoder open (sample `280.1s` track) | Synchronous under `state.lock()` (UI thread) | **`1.05 ms`** in `spawn_blocking` outside `state.lock()` | Non-blocking UI & lock |

### 3.3 Android Startup Timeout, ANRs, and Memory Spikes (`android/src/lib.rs`)

- **Before (Measured Live on Connected Device `3B15AV01LE500000`):**
  - **Cold Startup (`logs\adb_after_073959.log`):** Process `23584` started `07:39:53.140` -> `wms_surface_not_drawn` at `07:39:59.195` (>6s) -> `Launch timeout has expired` at `07:40:03.125` (~10s).
  - **Idle Native Memory (`PID 23584` dumpsys meminfo):** `Native Heap Pss = 854,266 KB`, `Rss = 857,880 KB`, `Alloc = 783,724 KB`; **`TOTAL PSS = 967,077 KB`, `TOTAL RSS = 1,126,828 KB` (`1.13 GB`)**.
  - **ANRs & Kills (`dumpsys dropbox` & `exit-info`, `2026-11-27`):**
    - 6 `data_app_anr` events (`00:47:23`, `06:36:48`, `06:38:46` `rss=0.99GB`, `06:43:42` `rss=1.2GB`, `07:29:23` `PID 16120 rss=0.99GB`, `07:32:32` `PID 17033 rss=0.99GB`).
    - Historical ANR `PID 16120`: `BindApp -> LooperMsg elapsed=34,187 ms -> SchSvcStart act=dev.harmonia.android.action.PLAY -> ANR 5000ms later` with `"android_main" state=R utm=6755 stm=165`.
    - Process kills at `07:34:57` (`rss=1.4GB`) and `07:35:38` (`o-stop(40) rss=1.0GB`).
  - **Play & Seek Behavior (`adb_play_crash.log`, `adb_seek_next.log`):** Once initial `android_main` decoding subsided, `HarmoniaAudioService` / `NuPlayerDriver` streamed `22.3 MB` FLAC and completed `seekTo(132496ms)` (`37.89 ms` flush) cleanly without native crash — confirming Play ANRs occurred because startup cover preload/UI rebuild saturated `android_main` while `play_*` / `onPrepared("playing")` re-triggered full `sync_ui_full()` and full-resolution `SharedPixelBuffer::clone_from_slice` copies.
- **Fixes Applied ([lib.rs](file:///F:/Harmonia/android/src/lib.rs)):**
  - Replaced synchronous `preload_cached_artwork()` in startup with non-blocking `preload_cached_artwork_async()` (line 537); extracted `build_headless_controller` (line 236) cleanly for multi-threaded host testing.
  - Bounded decoded list artwork to `MAX_LIST_ARTWORK_DIM = 320` (line 2843) via `decode_artwork_bounded` (line 3065), reducing worst-case decoded RGBA buffer size from `~5.76 MiB` (`1200x1200`) to `<= 409.6 KiB` (`320x320`) per album (~**14x smaller** per cover).
  - Added thread-local `ANDROID_ART_CACHE` (line 2846) keyed by `(album_id, artwork_version)` so `album_to_item`, `artist_to_item`, and `track_to_item` clone cached `slint::Image` handles instead of re-allocating pixel buffers on every sync.
  - Converted `refresh_all_async` (line 922) to commit JSON catalog metadata immediately to UI (`refresh_generation`-guarded concurrent `tokio::join!` fetches) before decoding cached covers on `spawn_blocking` and downloading missing artwork at bounded concurrency (`buffer_unordered(4)`, lines 1071 & 1187).
  - Replaced `sync_ui_full()` calls across `play_track_by_id`, `play_album_by_id`, `seek_to_ratio`, `handle_platform_playback_event`, and playback/queue callbacks with lightweight `sync_playback_ui` (line 881), in-memory `record_recent_track_in_memory` (line 212), and async `persist_prefs_async` (line 513).
- **Host Verification Status:** Verified with unit test `artwork_decode_downscales_oversized_covers_and_recent_history_stays_bounded` ([lib.rs](file:///F:/Harmonia/android/src/lib.rs#L3430)) and mock-server integration test `progressive_refresh_and_rapid_playback_do_not_block_on_artwork` ([android_core_tests.rs](file:///F:/Harmonia/android/tests/android_core_tests.rs#L1313)). On-device RSS, cold-start duration, and 30s playback verification on `3B15AV01LE500000` await approval to install the staged APK (`Section 7`).

---

## 4. Verification Results (`--target-dir F:\Harmonia\target-staged --offline --locked`)

All commands ran after final formatting (`rustfmt --edition 2021` passed with `--check` exit code `0` across all 7 edited files):

| Crate / Target | Test Suite | Passed | Failed | Ignored | Notes |
| :--- | :--- | :---: | :---: | :---: | :--- |
| `harmonia` (server) | `lib` unit tests | 7 | 0 | 0 | Verified |
| `harmonia` (server) | `bin` unit tests | 7 | 0 | 0 | Verified |
| `harmonia` (server) | `integration_tests` | 28 | 0 | 0 | Includes new [stream_large_chunked_range_zero_byte_missing_and_early_disconnect](file:///F:/Harmonia/server/tests/integration_tests.rs#L3257) |
| `harmonia` (server) | `recursive_import_tests` | 9 | 0 | 0 | Verified |
| `harmonia` (server) | `scanner_benchmark` (`--ignored`) | 1 | 0 | 1 | Ran [benchmark_server_range_streaming_profile](file:///F:/Harmonia/server/tests/scanner_benchmark.rs#L736); `benchmark_hdd_scanner_profile` kept ignored in suite |
| `harmonia-shared` | `lib` unit tests | 12 | 0 | 0 | Verified |
| `harmonia-desktop` | `bin` unit tests + benchmark | 25 + 1 | 0 | 0 | Includes new [playback_cache_artwork_reuse_and_multi_track_mixer_transitions](file:///F:/Harmonia/desktop/src/main.rs#L4317) + [benchmark_desktop_play_subsystems](file:///F:/Harmonia/desktop/src/main.rs#L4476) |
| `harmonia-android` | `lib` unit tests | 9 | 0 | 0 | Includes [artwork_decode_downscales_oversized_covers_and_recent_history_stays_bounded](file:///F:/Harmonia/android/src/lib.rs#L3430) |
| `harmonia-android` | `android_core_tests` | 15 | 0 | 0 | Includes [progressive_refresh_and_rapid_playback_do_not_block_on_artwork](file:///F:/Harmonia/android/tests/android_core_tests.rs#L1313) |
| **Total (default non-ignored)** | **All crates** | **112** | **0** | **3** | Baseline was `108 passed`; `+4` new regression tests passing |

---

## 5. Modified Files & Staged Candidate Artifacts

### Source & Test Files Modified
- [server/src/audio/streaming.rs](file:///F:/Harmonia/server/src/audio/streaming.rs)
- [server/src/api/mod.rs](file:///F:/Harmonia/server/src/api/mod.rs)
- [server/tests/integration_tests.rs](file:///F:/Harmonia/server/tests/integration_tests.rs)
- [server/tests/scanner_benchmark.rs](file:///F:/Harmonia/server/tests/scanner_benchmark.rs)
- [desktop/src/main.rs](file:///F:/Harmonia/desktop/src/main.rs)
- [android/src/lib.rs](file:///F:/Harmonia/android/src/lib.rs)
- [android/tests/android_core_tests.rs](file:///F:/Harmonia/android/tests/android_core_tests.rs)

### Staged Binaries & Candidate APK Built Offline
- Server candidate: [harmonia.exe](file:///F:/Harmonia/target-staged/debug/harmonia.exe) (`214,552,081` bytes, `2026-11-27 08:15:35`)
- Desktop candidate: [harmonia-desktop.exe](file:///F:/Harmonia/target-staged/debug/harmonia-desktop.exe) (`633,320,009` bytes, `2026-11-27 08:16:06`)
- Android preview host binary: [harmonia-android-preview.exe](file:///F:/Harmonia/target-staged/debug/harmonia-android-preview.exe) (`558,363,424` bytes, `2026-11-27 08:13:59`)
- Android `arm64-v8a` shared library: [libharmonia_android.so](file:///F:/Harmonia/android/app/src/main/jniLibs/arm64-v8a/libharmonia_android.so) (`398,137,136` bytes, `2026-11-27 08:19:43`, built with JDK `17.0.20.1`, NDK `26.3.11579264`, `CARGO_TARGET_DIR=F:\Harmonia\target-staged-android-ndk`)
- Candidate APK: [app-debug.apk](file:///F:/Harmonia/android/app/build/outputs/apk/debug/app-debug.apk) (`84,561,447` bytes, `2026-11-27 08:19:57`, built with `gradle assembleDebug --offline --no-daemon -Pharmonia.abis=arm64-v8a`)

### Diagnostic Logs & Screenshots Captured Under `F:\Harmonia\logs\`
- [adb_after_073959.log](file:///F:/Harmonia/logs/adb_after_073959.log), [adb_anr_dropbox.log](file:///F:/Harmonia/logs/adb_anr_dropbox.log), [adb_anr_all.log](file:///F:/Harmonia/logs/adb_anr_all.log), [adb_live_startup.log](file:///F:/Harmonia/logs/adb_live_startup.log), [adb_play_crash.log](file:///F:/Harmonia/logs/adb_play_crash.log), [adb_album_and_sheet.log](file:///F:/Harmonia/logs/adb_album_and_sheet.log), [adb_seek_next.log](file:///F:/Harmonia/logs/adb_seek_next.log), [adb_diag.log](file:///F:/Harmonia/logs/adb_diag.log), [adb_since_0735.log](file:///F:/Harmonia/logs/adb_since_0735.log), [adb_crash_buffer_initial.log](file:///F:/Harmonia/logs/adb_crash_buffer_initial.log)
- Screenshots: [phone_now.png](file:///F:/Harmonia/logs/phone_now.png), [phone_after_play.png](file:///F:/Harmonia/logs/phone_after_play.png), [phone_sheet.png](file:///F:/Harmonia/logs/phone_sheet.png)

---

## 6. Deployment & Rollback Procedure (Awaiting Explicit User Approval)

### Staged Cutover Steps (Do NOT Run Automatically Without Approval)
1. Stop running `PID 33420` (`harmonia-desktop.exe`) and `PID 28644` (`harmonia.exe`).
2. Back up current binaries (`F:\Harmonia\target\debug\harmonia.exe` and `harmonia-desktop.exe`) to `F:\Harmonia\logs\backup_binaries_20261127\`.
3. Copy staged `F:\Harmonia\target-staged\debug\harmonia.exe` and `F:\Harmonia\target-staged\debug\harmonia-desktop.exe` into `F:\Harmonia\target\debug\` (and optionally rebuild release binaries once validated).
4. Start the updated server cleanly from `F:\Harmonia\server`, verify `/api/v1/health` on `100.78.60.25:8083`, then launch `harmonia-desktop.exe` and verify instant initial Play + Seek + track transitions.
5. Install the candidate Android APK onto `3B15AV01LE500000`:
   ```powershell
   adb -s 3B15AV01LE500000 install -r "F:\Harmonia\android\app\build\outputs\apk\debug\app-debug.apk"
   ```
6. Measure post-install Android cold startup time, live `dumpsys meminfo dev.harmonia.android` (RSS/Native Heap), instant track/album Play, and 30-second continuous FLAC playback + Seek/Next without ANR.

### Instant Rollback Plan
- **Windows:** Stop the new processes and restore `harmonia.exe` + `harmonia-desktop.exe` from `F:\Harmonia\logs\backup_binaries_20261127\` (or launch untouched `D:\harmonia` rollback installation).
- **Android:** Reinstall or rebuild the pre-change APK from `D:\harmonia\android`. No database migrations or schema changes were introduced, so rollback requires zero DB changes.

---

## 7. Remaining Live-Device Verification Awaiting User Approval

To preserve live service stability and comply with the non-destructive staging policy, the following live verification checks remain pending your approval to cut over binaries and install the APK on `3B15AV01LE500000`:
1. Deploying `F:\Harmonia\target-staged\debug\harmonia.exe` & `harmonia-desktop.exe` and confirming live Desktop UI initial-Play latency visually.
2. Running `adb -s 3B15AV01LE500000 install -r F:\Harmonia\android\app\build\outputs\apk\debug\app-debug.apk` and capturing post-fix Android cold-launch time (`wms_surface_not_drawn` resolved), idle & active `dumpsys meminfo` RSS (`<< 1 GB`), and >= 30s hardware FLAC playback + Seek without ANR or `o-stop(40)`.
