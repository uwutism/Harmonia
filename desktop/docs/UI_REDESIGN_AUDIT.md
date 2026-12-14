# Harmonia Desktop — Phase A UI Redesign Audit

Date: 2026-11-25  
Scope audited: `D:\harmonia\desktop\` (read-only audit; zero files modified before audit)

---

## 1. Current Layout & Architecture

- **Main Shell (`desktop/ui/app.slint`)**:
  - `Window` (`1366×768` preferred, `1024×660` min) with `14px` outer padding and `12px` layout spacing.
  - Upper horizontal region: `GlassSidebar` (left) + center column (`GlassTopBar` + `content-frame` hosting 5 cross-fading pages) + `GlassQueuePanel` (collapsible right drawer).
  - Lower docked floating bar: `GlassPlayer` (`82px` height).
  - Overlays: `GlassContextMenu`, `GlassDialog` (`Connect to Harmonia Server`, `Rename Device`).
- **Views (`desktop/ui/views/`)**:
  - `albums_view.slint`: Responsive multi-column grid of `GlassAlbumCard` + album detail hero and tracklist.
  - `tracks_view.slint`: Track table and server search results view.
  - `artists_view.slint`: Responsive multi-column grid of `GlassArtistCard`.
  - `devices_view.slint`: 2-column split (`Pair a Device` QR + pending requests, `Authorized Devices` list/rename/revoke).
  - `settings_view.slint`: Server URL, keyring token input, library scan trigger, static metadata.

---

## 2. Existing Slint Components (`desktop/ui/components/`)

- `icons.slint`: 21 vector `Path` icons (`24×24` viewBox, `1.8px`–`2.2px` stroke or solid fill).
- `glass_panel.slint`: `GlassPanel` (`base` / `floating` / `interactive` variants, `backdrop-blur`, `drop-shadow-*`, `1px` specular top edge) + `GlassDivider`.
- `glass_button.slint`: `GlassButton` (`primary` / `secondary` / `ghost` / `danger`) + `GlassIconButton`.
- `glass_input.slint`: `GlassInput` (`TextInput` wrapper with clear trigger, search icon, password toggle, focus border).
- `glass_card.slint`: `GlassAlbumCard` & `GlassArtistCard`.
- `glass_dialog.slint`: `GlassDialog` modal scrim + centered floating card.
- `glass_context_menu.slint`: `GlassContextMenu` popup menu (`Play Now`, `Add to Queue`, `View Album`).
- `sidebar.slint`: `GlassSidebar` (`224px` / `196px` compact at `< 1340px`, gliding active indicator bar).
- `top_bar.slint`: `GlassTopBar` (`60px`, title, search input, connection pill, refresh/connect buttons).
- `glass_player.slint`: `GlassPlayer` (`82px`, artwork + metadata, transport controls, seek/progress bar, volume, queue button).
- `queue_panel.slint`: `GlassQueuePanel` (`316px` animated width drawer).

---

## 3. Color & Liquid Glass Audit (Findings)

1. **Too Blue / Navy-Tinted Base Surfaces**:
   - Current base surfaces in `theme.slint` (`#101216`, `#14181E`, `#151A21`, `#1A2028`, `#202833`, `#26313D`, `#161B23EB`) lean visibly navy-blue instead of true **black graphite** (`#090B0E`, `#0D1014`, `#101419`, `#14191F`, `#191F27`, `#202832`).
2. **Oversized Cyan Surface Fills & Button Noise**:
   - Primary CTA buttons (`Connect`, `Connect to Server`, `Start Pairing`, `Save & Connect`) and `GlassPlayer`'s Play/Pause circle use solid bright `#65BFFF` backgrounds (`HarmoniaTheme.blue-primary`), making cyan feel like a dominant surface color instead of a sharp accent.
   - Sidebar active navigation item uses a cyan-tinted pill (`#65BFFF18` + `#65BFFF45` border) in addition to the vertical cyan indicator bar.
3. **Indiscriminate Blur & Shadow Dose (`antislop-ui` R-10, R-11, R-12)**:
   - `backdrop-blur` is applied simultaneously to `GlassSidebar`, `GlassTopBar`, `GlassPlayer`, `GlassQueuePanel`, `GlassDialog`, `GlassContextMenu`, and `GlassPanel` cards in `DevicesView`/`SettingsView`/empty states. Over flat opaque backgrounds, blur adds cost without visible refraction while flattening visual hierarchy.
   - `drop-shadow-*` appears on almost every container (`GlassSidebar`, `GlassTopBar`, `GlassPanel`, `GlassQueuePanel`, `GlassPlayer`, `GlassDialog`, `GlassContextMenu`, artwork frames) rather than reserving elevation shadows selectively for genuinely floating layers.
   - `radius-pill` (`999px`) on the status pill mixes with `8px`/`12px`/`16px`/`20px` radii without strict control-class discipline.
