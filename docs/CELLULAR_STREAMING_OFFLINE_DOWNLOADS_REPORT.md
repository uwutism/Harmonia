# Harmonia — Cellular Streaming Fix & Offline Downloads Enhancement Report

**Date:** 2026-12-10  
**Workspace:** `F:\Harmonia`  
**Final Status:** **PASS WITH LIMITATIONS** — Cellular streaming fixes, server hardening, and manual offline downloads are implemented and verified across **243 automated tests** (0 failed; 2 pre-existing ignored scanner benchmarks) plus isolated Android APK and server release builds; however, **physical Android cellular, handover, and airplane-mode device tests are `NOT VERIFIED`** because `adb devices -l` reported `0` attached physical devices (`C:\Users\alex-\AppData\Local\Android\Sdk\platform-tools\adb.exe`), and **live device MP3 transcoding/downloads require upgrading/launching a Stage 5C+ server** because the currently running Desktop Server (PID `15876`, left untouched) predates Stage 5A/5C.

---

## 1. Executive Summary

Diagnosed and fixed the root causes behind unreliable Android streaming over mobile cellular networks and the `Could not switch streaming quality; continuing current stream.` failure, and implemented a complete user-controlled offline download system (quick track/album/playlist downloads, dedicated Downloads queue screen, `Download over mobile data` `Wi-Fi only` default with queue preservation and auto-resume, persisted per-track overrides, higher-quality protection, atomic quality upgrades, and Stage 5D storage count integration) while preserving Harmonia Android Lite independence and all production baselines.

---

## 2. Cellular Streaming Root Causes

Six interconnected root causes were identified across Android, Shared discovery/roaming, and the Server backend:

1. **Premature `streamGeneration` Increment & Broken Rollback (`HarmoniaAudioService.kt:529`, `HarmoniaPlaybackController.kt:165-184`, `HarmoniaMediaDataSource.kt:43,56,63`):**
   - `ACTION_SWITCH_QUALITY` incremented `streamGeneration` (`1 -> 2`) on the main thread *before* preparing the replacement `MediaPlayer`. Because the active `HarmoniaMediaDataSource` checks `currentGenProvider() != expectedGen` on every `readAt()`/`getSize()`, it immediately returned `-1` (EOF) and starved/killed the currently playing stream while the replacement was still connecting or transcoding.
   - `HarmoniaPlaybackController.switchStreamQuality` mutated `activeGen`, `isPrepared = false`, and `pendingSeekMs` before preparation; when the switch failed, rollback reverted `controller.activeGen` without reverting `HarmoniaAudioService.streamGeneration` or restarting `progressTicker`, leaving the old stream permanently dead despite reporting `"continuing current stream."`.
2. **Synchronous Blocking on `workerHandler` & Swallowed JNI Error Reasons (`bridge.rs`, `HarmoniaAudioService.kt`):**
   - `nativeStreamOpen` ran synchronously inside `workerHandler`, stalling pause/resume/seek/stop/progress updates during slow cellular/FFmpeg opens.
   - `nativeStreamOpen` mapped every failure (`Unauthorized`, `NotFound`, `501`, timeout, DNS/reset) to `-1`.
   - `nativeStreamReadAt` returned `-1` for both genuine EOF (`Ok(0)`) and network I/O errors (`Err(_)`), causing `MediaPlayer` to mistake mid-track cellular drops for clean end-of-track and skip to the next song instead of throwing `IOException`.
3. **Stale HTTP Keep-Alive Pools, Short Total Timeout & Full-Body RAM Buffering (`stream_cache.rs`, `downloads.rs`, `sync.rs`):**
   - `StreamCache` and `DownloadManager` held single immutable `reqwest::Client` instances that retained dead keep-alive TCP sockets across Wi-Fi ↔ cellular / VPN transitions and performed 0 retries on transient transport resets.
   - `REQUEST_TIMEOUT = 30s` acted as a total request timeout, aborting slow cellular/DERP requests while waiting on cold server-side FFmpeg transcoding of large FLAC files.
   - `stream_cache.rs` `200 OK` fallback buffered the entire body into RAM via `resp.bytes()` before writing blocks.
   - `WsSyncHandle` (`sync.rs`) had no keepalive `Ping` and silently ignored 30s read timeouts.
