# Harmonia Desktop — Design System Specification

**Visual Direction:** **SPOTIFY-INSPIRED LIQUID GLASS × GRAPHITE × SOFT BLUE**  
**Default Language:** Russian (`ru`), with English (`en`) runtime alternative  
**Target Stack:** Rust + Slint `1.19.1` (`backend-winit`, `renderer-femtovg`, `renderer-software` fallback)

> This document specifies the design system **before** UI redesign implementation begins. Every token name, Slint rendering rule, layout region, and localization constraint below must be treated as the single source of truth alongside `D:\harmonia\desktop\ui\theme.slint` during future implementation.

---

## 1. Visual Diagnosis of Current UI (`v2_*.png` & `theme.slint` Baseline)

Inspecting the current implementation (`desktop/ui/theme.slint`, `app.slint`, `sidebar.slint`, `top_bar.slint`, `views/*.slint`, and rendered captures `v2_01`..`v2_10`) surfaces five concrete problems the upcoming redesign must eliminate:

1. **Disallowed Green Status Accents (`#4FC390`):** `theme.slint:61-63` (`status-connected`, `status-connected-bg`, `status-connected-border`) renders bright green dots and tinted green pills in `GlassTopBar`, `GlassSidebar`, and `SettingsView` (`v2_01`, `v2_04`, `v2_05`, `v2_09`). Green must be removed completely; Soft Blue (`#78BFE8`) is the **only** accent color.
2. **Over-Saturated Arctic Cyan Instead of Soft Blue:** Existing tokens (`cyan-primary: #64C8FF`, `cyan-bright: #8AD8FF`, `cyan-highlight: #B0E7FF`) push saturated cyan across seek thumbs, volume fills, and active borders instead of calm, atmospheric Soft Blue (`#78BFE8` / `#9AD5F5`).
3. **Redundant Double Header & Box-in-Box Nesting:** Every screen currently shows both a floating `GlassTopBar` title (`"Albums"`, `"Tracks"`, `"Settings"`) *and* an immediate `25px` page heading (`"Albums"`, `"Tracks"`, `"Settings"`) directly below inside `content-frame`, surrounded by `14px` outer gutters and `12px` inter-panel gaps. Combined with nested `GlassPanel`-inside-`content-frame` borders (`v2_09`), chrome steals vertical space and introduces rectangular box noise.
4. **Under-Developed Spotify Ergonomics:** The left rail only holds 5 flat tabs without Library/Quick-Access grouping; Home drops into a sparse card grid with huge empty darkness (`v2_01`); Track rows and Album Detail lack crisp Spotify density and focus-keyboard navigation polish.
5. **100% Hardcoded English UI & Grammar Bugs:** Every `.slint` label and Rust status message (`desktop/src/main.rs`) is hardcoded in English (`"1 albums · 1 tracks · 2 artists"`), and narrow fixed widths (e.g. `84px` button containers) cannot safely expand for Russian labels.

---

## 2. Atmosphere & Core Visual Principles

- **Graphite Dominance:** Deep matte graphite layers (`#0B0D10` through `#242D36`) occupy ~90% of visual surface area. Never pure `#000000` everywhere (preserve elevation contrast) and never blue-washed panels.
- **Soft Blue ONLY Accent:** `#78BFE8` (Soft Blue) signals active playback, primary CTA focus, selected rail bar, focus ring, and timeline progress. Zero green, zero cyan-neon, zero purple gradients, zero multi-hue accents.
- **Spotify-Inspired IA (Not a Pixel Clone):** Adopt Spotify Desktop's proven spatial calm—compact left rail, unified single-header search/nav strip, hero + scannable track/grid content canvas, collapsible right queue, persistent compact bottom transport bar—while keeping **Harmonia's frosted Liquid Glass × Graphite identity**.
- **Calm Frosted Depth Over Decoration:** Selective translucency, hairline borders (`#FFFFFF10`–`#FFFFFF22`), subtle `1px` top specular rims, and constrained blur strictly on floating overlays.

---

## 3. Color & Contrast System (Mathematically Verified WCAG AA)

All text roles below were verified against all five graphite backgrounds (`#0B0D10`..`#242D36`):

### 3.1 Graphite Background & Surface Scale

