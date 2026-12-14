# Harmonia Desktop — Liquid Glass Design Report

Date: 2026-11-25  
Target Crate: `desktop/` (`harmonia-desktop v0.1.0`)

---

## 1. Implemented Design System

The desktop UI was rebuilt around a centralized **Liquid Glass / Modern Dark / Arctic Blue** design system defined in `desktop/ui/theme.slint` (`HarmoniaTheme` global), with **zero gradients anywhere** (no `@linear-gradient`, `@radial-gradient`, gradient borders, or gradient artwork placeholders).

### Color Tokens
- **Base Graphite Palette**:
  - Main background: `#101216`
  - Secondary content background: `#14181E`
  - Sidebar base: `#151A21`
  - Primary surface: `#1A2028`
  - Elevated surface: `#202833`
  - Hover surface: `#26313D`
- **Glass Surface Tokens (`#RRGGBBAA`)**:
  - Glass background: `#FFFFFF08`
  - Glass elevated: `#FFFFFF0D`
  - Glass hover: `#FFFFFF12`
  - Glass border: `#FFFFFF12`
  - Glass highlighted border: `#FFFFFF20`
  - Dark-tinted frosted composite fills for readable floating chrome:
    - Sidebar (`#151A21E6`), Header (`#14181EDB`), Floating Panels (`#1A2028DB`), Player (`#161B23EB`), Modals/Menus (`#1A2028F2`), Cards (`#1A2028B8` / `#202833E0`), Inputs (`#10121699` / `#14181ECC`).
- **Text Hierarchy**:
  - Primary `#F2F5F8`, Secondary `#AAB4C0`, Muted `#778391`, Disabled `#56616D`, On-Accent `#0B1219`.
- **Arctic Blue Accents** (used selectively for active nav, focal play/pause, progress fill, focus borders, and selected tracks):
  - Primary `#65BFFF`, Bright `#83CEFF`, Soft `#9BD9FF`, Deep `#398FC7`, Translucent surface `#65BFFF18`, Accent border `#65BFFF45`.

### Typography & Spacing
- Scale: Page heading `28px`, Section heading `19px`, Card title `15px`, Body `14px`, Metadata `12px`, Micro `11px`.
- Spacing tokens: `4px` (`xs`), `8px` (`sm`), `12px` (`md`), `16px` (`lg`), `24px` (`xl`), `32px` (`2xl`).
- Corner radii: `6px` (`xs`), `8px` (`sm`), `12px` (`md`), `16px` (`lg`), `20px` (`xl`), `999px` (`pill`).

---

## 2. Slint Capabilities, Blur Support & Limitations

Inspected `desktop/Cargo.toml` and `Cargo.lock`:
- **Slint Version**: `1.19.1` (`slint` and `slint-build`) with default features (`backend-winit`, `renderer-femtovg`, `renderer-software`, `accessibility`, `compat-1-2`, `system-tray`).
- **Actual Support Verified**:
  - **Alpha transparency (`#RRGGBBAA`)**: Fully supported across backgrounds, borders, and scrims.
  - **Rounded corners & clipping**: `border-radius` + `clip: true` cleanly clips artwork, cards, and inner highlight rims.
  - **Drop shadows**: `drop-shadow-blur`, `drop-shadow-offset-y`, and `drop-shadow-color` work natively on `Rectangle` via FemtoVG's `BoxShadowCache` (kept static rather than animated for performance).
  - **Backdrop blur**: `backdrop-blur` (`16px`–`24px`) is supported in Slint 1.19.1 (`FemtoVG` and `Skia` renderers). Verified visually in `06_settings_dialog_1366x768.png` where background settings text and inputs are frosted behind the modal dialog.
  - **Inner edge highlight**: Instead of `inner-shadow-*` (which is Skia-only in Slint 1.19), subtle glass top-rim specular lines are rendered cleanly as 1px `#FFFFFF12` inner rectangles inside `clip: true` rounded containers.
  - **Image hover scaling**: Instead of `transform-scale-*` (not uniformly supported across all Slint renderers including software fallback), `GlassAlbumCard` animates image `x`/`y`/`width`/`height` (+3% zoom) inside a `clip: true` square frame for zero layout shift across every renderer.