4. **No Endpoint Roaming on Network Switch, Boot Pref Loss & Redundant Switch Triggers (`lib.rs`, `shared/src/discovery.rs`):**
   - `set_network_changed_callback` never re-resolved `endpoint_urls` on Wi-Fi → cellular handoff, leaving `st.server_url` stuck on an unreachable LAN IP (`192.168.x.x`) instead of roaming to the saved Tailscale IP (`100.x.y.z`), while `resolve_server_endpoint` probed sequentially with a 3s timeout.
   - `set_network_changed_callback` triggered quality switches even when `kind == "offline"` or when `target_q == active_stream_quality` with unchanged URL, and reset `session_stream_override` during brief handover flaps.
   - `build_controller_internal` failed to hydrate `download_quality` and `stream_*` preferences from `disk_prefs` on startup, and duplicate `ui.on_stream_*` callback blocks (`L5534-5633`) shadowed earlier handlers.
5. **VPN/Tailscale Classification & Lifecycle Gaps (`HarmoniaNetworkMonitor.kt`, `HarmoniaActivity.kt`):**
   - `HarmoniaNetworkMonitor` did not filter `allNetworks` by `NET_CAPABILITY_VALIDATED`/`NOT_SUSPENDED` or consult meteredness flags during dual-transport VPN/Tailscale handoffs, had zero `offline` flap debounce, suppressed same-kind VPN/subnet transitions, and stopped monitoring in `HarmoniaActivity.onDestroy()` even while `HarmoniaAudioService` kept playing in background.
6. **Running Server Binary Mismatch & Backend Transcode Resiliency (`PID 15876`, `transcode.rs`, `api/mod.rs`):**
   - Read-only probes against currently running PID `15876` (`F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe`, built `08.12.2026 02:52:44`, listening on `127.0.0.1:8085` and `100.78.60.25:8085`) returned:
     - `GET /api/v1/health` → `200 OK` (`version: "0.1.0"`, `pairing_v3: true`)
     - `GET /api/v1/stream/capabilities` → `400 Bad Request`
     - `GET /api/v1/downloads/capabilities` → `404 Not Found`
     - `GET /api/v1/tracks/{id}/download?quality=original` → `404 Not Found`
     - `GET /api/v1/stream/{id}?quality=mp3_128` (`Range: bytes=0-15`) → `206` raw `audio/flac` (ignores `?quality=`, no `ETag`, no `X-Harmonia-Stream-Quality/Format`)
   - In the workspace server source (`transcode.rs`, `api/mod.rs`), `stream_track`/`download_track` spawned `ffmpeg -hide_banner -encoders` before checking disk cache on every 256 KiB Range chunk, lacked a transcode timeout, aborted nearly-finished FFmpeg jobs on client disconnect (`kill_on_drop`), dropped non-ASCII `Content-Disposition` headers, and lacked `skip_redundant_mp3` on `download_track`.

---

## 3. Exact Failing Requests & HTTP Status Codes

- Running pre-5A/5C Desktop Server (`127.0.0.1:8085` / `100.78.60.25:8085`, PID `15876`):
  - `GET /api/v1/stream/capabilities` → **`400 Bad Request`** (matched `/api/v1/stream/{track_id}` route and failed UUID parse).
  - `GET /api/v1/downloads/capabilities` → **`404 Not Found`**.
  - `GET /api/v1/tracks/{id}/download?quality=original` → **`404 Not Found`**.
  - `GET /api/v1/stream/{id}?quality=mp3_128` → **`206 Partial Content`** returning `audio/flac` instead of MP3 (server predates `?quality=` transcoding).