| Role | Token Name (`HarmoniaTheme`) | Hex | Purpose |
|---|---|---|---|
| Window Obsidian Canvas | `bg-main` | `#0B0D10` | Root `Window` background framing shell layers |
| Sunken Chrome / Sidebar | `bg-sidebar` | `#101318` | Left navigation rail & sunken region ground |
| Base Content Canvas | `bg-stage` | `#151A20` | Main scrollable discovery/library/detail surface (opaque, zero blur) |
| Interactive Surface / Card | `surface-card` | `#1B222A` | Album cards, setting groups, track row hover fill |
| Elevated Hover / Active | `surface-elevated` | `#242D36` | Active hover surfaces, pressed neutral controls, track row focus |

### 3.2 Liquid Glass Translucent Fills & Hairline Rims (Max 3 Elevation Tiers)

| Tier | Token Name | Value | `backdrop-blur` | Shadow | Usage |
|---|---|---|---|---|---|
| **Tier 1 (Base Stage)** | `bg-stage` / `surface-card` | `#151A20` / `#1B222A` | `0px` | None | Main scrollable view background, static sections, track rows |
| **Tier 2 (Frosted Interactive)** | `glass-rail` / `glass-card` | `#101318EB` / `#1B222AC2` | `0px` (or `16px` ONLY on sticky top header strip) | Soft card art frame shadow only | Left rail, sticky unified top header, album cards, subtle footer strip |
| **Tier 3 (Floating Overlay)** | `glass-player` / `glass-queue` / `glass-modal` | `#101318EC` / `#141920EA` / `#151A20F4` | `20px`–`24px` | `drop-shadow-blur: 22px`, `drop-shadow-offset-y: 8px`, `#00000066` | Bottom Player Bar, Right Queue Panel (when floating/docked), Context Menu, Modal Dialogs, Scrim (`#06080BCC`) |

Borders & Specular Highlights:
- `border-subtle`: `#FFFFFF0C` (section dividers, base panel edges)
- `border-standard`: `#FFFFFF14` (cards, inputs, buttons)
- `border-elevated`: `#FFFFFF1E` (hover borders, active row outline, top specular rim)
- `border-highlight`: `#FFFFFF28` (floating modals, context menus, top glass catchlight)

### 3.3 Soft Blue Accent System (ONLY Accent)

| Token Name | Hex | Purpose & Verified Contrast |
|---|---|---|
| `accent-primary` | `#78BFE8` | Focal Play/Pause fill/ring, active nav rail accent bar, seek/volume progress, active tab marker (`6.93:1` on `#242D36`, `9.65:1` on `#0B0D10`) |
| `accent-bright` | `#9AD5F5` | Active icon/track-title text highlight, primary hover stroke (`8.79:1` on `#242D36`, `12.24:1` on `#0B0D10`) |
| `accent-highlight` | `#B9E5FA` | Text selection highlight, active press glyph highlight (`10.41:1` on `#242D36`) |
| `accent-deep` | `#4B8FB8` | Pressed fill state on primary circular play button & slider grab state |
| `accent-subtle-bg` | `#78BFE818` | Selected row/item wash, connected neutral-blue chip tint, focus fill |
| `accent-hover-bg` | `#78BFE826` | Interactive hover wash on accent-tinted buttons/pills |
| `accent-border` | `#78BFE852` | Focus ring border (`GlassInput`, keyboard `FocusScope`), active badge rim |
| `text-on-accent` | `#091017` | Dark glyph/label over solid `#78BFE8` primary CTA or Play circle (`9.49:1` contrast) |

### 3.4 Neutral Text & Semantic Status (ZERO GREEN)

