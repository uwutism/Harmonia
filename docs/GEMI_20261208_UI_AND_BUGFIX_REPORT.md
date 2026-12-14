# Harmonia — UI Polish, Device Management & Playlist Fixes Report

**Date:** 2026-12-08  
**Workspace:** `F:\Harmonia`  
**Backup Snapshot:** `F:\Harmonia\backuped_01.12\gemi_20261208_20261208_000735` (22 initial files + `android\src\i18n.rs`, `SHA256_MISMATCH=0`)  
**Staged Output Directory:** `F:\Harmonia\builded_by_gemi_08.12`  

---

## 1. Executive Summary

| Area | Status | Summary |
| :--- | :--- | :--- |
| **A1 — Android Now Playing Layout** | **COMPLETE** | Refined portrait stack spacing, slightly reduced max artwork size (`396px` -> `332px`, `0.88 * width`), adjusted `art-slot` stretch (`0.75`), and added a balanced bottom spacer (`vertical-stretch: 0.25`, `max-height: 28px`) so primary transport controls sit higher while preserving `bottom-inset`. |
| **A2 — Android Media Library Tab Capsule** | **COMPLETE** | Removed the double vertical padding (`+ 8px` on `MobileGlassSurface` alongside `padding: 4px` in `lib-tabs-row`) and stretched `LibrarySegTab` to `height: 100%` so the active pill and labels center cleanly without an oversized bottom lip. |
| **A3 — Android Track List & Cards** | **COMPLETE** | Removed the redundant `+ 10px` height offset on `MobileTrackRow`, vertically centered `track-row-inner`, normalized horizontal padding (`12px` / `6px`), and preserved subtle graphite elevation (`glass-card-bg`) and `ListView` virtualization. |
| **B1 — Desktop Artist Page Section Order** | **COMPLETE** | Reordered `ArtistsView` so `artist-albums` (Discography) renders **before** `artist-tracks` while keeping navigation, playback, and album click handlers intact. |
| **B2 — Desktop Track Table Album Alignment** | **COMPLETE** | Added `min-width: 0px; preferred-width: 0px;` and inner horizontal padding (`4px`) to stretching Title and Album columns in both `TracksView` header and `TrackRow` so `horizontal-stretch: 2` / `1` aligns Album columns vertically across all rows and window widths without text/artwork overlap. |
| **C1 & C2 — Revoked Device Deletion (Desktop & Android)** | **COMPLETE** | Added individual delete button (`if dev.is_revoked`) and bulk `"Delete all revoked (N)"` action with confirmation dialogs, busy state, and inline error banners on both Desktop and Android; active devices remain protected and non-deletable. |
| **C3 — Server & Shared Revoked-Device API** | **COMPLETE** | Added `DELETE /api/v1/devices/revoked/{id}` and `DELETE /api/v1/devices/revoked` (operator-token protected, transactional SQLite, `409 CONFLICT` on active devices, `404 NOT_FOUND` on unknown IDs, WebSocket `device.deleted` / `devices.revoked_cleared` events) + `ApiClient::delete_revoked_device` / `delete_all_revoked_devices`. |
| **D — Playlist Creation & Add-to-Playlist (`not found:`)** | **COMPLETE (Client/Shared) / SERVER REBUILD REQUIRED** | Identified primary root cause: running `F:\Harmonia\target-staged\debug\harmonia.exe` (PID `8224`, built `27.11.2026 8:15:35`) predates Stage 3 playlist routes, causing Axum to return empty `404 Not Found` (`SharedError::NotFound("")` -> `"not found: "`). Improved `ApiClient::map_error` 404 parsing, added disconnected error feedback on Desktop & Android, and added tests. **Server binary rebuild & restart is required for live playlist & revoked-device endpoints.** |
| **F — Automated Verification** | **COMPLETE** | All Rust workspace tests (`server`, `shared`, `desktop`), Android Rust tests (`30/30`), Kotlin JUnit tests (`:app:testDebugUnitTest`), and Desktop Skia + Direct3D 12 `--verify-screenshots` verification passed. |
| **G — Dual Application Builds** | **COMPLETE** | Built Desktop Skia + D3D12 Release executable and Android Debug APK (`cargo-ndk` `arm64-v8a` + `x86_64`) into `F:\Harmonia\builded_by_gemi_08.12\`, and restored baseline `app-debug.apk`. |

---

## 2. Root Cause & Implementation Details

### Part A — Android UI Fixes
1. **Now Playing (`F:\Harmonia\android\ui\views\player_sheet.slint`):**
   - Portrait stack `art-slot` previously used `vertical-stretch: 1` with `box: min(parent.width, min(parent.height - 10px, 396px))` and `spacing: 18px`, pushing track info, seekbar, and transport controls to the bottom edge.
   - Updated to `vertical-stretch: 0.75`, `box: min(parent.width * 0.88, min(parent.height - 8px, 332px))`, `spacing: root.is-compact-height ? 9px : 13px`, and added a bottom spacer (`if !root.is-compact-height`, `vertical-stretch: 0.25`, `max-height: 28px`) while keeping `bottom-inset` padding.
2. **Media Library Tab Container (`F:\Harmonia\android\ui\views\library_view.slint`):**
   - `MobileGlassSurface` previously computed `height: max(44px, lib-tabs-row.preferred-height + 8px)` while `lib-tabs-row` already had `padding: 4px`, creating an extra `8px` bottom lip below the `36px` fixed-height `LibrarySegTab` pills.
   - Changed `MobileGlassSurface` height to `max(44px, lib-tabs-row.preferred-height)` and updated `LibrarySegTab` to `height: 100%; min-height: max(36px, lbl.preferred-height + 10px);` with vertically centered `Text`.
3. **Android Track List (`F:\Harmonia\android\ui\components\media_cards.slint`):**
   - Removed the redundant `+ 10px` on `MobileTrackRow` height (`height: max(58px, track-row-inner.preferred-height);`), vertically centered `track-row-inner` (`y: (parent.height - self.height) / 2`), normalized horizontal padding (`padding-left: 12px; padding-right: 6px;`), and applied `HarmoniaTheme.glass-card-bg` consistently with `MobileGlassRim`.

### Part B — Desktop UI Fixes
1. **Artist Page Ordering (`F:\Harmonia\desktop\ui\views\artists_view.slint`):**
   - Moved the `artist-albums` grid section ahead of the `artist-tracks` list inside the Discography & Songs container.
2. **Track Table Album Column (`F:\Harmonia\desktop\ui\components\track_row.slint`, `F:\Harmonia\desktop\ui\views\tracks_view.slint`):**
   - Slint `HorizontalLayout` distributes `horizontal-stretch` proportionally only after minimum/preferred widths; long titles or album strings previously expanded preferred widths and shifted the `Album` column across rows.
   - Added `min-width: 0px; preferred-width: 0px;` on the stretching Title and Album containers in both `TracksView` and `TrackRow` plus `x: 4px; width: max(0px, parent.width - 8px);` on the Album text cell for crisp vertical alignment and ellipsis truncation.

### Part C — Revoked Device Deletion (Server, Shared, Desktop, Android)
- **Server (`F:\Harmonia\server\src\api\mod.rs`, `F:\Harmonia\server\src\api\pairing.rs`):**
  - Registered `DELETE /api/v1/devices/revoked` (`pairing::delete_all_revoked_devices`) and `DELETE /api/v1/devices/revoked/{id}` (`pairing::delete_revoked_device`).
  - Protected by `auth_check` (operator token required; unauthenticated -> `401`, device token -> `403`).
  - Transactional SQLite checks: unknown ID -> `404 NOT_FOUND`, active (`revoked_at IS NULL`) -> `409 CONFLICT`, revoked -> deleted cleanly and broadcasts `device.deleted` or `devices.revoked_cleared`.
- **Shared Client (`F:\Harmonia\shared\src\client.rs`):**
  - Added `ApiClient::delete_revoked_device(&self, id: &str)` and `ApiClient::delete_all_revoked_devices(&self)`.
- **Desktop (`F:\Harmonia\desktop\ui\views\devices_view.slint`, `F:\Harmonia\desktop\ui\app.slint`, `F:\Harmonia\desktop\ui\strings.slint`, `F:\Harmonia\desktop\src\i18n.rs`, `F:\Harmonia\desktop\src\main.rs`):**
  - Added per-row trash button on revoked devices, bulk `"Delete all revoked (N)"` button, `GlassDialog` confirmation prompt, `devices_error` banner, and `on_delete_revoked_device` / `on_delete_all_revoked_devices` handlers that retain UI state on error.
- **Android (`F:\Harmonia\android\ui\views\devices_view.slint`, `F:\Harmonia\android\ui\mobile_app.slint`, `F:\Harmonia\android\ui\strings.slint`, `F:\Harmonia\android\src\i18n.rs`, `F:\Harmonia\android\src\lib.rs`):**
  - Added per-row delete button (`if dev.is_revoked`), bulk `"Delete all revoked (N)"` button, `MobileConfirmDialog` confirmation, `devices-error` banner, and localized EN/RU feedback (including clear `403` message if connected with a device-only token).

### Part D — Playlist Creation & Add-to-Playlist `not found` Investigation
- **Live HTTP Capture Against Running Server (`http://100.78.60.25:8083`, `harmonia.exe` PID `8224`, built `27.11.2026 8:15:35`):**
  - `GET /api/v1/health` -> `HTTP/1.1 200 OK` (`{"pairing_v3":true,"server_id":"9ca58214-fe67-4323-9dd4-0a2e659e10bd","server_name":"Harmonia (UWUPC)","status":"ok","version":"0.1.0"}`)
  - `GET /api/v1/playlists` -> `HTTP/1.1 404 Not Found`, `content-length: 0`
  - `POST /api/v1/playlists` (`{}`) -> `HTTP/1.1 404 Not Found`, `content-length: 0`
  - `POST /api/v1/playlists/00000000-0000-0000-0000-000000000000/tracks` (`{}`) -> `HTTP/1.1 404 Not Found`, `content-length: 0`