- Android client against any failed switch target (`401`, `404`, `501`, `408`, network reset): previously surfaced generic `Could not switch streaming quality; continuing current stream.` after destroying the active `MediaDataSource` generation. Now surfaces exact mapped HTTP/network error details (`nativeStreamLastError()`) while keeping the active stream uninterrupted, and degrades gracefully on pre-5A `400`/`404` capability/original-download responses.

---

## 4. Implemented Fixes

### A. Android Connectivity & Roaming (`HarmoniaNetworkMonitor.kt`, `HarmoniaActivity.kt`, `shared/src/discovery.rs`, `sync.rs`)
- **`HarmoniaNetworkMonitor.kt`**: Filters `allNetworks` by `NET_CAPABILITY_VALIDATED` (with fallback) and API 28+ `NET_CAPABILITY_NOT_SUSPENDED`; uses `!NET_CAPABILITY_NOT_METERED || cm.isActiveNetworkMetered` as tiebreaker for VPN/Tailscale; tracks `(kind, networkHandle, hasVpn)` epochs via `NetworkTransitionTracker` with `400 ms` `offline` flap debounce; emits on subnet/VPN transitions even when `kind` remains `"cellular"`.
- **`HarmoniaActivity.kt`**: Removed `HarmoniaNetworkMonitor.stop()` from `onDestroy()` so background playback retains network monitoring.
- **`shared/src/discovery.rs`**: Raised health probe timeout from `3s` to `5s`; added `is_tailscale_endpoint`, `is_rfc1918_lan_endpoint`, `order_endpoints_for_network`, and concurrent `resolve_server_endpoint_for_network` preferring Tailscale/WAN on cellular so dead LAN IPs never stall failover.
- **`android/src/sync.rs`**: Added `15s` WS connect timeout and `20s` WebSocket `Ping`/`Pong` keepalive (`5s` send timeout) with reconnect on stale half-open sockets.

### B. Prepare-First Playback, Cache & Quality Switching (`HarmoniaAudioService.kt`, `HarmoniaPlaybackController.kt`, `HarmoniaMediaDataSource.kt`, `HarmoniaBridge.kt`, `bridge.rs`, `stream_cache.rs`, `lib.rs`)
- **Decoupled Generations & Tracked Candidate:** `streamGeneration` increments *only* on `ACTION_PLAY`, `ACTION_STOP`, `MediaSession.onStop`, and `onDestroy`. Quality switches use `switchAttemptSeq` + tracked `PendingCandidate` on `HarmoniaAudioService` with bounded 2-thread `streamOpenExecutor` so `workerHandler` remains responsive.
- **Prepare-First Atomic Swap:** Candidate `MediaPlayer` + `HarmoniaMediaDataSource` prepares in parallel while the active stream continues untouched. On candidate `OnPrepared`, live `oldPlayer.currentPosition` is captured, the candidate seeks (`SEEK_CLOSEST` on API 26+, waiting for `OnSeekCompleteListener` with `1.5s` guard), swaps `player`/`activeDataSource`, releases old resources, and emits `nativeOnStreamInfo` only on commit. Failed/cancelled switches release only the candidate and restore UI state cleanly.
- **EOF vs I/O Error Separation:** `nativeStreamReadAt` returns `-2` for non-EOF/non-cancelled I/O errors; `HarmoniaMediaDataSource.readAt` throws `IOException` on `-2` while keeping `-1` strictly for clean EOF and stale/cancelled sessions.
- **Stream Cache (`stream_cache.rs`):** Replaced immutable client with `RwLock<reqwest::Client>` + `reset_http_client()` / `reset_global_http_client()` (`connect_timeout=15s`, `read_timeout=45s`, `pool_idle_timeout=15s`, `tcp_keepalive=30s`), 2 interruptible retries (`200ms`, `500ms`) with pool reset on `Network`/`502`/`503`/`504`, `tokio::select!` `100ms` cancellation polling on `open_stream_session_cancellable`, streaming chunk-by-chunk `200 OK` writes (zero full-file RAM buffering), `source_changed` `quality_id`/`format` & `prev_len` fixes, and `to_jni_open_code()` (`-401`, `-404`, `-416`, `-501`, `-408`, `-500`, `-2`, `-3`) + `last_stream_error()`.
- **`lib.rs` Wiring:** Hydrates all `prefs.*` on boot; removes duplicate `on_stream_*` callbacks; re-resolves endpoints and refreshes capabilities on network change; suppresses `offline`, `Error(_)`, and same-quality/same-URL no-op switches; rolls back `session_stream_override` on failure.