| Token Name | Hex | Verified Contrast Floor (`#242D36` .. `#0B0D10`) | Role |
|---|---|---|---|
| `text-primary` | `#F2F5F8` | `12.76:1` .. `17.78:1` | Headings, active track/album titles, primary labels |
| `text-secondary` | `#B0BAC5` | `7.10:1` .. `9.89:1` | Artist names, inactive nav labels, descriptions |
| `text-muted` | `#8F9AA6` | `4.88:1` .. `6.80:1` | Timestamps, format tags, table column headers, captions (strict AA `>= 4.5:1` even on `#242D36`!) |
| `text-disabled` | `#5B6672` | `>= 2.6:1` | Intentionally disabled icons/timestamps only (never body text) |
| **Connected Status** | `accent-primary` (`#78BFE8`) / `#B0BAC5` | Dot + subtle `accent-subtle-bg` (`#78BFE818`) or quiet neutral `#FFFFFF12` | **Replaces green `#4FC390` completely.** Connected = calm Soft Blue dot + crisp `"Подключено"` / `"Connected"` text (zero green!) |
| **Connecting / Loading** | `accent-bright` (`#9AD5F5`) | `accent-border` | Syncing/connecting pill & top hairline progress indicator |
| **Warning** | `status-warning`: `#D6A456` / `#D6A45618` | `6.19:1` .. `8.62:1` | Non-fatal offline/degraded hint (e.g., cached fallback, unsupported seek) |
| **Error / Destructive** | `status-error`: `#E07A7A` / `#E07A7A18` / `#E07A7A42` | `4.81:1` .. `6.70:1` | Connection error, revoked device danger CTA, validation failure |

---

## 4. Liquid Glass Rules for Slint `1.19.1` (`FemtoVG`)

Harmonia compiles `slint = "1.19.1"` (`backend-winit`, `renderer-femtovg`, `renderer-software` fallback — without `renderer-skia`):

1. **Real `backdrop-blur` Constraints (`FemtoVG`):** Verified in `slint-ui/slint@v1.19.1` `internal/renderers/femtovg/itemrenderer.rs:1368`, `backdrop-blur` uses GPU FBO Gaussian blur of content rendered *behind* the clipped rectangle.
   - Apply `backdrop-blur` (`20px`–`24px`) **only** to layers that genuinely sit above scrollable/dynamic artwork or content: `GlassPlayer`, `GlassContextMenu`, `GlassDialog`, and an optional sticky translucent top header strip inside the main stage.
   - Never apply `backdrop-blur` to individual grid cards, track rows, settings sections, or nested panels (wastes GPU passes and blurs solid dark `#0B0D10` behind opaque regions—pure fake glass!).
2. **Specular Edges Without `inner-shadow-*`:** `inner-shadow-*` is Skia-only in Slint `1.19.1`. Render crisp glass top rims via `1px` clipped highlight strips inset horizontally by `corner-radius * 0.65` (`#FFFFFF1E` / `#FFFFFF28`).
3. **Shadows Without Mud:** Apply static `drop-shadow-blur` + `drop-shadow-offset-y` strictly on Tier 3 floating overlays and album artwork frames—never animate shadow blur radius every frame.
4. **Zero Fake Blur / Zero Heavy Glow:** No blurred colored halos behind Play buttons or tabs; depth comes from surface step (`#0B0D10` -> `#101318` -> `#151A20` -> `#1B222A`), hairline border, and frosted scrim.

---

## 5. Spotify-Inspired Information Architecture (Structural Layout)

```
┌───────────────────────────────────────────────────────────────────────────────┐
│ [Left Rail: 224px / 188px]   [Main Content Stage]        [Right Queue: 300px] │
│  Harmonia (wordmark)          ┌──────────────────────────────────────────┐   │
│                               │ Unified Sticky Top Strip (52px)          │   │
│  Главная (Home)               │ [←] [🔍 Поиск треков, альбомов...] [● Подкл.]│   │
│  Поиск (Search)               └──────────────────────────────────────────┘   │
│  ───────────────               Hero Quick Grid (2x3 / 2x4 compact tiles)      │
│  Медиатека (Library)                                                          │
│   • Альбомы (Albums)           Альбомы (Responsive Card Grid)                 │
│   • Треки (Tracks)             or Album Detail Hero + Track Table             │
│   • Исполнители (Artists)      or Artists / Search / Devices / Settings       │
│  ───────────────                                                              │
│  Устройства (Devices)                                                         │
│  Настройки (Settings)                                                         │
│  [Quiet Connection Footer]                                                    │
├───────────────────────────────────────────────────────────────────────────────┤
│ [Bottom Floating Player Bar: 82px, full-width glass + backdrop-blur]          │
│  [Art 52x52] Track / Artist · FLAC    [Prev] (▶) [Next] [Stop]  [Queue] [Vol]│
│                                       0:00 ────────●──────── 3:45             │
└───────────────────────────────────────────────────────────────────────────────┘
```

