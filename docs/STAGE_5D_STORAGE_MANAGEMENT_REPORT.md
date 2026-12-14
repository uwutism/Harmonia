# Harmonia Stage 5D — Storage Management & Download Control Report

**Date:** 2026-12-09  
**Workspace:** `F:\Harmonia`  
**Status:** **PASS WITH LIMITATIONS** (all Rust, Kotlin, and Cargo NDK builds/tests passed and all 13 protected baselines verified; physical device `adb install` and on-device manual UI walkthrough were not performed per production/device safety constraints)

---

## 1. Executive Summary

Implemented complete Stage 5D Storage Management & Download Control for **Harmonia Android Full** (`dev.harmonia.android`), integrating with Stage 5A permanent downloads, Stage 5B temporary streaming cache, and artwork caching while keeping **Harmonia Android Lite** (`dev.harmonia.android.lite`) strictly isolated and local-only.

---

## 2. Initial Architecture Audit Findings

- **Storage Layout:**
  - Permanent Downloads (`android/src/downloads.rs`): `<app_data_dir>/downloads/` (`files/`, `tmp/*.part`, atomic `index.json`).
  - Temporary Streaming Cache (`android/src/stream_cache.rs`): `<app_cache_dir>/stream_cache/` (`blocks/<dir_name>/<block_idx>.blk`, atomic `index.json`, `256 KiB` blocks, `256 MiB` default cap, `active_pins`).
  - Artwork & Snapshot Cache (`android/src/cache.rs`): `<app_cache_dir>/artwork/` (`64 MiB` LRU cap), plus `<app_cache_dir>/library_snapshot.json` and `playlists_snapshot.json`.
- **Gaps Identified & Resolved:**
  1. `StreamCache.max_bytes` was immutable (`u64`); converted to `AtomicU64` with `set_max_bytes` + `AppPreferences.stream_cache_max_bytes`.
  2. `LocalCache::clear_all()` previously deleted `library_snapshot.json` and `playlists_snapshot.json` alongside `artwork/`; added `LocalCache::clear_artwork_cache()` to clear `artwork/` only.
  3. `on_clear_downloads` previously looped synchronously on the UI thread without confirmation or active-playback protection; added `DownloadManager::remove_downloads_batch` / `remove_all_downloads_safe` with `active_track_id` protection, background execution, and confirmation dialogs.
  4. `StreamCache::clear_all()` had no UI trigger; wired into Stage 5D Storage Management while preserving pinned active `StreamSession`s.

---

## 3. Files Changed

