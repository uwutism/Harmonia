# Harmonia Stage 5B — Smart Temporary Streaming Cache & Partial Downloads Report

**Date:** 2026-12-09  
**Workspace:** `F:\Harmonia`  
**Backup:** `F:\Harmonia\backuped_01.12\stage5b_stream_cache_20261209_180718` (`8` backed-up files + `8` protected baselines in `SHA256_MANIFEST.txt`, `SHA256_MISMATCH=0`)

---

## 1. Initial Architecture Findings

- **Android Playback (`android/src/playback.rs`, `HarmoniaAudioService.kt`):**
  - `HttpRangeMediaSource` in `playback.rs` previously used a `64 KiB` probe and `256 KiB` single in-memory sliding window (`RANGE_WINDOW_BYTES = 262_144`), while live Android playback passed `http://.../api/v1/stream/{track_id}` directly to `MediaPlayer.setDataSource(ctx, uri, headers)` with no persistent partial range cache across seeks or replays.
  - `minSdk = 26` (`compileSdk = 34`, `targetSdk = 34`) natively supports `android.media.MediaDataSource` (API 23+) with zero new Gradle or Rust dependencies.
- **Server & Desktop (`server/src/api/mod.rs`, `desktop/src/streaming.rs`):**
  - `/api/v1/stream/{track_id}` already emitted `Accept-Ranges: bytes`, `Content-Range`, `Content-Length`, and `416 Range Not Satisfiable`, but lacked `ETag` on `200`/`206` responses.
  - Desktop `streaming.rs` uses `BoundedFileCache` (`<= 128 MiB`) and `HttpRangeSource` (`> 128 MiB`) without reading `ETag`, so adding `ETag` on `/api/v1/stream/{track_id}` is 100% backwards-compatible.

---

## 2. Cache Architecture & Storage Separation

- **Isolated Temporary Stream Cache:** `<app_cache_dir>/stream_cache/` (`blocks/<safe_track_id>/<block_idx>.blk` + atomic `index.json`), gated `#[cfg(not(feature = "lite"))]`, initialized in `android/src/lib.rs`.
- **Strict Separation:**
  1. Original user music files (`music/`, SAF folders) — untouched.
  2. Stage 5A permanent downloads (`<app_data_dir>/downloads/`) — untouched by stream cache eviction/cleanup.
  3. Stage 5B temporary streaming cache (`<app_cache_dir>/stream_cache/`).
  4. Artwork cache (`<app_cache_dir>/artwork/`) — separate.
  5. Application metadata/databases — separate.

---

## 3. Range Block Size, HTTP Range Behavior & Metadata Format

- **Block Size:** Fixed `256 KiB` (`262_144` bytes, matching `RANGE_WINDOW_BYTES`) written atomically via `.tmp` + `rename` into `<block_idx>.blk` files.
- **HTTP Range Behavior (`android/src/stream_cache.rs`):**
  - Handles `206 Partial Content` (validates `Content-Range` start/end/total and `Content-Length`), `200 OK` fallback when Range is unsupported, invalid `Content-Range` rejection, `416 Range Not Satisfiable`, `401`/`403` authentication errors, and truncated-body / network interruption recovery.
  - Server (`server/src/api/mod.rs::stream_track`) now emits `ETag` (via `transcode::source_stamp` + `transcode::build_etag` and `streaming::stream_file_with_options`) on `200` and `206` responses.
- **Metadata Format (`index.json`):**
  - Written atomically via `.tmp` + `sync_all()` + `rename`.
  - Tracks per-entry `track_id` (sanitized against path traversal), `total_size`, `etag`, `last_modified`, cached block indices/sizes, and `last_accessed` timestamp. Never persists bearer tokens.
  - Survives restarts; corrupt `index.json` recovers cleanly without touching `downloads/`.

---

## 4. Request Coalescing, Eviction & Cache Invalidation

