# Harmonia — Desktop Lite Implementation Report (Part 2)

**Date:** 2026-12-08  
**Workspace:** `F:\Harmonia`  
**Output Directory:** `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop`  
**Backup Directory:** `F:\Harmonia\backuped_01.12\desktop_lite_20261208_101236`  

---

## 1. Architecture Decisions

- **Feature-Gated Standalone Edition (`lite`):** Implemented **Harmonia Desktop Lite** using a dedicated Cargo feature `lite` (`desktop/Cargo.toml`: `lite = ["dep:lofty", "dep:walkdir", "dep:serde"]`), keeping the default **Desktop Client** and `--features embedded-server` **Desktop Server** builds completely intact without duplicating the Desktop source tree.
- **Zero Server / Network Initialization:** Under `#[cfg(feature = "lite")]`, Desktop Lite never initializes `embedded_server`, `startup_connect_timer`, `start_desktop_ws_sync`, keyring token loading, the `http://100.78.60.25:8083` default server URL, or HTTP artwork/audio fetching.

---

## 2. Server-Only Functionality Removed

- **UI Gating (`desktop/ui/` via `App.is_lite: bool`):**
  - `sidebar.slint`: hides the `Devices` navigation tab (tab 5) and bottom server connection footer strip.
  - `top_bar.slint`: hides `status-chip` (server online/offline badge) and `connect-btn`.
  - `settings_view.slint`: hides the entire "Server Connection" `GlassPanel` (`server-url`, `api-token`, `discover-servers`, `connect/disconnect`, `discovered-servers`) and enables `scan-library`, `apply-folder-and-scan`, and `save-library-folder-only` without requiring `connected`.
  - `home_view.slint`, `albums_view.slint`, `artists_view.slint`, `tracks_view.slint`, `playlists_view.slint`, `search_view.slint`: replace server connection prompts / `connect_to_server_cta` with localized Lite library copy (`lite_empty_library_title`, `lite_empty_library_body`, `lite_select_folder_cta`, `lite_library_subtitle`) and `select-folder-clicked()` opening Settings / folder picker.
  - `app.slint`: disables `DevicesView`, `connect_dialog_open`, `rename_dialog_open`, and `device_delete_dialog_open` (`if !root.is_lite:`).

---

## 3. Local Library, Music Folder, Metadata & Artwork Architecture

- **Module:** `F:\Harmonia\desktop\src\lite_library.rs` (`#![cfg(feature = "lite")]`).
- **Isolated Data Root:** Uses `HARMONIA_LITE_DATA_DIR` if set, otherwise `%LOCALAPPDATA%\Harmonia\DesktopLite` (Windows) / `$XDG_DATA_HOME/harmonia-desktop-lite`. Preferences default to `<lite_data_dir>/preferences.json` unless `HARMONIA_PREFS_PATH` is set.
- **Music Folder & Recursive Scanning:**
  - `scan_music_folder(folder, cache_dir, prev_tracks)` recursively walks directories via `walkdir`, ignoring hidden/system folders and filtering supported audio extensions (`flac`, `mp3`, `m4a`, `mp4`, `aac`, `ogg`, `oga`, `wav`), running off the UI thread (`spawn_blocking`).
  - Handles missing/inaccessible directories and corrupt files gracefully without modifying, moving, renaming, or deleting any user music files.
  - Assigns deterministic UUIDs from normalized file paths (`deterministic_track_id`, `deterministic_artist_id`, `deterministic_album_id`) so playlists remain valid across rescans.
- **Metadata & Artwork:**
  - Extracts title, artists (with multi-artist `split_artists` / `artist_credits`), album, album artist, year, track number, disc number, genre, duration, file size, and format via `lofty`.
  - Extracts embedded artwork (`lofty`) or folder covers (`cover/folder/front.{jpg,jpeg,png}`) into `<lite_data_dir>/art_cache/` and serves cached art via `find_cached_artwork` with zero HTTP calls.
  - Persists catalog snapshot (`catalog.json`) for instant offline startup.

---

## 4. Local Playlist & History Persistence

- **Playlists (`playlists.json` + `<lite_data_dir>/playlist_art/`):** Supports `create_playlist`, `rename_playlist`, `delete_playlist`, `add_track`, `remove_track`, `reorder_tracks`, `set_artwork`, `resolve_playlist_detail(&catalog)`, play, and add-to-queue — persisted locally across application restarts.
- **Recently Played (`recently_played.json`):** `record_recently_played`, `load_recently_played`, and `save_recently_played` persist playback history locally without a server.

---

## 5. Direct Local Playback & Seeking

- In `desktop/src/main.rs` (`start_playback_track`), `#[cfg(feature = "lite")]` plays tracks directly from `PathBuf::from(&track.file_path)` via `open_seekable_decoder(&path, &track.file_format)` (`rodio::Decoder::builder().with_seekable(true).with_gapless(true)` reading from `BufReader<File>`).
- Zero HTTP Range requests or `BoundedFileCache` audio downloads; full `try_seek` support on large audio files (`dispatch_async_seek_inner` off the UI thread) with shuffle, repeat, and queue management preserved.

---