### Key IA Changes vs. Current Shell
1. **Eliminate Double Heading Waste:** Remove the separate floating box gap between `GlassTopBar` and `content-frame`! Merge top navigation (`Back ←`, unified Search capsule, subtle Connection chip + Refresh trigger) as a **sticky translucent header bar** anchored cleanly inside/over the scrollable main stage. View titles live *inside* the scroll canvas once (`24px` section hero or `28px` Album Hero), regaining ~72px of vertical breathing room and removing one redundant glass box border.
2. **Unified Spotify-Style Shell Proportions:** Keep modest shell margin (`10px`–`12px` window gutter, `10px` rail separation) so the sidebar, stage, right queue, and bottom bar feel cohesive rather than 5 disconnected floating rounded boxes.
3. **Home / Discovery Entry (`Главная`):** Instead of dropping cold into a barren 1-card grid, `Главная` starts with compact horizontal "Быстрый доступ / Quick Access" album tiles (up to 6 recent items in 2×3) followed by the "Альбомы / Albums" shelf—immediately looking balanced whether the library holds 1 album or 100!
4. **Primary Search Navigation (`Поиск`):** Typing in the top search bar (or clicking `Поиск` in the left rail / pressing `Ctrl+K`) smoothly transitions to structured Search Results (Albums + Tracks matching query, with empty-search discovery state rather than overloading the raw Tracks list silently).
5. **Single-Layer Settings & Devices:** Remove card-inside-card nesting (`GlassPanel` inside bordered `content-frame`). Settings and Devices sit directly on the clean `#151A20` stage separated by crisp hairline dividers (`border-subtle`) and Tier 2 cards (`#1B222A`) with concise RU/EN language switcher controls.
6. **Responsive Breakpoints (`min-width: 1024px`, `min-height: 660px`):**
   - `1024px–1279px` / `1280×720`: Compact Left Rail (`188px`), Right Queue defaults closed (opens cleanly as an overlay or squeezes stage only above `>= 1360px` so the track table never collapses below `540px`).
   - `1366×768`: Standard Rail (`224px`), spacious stage grid (3–4 album columns).
   - `>= 1600×900`: Standard/Wide Rail (`236px`), 4–5 album columns, comfortable split with docked `300px` Right Queue drawer.

---

## 6. Localization Architecture: Russian Default + English Alternative

### 6.1 Implementation Strategy (Zero External Runtime Toolchain)

Evaluate Slint `1.19.1` translation paths (`docs/astro/src/content/docs/guide/development/translations.mdx`):
- Slint `gettext` requires `--features slint/gettext` + external `libintl`/`gettext` DLLs on Windows MSVC.
- Slint `with_bundled_translations` compiles `.po` catalogs via `slint-tr-extractor`, **but** still leaves Rust-generated status strings (`status_text`, `library_summary`, `pairing_status`, track/album counts, error details) outside `.po` unless duplicated.

**Recommended Architecture for Harmonia Desktop:**
1. Create `desktop/src/i18n.rs` defining `pub enum Locale { Ru, En }` (default `Locale::Ru`, overridable at launch via `HARMONIA_LOCALE=en|ru` for deterministic CI/screenshot verification of both locales, and persistable in client preferences).
2. Define a reactive Slint global `export global HarmoniaStrings` (`desktop/ui/strings.slint`) populated and updated atomically from Rust whenever locale switches (`apply_locale(&app, locale)`), **zero binary restart required**.
3. Handle all **Russian 3-form plurals** deterministically in pure Rust (`plural_ru(n, one, few, many)` -> `1 трек`, `2 трека`, `5 треков`; `1 альбом`, `3 альбома`, `11 альбомов`; `1 устройство`, `2 устройства`, `5 устройств`), plus proper English singular/plural (`1 album`, `2 albums`) — fixing the current `"1 albums · 1 tracks"` defect.

### 6.2 Canonical Bilingual UI Vocabulary (RU Default / EN)