### C. Streaming Backend Hardening (`server/src/audio/transcode.rs`, `server/src/api/mod.rs`)
- Checks disk cache (`cached_mp3_transcode`) *before* spawning FFmpeg probe; caches `probe_ffmpeg_mp3_available()` with 30s TTL (preserving `DownloadProbeOverride` in tests).
- Runs FFmpeg inside detached coalesced `tokio::spawn` + `watch::channel` with `120s` `TRANSCODE_TIMEOUT` and in-flight map cleanup so client disconnects do not abort nearly-completed transcodes.
- Added ASCII fallback + RFC 5987 `filename*=UTF-8''...` in `content_disposition_attachment` for non-ASCII track titles and shared `should_skip_redundant_mp3` across both `stream_track` and `download_track`.

---

## 5. Download-Quality Architecture, Supported Profiles & Verification

- **Independent Settings:** `download_quality` (`original`, `mp3_320`, `mp3_256`, `mp3_192`, `mp3_128`), `download_over_mobile_data` (default `false` = Wi-Fi only), and `track_download_quality_overrides: HashMap<String, String>` are stored separately from `stream_auto_network` / `stream_quality_*` in `AppPreferences` (`i18n.rs`).
- **Capability Verification:** Android queries `GET /api/v1/downloads/capabilities` / `/api/v1/stream/capabilities` and displays only server-verified profiles. Against a pre-5A server (`400`/`404`), Android falls back to `Original` only and uses `/api/v1/stream/{id}` when `quality == "original"` (`404` on `/tracks/{id}/download`), never silently substituting `original` for requested `mp3_*`.
- **Higher-Quality Protection & Atomic Replacement (`downloads.rs`):** `quality_rank` orders `original > mp3_320 > mp3_256 > mp3_192 > mp3_128`. Batch/default enqueues skip tracks already downloaded at equal or higher rank; explicit re-download (`allow_downgrade = true` in `TrackActionSheet`) keeps the existing offline file (`superseded_file`) playable and protected during `reconcile()` until the new `.part` file atomically finalizes.

---

## 6. Manual Download UX, Queue, Cancellation & Recovery

- **Entry Points (`media_cards.slint`, `library_view.slint`, `glass_overlay.slint`):**
  - 1-tap `quick-download-clicked` action on `MobileTrackRow` & `PlaylistTrackItem` (Download / Cancel / Retry / Checkmark).
  - Persistent per-track override selector and explicit redownload action in `TrackActionSheet`.
  - **Download Album** and **Download Playlist** buttons + `BatchDownloadSheet` quality picker + aggregate progress (`X/N`, `%`) and **Cancel** button on Album & Playlist views.
  - **Dedicated Downloads View (`views/downloads_view.slint`):** Accessible as the 5th sub-tab (`Downloads`) inside `LibraryView` and via **Open Downloads** in Settings, grouped into **Active** (progress, EMA speed `bytes_per_sec`, `eta_secs`, Cancel), **Queued / Waiting for Wi-Fi** (Cancel Queue), **Failed** (error reason, Retry, Retry All), and **Completed / Offline** (quality badge, size, Play, Remove).