## 6. Files Changed & Created

- `F:\Harmonia\desktop\Cargo.toml` — added optional `lofty`, `walkdir`, `serde`, and `[features] lite`
- `F:\Harmonia\desktop\src\lite_library.rs` *(new)* — local scanner, metadata/artwork extraction, JSON catalog, playlists, and recently-played persistence
- `F:\Harmonia\desktop\src\main.rs` — wired `lite_library` startup, folder selection/rescan, local playlists, direct local file playback, and `app.set_is_lite(true)`
- `F:\Harmonia\desktop\src\i18n.rs` & `F:\Harmonia\desktop\ui\strings.slint` — added EN/RU Lite strings (`lite_empty_library_title`, `lite_empty_library_body`, `lite_select_folder_cta`, `lite_library_subtitle`)
- `F:\Harmonia\desktop\ui\app.slint`, `components\sidebar.slint`, `components\top_bar.slint`, `views\settings_view.slint`, `views\home_view.slint`, `views\albums_view.slint`, `views\artists_view.slint`, `views\tracks_view.slint`, `views\playlists_view.slint`, `views\search_view.slint` — gated server-only UI via `is-lite`
- `F:\Harmonia\desktop\tests\lite_integration.rs` *(new)* — focused Desktop Lite integration test suite

---

## 7. Backup & SHA-256 Manifest

**Backup Directory:** `F:\Harmonia\backuped_01.12\desktop_lite_20261208_101236` (`14` backed-up files + `4` baseline hashes, `SHA256_MISMATCH=0`)

Pre-edit baseline hashes from `SHA256_MANIFEST.txt`:
- `Cargo.lock`: `18fde28db2ed6f90de1f403a325c6e2b07537ee9f03bb037a7c354c090b57511`
- `desktop\Cargo.toml`: `7285d001f5113b5b55e26a99fb59bd44357637acf0445fe3a31078b33b9503fe`
- `desktop\src\main.rs`: `beb6d6cf544e6cee2025a7dc30f175a91a03190716a62283beae33b6c544a3df`
- `desktop\src\i18n.rs`: `2e96ce19c3a086be7bdbe44642ea4b13385759bd07ad07f5ba1ce97352030998`
- `builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe`: `3410a6f6bf9a5626012459e4a2f402623265B3F97DECDB3074CBE393B0BEF67D` *(verified untouched)*
- `builded_by_gemi_08.12\Harmonia Desktop Client\Desktop\harmonia-desktop.exe`: `e73cabe82c1c2d252dc0dc70271c555a7bc91e8a195780526ddd9b20aa16a8f5` *(verified untouched)*
- `target-staged\debug\harmonia.exe`: `e0ce1c0653801a13f77c86c8e47c4bafd8bcea3a35af1d4ba487c14ce633fa2c` *(verified untouched)*
- `server\config.toml`: `5f5b6bb5a31527546946bfd6ececb96b4178f9bdcfc22da25f72cd07385ec037` *(verified untouched)*

---

## 8. Tests & Results

1. **`cargo +stable-x86_64-pc-windows-msvc test --manifest-path F:\Harmonia\Cargo.toml --offline -p harmonia-desktop --features lite --test lite_integration`:**
   - `isolated_offline_startup_empty_catalog` — **ok**
   - `missing_dir_handled_gracefully` — **ok**
   - `direct_local_file_seekable_playback` — **ok**
   - `local_search_and_playlist_persistence` — **ok**
   - `recently_played_persistence_and_dedupe` — **ok**
   - `recursive_scan_non_destructive_and_artwork_cache` — **ok**
   - **Total:** `6 passed; 0 failed`.
2. **Non-Regression Compilation Checks:**
   - `cargo +stable-x86_64-pc-windows-msvc check --manifest-path F:\Harmonia\Cargo.toml --offline -p harmonia-desktop` (Desktop Client): **passed (exit 0)**.
   - `cargo +stable-x86_64-pc-windows-msvc check --manifest-path F:\Harmonia\Cargo.toml --offline -p harmonia-desktop --features embedded-server` (Desktop Server): **passed (exit 0)**.
3. **Isolated Smoke Launch (`Harmonia Desktop Lite\Desktop\harmonia-desktop.exe --verify-screenshots` in temp dir with `HARMONIA_NO_KEYRING=1`):**
   - **Exit 0**, verified `Slint Skia (Winit + WGPU Direct3D 12) | d3d12.dll=true dxgi.dll=true`, and rendered all 17 verification screenshots (`v4_01`..`v4_17`) cleanly.

---

## 9. Build Output & Launch Instructions

- **Executable Path:** `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop\harmonia-desktop.exe`
- **Size:** `53,039,104` bytes
- **SHA-256:** `D86511A2549F28983226A1D3A4325712AF12134DFB05BF89D525AE908491BE2A`
- **Launch:** Double-click `harmonia-desktop.exe` directly (no server or terminal required), then select your local **Music Folder** in Settings or from the empty-library prompt.
- **Known Limitations:** Inline audio file tag editing (`on_save_track_metadata`) is a server-side feature and is a no-op in Lite mode so user audio files are never modified.