| Key | Russian (`ru` Default) | English (`en`) |
|---|---|---|
| `nav_home` | Главная | Home |
| `nav_search` | Поиск | Search |
| `nav_albums` | Альбомы | Albums |
| `nav_tracks` | Треки | Tracks |
| `nav_artists` | Исполнители | Artists |
| `nav_devices` | Устройства | Devices |
| `nav_settings` | Настройки | Settings |
| `search_placeholder` | Поиск треков, альбомов и исполнителей... | Search tracks, albums, artists... |
| `status_connected` | Подключено | Connected |
| `status_connecting` | Подключение... | Connecting... |
| `status_offline` | Не в сети | Offline |
| `status_error` | Ошибка подключения | Connection Error |
| `btn_connect` | Подключить | Connect |
| `btn_reconnect` | Переподключить | Reconnect |
| `btn_play_all` | Слушать | Play |
| `btn_add_queue` | В очередь | Add to Queue |
| `btn_clear` | Очистить | Clear |
| `btn_scan` | Сканировать медиатеку | Scan Library |
| `queue_title` | Очередь | Queue |
| `queue_empty` | Очередь пуста | Queue is empty |
| `player_idle` | Ничего не воспроизводится | Nothing Playing |
| `player_idle_hint` | Выберите трек или альбом | Select a track or album |
| `settings_language` | Язык интерфейса | Interface Language |

### 6.3 Cyrillic Width & Layout Resilience Rules

Russian UI text averages **20–35% wider** than English (`"Devices & Pairing"` -> `"Устройства и сопряжение"`, `"Connect"` -> `"Подключить"`, `"Refresh library"` -> `"Обновить медиатеку"`):
- **Never** wrap text buttons inside fixed narrow widths (ban `width: 84px` wrappers around `GlassButton`). Always derive `min-width: max(<floor>, content.preferred-width + horizontal-padding)`.
- All single-line titles, artists, track names, and nav items **must** set `overflow: elide` inside constrained flex containers (`min-width: 0px` or explicit `horizontal-stretch: 1`).
- Multi-line helper/empty-state text **must** set `wrap: word-wrap` and never assume fixed box heights without `max(min_h, layout.preferred-height)`.

---

## 7. Typography, Spacing, Radii & Motion Tokens

- **Typography (`Segoe UI` / Cyrillic-complete system sans-serif):**
  - `font-hero`: `26px`, weight `600` (Album Detail title / Page Hero)
  - `font-section`: `18px`, weight `600` (Shelf headings, Modal title, Settings groups)
  - `font-card-title`: `14px`, weight `600` (Album/Artist card titles, Quick tiles)
  - `font-body`: `13.5px`, weight `500` / `400` (Track row titles, body copy, inputs)
  - `font-meta`: `12px`, weight `400` / `500` (Artist subtitle, table headers, badges)
  - `font-micro`: `11px`, weight `500` (Track index, timestamps `0:00` / `3:45`, format tags)
  - Rule: Max 2 font weights (`400`/`500` and `600`) per card/row. No `letter-spacing` wide-tracked all-caps eyebrow labels above headings.
- **Spacing Scale (`4px` base grid):** `space-xs: 4px`, `space-sm: 8px`, `space-md: 12px`, `space-lg: 16px`, `space-xl: 24px`, `space-2xl: 32px`. Zero arbitrary magic padding/margins outside this scale.
- **Shape Radii (Cohesive Hierarchy):**
  - `radius-control`: `8px` (icon buttons, compact badges, table highlight row)
  - `radius-input`: `10px` (inputs, search capsule, nav rows, standard buttons)
  - `radius-card`: `14px` (album/artist cards, setting groups)
  - `radius-panel`: `18px` (left rail, queue drawer, bottom player shell)
  - `radius-dialog`: `20px` (modals)
  - Circular (`height / 2`) reserved strictly for round Play/Pause transport triggers (`36px`–`44px`), Back icon button, Close icon button, and `6px` status dots.
- **Motion Craft (Communicated Intent Only):**
  - `dur-hover`: `140ms`, `dur-icon`: `160ms`, `dur-card`: `190ms`, `dur-panel`: `220ms`, `dur-dialog`: `200ms`.
  - Only animate to signal real state changes (hover tint, focus ring, rail indicator glide, drawer slide/opacity, card zoom). **Zero continuous pulsing/floating/breathing idle loops.**