- **Backend & Wiring (`F:\Harmonia\android\src\`):**
  - `downloads.rs`: `DownloadStorageBreakdown`, `BatchRemoveResult`, `DownloadReconcileReport`, `storage_breakdown()`, `remove_downloads_batch()`, `remove_all_downloads_safe()`, `reconcile()`.
  - `stream_cache.rs`: `AtomicU64` `max_bytes`, `MIN_STREAM_CACHE_BYTES` (`32 MiB`), `MAX_STREAM_CACHE_BYTES` (`2048 MiB`), `max_bytes()`, `set_max_bytes()`, `StreamCacheReconcileReport`, `reconcile()`.
  - `cache.rs`: `artwork_stats()`, `clear_artwork_cache()`.
  - `i18n.rs`: `AppPreferences.stream_cache_max_bytes`, `format_bytes_human()`, RU/EN `UiStrings` (`storage_*`).
  - `lib.rs`: Startup application of `stream_cache_max_bytes`, `sync_storage_ui`, `active_playing_track_id()`, background handlers for single/batch/all download deletion, stream cache clear, artwork cache clear, stream cache limit selection, and storage reconciliation (`#[cfg(not(feature = "lite"))]`).
- **UI (`F:\Harmonia\android\ui\`):**
  - `types.slint`: `DownloadedTrackItem`, `StreamCacheLimitOption`.
  - `strings.slint`: `storage_*` localized properties.
  - `views/settings_view.slint` & `mobile_app.slint`: Storage Management card (overview, limit selector, clear stream/artwork/downloads confirmations, downloaded-tracks list with multi-select & per-track delete, reconcile button).
- **Tests (`F:\Harmonia\android\tests\`):**
  - `stage5d_storage_tests.rs` (new, `#![cfg(not(feature = "lite"))]`).

---

## 4. Backup Location & SHA-256 Manifest

- **Backup Directory:** `F:\Harmonia\backuped_01.12\Stage5D\stage5d_20261209_212508`
- **Manifest:** `F:\Harmonia\backuped_01.12\Stage5D\stage5d_20261209_212508\SHA256_MANIFEST.txt` (`22` entries: `9` backed-up source/UI files + `13` protected baselines; `SHA256_MISMATCH=0`).

---

## 5. Storage Architecture & Accounting Methodology

- **Single Source of Truth without Double-Counting:**
  - `DownloadManager::storage_breakdown()` reports `completed_count`, `completed_bytes`, `temp_bytes` (`.part` files), and `total_bytes` strictly inside `<app_data_dir>/downloads/`.
  - `StreamCache::stats()` reports `total_bytes` strictly inside `<app_cache_dir>/stream_cache/`.
  - `LocalCache::artwork_stats()` reports `(bytes, item_count)` strictly inside `<app_cache_dir>/artwork/`.
  - Total managed storage sums these three disjoint subsystem totals without recursive `app_cache_dir` double-counting and without blocking the UI thread.

---

## 6. Deletion, Active-Playback Safety & Cache-Limit Behavior

- **Active-Playback Protection:**
  - `remove_downloads_batch` and `remove_all_downloads_safe` accept `active_track_id` (`PlaybackStatus != Stopped`). If the currently playing downloaded track is included, it is skipped (`skipped_active = true`) and `storage_active_protected_note` is surfaced in the UI without disrupting playback.
  - `StreamCache::clear_all()` and `StreamCache::evict_if_over_budget()` skip `active_pins` held by active `StreamSession`s.
  - `LocalCache::clear_artwork_cache()` clears only `artwork/` without touching `downloads/`, `stream_cache/`, or offline snapshots (`library_snapshot.json`, `playlists_snapshot.json`).
- **Cache-Limit Configuration:**
  - `StreamCache::set_max_bytes(new_max)` clamps to `[32 MiB, 2048 MiB]` (`MIN_STREAM_CACHE_BYTES`..`MAX_STREAM_CACHE_BYTES`), persists `AppPreferences.stream_cache_max_bytes`, and triggers `evict_if_over_budget()` immediately while protecting pinned sessions.
- **Reconciliation:**
  - `DownloadManager::reconcile()` and `StreamCache::reconcile()` compare managed directories (`downloads/files/`, `downloads/tmp/`, `stream_cache/blocks/`) against their respective `index.json` metadata, reclaiming orphaned files/directories and cleaning/flagging stale metadata strictly within Harmonia-managed directories.

---

## 7. UI Implementation Details (`settings_view.slint`, `mobile_app.slint`)

- Preserves Harmonia's dark graphite + restrained blue Liquid Glass design.
- **Full edition (`!root.is-lite`):** Storage Overview (`storage-total-summary`, `storage-downloads-summary`, `storage-stream-cache-summary`, `storage-artwork-cache-summary`), `StreamCacheLimitOption` selector (`64..1024 MB`), Clear Stream Cache & Clear All Downloads with confirmation dialogs (showing count & total size), Reconcile Storage action, and `downloaded-tracks` list with title, artist, album, size, quality, status, `is_playing` badge, individual delete, and multi-select + Delete Selected.
- **Lite edition (`root.is-lite`):** Server-dependent download and stream cache sections remain hidden and compiled out (`#[cfg(not(feature = "lite"))]`); only Artwork Cache management is shown, leaving Lite's SAF local music folder untouched.

---

## 8. Tests Performed & Exact Results

- **Stage 5D Rust Integration Tests (`stage5d_storage_tests.rs`):** **6 passed, 0 failed**
  - `disjoint_storage_breakdown_and_zero_double_counting`
  - `download_batch_and_clear_all_protect_active_playback`
  - `stream_cache_dynamic_limit_clamps_evicts_and_preserves_pinned_on_clear`
  - `clear_artwork_cache_preserves_snapshots_and_downloads`
  - `reconcile_cleans_orphans_strictly_inside_managed_dirs`
  - `preferences_and_downloads_persist_across_restart`
- **Full Android Rust Suite (`cargo test --manifest-path F:\Harmonia\android\Cargo.toml --locked --offline`):** **52 passed, 0 failed** (`lib` 11, `android_core_tests` 17, `android_ui_listview_tests` 2, `stage5a_download_tests` 5, `stage5b_stream_cache_tests` 9, `stage5c_stream_quality_tests` 2, `stage5d_storage_tests` 6).
- **Lite Android Rust Suite (`--features lite --lib --test lite_integration_tests --test android_ui_listview_tests --locked --offline`):** **22 passed, 0 failed** (`lib` 15, `android_ui_listview_tests` 2, `lite_integration_tests` 5).
- **Android Kotlin Unit Tests (`:app:testFullDebugUnitTest :app:testLiteDebugUnitTest "-Pharmonia.skipCargoNdk=true" --offline --rerun-tasks`):**
  - `testFullDebugUnitTest`: **24 passed, 0 failed, 0 skipped** (`HarmoniaPlaybackControllerTest` 17, `HarmoniaWindowInsetsHelperTest` 2, `SafMusicScannerTest` 5).
  - `testLiteDebugUnitTest`: **24 passed, 0 failed, 0 skipped**.

---

## 9. Build Output Paths & SHA-256 Hashes

- **Stage 5D Android Full APK (`:app:assembleFullDebug --offline`):**
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5D\app-full-debug.apk` (`153,234,744` bytes, SHA-256 `1A64727D8011E9D018B644C8DB2F691750807CCDE515861B63912903BA3262F4`; contains `lib/arm64-v8a/libharmonia_android.so` `77,198,408` bytes compiled via `:app:cargoNdkFullDebug`).
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5D\output-metadata.json` (`413` bytes, SHA-256 `AC053A7BE77E6F84ECEFA773574D5DD1F71C39CE62F6EA31206A4AA4371788A3`).
  - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\Stage5D\SHA256_MANIFEST.txt`.

---

## 10. Known Limitations, Inherited Items & Production Safety Confirmation

- **Known Limitations:** Physical device installation (`adb install`) and live on-device UI interaction were not executed per task safety rules.
- **Inherited Items from Stages 5A–5C:** `StreamCache` and `DownloadManager` remain `#[cfg(not(feature = "lite"))]` in Android Full; server `Stage5A`/`5B`/`5C` binaries remain separate in `F:\Harmonia\builded_by_gemi_08.12\Server\`.
- **Production Safety Confirmation:** Verified `BASELINE_MISMATCH=0` across all 13 protected baselines (`target-staged\debug\harmonia.exe`, `data\harmonia.db`, `server\config.toml`, `Harmonia Desktop Server\Desktop\harmonia-desktop.exe`, `Harmonia Android Lite\Android\harmonia-android-lite-debug.apk`, `Harmonia Android Full\Android\harmonia-android-debug.apk`, `Stage5A`/`5B`/`5C` APKs and server binaries, and `Server\harmonia.exe`). No production data, configuration, or original music files (`D:\harmonia\music`, `F:\Harmonia\music`) were modified or deleted.