- **Network Policy (`Download over mobile data`, default `false` = Wi-Fi only):** Enqueueing over cellular defers tracks as `paused_for_wifi`; Wi-Fi → cellular pauses active downloads non-destructively while keeping `.part` + `ETag` intact; returning to Wi-Fi/ethernet or toggling mobile data ON auto-resumes via `downloads.on_network_or_policy_changed(...)` with a fresh HTTP client pool.
- **Stage 5D Storage Integration (`downloads.rs`, `settings_view.slint`, `lib.rs`):** `DownloadStorageBreakdown` now exposes `active_count`, `queued_count`, and `failed_count` alongside `completed_count`, `completed_bytes`, `temp_bytes`, and `total_bytes`, displayed in Stage 5D Storage Management (`format_storage_downloads_summary`). Stale worker task generation guard (`current_task_gen`) prevents cancelled/paused tasks from clobbering resumed tasks.

---

## 7. Files Changed

- **Server (`F:\Harmonia\server\`):** `src\audio\transcode.rs`, `src\api\mod.rs`, `tests\stage5c_stream_quality_tests.rs`.
- **Shared (`F:\Harmonia\shared\`):** `src\discovery.rs`.
- **Android Rust (`F:\Harmonia\android\`):** `src\stream_cache.rs`, `src\downloads.rs`, `src\playback.rs`, `src\bridge.rs`, `src\sync.rs`, `src\i18n.rs`, `src\lib.rs`, `tests\part_b_download_manager_tests.rs` (new).
- **Android Slint (`F:\Harmonia\android\ui\`):** `types.slint`, `strings.slint`, `components\media_cards.slint`, `components\glass_overlay.slint`, `views\downloads_view.slint` (new), `views\library_view.slint`, `views\settings_view.slint`, `views\home_view.slint`, `views\search_view.slint`, `mobile_app.slint`.
- **Android Kotlin (`F:\Harmonia\android\app\src\`):** `main\java\dev\harmonia\android\HarmoniaNetworkMonitor.kt`, `HarmoniaActivity.kt`, `HarmoniaAudioService.kt`, `HarmoniaPlaybackController.kt`, `HarmoniaMediaDataSource.kt`, `HarmoniaBridge.kt`, and `test\java\dev\harmonia\android\HarmoniaPlaybackControllerTest.kt`.

---

## 8. Backup & Build Artifacts

- **Backup Directory:** `F:\Harmonia\backuped_01.12\CellularStreamingOfflineFix\backup_20261210_062518` (`27` source files + `16` baselines in `SHA256_MANIFEST.txt`, `SHA256_MISMATCH=0`).
- **Android Full APK (`:app:assembleFullDebug --offline` + `:app:cargoNdkFullDebug`):**
  - **Path:** `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\CellularStreamingOfflineFix\app-full-debug.apk`
  - **Size:** `159,183,368` bytes | **SHA-256:** `7969F5115128F83F99C84F2640D0F350DEF3A7F3379B42F0A7A82A07B87EC33E`
  - **JNI `.so` (`lib/arm64-v8a/libharmonia_android.so`):** `83,147,032` bytes
  - **`output-metadata.json`:** `413` bytes | **SHA-256:** `AC053A7BE77E6F84ECEFA773574D5DD1F71C39CE62F6EA31206A4AA4371788A3`
- **Isolated Server Binary (`cargo build --release --locked --offline`):**
  - **Path:** `F:\Harmonia\builded_by_gemi_08.12\Server\CellularStreamingOfflineFix\harmonia.exe`
  - **Size:** `20,512,583` bytes | **SHA-256:** `E13AA203F3570DB808BBFAB7D6AE1F78533609F8DB0D65C42F1452B3151A1D65`

---

## 9. Test Matrix (Section 17)

| Area | Verification Item | Status | Evidence / Notes |
|---|---|---|---|
| Server & Shared | Auth, Range 200/206/416, ETag, MP3 transcode, cache-before-probe, non-ASCII Content-Disposition, redundant MP3 skip | **PASS** | `cargo test --manifest-path F:\Harmonia\server\Cargo.toml --locked --offline`: **75 passed, 0 failed, 2 ignored** (`stage5a_download_tests` 4/4, `stage5c_stream_quality_tests` 4/4, `integration_tests` 30/30, etc.) |
| Shared Discovery | Tailscale/WAN ordering & non-stalling parallel failover | **PASS** | `cargo test --manifest-path F:\Harmonia\shared\Cargo.toml --locked --offline`: **23 passed, 0 failed** |
| Desktop Streaming | HTTP Range compatibility (`streaming::tests`) | **PASS** | `cargo +stable-x86_64-pc-windows-msvc test --manifest-path F:\Harmonia\desktop\Cargo.toml streaming::tests --locked --offline`: **9 passed, 0 failed** |
| Playback & Switch (Kotlin) | Prepare-first quality switch, live-pos swap, failure/cancel survival, `-2`→`IOException`, metered VPN/Tailscale classification, handover debounce | **PASS** | `:app:testFullDebugUnitTest` & `:app:testLiteDebugUnitTest` (`--offline --rerun-tasks`): **Full 26 passed, 0 failed; Lite 26 passed, 0 failed** |
| Cache, Quality & Downloads (Android Rust) | HTTP pool reset, retries, cancellable open, chunked `200` stream, Variant isolation, batch album/playlist, Wi-Fi-only pause/resume, persisted overrides, higher-quality protection, Stage 5D storage counts | **PASS** | `cargo test --manifest-path F:\Harmonia\android\Cargo.toml --locked --offline`: **61 passed, 0 failed** (`part_b_download_manager_tests` 5/5, `stage5a` 5/5, `stage5b` 9/9, `stage5c` 2/2, `stage5d` 6/6, `android_core_tests` 17/17, `lib` 15/15, `listview` 2/2) |
| Android Lite Isolation | Zero server/download leakage, SAF local library & playback | **PASS** | `cargo test --features lite --lib --test lite_integration_tests --test android_ui_listview_tests --locked --offline`: **23 passed, 0 failed** + Kotlin Lite **26/26** + `!root.is-lite` gating |
| Physical Device Cellular & Offline Walkthrough | Live cellular streaming, Wi-Fi ↔ cellular on-device Tailscale handoff, real Android `MediaPlayer` MP3/FLAC seek, airplane-mode offline playback | **NOT VERIFIED** | `adb devices -l` returned `0` attached devices; live server PID `15876` runs pre-5A/5C build. Must be manually tested on phone against Stage 5C/Cellular server build. |

---

## 10. Android Lite Isolation & Production Safety Confirmation

- **Android Lite Isolation:** All new download UI (`DownloadsView`, sub-tab `Downloads`, `BatchDownloadSheet`, Album/Playlist download controls & progress, `MobileTrackRow` & `PlaylistTrackItem` quick-download buttons, `TrackActionSheet` download/override rows, Settings mobile-data toggle / Streaming Quality / Storage Management downloads) is strictly gated with `if !root.is-lite` and `#[cfg(not(feature = "lite"))]`. Lite Rust (**23/23**) and Lite Kotlin (**26/26**) pass.
- **Production Safety (`BASELINE_MISMATCH=0`):** Verified all **16** protected baselines from #152 untouched (`target-staged\debug\harmonia.exe`, `data\harmonia.db`, `server\config.toml`, running PID `15876` Desktop Server, Desktop Client/Lite, Android Lite, Android Full baseline, Stage 5A–5D APKs, and Server Stage 5A–5C binaries). Neither `D:\harmonia\music` nor `F:\Harmonia\music` was modified.

---

## 11. Known Limitations & Operator Action Required

1. **Physical Device Tests Pending (`NOT VERIFIED`):** Automated suites verify the full HTTP/JNI/controller/download/storage stack in mocked/isolated environments, but physical cellular streaming and airplane-mode playback on an actual Android handset remain unverified until installed (`adb devices` was empty).
2. **Running Desktop Server Upgrade Required for MP3/Download Features:** The live Desktop Server (`PID 15876`) currently running on port `8085` predates Stage 5A/5C. Launch the new server binary (`F:\Harmonia\builded_by_gemi_08.12\Server\CellularStreamingOfflineFix\harmonia.exe`, or an updated Desktop Server) when ready to test transcoded MP3 streaming and dedicated download endpoints on-device.