- **Diagnosis:** The missing resource is the **server API endpoints themselves** (`/api/v1/playlists*`), because the running binary (`F:\Harmonia\target-staged\debug\harmonia.exe`) predates Stage 3. Axum returns an empty `404 Not Found` before JSON extraction/handlers run, which `ApiClient::map_error` mapped to `SharedError::NotFound("")` (and after our fix, `"not found: endpoint or resource not found (server may need update/restart)"`).
- **Fixes & Contract Verification:**
  - Updated `ApiClient::map_error` (`F:\Harmonia\shared\src\client.rs`) to extract JSON `error`/`message` fields on `404` and return `"endpoint or resource not found (server may need update/restart)"` when the body is empty.
  - Updated `on_submit_playlist_edit` and `on_create_playlist_and_add` in both `F:\Harmonia\android\src\lib.rs` and `F:\Harmonia\desktop\src\main.rs` to display localized offline errors when disconnected instead of silently returning.
  - Built a standalone updated server executable at `F:\Harmonia\builded_by_gemi_08.12\Server\harmonia.exe` and verified it in an isolated temporary instance (`127.0.0.1:18089`):
    - `POST /api/v1/playlists` -> `200 OK` (returns created `Playlist` JSON with `revision: 1`)
    - `GET /api/v1/playlists` -> `200 OK` (returns playlist array)
    - `POST /api/v1/playlists/{id}/tracks` (with missing track UUID) -> `404` (`{"error":"track not found"}`)
    - `DELETE /api/v1/devices/revoked` -> `200 OK` (`{"deleted_count":0,"deleted_ids":[]}`)