- **Request Coalescing:** Per-`(track_id, block_idx)` `InFlightBlock` (`Mutex` + `Condvar`) deduplicates concurrent reads for the same missing block into a single upstream HTTP `Range` request.
- **Eviction Policy:** Bounded LRU eviction (default `256 MiB` configurable cap). Active `StreamSession`s hold an `active_pins` refcount pin so active playback data is never evicted; `StreamSession::close()` releases the pin and runs `evict_if_over_budget()` on unpinned entries sorted by `last_accessed`. Stage 5A permanent downloads are never evicted.
- **Cache Invalidation:** Upstream `ETag`, `Last-Modified`, and `total_size` are checked on session open/fetch; any mismatch purges stale cached blocks for that track and restarts cleanly.

---

## 5. Seeking, Generation Protection & Playback Source Priority

- **Android `MediaDataSource` Integration (`HarmoniaMediaDataSource.kt`, `HarmoniaAudioService.kt`, `HarmoniaPlaybackController.kt`, `HarmoniaBridge.kt`, `android/src/bridge.rs`):**
  - Remote `http://`/`https://` tracks (when `!HarmoniaBridge.isLiteBuild() && trackId.isNotBlank()`) open a Rust stream-cache session via `nativeStreamOpen` and play through `HarmoniaMediaDataSource` (`mp.setDataSource(ds)`), with `nativeStreamSize`, `nativeStreamReadAt`, and `nativeStreamClose` (`JByteArray::set_region`).
  - `HarmoniaMediaDataSource` handles `size == 0` -> `0`, `position >= totalLen` -> `-1` (EOF), and idempotent `close()`.
  - Monotonic `AtomicU64` generation IDs (`streamGeneration` in Kotlin + `stream_session_advance_gen` / `gen` check in Rust) immediately abort stale reads/seeks on superseded seeks or track switches.
- **Playback Source Priority (`playback::resolve_platform_play_target` & `HarmoniaAudioService`):**
  1. Stage 5A permanent downloads (`file://<path>`) — played directly via `mp.setDataSource(filePath)`.
  2. Stage 5B temporary streaming cache (`HarmoniaMediaDataSource` over `stream_cache`) for remote tracks.
  3. Offline fallback serves valid cached blocks if present and reports missing data when uncached (never marking partial stream cache as a Stage 5A permanent download).
  4. Android Lite (`content://`) — remains completely direct and isolated.

---

## 6. Performance Measurements

Measured in `stage5b_stream_cache_tests::partial_block_range_hit_miss_and_replay_benchmark` (`768 KiB` track, `256 KiB` blocks):
- **First play (cold block 0):** `103,948 µs` (`103.9 ms`)
- **Replay (warm block 0 + block 2):** `830 µs` (`0.83 ms`)
- **Cold seek (block 2):** `25,508 µs` (`25.5 ms`)
- **Warm seek (block 2):** `643 µs` (`0.64 ms`)
- **HTTP requests:** `2` total on first pass (`0` on replay)
- **Bytes transferred:** `524,288` B
- **Cache hits / misses:** `3 / 2` (`60.0%` hit rate across cold+warm pass)
- **Cache size:** `524,288` B

---

## 7. Files Changed