---

## 8. Explicit Anti-Patterns (Strictly Forbidden)

1. **Any Green Accent (`#4FC390`, emerald, mint, Spotify neon green `#1DB954`)** — even for `"Connected"` or `"Online"` status dots/badges.
2. **Arctic Neon Cyan (`#64C8FF`) or Electric Neon Glows** — Soft Blue `#78BFE8` stays matte, calm, and legible.
3. **Purple-Blue Gradients or Multi-Stop Gradient Text**.
4. **Card-in-Card Nesting** — bordered panels inside bordered outer frames (`content-frame` -> `GlassPanel` -> `GlassInput`). Flatten to max 1 bordered container per logical region.
5. **Fake Blur Everywhere** — applying `backdrop-blur` to flat opaque blocks, scrollable grid cards, or table rows.
6. **Eyebrow Kickers & Emoji Icons** — no `ALL CAPS WIDE TRACKED` labels above headings and no unicode emoji replacing `icons.slint` paths.
7. **Hover-Only Critical Controls Without Keyboard Access** — every actionable icon/card/dialog/menu must support `FocusScope`, `Escape` dismissal, `accessible-role`, and localized `accessible-label`.
8. **Hardcoded English Copy or Unelided Russian Text** — zero bare `"Offline"`, `"Connect"`, or `"1 albums"` remnants.

---

## 9. Cross-Platform Light Theme Family & Centralized Motion System

All theme tokens and motion specs are derived centrally in `harmonia_shared::{theme, motion}` so Desktop and Android stay visually consistent while adapting cleanly to platform idioms.

### 9.1 Appearance Modes & Surface Materials

- **`AppearanceMode`**: `Dark` (default for full backwards compatibility), `Light`, `System` (follows OS `prefers-dark` preference, falling back to `Dark` when unknown).
- **`ThemeTone`**: `Dark`, `Light`.
- **`ThemeMaterial`**:
  - `Glass` — Translucent composite fills with GPU `backdrop-blur` (`enable_blur = true`), top specular rim catchlights, and subtle sheen gradients.
  - `Crisp` — High-clarity opaque/near-opaque surfaces (`enable_blur = false`, `glass_surface_alpha = 0xFF` on light) with crisp dark-alpha hairlines (`#111824` base) and clean elevation shadows.
  - `Soft` — Gentle frosted translucency (`enable_blur = true`, higher surface opacity than `Glass`) with softer rim/border contrast.

### 9.2 Primary Built-In Presets (Zero Yellow/Beige Cast, Zero Green)

| Preset ID | Name | Tone | Material | `bg-main` | `accent-primary` |
|---|---|---|---|---|---|
| `default` | Graphite Dark | Dark | Glass | `#07090C` | `#78BFE8` |
| `pure_white` | Pure White | Light | Crisp | `#FFFFFF` | `#182230` |
| `soft_light` | Soft Light | Light | Soft | `#F7F8FA` | `#222B38` |
| `light_glass` | Light Glass | Light | Glass | `#F2F4F8` | `#1C2636` |

Legacy dark presets (`midnight_slate`, `obsidian_steel`) remain registered after the four primary presets for saved-preference compatibility.

### 9.3 Light Theme Polarity, Contrast & Overlay Rules

- **Validation Floor (`validate_theme_config`)**:
  - `ThemeTone::Dark`: `relative_luminance(background) <= 0.07`, contrast vs `#F2F6F8 >= 7.0`, bright accent contrast `>= 3.0`.
  - `ThemeTone::Light`: `relative_luminance(background) >= 0.72`, contrast vs `#111418 >= 7.0`, accent contrast vs background `>= 4.5`.
- **Neutral Cool-Slate Light Inks (WCAG AA across all surfaces including hover)**:
  - `text-primary`: `#111418`, `text-secondary`: `#434D5B`, `text-muted`: `#566170`, `text-disabled`: `#8E99A7`.
- **Alpha-Aware Borders & Shadows**:
  - Dark themes use `#FFFFFF` hairlines (`border_base`) and `#000000` shadows; Light themes invert `border_base` to `#111824` dark-alpha hairlines (`0x0E`–`0x34`) and cool slate shadows (`#0F1722`, `0x10`–`0x34`) with `#FFFFFF` top catchlights on `Soft`/`Glass`.
