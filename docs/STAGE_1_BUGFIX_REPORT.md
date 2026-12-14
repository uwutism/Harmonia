# Harmonia — Stage 1 Bugfix & Verification Report

**Date:** 2026-12-01  
**Workspace:** `F:\Harmonia`  
**Execution Order:** **B -> D -> C -> A**  
**Build Constraint:** **No application builds** (no `.apk`, desktop `.exe`, installer, bundle, or `target-staged` binary was built; all verification used unit/integration tests and static analysis only).

---

## 1. Pre-Edit Backups & File Inventory

All pre-existing files touched during Stage 1 were backed up with preserved relative paths prior to modification under:

`F:\Harmonia\backuped_01.12\stage1_gemini_20261201_162800\`

### Modified Existing Files

| Relative Path | Backup SHA-256 | Current SHA-256 | Work Area |
| --- | --- | --- | --- |
| `android\app\build.gradle.kts` | `B89F54E80163F7DCFCE8EBD6CC7B3AC0863289D02F42D4AE4018A1197C599C8B` | `5B87CCAAE2C12246F9CC1A74C946A158C4818234749F6B8C3F2C8DE958AA3F72` | B |
| `android\app\src\main\java\dev\harmonia\android\HarmoniaAudioService.kt` | `F383622A1BE72FA48B36AD1E97CD8F1C0E8C3AE1325383559D54C3D1201CFAEA` | `BC2CEE3F3FFA5428B32A9780FF5BF340393AF350928E192691BB838FEE7ACB1D` | B |
| `android\src\lib.rs` | `C7F5260C219DD1A2029F7076AA64E78951EE9A5C442EE4C562D8B9A9B17FFD07` | `A2172E3C338A6302C550DF14EAFA5706973EEFBA6465966346C96E25D128AD02` | D |
| `android\ui\mobile_app.slint` | `1B0A4FE23FC69B935528919F6399F0F7A698F7D70A8A06A9659107BB5886F415` | `0E09B57ACF086B1AADE3B5C013AEFA644B8A581FD980C5B244D97568811FF830` | D |
| `android\ui\views\library_view.slint` | `81D4DF2F5F8AF08444BCDAC87BEEDF830B21EEBF52BEDEAFF8A330F9A527282D` | `97C513812C5AF7F33BE066F054248C9D78721675A84D0212C988007C9486D5F0` | D |
| `desktop\src\main.rs` | `1786ED7572FC761CC4B5C4EFD87129B3597B444AC92F68F60B28E4E7AC642C47` | `820326D7773A49D6BDFB763C5F68B2639C1F30E23DD324F3888B5D82F1882967` | A |
| `desktop\src\streaming.rs` | `8E750EF87BBE2F512FB20A67403D9FD3A31668CECE2FEAA2CF2F6EC315C7179F` | `C1FFA71D3A6AD2DFFE6129F69753970916B887E3D87E5C509D853C56F4A52498` | A |
| `android\tests\android_core_tests.rs` | `A1DEA666E2EE0700471A1D1BFB9BD5F6729F0E5AC79781C62F4E09A02361854A` | `A1DEA666E2EE0700471A1D1BFB9BD5F6729F0E5AC79781C62F4E09A02361854A` | Restored identical to backup |

### Newly Created Files

- `android\app\src\main\java\dev\harmonia\android\HarmoniaPlaybackController.kt` (Area B)
- `android\app\src\test\java\dev\harmonia\android\HarmoniaPlaybackControllerTest.kt` (Area B)
- `android\tests\android_ui_listview_tests.rs` (Area D)
- `docs\STAGE_1_BUGFIX_REPORT.md` (this report)

---

## 2. Work Area B — Android Pause -> Play & Audio Focus Lifecycle

### Root Causes Addressed

1. **Duplicate / orphaned `AudioFocusRequest` on Resume:** Resuming from user pause called `requestAudioFocus()` without reusing currently held focus or abandoning the prior request object, allowing Android's focus stack to retain an older listener and trigger self-steal / silent focus loss.
2. **`ACTION_STOP -> ACTION_PLAY` Generation Race:** `ACTION_STOP` mutated/stopped asynchronously relative to a quickly following `ACTION_PLAY`, allowing a stale stop task to invoke `stopSelf()` against the newer stream generation.
3. **Unserialized / Stale Callback Races & Preparing-State Pause:** Focus loss/gain and `MediaPlayer` callbacks from superseded generations or focus tokens could alter active playback state, and pausing before `onPrepared` did not prevent auto-start when preparation completed.
4. **Kotlin Receiver Shadowing in `MediaSession` setup:** Fixed `mediaSession.apply { controller }` shadowing in `HarmoniaAudioService.kt`.

### Implemented Solution

- Extracted a worker-serialized pure Kotlin state machine in [`HarmoniaPlaybackController.kt`](file:///F:/Harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaPlaybackController.kt) (`AudioFocusGateway`, `MediaPlayerGateway`, `PlaybackOutputGateway`):
  - Tracks `activeFocusToken`, `hasAudioFocus`, `isPrepared`, `playWhenPrepared`, `pausedByTransientFocusLoss`, `isDucked`, and `pendingSeekMs`.
  - `ensureAudioFocus()` reuses held focus across `Play -> Pause -> Play` without issuing duplicate focus requests; when re-acquiring focus (e.g., after `LOSS` or `LOSS_TRANSIENT`), it explicitly calls `abandonActiveFocus()` first so two requests never coexist.
  - Ignores stale focus callbacks whose `focusToken != activeFocusToken` and ignores `onPrepared` / `onCompletion` / `onError` events whose `gen != activeGen`.
  - Handles pause prior to `onPrepared` by setting `playWhenPrepared = false`, and applies ducking (`currentVolume * 0.35f`) cleanly on `LOSS_TRANSIENT_CAN_DUCK`.
  - On focus denial during `resumePlayback()`, emits `"paused"` to Rust/UI and pauses cleanly instead of stalling.
- Updated [`HarmoniaAudioService.kt`](file:///F:/Harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaAudioService.kt) to store `focusRequests = HashMap<Long, AudioFocusRequest>()`, abandon by exact token, pass main-thread monotonic `stopGen = streamGeneration.incrementAndGet()` into `controller.stopPlayback(stopGen)` and `stopServiceIfIdle(stopGen)`, and delegate all lifecycle actions to `HarmoniaPlaybackController`.
- Updated [`android/app/build.gradle.kts`](file:///F:/Harmonia/android/app/build.gradle.kts) so offline builds resolve local `junit-4.*.jar` / `hamcrest-core-*.jar` from `gradle.gradleHomeDir/lib` and added JVM unit tests in [`HarmoniaPlaybackControllerTest.kt`](file:///F:/Harmonia/android/app/src/test/java/dev/harmonia/android/HarmoniaPlaybackControllerTest.kt).

### Verification

- Executed offline Gradle JVM test task without native `.so`/APK build:
  - `gradle :app:testDebugUnitTest --offline "-Pharmonia.skipCargoNdk=true" --rerun-tasks`
  - **Result:** `BUILD SUCCESSFUL` — `10 tests, 0 skipped, 0 failures, 0 errors` (`TEST-dev.harmonia.android.HarmoniaPlaybackControllerTest.xml`).

---

## 3. Work Area D — Android Media Library & Tracks Performance

### Root Causes Addressed

1. **Full Materialization of All Track Rows:** `LibraryView` Sub-tab 2 (`Tracks`) rendered all track rows inside a plain `ScrollView` + `VerticalLayout`, instantiating the full 699+ row widget tree upfront instead of virtualizing rows.
2. **Oversized Mutex Hold & Full Model Rebuilds on Minor Actions:** `sync_ui_full()` rebuilt Home, Library Albums, Library Artists, Library Tracks, Search, Devices, and Details under `state.lock()` across multiple refresh phases and unrelated callbacks (tab switches, pairing updates, Year sort).
3. **Tracks Sorting Defect & Bottom Mini-Player Overlap:** `on_sort_changed` needed deterministic `Default` (`0`) vs `Title` (`1`) track sorting without disturbing tracks on `Year` (`2`) album sorts, and bottom clearance was needed below `ListView` for `FloatingMiniPlayer`.

### Implemented Solution

- Updated [`library_view.slint`](file:///F:/Harmonia/android/ui/views/library_view.slint) and [`mobile_app.slint`](file:///F:/Harmonia/android/ui/mobile_app.slint):
  - Fixed header (`Library` title, segmented tabs, flickable sort chips) sits above a `vertical-stretch: 1` container.
  - Replaced Sub-tab 2's `ScrollView` with Slint 1.19.1 `tracks-list := ListView { vertical-stretch: 1; }` containing `for tr[idx] in root.tracks: Rectangle { width: tracks-list.visible-width; height: 66px; ... MobileTrackRow { height: 64px; ... } }` as its sole direct `for` child.
  - Added `Rectangle { height: root.mini-clearance; }` below `tracks-list` (`mini-clearance: root.is-landscape ? (82px + root.inset-bottom) : 84px`), preventing the floating mini-player from obscuring the final track row.
- Refactored [`android/src/lib.rs`](file:///F:/Harmonia/android/src/lib.rs):
  - Added shared `UiSyncMetrics` / `UiSyncMetricsSnapshot`, `sort_tracks_refs`, and persistent `VecModel::set_vec` helper `update_or_set_vec_model` (preserving `VecModel` instance identity).
  - Split monolithic UI refreshes into lock-released scoped updaters (`sync_connection_and_settings_ui`, `sync_pairing_ui`, `sync_devices_ui`, `sync_album_detail_ui`, `sync_artist_detail_ui`, `sync_search_ui`, `sync_library_sorted_ui`, `sync_artwork_updates_ui`, `sync_artwork_cleared_ui`, `sync_catalog_ui`).
  - Reduced full catalog rebuilds during `refresh_all_async()` to a single catalog pass plus incremental in-place artwork row patches.
  - Fixed `on_sort_changed` so `Tracks` sorts deterministically by `Default` (`0`) or case-folded `Title` (`1`), while album-only `Year` (`2`) sort skips rebuilding `library_tracks`.
- Added unit test `track_sorting_handles_empty_single_and_large_catalog_deterministically` in `android/src/lib.rs` and isolated `winit` UI integration test `library_listview_virtualization_sorting_artwork_and_scoped_sync` in [`android_ui_listview_tests.rs`](file:///F:/Harmonia/android/tests/android_ui_listview_tests.rs).

### Verification

- Executed in `F:\Harmonia\android`: `cargo test --locked --offline`
  - `src\lib.rs`: **10 passed, 0 failed, 0 ignored**
  - `src\bin\android_preview.rs`: **0 tests**
  - `tests\android_core_tests.rs`: **17 passed, 0 failed, 0 ignored**
  - `tests\android_ui_listview_tests.rs`: **1 passed, 0 failed, 0 ignored** (covers empty, single-track, 699-track `ListView` virtualization, `Default`/`Title` sorting, `Year` skip, unrelated-action non-rebuild, persistent `VecModel` identity on artwork patches/clear, and `mini-clearance` layout presence).

---

## 4. Work Area C — Android Refresh Rate Investigation & Verification

### Verification Scope & Findings (Zero App Code Edits Required)

1. **Application Manifest, Theme, and Kotlin Sources:** Checked `AndroidManifest.xml`, `styles.xml`, `HarmoniaActivity.kt`, `HarmoniaAudioService.kt`, `HarmoniaBridge.kt`, and `android/src/*.rs`. No manifest attributes, window flags, Surface/Display `preferredRefreshRate` overrides, or frame-rate throttles exist anywhere in Harmonia's codebase.
2. **Android SDK 34 Validation:** Checked `platforms/android-34/data/res/values/attrs*.xml`; `preferredRefreshRate`, `preferredDisplayModeId`, and `FrameRate` XML manifest attributes do not exist in SDK 34.
3. **Slint 1.19.1 Frame Pacing:** Verified `i-slint-backend-android-activity-1.19.1` drives rendering via `VsyncDriver` / `AChoreographer_postFrameCallback` during animations and scroll interactions.
4. **Device Logcat Evidence (`F:\Harmonia\logs\adb_after_073959.log`):**
   - Lines `2491`, `2499-2505`: ColorOS `OplusDisplayModeManager` / `OplusDynamicFRTCConfig` initializes dynamic framerate control (`PACKAGE_ENABLE = true`, `FRTC_CAPABILITY = 0`, `SCROLL_ANIMATION_SPEED_RATE = 20`) and `overrideWindowRefreshRate ... refreshRateId 2`.
   - Lines `2668-2687`: `OPlusRefreshRatePolicy` (`mWindowOverrideRateId:2`, `appReqFirst=false`) + `DisplayModeDirector` + `SurfaceFlinger` override `dev.harmonia.android/dev.harmonia.android.HarmoniaActivity` to `60.000004 Hz` (`modeId: 2` / `setDesiredMode ... 60.00 Hz`).
   - App-level rendering stutters in Library/Tracks were caused by UI-thread model rebuilds and non-virtualized row inflation, addressed cleanly in Work Area D.

---

## 5. Work Area A — Desktop Large Audio Streaming & Seeking

### Root Causes Addressed

1. **128 MiB Whole-File Download Limit & Blocking Full-File Wait:** `stream_track_to_bounded_cache` downloaded the entire file to disk before decoding and failed tracks exceeding `MAX_AUDIO_CACHE_BYTES` (`128 MiB`).
2. **Blocking `player.try_seek` Under `SharedState` Mutex:** `on_seek_to` ran `player.try_seek(...)` while holding the `SharedState` lock on the UI thread, freezing UI/progress timers whenever the mixer thread waited or decoded compressed/network ranges.
3. **UnCancelled Old Streams & Out-of-Order Rapid Seeks:** Switching tracks, stopping playback, or exiting did not cancel active HTTP transfers, and rapid seeks could execute out of order against `rodio::Player`.

### Implemented Solution

- Extended [`desktop/src/streaming.rs`](file:///F:/Harmonia/desktop/src/streaming.rs):
  - Added `StreamCancellation`, `CacheStreamError`, `stream_track_to_bounded_cache_cancellable`, strict `ParsedContentRange` / `parse_content_range`, `RangeStreamError`, `RangeStreamStats`, and `MultiWindowCacheInner`.
  - Implemented `HttpRangeSource` (`Read + Seek + Send + Sync + 'static`):
    - Fetches aligned `RANGE_WINDOW_BYTES` (`256 KiB`) HTTP `206 Partial Content` slices into a bounded `DEFAULT_RANGE_CACHE_WINDOWS` (`24` windows = `6 MiB`) LRU RAM cache with in-flight deduplication and sequential next-window prefetch.
    - Immediately rejects `200 OK` responses before downloading the full payload (`RangeStreamError::RangeNotSupported`) and rejects malformed `Content-Range` headers.
    - Cancels in-flight HTTP requests immediately on `StreamCancellation::cancel()` or drop of the last `ActiveRangeStreamLifecycle` handle, and supports `clone_reset_cursor()` sharing the warm cache for decoder retries.
  - Retained bounded disk caching (`BoundedFileCache`, `MAX_AUDIO_CACHE_BYTES = 128 MiB`) for smaller tracks with cancellation and automatic HTTP Range fallback on `CacheStreamError::ExceedsLimit`.
- Updated [`desktop/src/main.rs`](file:///F:/Harmonia/desktop/src/main.rs):
  - Added `seek_gen`, `pending_seek_until`, `seek_serial: Arc<tokio::sync::Mutex<()>>`, `active_stream_cancel`, and `player: Option<Arc<rodio::Player>>` to `SharedState`.
  - Routed `!cached && track.file_size > MAX_AUDIO_CACHE_BYTES as i64` (and `CacheStreamError::ExceedsLimit` fallback) through `HttpRangeSource::open` + `open_seekable_decoder_from_range` sharing `configure_seekable_decoder` / `open_seekable_decoder_from_factory`.
  - Cancelled `active_stream_cancel` and bumped `playback_gen` / `seek_gen` in `start_playback_track`, `on_stop_playback` (also clearing `is_loading`), and application shutdown cleanup.
  - Implemented lock-free `dispatch_async_seek` / `dispatch_async_seek_inner`: snapshots `Arc<rodio::Player>` and target position, releases `SharedState` lock immediately, sets `pending_seek_until` (preventing 200ms timer UI snapback), serializes seeks off-lock via `seek_serial.lock().await`, skips stale `(playback_gen, seek_gen)` entries before calling `player.try_seek(...)` inside `spawn_blocking`, and validates generation tags before clearing `pending_seek_until` or reporting errors.

### Verification

- Added 7 unit tests in `desktop/src/streaming.rs` covering `parse_content_range`, HTTP 206 near-EOF/backward seeks & EOF handling, bounded LRU eviction (6 MiB RAM bound), sequential next-window prefetch, immediate rejection of `200 OK` / malformed `Content-Range`, prompt in-flight cancellation, and small-track disk caching.
- Added 3 integration tests in `desktop/src/main.rs` (`mod player_and_library_tests`) verifying `open_seekable_decoder_from_range` WAV & CBR MP3 seeking over mock HTTP 206 without full download, `dispatch_async_seek_inner` off-lock execution (`state.try_lock().is_ok()` while stalled) + `seek_gen` ordering, and immediate cancellation of stalled Range opens.

---

## 6. Post-Final-Edit Verification Results

All checks below ran cleanly after the final source edits in `F:\Harmonia`:

| Suite / Check | Command (`Set-Location F:\Harmonia` unless noted) | Result |
| --- | --- | --- |
| Desktop + Shared Tests | `cargo test --locked --offline -p harmonia-desktop -p harmonia-shared` | **harmonia-desktop:** `47 passed, 0 failed, 1 ignored` (`benchmark_desktop_play_subsystems`); **harmonia-shared:** `12 passed, 0 failed` |
| Android Rust + Slint UI Tests | `Set-Location F:\Harmonia\android; cargo test --locked --offline` | **lib:** `10 passed, 0 failed`; **android_core_tests:** `17 passed, 0 failed`; **android_ui_listview_tests:** `1 passed, 0 failed` |
| Android Kotlin Unit Tests (Gradle) | `Set-Location F:\Harmonia\android; gradle :app:testDebugUnitTest --offline "-Pharmonia.skipCargoNdk=true" --rerun-tasks` | **BUILD SUCCESSFUL** (`22 actionable tasks: 22 executed`); **HarmoniaPlaybackControllerTest:** `10 tests, 0 skipped, 0 failures, 0 errors` |
| Desktop Clippy (incl. Tests) | `cargo clippy --tests --locked --offline -p harmonia-desktop -- --no-deps` | Exited `0` (`0` errors; 21 pre-existing/style lints) |
| Android Clippy (incl. Tests) | `Set-Location F:\Harmonia\android; cargo clippy --tests --locked --offline -- --no-deps` | Exited `0` (`0` errors) |
| Rustfmt Check (New/Formatted Files) | `rustfmt --edition 2021 --check desktop\src\streaming.rs android\tests\android_ui_listview_tests.rs` | Exited `0` (clean) |

*(Note: `server` crate tests were listed only with `cargo test --locked --offline -p harmonia -- --list`; no server source or production database was modified or exercised.)*

---

## 7. Build Restrictions & Production Preservation Confirmation

- **No application builds performed:** Verified timestamps remain unchanged on pre-existing build outputs:
  - `F:\Harmonia\target-staged\debug\harmonia.exe` (`27.11.2026 8:15:35`)
  - `F:\Harmonia\target-staged\debug\harmonia-desktop.exe` (`30.11.2026 22:21:28`)
  - `F:\Harmonia\target-staged\debug\harmonia-android-preview.exe` (`01.12.2026 0:08:33`)
  - `F:\Harmonia\android\app\build\outputs\apk\debug\app-debug.apk` (`01.12.2026 0:10:53`)
- **Production environment untouched:** No edits were made to `F:\Harmonia\server\`, `F:\Harmonia\server\config.toml`, `F:\Harmonia\data\harmonia.db`, `F:\Harmonia\music\`, `F:\Harmonia\cache\`, Tailscale configuration, or device pairing credentials/secrets.