- **Server (`F:\Harmonia\server\`):**
  - `src/api/mod.rs` (`ETag` on `stream_track`)
  - `tests/integration_tests.rs` (`stream_track_emits_etag_on_200_and_206_and_updates_on_source_change`)
- **Android Rust (`F:\Harmonia\android\`):**
  - `src/stream_cache.rs` (new, `#[cfg(not(feature = "lite"))]`)
  - `src/lib.rs` (init `StreamCache` at `<app_cache_dir>/stream_cache/`)
  - `src/bridge.rs` (JNI `nativeStreamOpen`/`Size`/`ReadAt`/`Close`, `#[cfg(not(feature = "lite"))]`)
  - `tests/stage5b_stream_cache_tests.rs` (new)
- **Android Kotlin (`F:\Harmonia\android\app\src\`):**
  - `main/java/dev/harmonia/android/HarmoniaMediaDataSource.kt` (new)
  - `main/java/dev/harmonia/android/HarmoniaBridge.kt`
  - `main/java/dev/harmonia/android/HarmoniaPlaybackController.kt`
  - `main/java/dev/harmonia/android/HarmoniaAudioService.kt`
  - `test/java/dev/harmonia/android/HarmoniaPlaybackControllerTest.kt`

---

## 8. Tests & Results

- **Server Rust Tests (`--locked --offline`):**
  - `integration_tests`: **30 passed, 0 failed**
  - `stage5a_download_tests`: **4 passed, 0 failed**
- **Desktop Rust Tests (`+stable-x86_64-pc-windows-msvc --locked --offline`):**
  - `streaming::tests`: **9 passed, 0 failed**
- **Android Rust Tests (`--locked --offline`):**
  - Full: **44 passed, 0 failed** (`lib` 11, `android_core_tests` 17, `android_ui_listview_tests` 2, `stage5a_download_tests` 5, `stage5b_stream_cache_tests` 9)
  - Lite (`--features lite --lib --test lite_integration_tests --test android_ui_listview_tests`): **22 passed, 0 failed** (`lib` 15, `android_ui_listview_tests` 2, `lite_integration_tests` 5)
- **Android Kotlin Unit Tests (`:app:testFullDebugUnitTest :app:testLiteDebugUnitTest "-Pharmonia.skipCargoNdk=true" --offline --rerun-tasks`):**
  - `testFullDebugUnitTest`: **21 passed, 0 failed, 0 skipped** (`HarmoniaPlaybackControllerTest` 14, `HarmoniaWindowInsetsHelperTest` 2, `SafMusicScannerTest` 5)
  - `testLiteDebugUnitTest`: **21 passed, 0 failed, 0 skipped**

---

## 9. Build Outputs & Protected Baseline Verification

- **Stage 5B Android Full APK (`:app:assembleFullDebug --offline`):**
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5B\app-full-debug.apk` (`149,803,624` bytes, SHA-256 `C5997C37C066888163DDB8EBB81185D6526B8F52FEEF5568128B9888ED895209`; contains `lib/arm64-v8a/libharmonia_android.so` `73,767,288` bytes)
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5B\output-metadata.json` (`413` bytes, SHA-256 `AC053A7BE77E6F84ECEFA773574D5DD1F71C39CE62F6EA31206A4AA4371788A3`)
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5B\SHA256_MANIFEST.txt`
- **Stage 5B Server Binary:**
  - `F:\Harmonia\builded_by_gemi_08.12\Server\Stage5B\harmonia.exe` (`204,623,547` bytes, SHA-256 `6BCC72A4219CBE56B51DCDA62AFD1104F80A5C5B3D793E34B0966C26B7959932`)
- **Protected Baselines (`BASELINE_MISMATCH=0`):**
  - All 8 protected baselines (`target-staged\debug\harmonia.exe`, `data\harmonia.db`, `server\config.toml`, `Harmonia Desktop Server\Desktop\harmonia-desktop.exe`, `Harmonia Android Lite\Android\harmonia-android-lite-debug.apk`, `Harmonia Android Full\Android\harmonia-android-debug.apk`, `Harmonia Android Full\Android\Stage5A\app-full-debug.apk`, `Server\Stage5A\harmonia.exe`) verified unchanged.

---

## 10. Known Limitations & Remaining Work (Stages 5C–5D)

- **Physical Device Installation:** In accordance with project safety constraints, the Stage 5B APK and server binary were not deployed or installed onto a physical Android device or production server.
- **Container Seeking:** Android `MediaPlayer` handles container/codec seeking natively through `MediaDataSource.readAt(position, ...)` + `getSize()`; formats with non-linear or missing seek tables depend on `MediaPlayer`'s own probe reads.
- **Stage 5C (Deferred):** Streaming quality selector and Wi-Fi/mobile streaming profiles.
- **Stage 5D (Deferred):** Full Storage Management UI screen.