- **Zero-Green Semantic Status**:
  - Dark: `status-success` `#78BFE8`, `status-warning` `#D6A456`, `status-error` `#E07A7A`.
  - Light: `status-success` `#1E4D72` (deep slate-blue), `status-warning` `#9A6312`, `status-error` `#B8383B`.

### 9.4 Centralized Motion System (`harmonia_shared::motion::MotionSpec`)

| Token (`HarmoniaTheme`) | Normal (`reduced-motion: false`) | Reduced (`reduced-motion: true`) | Usage |
|---|---|---|---|
| `dur-press` | `120ms` | `0ms` | Tactile button, row, and icon press feedback |
| `dur-state` | `160ms` | `80ms` | Hover tint, focus ring, toggle, selection state |
| `dur-popover` | `190ms` | `90ms` | Context menus, dropdowns, tooltips |
| `dur-dialog` | `210ms` | `100ms` | Modal dialogs and confirmation prompts |
| `dur-screen` | `240ms` | `100ms` | Primary view / tab navigation transitions |
| `dur-player-expand` | `280ms` | `110ms` | Full player drawer / mobile sheet expansion |
| `dur-artwork` | `290ms` | `120ms` | Album / track artwork crossfades |
| `motion-slide-sm` | `8px` | `0px` | Small entrance displacement (popovers, banners) |
| `motion-slide-md` | `16px` | `0px` | Medium screen / drawer slide displacement |
| `motion-sheet-offset` | `28px` | `0px` | Bottom sheet / player expand travel |
| `motion-enable-scale` | `true` | `false` | Micro-press / focus scale transforms |

`ThemePreferences.reduced_motion_override` (`Option<bool>`) overrides OS reduced-motion when `Some(v)`, or follows OS accessibility settings when `None`.

### 9.5 Shared Slint `HarmoniaTheme` Contract (`desktop/ui/theme.slint` & `android/ui/theme.slint`)

Both Desktop and Android `HarmoniaTheme` globals expose these `in-out` properties driven by `DerivedThemeTokens` and `MotionSpec`:
- **Mode & Semantic Surfaces**: `is-light`, `material-mode`, `bg-secondary`, `surface-secondary`, `icon-primary`, `icon-secondary`, `divider`, `player-background`, `player-controls`, `selection-background`, `status-success`, `status-success-bg` (with existing `text-disabled` and `status-*` upgraded to `in-out`).
- **Motion**: `reduced-motion`, `dur-press`, `dur-state`, `dur-popover`, `dur-dialog`, `dur-screen`, `dur-player-expand`, `dur-artwork`, `motion-slide-sm`, `motion-slide-md`, `motion-sheet-offset`, `motion-enable-scale`.


---

## 10. Visual Refinement, 21-Slot Theme Editor, Non-Blocking WCAG & Custom Title Bar

### 10.1 Refined Light Preset Family (`soft_white` Recommended Default)

`default_light_theme()` and `default_light_preset_id()` now resolve to **`soft_white`**. Legacy `"soft_light"` saved references migrate transparently to `"soft_white"` via `migrate_preset_id`, `resolve_effective_theme`, and `ThemeEditorState::new`.

| Preset ID | Name | Tone | Material | `bg-main` | `bg-secondary` / `nav-background` | `card-background` | `surface-elevated` | `text-primary` | `accent-primary` |
|---|---|---|---|---|---|---|---|---|---|
| `default` | Graphite Dark | Dark | Glass | `#07090C` | derived | derived | derived | `#F2F6F8` | `#78BFE8` |
| `soft_white` | **Soft White** *(Recommended Light)* | Light | Soft | `#F5F6F8` | `#ECEFF3` | `#FFFFFF` | `#E4E8EE` | `#181F29` | `#253244` |
| `pearl` | Pearl | Light | Soft | `#EFF2F6` | `#E5E9F0` | `#F9FAFC` | `#F9FAFC` | `#1A212C` | `#2E3D52` |
| `pure_white` | Pure White | Light | Crisp | `#FFFFFF` | `#F3F5F8` | `#FFFFFF` | `#E8ECF2` | `#111418` | `#182230` |
| `light_glass` | Light Glass | Light | Glass | `#EEF1F6` | frosted tint | frosted white | `#D8E0EC` | `#141A23` | `#1F2B3D` |