- **Required Server Update & Restart Steps (Manual Operator Action):**
  1. Stop the running `harmonia.exe` process (`F:\Harmonia\target-staged\debug\harmonia.exe`, PID `8224`) cleanly.
  2. Back up `F:\Harmonia\target-staged\debug\harmonia.exe` and `F:\Harmonia\data\harmonia.db`.
  3. Copy `F:\Harmonia\builded_by_gemi_08.12\Server\harmonia.exe` to your deployment target (e.g., `F:\Harmonia\target-staged\debug\harmonia.exe` or your production service path).
  4. Start the new `harmonia.exe` with `F:\Harmonia\server\config.toml` (database migrations including `0009` playlists revision support run automatically on startup).
  5. Verify `GET http://100.78.60.25:8083/api/v1/playlists` with Bearer auth returns `200 OK` (`[]` or playlist list) instead of `404 Not Found`.

---

## 3. Verification Results

### Workspace Tests (`cargo +stable-x86_64-pc-windows-msvc test --manifest-path F:\Harmonia\Cargo.toml --locked --offline`)
- `harmonia` lib unit tests: `9 passed; 0 failed`
- `harmonia` bin unit tests: `9 passed; 0 failed`
- `harmonia` `integration_tests` (includes `revoked_device_deletion_single_bulk_guards_and_auth` covering all 7 Part C3 cases): `29 passed; 0 failed`
- `harmonia` `recursive_import_tests`: `9 passed; 0 failed`
- `harmonia` `scanner_benchmark`: `0 passed; 0 failed; 2 ignored`
- `harmonia` `stage2_library_tests`: `6 passed; 0 failed`
- `harmonia` `stage3_playlist_tests`: `3 passed; 0 failed`
- `harmonia-desktop` unit tests (includes `desktop_ui_layout_and_device_delete_invariants`): `57 passed; 0 failed; 1 ignored`
- `harmonia-shared` unit tests (includes `not_found_error_mapping_and_revoked_device_delete_routes`): `21 passed; 0 failed`