---

## 3. Animation & Motion Design

Implemented using native Slint `animate` property transitions (`ease-in-out` / `ease-out`):
- **Button / icon hover**: `140ms`–`160ms` background, border, and icon color transitions (`glass_button.slint`, `icons.slint`).
- **Sidebar active indicator**: `200ms` (`ease-in-out`) gliding Arctic Blue vertical bar (`sidebar.slint`) + background/border interpolation.
- **Album cards**: `200ms` (`ease-out`) subtle +3% artwork zoom inside `clip: true`, `160ms` fade-in of translucent play & context triggers (`glass_card.slint`).
- **Inputs**: `160ms` border and background transition to Arctic Blue on focus (`glass_input.slint`).
- **Queue drawer**: `230ms` width + opacity slide/fade (`queue_panel.slint`) without covering the bottom player.
- **Dialogs & context menus**: `210ms` scrim opacity + subtle vertical entrance (`glass_dialog.slint`, `glass_context_menu.slint`).
- **Page transitions**: `200ms` opacity cross-fade between `Albums`, `Tracks`, `Artists`, `Devices & Pairing`, and `Settings` (`app.slint`).
- **Performance**: No continuously running idle animations, no animated shadows, and `backdrop-blur` is restricted to static floating shell layers (`GlassSidebar`, `GlassTopBar`, `GlassPlayer`, `GlassQueuePanel`, `GlassDialog`, `GlassContextMenu`).

---

## 4. Components & Files Created / Modified

All changes were strictly scoped inside `desktop/` (`server/` and `shared/` untouched):

| File | Role |
|---|---|
| `desktop/ui/theme.slint` | Centralized color, glass, spacing, radius, typography, blur, and duration tokens |
| `desktop/ui/types.slint` | Shared Slint structs (`AlbumItem`, `ArtistItem`, `TrackItem`, `QueueItem`, `DeviceItem`, `PendingRequestItem`) |
| `desktop/ui/components/icons.slint` | Clean 24×24 geometric vector `Path` icon suite |
| `desktop/ui/components/glass_panel.slint` | Three-tier `GlassPanel` (`base` / `floating` / `interactive`) + `GlassDivider` |
| `desktop/ui/components/glass_button.slint` | `GlassButton` (`primary` / `secondary` / `ghost` / `danger`) + `GlassIconButton` |
| `desktop/ui/components/glass_input.slint` | `GlassInput` with search icon, clear trigger, password mode, blue focus border |
| `desktop/ui/components/glass_card.slint` | `GlassAlbumCard` & `GlassArtistCard` |
| `desktop/ui/components/glass_dialog.slint` | `GlassDialog` frosted modal shell |
| `desktop/ui/components/glass_context_menu.slint` | `GlassContextMenu` floating popup actions |
| `desktop/ui/components/sidebar.slint` | `GlassSidebar` with gliding active bar and responsive compact mode (`< 1340px`) |
| `desktop/ui/components/top_bar.slint` | `GlassTopBar` with page heading, search input, connection status pill, refresh/connect |
| `desktop/ui/components/glass_player.slint` | `GlassPlayer` floating bottom playback bar with honest `can-seek` gating |
| `desktop/ui/components/queue_panel.slint` | `GlassQueuePanel` right-side drawer |
| `desktop/ui/views/albums_view.slint` | Responsive multi-column album grid + album detail hero & tracklist |
| `desktop/ui/views/tracks_view.slint` | Track table & server search results view |
| `desktop/ui/views/artists_view.slint` | Responsive artist grid |
| `desktop/ui/views/devices_view.slint` | Security v2 QR pairing, pending request approval/rejection, device list/rename/revoke |
| `desktop/ui/views/settings_view.slint` | Server URL, OS keyring token input, library scan trigger, runtime metadata |
| `desktop/ui/app.slint` | Responsive desktop shell, state bindings, dialogs, context menu overlay |
| `desktop/src/main.rs` | Shared Tokio runtime, `weak.upgrade_in_event_loop` thread-safe updates, library/artwork fetch, `rodio` playback/pause/seek-probe/volume/queue, pairing & device management, `--verify-screenshots` runner |
| `desktop/src/snapshot.rs` | Dependency-free RGBA8 → PNG snapshot encoder using `window().take_snapshot()` |

