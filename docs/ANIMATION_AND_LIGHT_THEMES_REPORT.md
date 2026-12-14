# Harmonia Cross-Platform Animation System & Light Theme Expansion — Verification & Integration Report

**Date:** 2026-12-14  
**Scope:** Harmonia Shared Design System (`harmonia-shared`), Desktop (`Client`, `Lite`, `Server`), Android (`Full`, `Lite`)  
**Final Status:** **PASS WITH LIMITATIONS** (All 6 Rust suites + 2 Android Kotlin JVM suites passed; all 5 release editions built, signed/icon-verified, and staged into isolated `AnimationThemes\` directories; Desktop Lite live Skia D3D12 visual & memory verification passed across all 4 presets; no physical ARM64 Android device attached for on-device refresh-rate/battery profiling)

---

## 1. Initial Architecture Audit

Before implementing the cross-platform light theme family and centralized motion system, the existing codebase was audited across `shared/`, `desktop/`, and `android/`:

- **Theme Model (`shared/src/theme.rs`):** Originally supported dark-only presets (`default`, `midnight_slate`, `obsidian_steel`) with `validate_theme_config` rejecting any background with `relative_luminance > 0.07` (`ThemeValidationError::BackgroundTooBright`), and `DerivedThemeTokens` lacked explicit polarity (`is_light`), material modes (`Glass`/`Crisp`/`Soft`), dark-alpha border/shadow/scrim tokens, and dedicated light-safe player/icon/selection/divider semantic tokens.
- **Slint UI Color Hygiene:** Several Slint UI components across `desktop/ui/` and `android/ui/` used legacy dark-only hex literals (for example, `android/ui/views/player_sheet.slint` contained 6 dark-only surface/overlay hex literals, and `android/ui/views/settings_view.slint` line 883 used `#0B0E14`), while `HarmoniaTheme` lacked `in-out` motion duration/travel tokens and light-mode semantics.
- **Motion Timing & Accessibility:** Animation durations (`dur-hover`, `dur-icon`, `dur-card`, `dur-panel`, `dur-dialog`) were scattered as fixed Slint constants without a centralized Rust `MotionSpec`, OS reduced-motion detection (`SPI_GETCLIENTAREAANIMATION` on Windows; `Settings.Global.ANIMATOR_DURATION_SCALE` on Android), or a user `reduced_motion_override` setting.
- **Platform Integration:** Desktop lacked Windows dark/light personalization polling (`HKCU\...\Personalize\AppsUseLightTheme`) and reduced-motion query; Android lacked `HarmoniaActivity` -> `HarmoniaBridge.nativeOnSystemAppearance` -> Rust live theme/motion synchronization and `WindowInsetsControllerCompat` light/dark system bar icon polarity switching (`setSystemBarAppearance`).
- **Backup Baseline Created:** Wave 1 created an immutable pre-change snapshot of 62 tracked files with `SHA256_MANIFEST.txt` at `F:\Harmonia\backuped_01.12\AnimationThemes\20261214_175812\`.

---

## 2. Files Changed

Verified against `F:\Harmonia\backuped_01.12\AnimationThemes\20261214_175812\SHA256_MANIFEST.txt` (52 modified files from the 62-file snapshot, plus 1 new source file and 2 documentation files):

### New Files
- `shared/src/motion.rs` — Centralized motion timing constants, `MotionSpec`, `resolve_reduced_motion`, and unit tests.
- `docs/ANIMATION_AND_LIGHT_THEMES_REPORT.md` — This final QA & integration report.

### Shared (`shared/`)
- `shared/src/lib.rs` — Exports `pub mod motion;` and `pub use motion::*;`.
- `shared/src/theme.rs` — Added `ThemeTone`, `AppearanceMode`, `ThemeMaterial`, 4 primary built-in presets (`default`, `pure_white`, `soft_light`, `light_glass`) + 2 legacy dark presets, expanded `CustomThemeConfig`, `ThemePreferences`, `DerivedThemeTokens`, `resolve_effective_theme`, `ThemeEditorState` helpers, light/dark validation, and comprehensive unit tests.

### Desktop (`desktop/`)
- `desktop/docs/HARMONIA_DESIGN_SYSTEM.md` — Added Section 9 documenting Light Theme Family, contrast rules, and Centralized Motion System.
- `desktop/src/main.rs` — Added Win32 `detect_os_prefers_dark()` and `detect_os_reduced_motion()`, `apply_theme_to_desktop_window`, `apply_motion_to_desktop_window`, live OS change polling in `System`/auto modes, UI callbacks (`set_appearance_mode`, `set_reduced_motion_mode`), and `desktop_light_themes_motion_tokens_and_os_detection_invariants` unit test.
- `desktop/src/i18n.rs` — Added RU/EN localization for Appearance Mode, Reduce Motion, and Theme Presets/descriptions.
- `desktop/ui/theme.slint`, `desktop/ui/types.slint`, `desktop/ui/strings.slint`, `desktop/ui/app.slint`
- `desktop/ui/components/`: `glass_button.slint`, `glass_card.slint`, `glass_context_menu.slint`, `glass_dialog.slint`, `glass_input.slint`, `glass_panel.slint`, `glass_player.slint`, `glass_playlist_dialogs.slint`, `glass_select.slint`, `glass_theme_editor.slint`, `queue_panel.slint`, `sidebar.slint`, `top_bar.slint`, `track_row.slint`
- `desktop/ui/views/`: `albums_view.slint`, `artists_view.slint`, `playlists_view.slint`, `settings_view.slint`

### Android (`android/`)
- `android/app/proguard-rules.pro` — ProGuard keep rules for updated `HarmoniaBridge` / `HarmoniaActivity` JNI callbacks.
- `android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt` — OS night/light & `ANIMATOR_DURATION_SCALE` reduced-motion detection across lifecycle & `onConfigurationChanged`, plus `setSystemBarAppearance(isLight)` via `WindowInsetsControllerCompat`.
- `android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt` — `nativeOnSystemAppearance(isDark, reducedMotion)` JNI bridge.
- `android/src/bridge.rs` — `SystemAppearance` struct, `nativeOnSystemAppearance` JNI export, and `#[cfg(not(target_os = "android"))]` host stubs.
- `android/src/i18n.rs` — RU/EN localization for Appearance Mode, Reduce Motion, and Theme Presets.
- `android/src/lib.rs` — Expanded `apply_theme_to_mobile_window`, added `apply_motion_to_mobile_window`, wired `set_appearance_mode`, `set_reduced_motion_mode`, `set_system_appearance`, preset selection, and `android_light_themes_appearance_modes_and_motion_wiring` test.
- `android/ui/theme.slint`, `android/ui/types.slint`, `android/ui/strings.slint`, `android/ui/mobile_app.slint`
- `android/ui/components/`: `bottom_nav.slint`, `glass_overlay.slint`, `glass_surface.slint`, `media_cards.slint`, `mini_player.slint`, `touch_button.slint`, `touch_input.slint`, `touch_select.slint`, `touch_theme_editor.slint`
- `android/ui/views/`: `home_view.slint`, `library_view.slint`, `pairing_sheet.slint`, `player_sheet.slint`, `playlist_sheets.slint`, `queue_sheet.slint`, `settings_view.slint`

*(Unchanged from backup: `icons.slint`, `devices_view.slint`, `search_view.slint` on both platforms; `downloads_view.slint` on Android; `home_view.slint`, `tracks_view.slint`, `skia_poc_view.slint` on Desktop.)*

---

## 3. Shared Design-System Changes

- **`harmonia_shared::theme` (`shared/src/theme.rs`):**
  - `ThemeTone { Dark, Light }`, `AppearanceMode { Dark, Light, System }` (defaults to `Dark` for full backwards compatibility with existing `preferences.json`), `ThemeMaterial { Glass, Crisp, Soft }`.
  - `CustomThemeConfig` extended with `#[serde(default)] tone` and `#[serde(default)] material`.
  - `ThemePreferences` extended with `#[serde(default)] appearance_mode`, `preferred_dark_preset_id` (default `"default"`), `preferred_light_preset_id` (default `"pure_white"`), and `reduced_motion_override: Option<bool>`.
  - `validate_theme_config(cfg)` enforces polarity-aware floors:
    - `ThemeTone::Dark`: `relative_luminance(background) <= 0.07`, contrast vs `#F2F6F8 >= 7.0`, bright accent contrast `>= 3.0`.
    - `ThemeTone::Light`: `relative_luminance(background) >= 0.72`, contrast vs `#111418 >= 7.0`, accent contrast vs background `>= 4.5`.
  - `derive_theme_tokens(cfg)` outputs complete `DerivedThemeTokens` including light/dark `border_base` (`#111824` dark-alpha hairlines on Light; `#FFFFFF` on Dark), cool slate shadows (`#0F1722` on Light), `rim_color`/`sheen_color`/`scrim_color` alpha tokens, `glass_*_alpha`, `enable_blur` (`false` for `Crisp`), `player_background`, `player_controls`, `selection_background`, `icon_primary`/`icon_secondary`, `divider`, and Zero-Green semantic status colors (`status_success` `#78BFE8` on Dark / `#1E4D72` on Light).
  - `resolve_effective_theme(&ThemePreferences, os_prefers_dark: Option<bool>) -> CustomThemeConfig` resolves `Dark`/`Light`/`System` modes cleanly while remembering per-polarity user presets.
- **`harmonia_shared::motion` (`shared/src/motion.rs`):**
  - `MotionSpec` struct and `MotionSpec::resolve(reduced_motion: bool)` + `resolve_reduced_motion(override_opt, os_reduced_motion)`.
- **Slint Global Contract (`desktop/ui/theme.slint` & `android/ui/theme.slint`):**
  - Both expose matching `in-out` semantic tokens (`is-light`, `material-mode`, `bg-secondary`, `surface-secondary`, `icon-primary`, `icon-secondary`, `divider`, `player-background`, `player-controls`, `selection-background`, `status-success`, `status-success-bg`, plus upgraded `text-disabled`, `status-warning*`, `status-error*`) and `in-out` motion tokens (`reduced-motion`, `dur-press`, `dur-state`, `dur-popover`, `dur-dialog`, `dur-screen`, `dur-player-expand`, `dur-artwork`, `motion-slide-sm`, `motion-slide-md`, `motion-sheet-offset`, `motion-enable-scale`).
  - Blur tokens (`blur-surface`, `blur-floating`, `blur-modal`) are gated by `blur-enabled && material-mode != "crisp"` on Desktop and `blur-enabled` on Android.

---

## 4. Implemented Themes

Four primary built-in presets are exposed in Settings (with `2x2` / `4x1` Visual Theme Preview Swatch Cards on Desktop and touch preview cards on Android), plus two legacy dark presets retained for backwards compatibility:

| Preset ID | Display Name | Tone | Material | `bg-main` | `accent-primary` | Blur | Notes |
|---|---|---|---|---|---|---|---|
| `default` | Graphite Dark | Dark | Glass | `#07090C` | `#78BFE8` | Enabled | Default dark theme (`Glass` translucency & specular rims) |
| `pure_white` | Pure White | Light | Crisp | `#FFFFFF` | `#182230` | Disabled (`0xFF` opaque) | High-clarity crisp white canvas, dark-alpha `#111824` hairlines |
| `soft_light` | Soft Light | Light | Soft | `#F7F8FA` | `#222B38` | Enabled (`0xF2–0xFA`) | Cool-neutral frosted light surface, zero yellow/beige cast |
| `light_glass` | Light Glass | Light | Glass | `#F2F4F8` | `#1C2636` | Enabled (`0xC2–0xEB`) | Cool translucent light glass with `#FFFFFF` top catchlights |
| `midnight_slate` | Midnight Slate | Dark | Glass | `#0A0D12` | `#6CAEE0` | Enabled | Legacy dark preset preserved |
| `obsidian_steel` | Obsidian Steel | Dark | Glass | `#07090B` | `#8EC5E8` | Enabled | Legacy dark preset preserved |

- **Color Hygiene Audit:** Automated scan across `desktop/ui/**/*.slint` and `android/ui/**/*.slint` (excluding `theme.slint` and `skia_poc_view.slint`) confirmed zero leftover dark-only surface, text, or border hex literals. Only mathematical HSV picker gradients (`#FFFFFF`/`#000000`/`#FF0000`..), transparent gradient stops (`#00000000`), `#000000` on `IconHarmonia` chibi badge, and light-aware swatch borders (`pal.is_light ? #1118241C : #FFFFFF18`) remain.
- **Zero-Green & Cool-Neutral Compliance:** Verified by unit tests in `shared/src/theme.rs` (`status_success.b >= status_success.g` and `preset.background.b >= preset.background.r` on all light presets, with WCAG AA/AAA text & accent contrast >= 4.5 / >= 7.0 across `bg_main`, `bg_sidebar`, `bg_stage`, `surface_card`, `surface_elevated`, and `surface_hover`).

---

## 5. Animation Inventory

All animations are purely reactive Slint property transitions (zero polling timers or continuous idle loops):

- **Desktop (`desktop/ui/`):**
  - `glass_button.slint`: Background/opacity/border-color transitions (`dur-press` / `dur-state`) and subtle vertical press travel (`1px` gated by `motion-enable-scale`, `dur-press`).
  - `glass_card.slint`: Hover zoom (`zoom-extra` gated by `motion-enable-scale`, `dur-card`), card background tint (`dur-card`), play-overlay opacity & lift (`dur-state`), press background (`dur-press`).
  - `glass_context_menu.slint`: Scrim/menu opacity & `motion-slide-sm` entrance (`dur-popover`), item hover background/text (`dur-state`).
  - `glass_dialog.slint` & `glass_playlist_dialogs.slint`: Backdrop opacity & dialog `motion-slide-sm` entrance (`dur-dialog`).
  - `glass_input.slint`, `glass_select.slint`, `glass_panel.slint`, `glass_theme_editor.slint`: Focus ring, border, background, and dropdown transitions (`dur-state`, `dur-popover`).
  - `sidebar.slint`: Active rail indicator & nav row state highlights (`dur-state`).
  - `track_row.slint`: Row hover/selection tint and icon emphasis (`dur-state` / `dur-press`).
  - `glass_player.slint`: Player shell background & title state (`dur-state`), artwork/placeholder crossfade (`dur-artwork`), artwork box press contraction and seek/volume track & thumb press expansion (`dur-press`, `motion-enable-scale`).
  - `queue_panel.slint`: Drawer `width` (`reduced-motion ? 0ms : dur-panel`, `cubic-bezier(0.22, 1.0, 0.36, 1.0)`) and `opacity` (`dur-panel`), row highlight (`dur-state`), remove button (`dur-press`).
  - `app.slint`, `albums_view.slint`, `artists_view.slint`, `playlists_view.slint`, `settings_view.slint`: Top-level tab transitions (`dur-screen`, `motion-slide-sm`, `visible: self.opacity > 0.01`), hierarchical grid-to-detail horizontal transitions (`motion-slide-md`, preserving `sv-grid` scroll position), and Appearance/Reduced-Motion segmented pill slides (`dur-state`).
- **Android (`android/ui/`):**
  - `touch_button.slint`, `media_cards.slint`, `touch_input.slint`, `touch_select.slint`, `touch_theme_editor.slint`: Tactile press contraction (`motion-enable-scale`, `dur-press`) and state tint transitions (`dur-state`, `dur-popover`).
  - `bottom_nav.slint`: Active indicator bar width/color/opacity transitions (`dur-state`).
  - `mini_player.slint`: Press background/button contraction (`dur-press`, `motion-enable-scale`), artwork crossfade (`dur-artwork`), playing border/title/progress-fill state highlight (`dur-state`).
  - `player_sheet.slint`: Independent scrim fade + `sheet-container` `y` (`motion-sheet-offset`, `dur-player-expand`, `cubic-bezier(0.22, 1.0, 0.36, 1.0)`) wrapped inside 1:1 swipe-dismiss `drag-layer`, `dur-artwork` cover/glow crossfades, and `dur-press` seek knob & transport button contraction (`motion-enable-scale`).
  - `queue_sheet.slint`, `pairing_sheet.slint`, `playlist_sheets.slint`, `glass_overlay.slint`: Scrim fade + sheet `motion-sheet-offset` slide-up (`dur-dialog`, `cubic-bezier(0.22, 1.0, 0.36, 1.0)`), collapsing to fade-only under `reduced-motion`.
  - `mobile_app.slint`, `home_view.slint`, `library_view.slint`, `settings_view.slint`: Tab transitions (`dur-screen`, `motion-slide-sm`), hierarchical `LibraryView` navigation (`x` + `opacity` preserving `ListView` virtualization & scroll), and segmented Appearance/Motion pill indicator (`x`, `cubic-bezier(0.22, 1.0, 0.36, 1.0)`).

---

## 6. Timing & Easing Specification

Canonical values resolved by `harmonia_shared::motion::MotionSpec::resolve`:

| Token (`HarmoniaTheme`) | Normal (`reduced-motion: false`) | Reduced (`reduced-motion: true`) | Primary Easing Curves |
|---|---:|---:|---|
| `dur-press` | `120ms` | `0ms` | `ease-out` |
| `dur-state` | `160ms` | `80ms` | `ease-in-out` / `ease-out` |
| `dur-popover` | `190ms` | `90ms` | `ease-out` |
| `dur-dialog` | `210ms` | `100ms` | `ease-out` / `cubic-bezier(0.22, 1.0, 0.36, 1.0)` |
| `dur-screen` | `240ms` | `100ms` | `ease-out` / `cubic-bezier(0.22, 1.0, 0.36, 1.0)` |
| `dur-player-expand` | `280ms` | `110ms` | `cubic-bezier(0.22, 1.0, 0.36, 1.0)` |
| `dur-artwork` | `290ms` | `120ms` | `ease-out` |
| `motion-slide-sm` | `8px` | `0px` | — |
| `motion-slide-md` | `16px` | `0px` | — |
| `motion-sheet-offset` | `28px` | `0px` | — |
| `motion-enable-scale` | `true` | `false` | — |

---

## 7. Reduced-Motion Behavior

- **Preference Precedence (`resolve_reduced_motion`):**
  - `reduced_motion_override = None` (`"system"`): follows Windows `SPI_GETCLIENTAREAANIMATION` (`!enabled`) or Android `Settings.Global.ANIMATOR_DURATION_SCALE == 0f`.
  - `reduced_motion_override = Some(true)` (`"on"`): forces reduced motion on regardless of OS setting.
  - `reduced_motion_override = Some(false)` (`"off"`): forces normal motion regardless of OS setting.
- **Visual Transformation When Reduced:**
  - Spatial travel tokens (`motion-slide-sm`, `motion-slide-md`, `motion-sheet-offset`) collapse to `0px`.
  - `motion-enable-scale` becomes `false`, disabling press shrink/zoom micro-transforms.
  - `dur-press` collapses to `0ms` (instant press feedback).
  - Non-press transitions collapse to short, calm opacity crossfades (`80ms–120ms`); sheets/drawers disable spatial slide and fade cleanly.

---

## 8. Performance Considerations

- **Zero Idle Loops:** No continuous breathing, pulsing, or frame-polling timers were added. Animations only trigger on real user input or state transitions.
- **Backdrop Blur Policy:** `Crisp` (`Pure White`) sets `enable_blur = false` (`glass_surface_alpha = 0xFF`), avoiding backdrop blur overhead entirely; `Soft Light` and `Light Glass` keep lightweight GPU blur (`Skia D3D12` on Desktop), and Desktop `--software`/`--low-ram` continues to force blur off.
- **Virtualization & Scroll Preservation:** `AlbumsView`, `ArtistsView`, `PlaylistsView` on Desktop preserve `sv-grid` scroll offsets across detail transitions; `LibraryView` on Android preserves `ListView` virtualization during tab/hierarchy transitions.
- **Measured Desktop Lite Steady-State Footprint (Skia Winit + WGPU Direct3D 12, isolated catalog):**
  - `Graphite Dark` (`default`): Working Set **144.93 MB**, Private RAM **250.05 MB**
  - `Pure White` (`pure_white`): Working Set **143.68 MB**, Private RAM **249.10 MB**
  - `Soft Light` (`soft_light`): Working Set **143.88 MB**, Private RAM **249.67 MB**
  - `Light Glass` (`light_glass`): Working Set **143.47 MB**, Private RAM **249.37 MB**
  - Active renderer verified on all runs via `verify_post_show_graphics_backend`: `Slint Skia (Winit + WGPU Direct3D 12) | d3d12.dll=true dxgi.dll=true d3d11.dll=false opengl32.dll=true vulkan-1.dll=false`.

---

## 9. Tests Performed & Exact Results

### Rust Test Suites (All executed with `cargo +stable-x86_64-pc-windows-msvc ... --offline`)
1. `cargo +stable-x86_64-pc-windows-msvc test --offline -p harmonia-shared`:
   - **Result:** **31 passed, 0 failed, 0 ignored** (doc-tests: 0).
2. `cargo +stable-x86_64-pc-windows-msvc test --offline -p harmonia-desktop --bins --tests`:
   - **Result:** **58 passed, 0 failed, 1 ignored** (`player_and_library_tests::benchmark_desktop_play_subsystems` pre-existing benchmark test ignored; `embedded_server_integration` & `lite_integration` run 0 without feature flags).
3. `cargo +stable-x86_64-pc-windows-msvc test --offline -p harmonia-desktop --features lite --test lite_integration`:
   - **Result:** **6 passed, 0 failed, 0 ignored**.
4. `cargo +stable-x86_64-pc-windows-msvc test --offline -p harmonia-desktop --features embedded-server --test embedded_server_integration`:
   - **Result:** **4 passed, 0 failed, 0 ignored**.
5. `Set-Location F:\Harmonia\android; cargo +stable-x86_64-pc-windows-msvc test --offline --lib --test android_ui_listview_tests` (Android Full):
   - **Result:** `--lib` **16 passed, 0 failed**; `android_ui_listview_tests` **2 passed, 0 failed** (Total: **18 passed, 0 failed**).
6. `Set-Location F:\Harmonia\android; cargo +stable-x86_64-pc-windows-msvc test --offline --features lite --lib --test android_ui_listview_tests --test lite_integration_tests` (Android Lite):
   - **Result:** `--lib` **17 passed, 0 failed**; `android_ui_listview_tests` **2 passed, 0 failed**; `lite_integration_tests` **5 passed, 0 failed** (Total: **24 passed, 0 failed**).

### Android Kotlin JVM Unit Tests
7. `Set-Location F:\Harmonia\android; & 'C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat' ':app:testFullDebugUnitTest' ':app:testLiteDebugUnitTest' '-Pharmonia.skipCargoNdk=true' '--no-daemon' '--offline'`:
   - **Full Debug Unit Test:** **26 passed, 0 failed, 0 skipped** (`HarmoniaPlaybackControllerTest`: 19, `SafMusicScannerTest`: 5, `HarmoniaWindowInsetsHelperTest`: 2).
   - **Lite Debug Unit Test:** **26 passed, 0 failed, 0 skipped** (`HarmoniaPlaybackControllerTest`: 19, `SafMusicScannerTest`: 5, `HarmoniaWindowInsetsHelperTest`: 2).

### Binary, APK, JNI, Icon, & Visual Verification
- **PE Icon Count (`ExtractIconEx`):** Desktop Client = `1`, Desktop Lite = `1`, Desktop Server = `1`.
- **Android APK Signing (`apksigner verify --print-certs`):** Both Full and Lite APKs verified cleanly (Android Debug cert SHA-256 `0e69fd9b8f0dfce5c912d5c0c9664650ae7ef6b0e79d7f8b5ad436a251732e08`).
- **Android Badging (`aapt2 dump badging`):**
  - Full: `package: name='dev.harmonia.android' versionCode='1' versionName='0.1.0'`, `application-label:'Harmonia'`, `native-code: 'arm64-v8a'`.
  - Lite: `package: name='dev.harmonia.android.lite' versionCode='1' versionName='0.1.0'`, `application-label:'Harmonia Lite'`, `native-code: 'arm64-v8a'`.
- **Android JNI Symbol Exports (`llvm-nm -D --defined-only`):** Verified `Java_dev_harmonia_android_HarmoniaBridge_nativeOnSystemAppearance` and all existing `HarmoniaBridge` JNI symbols are present in both Full (`libharmonia_android.so`: `28,199,240` bytes) and Lite (`libharmonia_android.so`: `27,803,640` bytes) `arm64-v8a` libraries.
- **Live Desktop Lite Visual Inspection:**
  - Verified `--verify-screenshots` (17 snapshots via Slint `take_snapshot` on `Graphite Dark`) and isolated `PrintWindow` full-DPI (`2071x1208`) captures on **Pure White**, **Soft Light**, and **Light Glass** (Settings & Home/Library views). Confirmed crisp text/icon contrast, dark-alpha hairlines, high-contrast player bar & volume slider, Appearance Mode & Reduce Motion segmented controls, Theme Preset preview cards, and clean Lite isolation.
- **Temporary Cache Cleanup:** Removed `F:\Harmonia\target`, `F:\Harmonia\android\target`, `F:\Harmonia\android\app\build`, `F:\Harmonia\android\.gradle`, `%TEMP%\skia-binaries-*.tar.gz`, and `%TEMP%\harmonia_anim_*`. `Volume F:` free space after cleanup: **143.14 GB / 237.69 GB**.

---

## 10. Build Output Paths

All 5 release editions were built into isolated `AnimationThemes\` directories without touching existing staged builds:

1. **Harmonia Desktop Client (Release):**
   `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Client\Desktop\AnimationThemes\harmonia-desktop.exe`
2. **Harmonia Desktop Lite (Release, `--features lite`):**
   `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop\AnimationThemes\harmonia-desktop.exe`
3. **Harmonia Desktop Server (Release, `--features embedded-server`):**
   `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\AnimationThemes\harmonia-desktop.exe`
4. **Harmonia Android Full (Release, `arm64-v8a`, R8):**
   - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\AnimationThemes\harmonia-android-full-release.apk`
   - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\AnimationThemes\output-metadata.json`
5. **Harmonia Android Lite (Release, `arm64-v8a`, R8):**
   - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android\AnimationThemes\harmonia-android-lite-release.apk`
   - `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android\AnimationThemes\output-metadata.json`

---

## 11. SHA-256 Hashes

| Edition / Artifact | Size (Bytes) | SHA-256 |
|---|---:|---|
| Desktop Client (`harmonia-desktop.exe`) | 33,342,976 | `A6A1EAC4F8A63ABA32233EA1ED968777A7260BF88F7A3752AC40772D087AEDFA` |
| Desktop Lite (`harmonia-desktop.exe`) | 33,711,616 | `12E5345658AAF7C438E30288675BC2DEABF1FE51C11383D6B35AE452AAC62A7F` |
| Desktop Server (`harmonia-desktop.exe`) | 38,897,664 | `E0A4FF091562B2BB4CD571B928BA8C4D72DCEF1C7C4045E1CF8080BA3B960777` |
| Android Full (`harmonia-android-full-release.apk`) | 11,876,434 | `82345F7B124C51CB0F58CC17FE10D447B015B402DDFDAD1983CAA05EF4726A2D` |
| Android Full `output-metadata.json` | 729 | `CA67310EFA13F01554432F9525C1EDFDC0DE7C4DC6F80804BEEF5EC72BB671D5` |
| Android Lite (`harmonia-android-lite-release.apk`) | 11,737,226 | `109EEEF209E982675C0D923A2C630394279BBF1986EC126F3AB1F393B769184D` |
| Android Lite `output-metadata.json` | 734 | `DBF3C93F0485FECA504591F7A53926084B4D69FAF4C8C6A457875FF18E2DFB34` |

---

## 12. Known Limitations

- **No Physical ARM64 Android Device Attached (`adb devices` empty):** Runtime on-device Android verification—including physical 60/90/120 Hz frame-pacing, swipe-to-dismiss `PlayerSheet` touch latency, `WindowInsetsControllerCompat` status/nav bar icon polarity rendering, live OS dark-mode / `ANIMATOR_DURATION_SCALE` switching, and battery/thermal profiling—could not be executed on physical hardware in this environment. Android correctness in this report is backed by Rust Full/Lite unit & Slint structural tests, Kotlin JVM unit tests, Cargo NDK `arm64-v8a` release compilation, R8 minification, `apksigner`, `aapt2`, and `llvm-nm` JNI symbol verification.
- **Desktop Headless/Non-Interactive Desktop Station:** `Graphics.CopyFromScreen` failed with `"The handle is invalid"` under the non-interactive session; full visual verification was performed using Slint's built-in `take_snapshot` (`--verify-screenshots`) and Win32 `PrintWindow(..., PW_RENDERFULLCONTENT)` on real running Desktop Lite windows.

---

## 13. Edition Coverage & Feature Compatibility Confirmation

- **All 5 Editions Addressed:** Confirmed across **Desktop Client**, **Desktop Lite**, **Desktop Server**, **Android Full**, and **Android Lite** — each shares the `harmonia_shared::{theme, motion}` core, exposes the Light Theme Family + Appearance Mode + Reduce Motion controls, preserves Lite feature isolation (`!is-lite` / `#[cfg(not(feature = "lite"))]`), and builds cleanly into its dedicated `AnimationThemes\` release output.
- **Playback & Existing Features Functional:** Verified by Desktop unit/integration suites (including WAV/MP3 seeking, range streaming, bounded cache, shuffle/repeat, playlist CRUD, embedded server integration, Lite local catalog integration) and Android Full/Lite Rust + Kotlin playback controller, SAF scanner, and ListView virtualization suites. All production assets (`music/`, `data/harmonia.db`, `server/config.toml`, `target-staged/`, `backuped_01.12/`, and pre-existing staged builds) remain untouched.

---

## 14. Final Status

**PASS WITH LIMITATIONS** — Ready for on-device Android validation once a physical ARM64 Android device is connected.