### Android Tests
- `cargo test --manifest-path F:\Harmonia\android\Cargo.toml --locked --offline`:
  - `harmonia-android` lib unit tests: `11 passed; 0 failed`
  - `android_core_tests`: `17 passed; 0 failed`
  - `android_ui_listview_tests`: `2 passed; 0 failed`
  - Total Rust Android tests: `30 passed; 0 failed`
- `gradle.bat -p F:\Harmonia\android :app:testDebugUnitTest --offline`: `BUILD SUCCESSFUL` (22 tasks up-to-date)

### Desktop Skia + Direct3D 12 Runtime Check
- Executed `F:\Harmonia\builded_by_gemi_08.12\Desktop\harmonia-desktop.exe --verify-screenshots` with isolated `HARMONIA_PREFS_PATH`:
  - Verified log: `[harmonia-desktop] backend selector configured: policy=skia (winit+d3d12)`
  - Verified log: `[harmonia-desktop] active renderer verified: Slint Skia (Winit + WGPU Direct3D 12) | d3d12.dll=true dxgi.dll=true d3d11.dll=false opengl32.dll=true vulkan-1.dll=false`

---

## 4. Staged Build Artifacts (`F:\Harmonia\builded_by_gemi_08.12`)

| Platform | Artifact Path | Size (Bytes) | SHA-256 | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Desktop (Windows x64 MSVC)** | `F:\Harmonia\builded_by_gemi_08.12\Desktop\harmonia-desktop.exe` | `52,340,224` | `E73CABE82C1C2D252DC0DC70271C555A7BC91E8A195780526DDD9B20AA16A8F5` | Built with `cargo +stable-x86_64-pc-windows-msvc build --release --locked --offline -p harmonia-desktop` (Slint 1.19.1 Skia + WGPU D3D12). |
| **Android (APK)** | `F:\Harmonia\builded_by_gemi_08.12\Android\harmonia-android-debug.apk` | `154,435,463` | `18B7275ABE8EF5A23451E1021249BA26DC273C3788273EE4C5FD09B35135A786` | Built with `gradle.bat :app:assembleDebug --offline "-Pharmonia.abis=arm64-v8a,x86_64"` (`cargoNdkDebug`). Contains `lib/arm64-v8a/libharmonia_android.so` (`70,206,984` bytes) and `lib/x86_64/libharmonia_android.so` (`81,673,184` bytes). |
| **Server (Windows x64 MSVC)** | `F:\Harmonia\builded_by_gemi_08.12\Server\harmonia.exe` | `11,185,152` | `E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C` | Built with `cargo +stable-x86_64-pc-windows-msvc build --release --locked --offline -p harmonia`. Verified in isolated smoke test on `127.0.0.1:18089`; live `F:\Harmonia\target-staged\debug\harmonia.exe` left untouched. |

Baseline `F:\Harmonia\android\app\build\outputs\apk\debug\app-debug.apk` was restored after staging (`SHA-256`: `94E148F510764C505E09AAA405F5295E9CE252F2F0F3D9F7B792FA32AD72521A`).