`pure_white` uses crisp `#11182422` standard hairlines (`border_alpha_standard = 0x22`). `midnight_slate` and `obsidian_steel` remain registered as legacy dark presets.

### 10.2 21-Slot Per-Token Customization (`ThemeColorSlot` & `ThemeColorOverrides`)

`CustomThemeConfig` carries `#[serde(default)] pub overrides: ThemeColorOverrides` and `#[serde(default)] pub allow_low_contrast: bool`. All 21 customizable roles serialize as optional `Option<RgbColor>` fields (omitted when `None` for backwards-compatible JSON):

`bg_main`, `bg_secondary`, `surface_primary`, `surface_secondary`, `surface_elevated`, `text_primary`, `text_secondary`, `text_muted`, `accent_primary`, `accent_secondary`, `button_bg`, `button_fg`, `icon_primary`, `icon_secondary`, `border`, `divider`, `player_background`, `player_controls`, `selection_hover`, `nav_background`, `card_background`.

Polarity is auto-inferred from the effective `bg_main` relative luminance (`>= 0.45` = light). Explicit overrides are applied verbatim without silently overwriting unrelated user choices. `harmonia_shared::theme` also exposes `rgb_to_hsl`, `hsl_to_rgb`, and `parse_hsl_channels` alongside HEX/RGB/HSV helpers.

### 10.3 Non-Blocking WCAG Contrast Analyzer

`analyze_theme_contrast(&CustomThemeConfig) -> ContrastReport` evaluates:
- **Normal text (4.5:1):** `text_primary` on `bg_main` & `card_background`, `text_secondary` on `bg_main` & `card_background`, `button_fg` on `button_bg`.
- **UI & controls (3.0:1):** `accent_primary` on `bg_main` & `card_background`, `player_controls` on `player_background`, `icon_primary` on `bg_main`.

Bright light backgrounds are **never** rejected for luminance. Users may always keep custom colors (`acknowledge_low_contrast()` -> `allow_low_contrast = true`) or apply one-click suggestions (`preview_contrast_suggestion(slot)` / `apply_contrast_suggestion(slot)`). Palette management adds `rename_custom_palette(id, new_name)` and `duplicate_palette(id, new_name)`.

### 10.4 Expanded Motion Timing Spec (`harmonia_shared::motion::MotionSpec`)

| Constant | Normal | Reduced (`0–110ms`, fade-only) | `HarmoniaTheme` Property |
|---|---|---|---|
| `PRESS_MS` | `110ms` | `0ms` | `dur-press` |
| `HOVER_MS` | `125ms` | `60ms` | `dur-hover` |
| `TOGGLE_MS` | `150ms` | `70ms` | `dur-toggle` |
| `STATE_MS` | `160ms` | `80ms` | `dur-state` |
| `POPOVER_MS` | `190ms` | `90ms` | `dur-popover` |
| `DIALOG_MS` | `210ms` | `100ms` | `dur-dialog` |
| `CARD_EXPAND_MS` | `220ms` | `100ms` | `dur-card-expand` |
| `SCREEN_MS` | `240ms` | `100ms` | `dur-screen` |
| `LARGE_PANEL_MS` | `260ms` | `110ms` | `dur-large-panel` |
| `PLAYER_EXPAND_MS` | `280ms` | `110ms` | `dur-player-expand` |
| `ARTWORK_MS` | `290ms` | `110ms` | `dur-artwork` |

Spatial displacement (`slide_sm_px`, `slide_md_px`, `sheet_offset_px`) collapses to `0.0` and `enable_scale` becomes `false` under reduced motion.

### 10.5 Wave 2 Slint `HarmoniaTheme` Properties & Custom Title Bar

Wave 2 adds these `in-out` properties to `HarmoniaTheme`:
- **Color & Surface:** `button-bg`, `button-fg`, `accent-secondary`, `nav-background`, `card-background`
- **Motion:** `dur-hover`, `dur-toggle`, `dur-card-expand`, `dur-large-panel`
- **Custom Title Bar (Desktop):** `titlebar-bg`, `titlebar-fg`
