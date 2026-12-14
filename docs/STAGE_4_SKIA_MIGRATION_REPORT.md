# Harmonia Stage 4 — Desktop Skia Migration & Liquid Glass Redesign Report

**Date:** 2026-12-04  
**Workspace:** `F:\Harmonia`  
**Toolchain:** `stable-x86_64-pc-windows-msvc`  
**Target / Output Directory:** `F:\Harmonia\builded_by_qwen\Desktop_Skia`  
**Overall Migration Status:** **COMPLETE** (with explicitly scoped runtime notes in Sections 8 & 11)

---

## Executive Requirement Matrix

| Requirement | Status | Verification Summary |
| --- | --- | --- |
| Mandatory initial inspection & safety constraints | COMPLETE | Inspected POC report, `Cargo.toml`/`Cargo.lock`, renderer internals, theme/components, and verification harness before editing; zero production, server, DB, Android, or prior-build mutations. |
| Verified timestamped SHA-256 backup | COMPLETE | 29 pre-edit files backed up to `F:\Harmonia\backuped_01.12\stage4_skia_migration_20261204_141200\` with verified `SHA256_MANIFEST.txt`. |
| Desktop renderer migration (`Slint 1.19.1`, Skia + WGPU 30 + Direct3D 12, fail-loud guard) | COMPLETE | Enforced via [renderer.rs](file:///F:/Harmonia/desktop/src/renderer.rs) (`BackendSelector::new().backend_name("winit").renderer_name("skia").require_d3d()`), `RenderingSetup` guard, post-show Win32 PE module verification (`d3d12.dll=true`, `dxgi.dll=true`), and explicit diagnostic logs. |
| Explicit FemtoVG runtime fallback (`--femtovg` / `SLINT_BACKEND=winit-femtovg`) | COMPLETE | Verified both CLI `--femtovg` and `SLINT_BACKEND=winit-femtovg` launch cleanly (`exit_code=0`) with `FemtoVG renderer with OpenGL backend` & `NativeOpenGL`. |
| Centralized Liquid Glass material system | COMPLETE | Replaced opaque/bordered tokens in [theme.slint](file:///F:/Harmonia/desktop/ui/theme.slint), [glass_panel.slint](file:///F:/Harmonia/desktop/ui/components/glass_panel.slint), and `apply_theme_to_desktop_window` in [main.rs](file:///F:/Harmonia/desktop/src/main.rs). Zero green UI accents; Soft Blue (`#78BFE8`) default preserved. |
| Redesign Desktop shell, components & views + preserve features | COMPLETE | Floating `GlassTopBar`, floating full-width `GlassPlayer` over scrollable Stage & `GlassQueuePanel`, updated components/views, preserved theme editor, RU/EN switching, pairing/QR, queue, shuffle/repeat, search, and playlists. |
| Checks, unit tests, static checks, multi-resolution & feature verification | COMPLETE | `cargo check` (exit 0), `56 passed; 0 failed; 1 ignored` unit tests, `rustfmt --check renderer.rs` (exit 0), `cargo clippy` (exit 0), `--verify-screenshots` across `3840x2160`, `2560x1440`, `1920x1080`, `1600x900`, `1366x768`, `1280x720`, `--noblur`, `140 MiB` sparse WAV `HTTP 206` Range playback, and isolated `HARMONIA_PREFS_PATH` persistence. |
| Production Skia Release build (`builded_by_qwen\Desktop_Skia\release\`) | COMPLETE | Built `F:\Harmonia\builded_by_qwen\Desktop_Skia\release\harmonia-desktop.exe` (`52,244,992` bytes, SHA-256 `C5D43A9F...985DB`) without touching `Desktop\`, `SkiaPOC\`, or `target-staged\`. |

---

## 1. Backup Path and SHA-256 Verification

- **Backup Directory:** `F:\Harmonia\backuped_01.12\stage4_skia_migration_20261204_141200\`
- **Manifest:** `F:\Harmonia\backuped_01.12\stage4_skia_migration_20261204_141200\SHA256_MANIFEST.txt` (29 files preserved with full relative paths, SHA-256 verified against originals prior to any edits).
- **Earlier Backups Preserved:** `F:\Harmonia\backuped_01.12\skia_poc_20261204_093000\` and all prior snapshots were left untouched.

Selected key backup hashes from `SHA256_MANIFEST.txt`:

| Relative Path | Original Pre-Stage-4 SHA-256 |
| --- | --- |
| `desktop\Cargo.toml` | `BDE253C7072345960FF933AAB808D16883192BED9EA9CF2EF46139401A335F3E` (unchanged) |
| `Cargo.lock` | `6451D85FECC4ECB7938DC280773C87B5AD27AF67358200106D472435C3F7DF67` (unchanged) |
| `desktop\src\main.rs` | `91CC5F82521FDE32094BCE386951A61B14F14D5DF1B3B475812F1B707B042688` |
| `desktop\ui\theme.slint` | `7E97FB98CBDB64280E6FD10E4F3904548616B48FD636162DF4CC04DF3301CCBE` |
| `desktop\ui\app.slint` | `47FFF2B825A14F1563E14182301D510581B39C6FC4D934DD78D22D279230B4AF` |

---

## 2. Files Changed

Zero files were altered in `server/`, `shared/`, `android/`, `desktop/Cargo.toml`, `Cargo.lock`, `target-staged/`, or `music/`. One new Rust module (`desktop/src/renderer.rs`) was added cleanly using existing Slint `1.19.1` APIs (`BackendSelector`, `RenderingNotifier`, `GraphicsAPI`, and Win32 `GetModuleHandleW`).

| Status | File | Size (Bytes) | Final SHA-256 |
| --- | --- | --- | --- |
| Created | `F:\Harmonia\desktop\src\renderer.rs` | 10,293 | `977E7EEDDAB822C5EA497B88224094454C3991C304792C692F9AB36983829D1E` |
| Modified | `F:\Harmonia\desktop\src\main.rs` | 401,071 | `0EAAC2748922E8215CBFD7D5E2BA1D7211112B218E80CC31979DA89DB4DBDDA4` |
| Modified | `F:\Harmonia\desktop\ui\theme.slint` | 6,232 | `E3A00FC0525442D0DB470A7DD01CFB1E82F67EAAC3497BD2DA3F1CBA2FFAE36D` |
| Modified | `F:\Harmonia\desktop\ui\app.slint` | 63,714 | `21E836F7876B5BC5EB6BF1C66BC29C01A016CFC2B93C83ADA422C03B6590C3E7` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_panel.slint` | 4,638 | `2E9CD938D0DFB672FB9FACDBFDFB23C9F54C1A55D55F82D8EF3F3E3F3AE0BC1E` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_button.slint` | 8,308 | `8A793491939D3AD4F5D3625A3FF545BDA09C0C2644185DCB0B984D94072D03A7` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_card.slint` | 12,229 | `EE81F67D66CFD8E17C1C32CA4F3C254DB15CC5D1C312F10CB075040ABDEECBDA` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_context_menu.slint` | 7,541 | `2ACB86995BCD9BBF3A7C4EC630D058C3FCD9A4D2766FE99C90CC91E8DB8A712C` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_dialog.slint` | 3,387 | `67C357E6D95B8BF615BDD946B92D1081B4C255B504C77C5D664900F2C4C146CC` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_input.slint` | 4,264 | `F00F6E432032D7186114DC30F4EA969BE57F5D25CB911523BEF65F42FF44A761` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_player.slint` | 30,429 | `B4AF2CF6EA323756AFCC9B90E330AC05F35F8157A3C89B6A1E8A6807252CEE78` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_playlist_dialogs.slint` | 22,534 | `F3AF15CBC7D50B15530D938679FAFC9122AAC4633E3116FBFB741E99E81BFC74` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_select.slint` | 7,240 | `8FE79EC23F5F2E7E86E58F6BD28D52CE73630D17FA3A608788A40E0EA5E84F15` |
| Modified | `F:\Harmonia\desktop\ui\components\glass_theme_editor.slint` | 16,103 | `6228D6553C961315B9E29F9B2D93DBD36B6A874EB88938F4188B1FB55A66A84D` |
| Modified | `F:\Harmonia\desktop\ui\components\queue_panel.slint` | 10,124 | `272FF9167BBB08B327983C6F598C5F85D1D3E4726D6D0C05E2EC5D47C8C50CA7` |
| Modified | `F:\Harmonia\desktop\ui\components\sidebar.slint` | 17,672 | `349CD0C447754248D2AEF82BB947501980B8875D8D2EF71F1C5FFAF72199E7DC` |
| Modified | `F:\Harmonia\desktop\ui\components\top_bar.slint` | 7,899 | `AAFF52CE28E4FCF44AB480BDDC6A9AC71B1591F0D5ED0F685A0F12D6F1EF4F32` |
| Modified | `F:\Harmonia\desktop\ui\components\track_row.slint` | 10,923 | `5A60AF2F9F5BB6D47AD5E437B3E4CBE336600427A65AA1F7666098A5C82B4206` |
| Modified | `F:\Harmonia\desktop\ui\views\albums_view.slint` | 25,873 | `D0E9044FF44E52912298A5EBFF2CE0E383B9D6CB1804E8DE2911B3FB6F65F31D` |
| Modified | `F:\Harmonia\desktop\ui\views\artists_view.slint` | 15,822 | `8F3D40CAA35119A32911B6BCBADD649B734ED0F4934300CCB6235A1A45A5A589` |
| Modified | `F:\Harmonia\desktop\ui\views\devices_view.slint` | 26,395 | `DB354B7A6D1AD4643F55C9595608521CFC274D06297C14180C6DDDE6131BB1EA` |
| Modified | `F:\Harmonia\desktop\ui\views\home_view.slint` | 15,688 | `9B1EF56E72A7D74CCF59554256A877B08904B597CA97BF0826895A2658311815` |
| Modified | `F:\Harmonia\desktop\ui\views\playlists_view.slint` | 28,129 | `7881DA8E846B3BEA3D4C44D747E63102654A0048FAAE17F7E14346313A546EC7` |
| Modified | `F:\Harmonia\desktop\ui\views\search_view.slint` | 24,875 | `29FD30220ADEA0BD14A1FE45B4CFF07D365232DBAAFCB82C655A471D40E50AD4` |
| Modified | `F:\Harmonia\desktop\ui\views\settings_view.slint` | 28,099 | `938BF99782F9C00640B07D7B3EA7D03927CB4D01A95FCA37E0A3EA77986A14C4` |
| Modified | `F:\Harmonia\desktop\ui\views\tracks_view.slint` | 5,918 | `515E0DD72CC6FC2170E14D9FCCC28FB2451C462EE114DE879A46C92CA3EC309B` |

*(Backup files `desktop/Cargo.toml`, `Cargo.lock`, `desktop/src/i18n.rs`, `desktop/ui/strings.slint` had no functional edits required during implementation.)*

---

## 3. Renderer Configuration Changes

- **Slint & Dependencies (`desktop/Cargo.toml`, `Cargo.lock`):** Kept locked Slint `1.19.1` with `renderer-skia`, WGPU 30, `skia-safe 0.157.0`, `i-slint-backend-winit`, and `i-slint-renderer-femtovg` cleanly on Windows MSVC (`stable-x86_64-pc-windows-msvc`). Zero unstable WGPU APIs added.
- **Explicit Policy & Fail-Loud Skia Enforcement (`desktop/src/renderer.rs` + `desktop/src/main.rs`):**
  1. `resolve_renderer_policy(&args, env_backend)` returns `RendererPolicy::RequireSkia` on normal launch and `RendererPolicy::ExplicitOverride(...)` only when `--femtovg` CLI flag or non-empty `SLINT_BACKEND` environment variable is supplied.
  2. Before `App::new()`, `select_desktop_backend` configures:
     `BackendSelector::new().backend_name("winit").renderer_name("skia").require_d3d().select()`, guaranteeing Slint will fail immediately with an explicit error message rather than silently degrading to FemtoVG or Software if Skia Direct3D 12 initialization fails.
  3. `attach_renderer_verifier` attaches `Window::set_rendering_notifier`: under `RequireSkia`, receiving `GraphicsAPI::NativeOpenGL` flags an unexpected fallback error and quits the event loop; receiving `SetRenderingNotifierError::Unsupported` fails immediately instead of allowing silent software fallback.
  4. Post-show (`150 ms` timer in normal mode and step `0` in `--verify-screenshots` mode), `verify_post_show_graphics_backend` invokes `GetModuleHandleW` (`probe_loaded_graphics_modules`) to verify `d3d12.dll` and `dxgi.dll` are loaded in-process and logs the active renderer state to `stderr`.
  5. Added `--noblur` CLI flag / `HARMONIA_BLUR=0` toggle mapped directly to `HarmoniaTheme.blur-enabled`.

---

## 4. Runtime Renderer Verification

Every launch mode was executed against the final Release binary (`F:\Harmonia\builded_by_qwen\Desktop_Skia\release\harmonia-desktop.exe`) and verified via stdout/stderr logs and Win32 PE module enumeration:

- **Default Skia Production Launch (`--verify-screenshots` & isolated `HARMONIA_PREFS_PATH` launch):**
  - `[harmonia-desktop] backend selector configured: policy=skia (winit+d3d12)`
  - `[harmonia-desktop] active renderer verified: Slint Skia (Winit + WGPU Direct3D 12) | d3d12.dll=true dxgi.dll=true d3d11.dll=true opengl32.dll=true vulkan-1.dll=false` *(in headless/brief prefs probe prior to full texture/scroll pipeline: `d3d12.dll=true dxgi.dll=true`)*
  - Slint diagnostic performance banner: `Slint: Build config: release; Backend: Skia renderer (skia backend wgpu; surface: 32 bpp)`
  - Win32 loaded graphics modules (`bench_desktop.py`): `D3D10Warp.dll`, `D3D12Core.dll`, `D3DCOMPILER_47.dll`, `D3DSCache.dll`, `d3d11.dll`, `d3d12.dll`, `dxgi.dll`, `opengl32.dll`.
- **Blur Toggle Check (`--noblur`):**
  - Runs Skia Direct3D 12 cleanly (`exit_code=0`); visual comparison against `s4_08_queue_1600x900.png` confirms real blur toggle (`blurred SHA-256 = d7dc638062b83845098d653a049ef3fc55ae910c8a833684bb9314b365c9da20` vs `noblur SHA-256 = 329d8c5daaf2d2dc45772976828fcd6926c315ef8f53d96aa2db70213de4716e`).
- **Explicit FemtoVG Fallback Override (`--femtovg` and `SLINT_BACKEND=winit-femtovg`):**
  - Both modes exit `0` and log:
    - `[harmonia-desktop] explicit renderer override configured: 'winit-femtovg'`
    - `Slint: Build config: release; Backend: FemtoVG renderer with OpenGL backend`
    - `[harmonia-desktop] runtime GraphicsAPI setup: NativeOpenGL (policy=explicit(winit-femtovg))`
    - `[harmonia-desktop] active renderer verified under override 'winit-femtovg' | ... opengl32.dll=true ...`

---

## 5. Liquid Glass Components Implemented

- **Centralized Token Architecture ([theme.slint](file:///F:/Harmonia/desktop/ui/theme.slint) + `apply_theme_to_desktop_window` in [main.rs](file:///F:/Harmonia/desktop/src/main.rs)):**
  - Tiered near-black canvas (`bg-main`, static `ambient-glow-primary`/`secondary`, translucent `bg-stage`, translucent `glass-*` layers).
  - Directional rim catchlights (`glass-rim-top`, `glass-rim-modal`, `glass-rim-accent`, `glass-rim-tail`, `glass-sheen-*`).
  - Skia depth & lighting (`inner-shadow-card`, `inner-shadow-floating`, `inner-shadow-modal`, `inner-shadow-recessed`, `shadow-floating/modal/card`).
  - Controlled GPU blur (`blur-surface: 18px`, `blur-floating: 22px`, `blur-modal: 28px`, gated by `blur-enabled`), with **zero blur on scrolling grid cards** to maintain high FPS.
  - Restrained Soft Blue (`#78BFE8`) accent tokens, semantic warning/error tokens without any green accents anywhere in the UI, and live dynamic derivation of translucent glass & rim tokens from custom user HEX/RGB palettes.
- **Core Primitives & Shell Components (`desktop/ui/components/*.slint`):**
  - `GlassSpecularRim` and unified 5-tier `GlassPanel` (`base` / `card` / `elevated` / `floating` / `modal`).
  - Floating shell layout in [app.slint](file:///F:/Harmonia/desktop/ui/app.slint): static ambient radial lighting behind shell -> `GlassSidebar` clearing the floating player -> full-height translucent Stage with overlaid frosted `GlassTopBar` -> right collapsible `GlassQueuePanel` extending underneath -> full-width floating `GlassPlayer` (`backdrop-blur: 22px`, inner catchlight, drop shadow) refracting live scrolling tracks, artwork, and queue rows beneath.
  - Borderless tonal interactive rows & controls across `sidebar.slint`, `track_row.slint`, `queue_panel.slint`, `glass_button.slint`, `glass_card.slint`, `glass_input.slint`, `glass_select.slint`, `glass_context_menu.slint`, `glass_dialog.slint`, `glass_playlist_dialogs.slint`, and `glass_theme_editor.slint` — ensuring resting transparent items disable `inner-shadow-blur` so no phantom rectangular outlines appear.
- **Redesigned Views (`desktop/ui/views/*.slint`):** `home_view.slint`, `albums_view.slint`, `artists_view.slint`, `tracks_view.slint`, `playlists_view.slint`, `search_view.slint`, `devices_view.slint`, `settings_view.slint` updated with `stage-top-inset` (`70px`) and `player-clearance` (`100px`) scroll paddings, gradient atmospheric hero bands, tonal cards with `GlassSpecularRim`, and recessed input surfaces.

---

## 6. Screenshots and Their Locations

All verification captures were written strictly to isolated scratch directories (never committed to source or production dirs):

- **Main Production Stage 4 Benchmark Shots (17 PNGs):**  
  `C:\Users\alex-\.gemini\antigravity\brain\dc1b832e-1e99-4d76-acdc-7bef972a00ff\scratch\stage4_shots\stage4_skia_01..17_*.png`
- **Multi-Resolution + Playlists Shots (21 PNGs):**  
  `C:\Users\alex-\.gemini\antigravity\brain\dc1b832e-1e99-4d76-acdc-7bef972a00ff\scratch\stage4_shots_highres\s4_*.png`
- **No-Blur Comparison (`--noblur`):**  
  `C:\Users\alex-\.gemini\antigravity\brain\dc1b832e-1e99-4d76-acdc-7bef972a00ff\scratch\stage4_shots_noblur\nb_*.png`
- **FemtoVG Fallback Shots (`--femtovg` & `SLINT_BACKEND=winit-femtovg`):**  
  `C:\Users\alex-\.gemini\antigravity\brain\dc1b832e-1e99-4d76-acdc-7bef972a00ff\scratch\stage4_shots_femto\*.png`
- **Live RU→EN Switch + Pairing Shots:**  
  `C:\Users\alex-\.gemini\antigravity\brain\dc1b832e-1e99-4d76-acdc-7bef972a00ff\scratch\stage4_shots_live\live_*.png`
- **Shuffle / Repeat Mode Shots:**  
  `C:\Users\alex-\.gemini\antigravity\brain\dc1b832e-1e99-4d76-acdc-7bef972a00ff\scratch\stage4_shots_shuffle\sr_*.png`
- **Baseline References Compared:**  
  - Old FemtoVG UI: `...\scratch\femtovg_shots\femtovg_*.png`
  - Stage 1 Skia POC: `...\scratch\poc_shots_final\skia_*.png`

**Visual Inspection Summary:** Directly inspected `stage4_skia_01_home`, `02_albums_grid`, `03_album_detail`, `04_artists_grid`, `07_context_menu`, `08_queue_1600x900`, `11_devices_qr`, `12_settings`, `13_settings_compact_1280x720`, `17_connect_dialog`, `s4_22_albums_1920x1080`, `s4_23_home_2560x1440`, `s4_24_albums_3840x2160`, `s4_25_playlists`, `nb_08_queue_1600x900`, `live_19_devices_en`, `femtovg_01_home`, and `skia_poc_01_stage`. Confirmed real GPU backdrop blur through floating player bar (`08_queue` vs `nb_08`), elimination of heavy gray card/sidebar borders vs old `femtovg_01_home`, clean catchlights, crisp Cyrillic & English typography without truncation, unclipped `1280x720` sidebar footer after compact refinement, and removal of the dev `POC` header badge from production sidebar navigation.

---

## 7. Resolution and Responsiveness Results

Tested across all required desktop logical resolutions (recorded physical PNG dimensions reflect the Windows 1.5x display scale factor):

| Logical Resolution | Physical PNG Size | Views Verified | Result |
| --- | --- | --- | --- |
| `3840×2160` | `5760×3240` | Albums Grid (`s4_24`) | **PASS** — clean 14-column grid, proportional floating player & top bar, zero text/card distortion. |
| `2560×1440` | `3840×2160` | Home (`s4_23`) | **PASS** — crisp spacing, proportional quick picks/recents/artists, floating player clearance preserved. |
| `1920×1080` | `2880×1620` | Albums Grid (`s4_22`) | **PASS** — balanced 7-column grid, rows scroll smoothly underneath floating top bar and bottom player. |
| `1600×900` | `2400×1350` | Tracks + Open Queue (`stage4_skia_08`) | **PASS** — right Queue drawer + Stage extend behind frosted player with visible underlying artwork blur. |
| `1366×768` | `2049×1152` | Home, Albums, Album Detail, Artists, Artist Detail, Tracks, Context Menu, Search, Devices, Settings, Playlists, Error State, Connect Dialog, EN switch | **PASS** — zero clipping on dialogs, context menus, sidebar, or stage headers. |
| `1280×720` | `1920×1080` | Compact Settings, Compact Tracks+Queue, Compact Home (`stage4_skia_13..15`) | **PASS** — compact `196px` sidebar + tightened vertical spacing keeps `Сервер в сети` footer unclipped above floating player. |

---

## 8. Test Results

| Check / Suite | Command | Result | Status |
| --- | --- | --- | --- |
| Cargo check (final edit) | `cargo +stable-x86_64-pc-windows-msvc check --locked -p harmonia-desktop` | Exit `0` (4 pre-existing `dead_code` warnings in `i18n.rs`/`streaming.rs`/`sync.rs`, 0 errors) | COMPLETE |
| Unit & integration test suite | `cargo +stable-x86_64-pc-windows-msvc test --locked -p harmonia-desktop` | Exit `0`: **`56 passed; 0 failed; 1 ignored`** (`0.25s`), including new `renderer::tests::*`, playback, seek, streaming `HTTP 206`, theme editor, i18n RU/EN, playlist fallback/sync round-trip, pairing/QR | COMPLETE |
| Formatting check (`renderer.rs`) | `rustfmt --check F:\Harmonia\desktop\src\renderer.rs` | Exit `0` (workspace `cargo fmt --check` also exits 1 on pre-existing lines in `main.rs`, `i18n.rs`, `folder_picker.rs`) | COMPLETE |
| Static lint (`clippy`) | `cargo +stable-x86_64-pc-windows-msvc clippy --locked -p harmonia-desktop` | Exit `0`, **0 warnings in `renderer.rs`** (17 pre-existing warnings in untouched helpers) | COMPLETE |
| Green hex audit | PowerShell `Select-String` across `desktop\ui\` & `renderer.rs` | `0` accidental green UI accents (only 1 match: HSV Hue slider rainbow `@linear-gradient` in `glass_theme_editor.slint:128`) | COMPLETE |
| Large-track `HTTP 206` Range playback | `verify_stage4_extra.py` (`146,800,640` bytes / `140 MiB` sparse WAV server) | Exit `0`, served 6 incremental `256 KiB` `Range` requests (`bytes=0-262143` .. `bytes=1310720-1572863`) without downloading full file | COMPLETE |
| Playback, queue, shuffle & repeat | `HARMONIA_VERIFY_SHUFFLE_REPEAT=1` live run | Exit `0`: `VERIFY_SHUFFLE_REPEAT_DONE playing=true queue_len=14 shuffle=true repeat=album queue_index=Some(8)` | COMPLETE |
| Theme & language persistence | Live isolated `HARMONIA_PREFS_PATH` probe + `HARMONIA_VERIFY_LIVE_SWITCH=1` + Rust tests | Exit `0`: preserved `locale="en"`, `palette_id="deep-graphite"`, `custom_accent_hex="#6FAFE8"`, `server_id`, and saved preferences cleanly | COMPLETE |
| Playlists operations | Rust test `stage3_desktop_playlist_unavailable_fallback_and_mock_sync_roundtrip` + `s4_25_playlists_1366x768.png` | Unit/HTTP playlist CRUD/reorder round-trip passed + UI empty state screenshot verified *(populated live GUI playlist mutation was not scripted separately via UI clicks)* | PARTIAL (GUI flow; Rust tests COMPLETE) |

*(Note: 1 pre-existing test in `harmonia-desktop`, `player_and_library_tests::benchmark_desktop_play_subsystems`, is marked `#[ignore]` in the baseline repository and remained ignored.)*

---

## 9. Release Build Details and SHA-256

- **Executable Path:** `F:\Harmonia\builded_by_qwen\Desktop_Skia\release\harmonia-desktop.exe`
- **File Size:** `52,244,992` bytes (`49.82 MiB`)
- **Last Modified:** `2026-12-04T14:37:07`
- **SHA-256:** `C5D43A9F6A836A785CB0E96B7A1429180BCBA981B24158AE7F554023793985DB`
- **Untouched Artifact Verification:**
  - `F:\Harmonia\builded_by_qwen\Desktop\harmonia-desktop.exe`: untouched (`2026-12-02T15:33:47`)
  - `F:\Harmonia\builded_by_qwen\SkiaPOC\release\harmonia-desktop.exe`: untouched (`2026-12-04T09:43:49`, `51,661,312` bytes, SHA-256 `4578D38C9DE009D1A0B66991FEACA06D5D01985E7D3D4E1D7229FE65C5A0E4EC`)
  - `F:\Harmonia\target-staged\`: untouched (`2026-12-01T00:08:34`)

---

## 10. Performance Comparison with FemtoVG & POC Baselines

Measured via `bench_desktop.py` on identical synthetic catalog (25 artists, 50 albums, 699 tracks) and hardware (`femtovg_baseline.json`, `skia_final.json`, `stage4_skia.json`):

| Metric | Old Production (`FemtoVG`, GL) | Stage 1 Skia POC Binary (`D3D12`) | Stage 4 Production Skia (`D3D12`, Liquid Glass UI) |
| --- | --- | --- | --- |
| Release Binary Size | `68.14 MiB` | `49.27 MiB` | **`49.82 MiB`** (`-26.9%` vs FemtoVG) |
| Cold Startup (3 runs, ms) | `276.4`, `273.9`, `273.4` ms | `747.2`, `299.7`, `296.1` ms | `812.8`, `365.1`, `345.3` ms |
| Idle Disconnected Working Set | `141.6 MiB` (`peak 147.5 MiB`) | `132.9 MiB` (`peak 132.9 MiB`) | **`135.7 MiB`** (`peak 135.7 MiB`) |
| Idle Disconnected CPU / GPU | `0.0%` CPU / `0.0%` GPU | `0.0%` CPU / `0.0%` GPU | **`0.0%` CPU / `0.0%` GPU** |
| Connected Scroll Workload RAM | `196.9 MiB` (`peak 198.1 MiB`) | `188.2 MiB` (`peak 190.0 MiB`) | **`190.0 MiB`** (`peak 192.1 MiB`) |
| Connected Scroll Workload GPU (`typeperf` 3D) | `0.77%` avg (`0.95%` max) | `4.24%` avg (`4.46%` max) / POC tab `8.06%` | **`6.09%` avg (`6.37%` max)** |
| Connected Scroll Full-Speed FPS (`SLINT_DEBUG_PERFORMANCE`) | `31–32 FPS` | `103–161 FPS` (steady `147–160 FPS`) | **`98–159 FPS` (steady `147–159 FPS`)** |
| `--verify-screenshots` Peak RAM / Elapsed | `320.4 MiB` WS (`863.9 MiB` priv) / `14.42s` | `379.3 MiB` WS (`1007.7 MiB` priv) / `13.82s` | **`315.3 MiB` WS (`755.7 MiB` priv) / `13.82s`** |

**Key Takeaways:** Production Stage 4 Skia maintains the full `~147–159 FPS` fluid frame cadence (~5x higher than FemtoVG under stress), keeps **`0.0%` idle CPU and `0.0%` idle GPU**, uses **less GPU than the POC animated stress view** (`6.09%` vs `8.06%`), and reduces `--verify-screenshots` peak Working Set by `64 MiB` and Private Bytes by `252 MiB` relative to the POC benchmark run.

---

## 11. Known Limitations & Non-Blocking Observations

1. **Error-path fault injection for D3D12 unavailability:** Fail-loud behavior (`RendererPolicy::RequireSkia` + `.require_d3d()` + `RenderingSetup` OpenGL refusal + `GetModuleHandleW` check) is proven at compile/unit-test level (`default_launch_enforces_skia_without_fallback`) and Slint crate source inspection, rather than deliberately breaking the host GPU driver or D3D12 DLLs.
2. **Playlists live GUI interaction:** Playlist functionality and HTTP/sync round-trips passed Rust tests, and empty state renders cleanly (`s4_25_playlists_1366x768.png`), while automated UI-click playlist creation/reordering inside the live GUI session was not scripted separately.
3. **Devices view pre-existing duplicate status label:** On loopback (`127.0.0.1`), `devices_view.slint` displays both the dedicated QR-blocked warning card and the bottom `pairing-status` text line (preserved untouched from pre-Stage-4 pairing validation logic).
4. **Pre-existing formatting & clippy warnings:** Unrelated legacy code in `main.rs`, `i18n.rs`, `streaming.rs`, `sync.rs`, and `folder_picker.rs` still triggers pre-existing `cargo fmt` / clippy / `dead_code` warnings (`renderer.rs` has 0 formatting diffs and 0 clippy warnings).
5. **Android & untouched components:** Android workspace was intentionally untouched in Stage 4; no production data, credentials, or running server processes were modified.

---

## 12. Rollback Instructions

Because backups were captured with SHA-256 verification and the new Release artifact lives in an isolated directory (`F:\Harmonia\builded_by_qwen\Desktop_Skia`), rollback is zero-risk and immediate:

1. **Binary rollback (no recompile needed):** Keep launching `F:\Harmonia\target-staged\debug\harmonia-desktop.exe` or `F:\Harmonia\builded_by_qwen\Desktop\harmonia-desktop.exe`, or pass `--femtovg` / `SLINT_BACKEND=winit-femtovg` to override the renderer temporarily at runtime.
2. **Full source rollback:**
   - Remove `F:\Harmonia\desktop\src\renderer.rs`.
   - Copy all files from `F:\Harmonia\backuped_01.12\stage4_skia_migration_20261204_141200\` back over `F:\Harmonia\` preserving relative paths.
   - Verify restored files against `F:\Harmonia\backuped_01.12\stage4_skia_migration_20261204_141200\SHA256_MANIFEST.txt`.
   - Remove `F:\Harmonia\builded_by_qwen\Desktop_Skia\` if reclaiming build artifacts.