4. **Typography, Copy & Accessibility Gaps**:
   - Em dash (`—`) appears in `tracks_view.slint:185` (`antislop` R-02 violation).
   - Several headings use `font-weight: 700` at `28px`, while sidebar uses wide-tracked all-caps eyebrow `"DESKTOP"` / `"LIBRARY"`.
   - `GlassDialog` and `GlassContextMenu` lack `FocusScope` `Escape` key handling (`antislop` R-32), and icon-only buttons lack hover tooltips.
   - Disabled button opacity (`0.45` on `GlassIconButton`) reduces legibility against `#090B0E` / `#101419`.

---

## 4. Current Animations & Slint Renderer Capabilities

- **Slint Version & Renderer (`desktop/Cargo.toml`, `Cargo.lock`)**: `slint 1.19.1` default features (`backend-winit`, `renderer-femtovg`, `renderer-software`, `accessibility`, `compat-1-2`).
- **Verified Capabilities**:
  - **Alpha transparency (`#RRGGBBAA`)**, **`border-radius`**, and **`clip: true`**: Fully supported.
  - **`backdrop-blur`**: Supported on `FemtoVG` and `Skia` in Slint 1.19.1 (visually confirmed in `06_settings_dialog_1366x768.png` behind the connection modal).
  - **`drop-shadow-*`**: Supported in `FemtoVG` via `BoxShadowCache` (keep static for frame performance).
  - **`inner-shadow-*`**: Skia-only in Slint 1.19; FemtoVG renders specular edges cleanly via clipped `1px` top-edge / border overlays.
  - **Hover image zoom**: `GlassAlbumCard` animates `x`/`y`/`width`/`height` inside `clip: true` (`200ms ease-out`) rather than `transform-scale-*`, ensuring compatibility across `FemtoVG` and `Software` renderers without layout shift.
- **Current Animation Durations**: `dur-hover: 140ms`, `dur-icon: 160ms`, `dur-card: 200ms`, `dur-nav: 200ms`, `dur-panel: 230ms`, `dur-dialog: 210ms`, `dur-page: 200ms`. No continuous idle loops exist.

---

## 5. Audit of `--verify-screenshots` & Safety Checks

Inspecting `desktop/src/main.rs` lines 79–96 and 854–959:
1. **Keyring isolation**: `no_keyring` is `true` when `--verify-screenshots` is passed (`main.rs:82`), preventing `load_token()` and `save_token()` calls. **PASS**.
2. **Server URL fallback risk (MUST FIX)**: `main.rs:85-86` falls back to `"http://100.78.60.25:8083"` if `HARMONIA_SERVER_URL` is unset, and `app.slint:11` sets `server_url: "http://100.78.60.25:8083"`. In verification mode, we must enforce an explicit loopback guard so `--verify-screenshots` can never connect to `100.78.60.25:8083`.
3. **Existing screenshot preservation (MUST FIX)**: `run_visual_verification` currently writes `01_albums_1366x768.png`..`06_settings_dialog_1366x768.png`, overwriting existing files. We must write new descriptive filenames (`v2_*.png`) and expand coverage to all 10 required states (populated albums, artwork/hover state, tracks, active playback progress, queue, search results, devices, pairing QR, settings, smaller resolution).
4. **Artwork indexing on synthetic media**: `server/src/metadata/extractor.rs` reads embedded `PictureType::CoverFront` via `lofty` (`scanner.rs:168-181`). Synthetic test WAV media for isolated verification must embed a valid PNG front cover inside an ID3v2 tag (RIFF `id3 ` chunk) so `/api/v1/artwork/{album_id}` serves real artwork.

---

## 6. Design Direction Read (`antislop`)

- **Design Read**: Desktop music library and playback client for personal audio collections, in a **Black Graphite × Arctic Cyan × Liquid Glass** visual language, dial **ENERGY 2 / RHYTHM 2 / MOTION 2**.
- **Glass Dose Strategy (`antislop-ui` R-10)**: Apply `backdrop-blur` selectively to floating overlay chrome (`GlassPlayer`, `GlassDialog`, `GlassContextMenu`, and `GlassQueuePanel`), while structural surfaces (`GlassSidebar`, `GlassTopBar`, cards, inputs, settings/devices panels) achieve layered depth through translucent white-over-graphite overlays (`#FFFFFF06`–`#FFFFFF19`), subtle `1px` borders (`#FFFFFF0A`–`#FFFFFF24`), inner specular top rims, and selective floating elevation shadows.