---

## 5. Build Results

- Command: `cargo build -p harmonia-desktop`
- Result: **Succeeded with 0 errors and 0 compiler warnings** (`Finished dev profile [unoptimized + debuginfo]`).
- Confirmed Slint binding-loop warnings resolved across `app.slint`, `top_bar.slint`, and `glass_player.slint`.

---

## 6. Visual & Runtime Verification

Screenshots captured from the compiled `harmonia-desktop.exe` using Slint's `Window::take_snapshot()` across all four target logical resolutions (rendered at 1.5× display scale):

- `desktop/docs/screenshots/01_albums_1366x768.png` (`2049×1152`) — Albums view + sidebar + floating top bar + floating bottom player.
- `desktop/docs/screenshots/02_albums_queue_1600x900.png` (`2400×1350`) — Albums view with open right-side Queue drawer (does not overlap bottom player).
- `desktop/docs/screenshots/03_album_detail_1600x900.png` (`2400×1350`) — Tracks/Detail layout at `1600×900`.
- `desktop/docs/screenshots/04_tracks_1280x720.png` (`1920×1080`) — Compact sidebar (`196px`) + Tracks view + bottom player at `1280×720`.
- `desktop/docs/screenshots/05_devices_pairing_1920x1080.png` (`2880×1620`) — Two-column balanced `Devices & Pairing` layout at `1920×1080`.
- `desktop/docs/screenshots/06_settings_dialog_1366x768.png` (`2049×1152`) — Settings view with frosted `Connect to Harmonia Server` modal dialog demonstrating `backdrop-blur`.

### Issues Caught & Fixed During Visual Inspection
1. At `1280×720` and `1366×768`, `SettingsView`'s `ScrollView` initially propagated its preferred height up through `content-frame`, pushing `GlassPlayer` off the bottom of the window. Fixed by setting `min-height: 0px` on the upper layout containers and `sv.visible-width` on `ScrollView` content layouts.
2. In compact sidebar mode (`< 1340px`), `"Devices & Pairing"` truncated to `"Devices & Pairi..."`. Fixed by widening compact sidebar from `186px` to `196px` and tightening horizontal row padding.
3. In `DevicesView`, the `"Start Pairing"` button clipped slightly and the two glass panels initially did not stretch 50/50 across the container width. Fixed `GlassButton` `min-width`/`preferred-width` calculation and explicit container sizing in `devices_view.slint`.

---

## 7. Remaining Limitations

- **Live Server Connection / Audio Playback Runtime**: In the sandboxed verification environment, outbound/loopback network access is disabled, so the captured screenshots verify the disconnected/offline states, modal dialogs, responsive layouts, and Liquid Glass surfaces. Live connected library data (populated album artwork cards, populated track rows, active playback progress bar, and live QR code rendering) requires running against an isolated or reachable Harmonia server outside the network-restricted sandbox.
- **Seekability**: `can_seek` is dynamically probed via `rodio::Source::try_seek` when decoding a track; the draggable progress thumb is only displayed when the active decoder reports seek support.
- **No WebSocket Auto-Refresh**: Library refresh uses explicit user actions (`Refresh` / `Scan Library`) and REST calls via `harmonia-shared::ApiClient`.
