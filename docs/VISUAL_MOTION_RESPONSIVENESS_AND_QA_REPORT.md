# Harmonia — Visual Refinement, Custom Title Bar, Motion Design, Responsiveness & Cross-Platform QA Report

**Date:** 2026-12-23  
**Wave:** Wave 3 — Integration, Build, Verification & Release QA (`qa-release-v2`)  
**Workspace:** `F:\Harmonia`  
**Backup Location:** `F:\Harmonia\backuped_01.12\VisualRefinementQA\20261223_210059` (63 files + `SHA256_MANIFEST.txt`)  
**Final Status:** **`PASS WITH LIMITATIONS`**

> Safety & isolation note: Production music files, `F:\Harmonia\data\harmonia.db`, `F:\Harmonia\server\config.toml`, `F:\Harmonia\target-staged`, Tailscale configuration, firewall rules, pairing credentials, `F:\Harmonia\backuped_01.12`, and pre-existing staged builds were never modified. All 5 new release builds were emitted into isolated `VisualRefinementQA\` directories.

---

## 1. Executive Summary

Wave 1 and Wave 2 delivered a unified 5-preset light/dark theme system with a 21-slot custom color editor and non-blocking WCAG contrast analysis, a native Win32/DWM custom title bar across all 3 Windows desktop editions, expanded motion timing tokens with full `reduced-motion` support, and responsiveness improvements (local-first debounced search, off-UI-thread preference persistence, and non-blocking artwork decode).

Wave 3 ran the full automated test suites across Shared, Server, Desktop (default / `lite` / `embedded-server`), and Android (Full / Lite Rust + Gradle unit tests), compiled and verified all 5 release artifacts into isolated `VisualRefinementQA\` directories, executed live Desktop window/theme/title-bar verification with screenshot inspection, and documented all honest findings and limitations.

---

## 2. Theme System (`harmonia-shared::theme`)

- **5 Primary Built-in Presets** (plus legacy `midnight_slate` and `obsidian_steel`):
  1. `default` — **Graphite Dark** (`#07090C` bg, `#78BFE8` accent, Dark / Glass)
  2. `soft_white` — **Soft White** (Recommended default light theme, `#F5F6F8` bg, `#ECEFF3` nav, `#FFFFFF` card, `#E4E8EE` elevated, `#181F29`/`#4A5565`/`#687385` text, `#253244` accent, Light / Soft)
  3. `pearl` — **Pearl** (`#EFF2F6` bg, `#E5E9F0` nav, `#F9FAFC` card, `#1A212C` text, `#2E3D52` accent)
  4. `pure_white` — **Pure White** (`#FFFFFF` bg, `#F3F5F8` nav, `#E8ECF2` elevated, `#111418` text, `#182230` accent, Light / Crisp)
  5. `light_glass` — **Light Glass** (`#EEF1F6` bg, frosted white surfaces, `#141A23` text, `#1F2B3D` accent, Light / Glass)
- **Migration:** `migrate_preset_id("soft_light") -> "soft_white"` applied in `find_valid_theme_by_id`, `resolve_effective_theme`, `ThemeEditorState::new`, `select_palette`, `set_appearance_mode`, and `duplicate_palette`.
- **21-Slot Custom Theme Editor (`ThemeColorSlot` / `ThemeColorOverrides`):**
  - Slots: `BgMain`, `BgSecondary`, `SurfacePrimary`, `SurfaceSecondary`, `SurfaceElevated`, `TextPrimary`, `TextSecondary`, `TextMuted`, `AccentPrimary`, `AccentSecondary`, `ButtonBg`, `ButtonFg`, `IconPrimary`, `IconSecondary`, `Border`, `Divider`, `PlayerBackground`, `PlayerControls`, `SelectionHover`, `NavBackground`, `CardBackground`.
  - Auto-polarity inference from effective `bg_main` luminance (`>= 0.45`). Explicit user overrides apply verbatim without clobbering unrelated colors.
  - Supports HSV square + hue bar, HEX, RGB, and HSL inputs, plus Rename, Duplicate, Reset Single Color, and Reset Theme.
- **Non-Blocking WCAG Contrast Analysis:**
  - `analyze_theme_contrast` / `validate_custom_theme_non_blocking` return `ContrastReport` with ratios and `ContrastIssue` suggestions (`suggest_accessible_color`).
  - Removed legacy blocking `BackgroundTooBright` rejection and obsolete Russian blocker text. Users can Preview Suggestion, Apply Suggestion, or Keep My Colors (`allow_low_contrast`).
- **Cross-Platform Parity:** All new `DerivedThemeTokens` (`button_bg`, `button_fg`, `accent_secondary`, `nav_background`, `card_background`) are wired into Desktop (`desktop/ui/theme.slint`, `desktop/src/main.rs`) and Android (`android/ui/theme.slint`, `android/src/lib.rs`).

---

## 3. Desktop Custom Windows Title Bar (`desktop/src/window_chrome.rs`, `desktop/ui/components/title_bar.slint`)

- Implemented pure Win32 FFI `SetWindowSubclass`, `DwmExtendFrameIntoClientArea`, `DWMWCP_ROUND`, live `DWMWA_USE_IMMERSIVE_DARK_MODE` synced to `tokens.is_light`, DPI-aware `WM_NCCALCSIZE` work-area clamp, `WM_NCHITTEST` (6px resize borders, `HTCAPTION`, `HTMAXBUTTON` Win11 Snap Layouts), and `WM_SIZE`/`WM_ACTIVATE`.
- Added theme-aware 38px `HarmoniaTitleBar` with Harmonia chibi emblem, title, optional `Lite`/`Server` edition badge, drag region, and custom Minimize / Maximize-Restore / Close buttons.
- **Visual Verification:** Confirmed on live Desktop Lite window capture (`live_lite_graphite_dark_titlebar.png`) and `--verify-screenshots` captures — **zero duplicate native Windows title bar**, seamless background integration in both Graphite Dark and Soft White.

---

## 4. Animation & Motion System (`harmonia-shared::motion`)

| Token | Normal (`ms`) | Reduced Motion (`ms`) |
|---|---|---|
| `PRESS_MS` | `110` | `0` |
| `HOVER_MS` | `125` | `60` |
| `TOGGLE_MS` | `150` | `70` |
| `STATE_MS` | `160` | `80` |
| `POPOVER_MS` | `190` | `90` |
| `DIALOG_MS` | `210` | `100` |
| `CARD_EXPAND_MS` | `220` | `100` |
| `SCREEN_MS` | `240` | `100` |
| `LARGE_PANEL_MS` | `260` | `110` |
| `PLAYER_EXPAND_MS` | `280` | `110` |
| `ARTWORK_MS` | `290` | `110` |

- Under `reduced-motion`: `slide_* = 0.0`, `enable_scale = false`, fade-only transitions.
- Playback & queue surfaces updated across Desktop (`glass_player.slint`, `queue_panel.slint`) and Android (`mini_player.slint`, `player_sheet.slint`, `queue_sheet.slint`) with zero continuous idle animation loops, pointer-safe drawer visibility (`visible: root.open || self.opacity > 0.01`), and `dur-toggle` active indicator dots.

---

## 5. Responsiveness & Before/After Measurements

### Responsiveness Improvements Landed (Waves 1–2)
- **Desktop (`desktop/src/main.rs`):** Local-first, 160ms debounced search with monotonic `search_generation: AtomicU64`; off-UI-thread preference persistence (`spawn_persist_theme_prefs`, `spawn_persist_playback_prefs` via `rt.spawn_blocking`); non-blocking `load_or_get_cached_art_image` (background decode on cache miss).
- **Android (`android/src/lib.rs`, `android/ui/views/search_view.slint`):** Instant local catalog matches while HTTP search runs asynchronously with `search_generation` guard; async `persist_prefs_async` on locale changes; async storage stats refresh on Settings tab; calm static skeleton placeholders while `is-loading && !has-results`.

### Before / After Desktop Measurements (Isolated `%TEMP%` `LOCALAPPDATA`)

| Build / Scenario | Cold Startup to Responding+HWND | Steady-State WS (MB) | Steady-State Private (MB) | Idle CPU (5s window, 12 cores) | Responding |
|---|---:|---:|---:|---:|---|
| **Before Baseline** — existing Desktop Lite (`2026-12-14`) | `1280 ms` | `142.49 MB` | `302.36 MB` | `0.000%` (`0.0000s` delta) | `True` |
| **After** — `VisualRefinementQA` Desktop Lite *(active UI interaction during window)* | **`1042 ms`** (`-238 ms` / `-18.6%`) | `284.18 MB` | `701.36 MB` | `2.344%` (`1.4063s` delta) | `True` |
| **After** — `VisualRefinementQA` Desktop Client *(idle smoke test, t=2s)* | — | `146.97 MB` | `304.50 MB` | — | `True` |
| **After** — `VisualRefinementQA` Desktop Server *(idle smoke test, t=3s)* | — | `149.87 MB` | `304.67 MB` | — | `True` |

> Note on After Lite reading: During the 10-second live capture window, user/OS interaction navigated into Settings and switched the theme to Soft White (verified by `live_lite_graphite_dark_titlebar.png` showing Settings in Soft White rather than Home in Graphite Dark). The higher WS/Private/CPU values reflect active UI rendering/settings interaction, whereas idle smoke tests on the same release binaries (`Client`: `146.97 MB` WS / `304.50 MB` Private; `Server`: `149.87 MB` WS / `304.67 MB` Private) closely match the Before baseline.

---

## 6. Full 5-App Release Audit & Deliverables

| Edition | Output Path | Size (bytes) | PE / APK Checks | SHA-256 |
|---|---|---:|---|---|
| **Desktop Client** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Client\Desktop\VisualRefinementQA\harmonia-desktop.exe` | `33,768,960` | `Subsystem=2` (GUI-only), `Icons=1`, `Responding=True` | `33B1BAD82C7EE3C105C2C854498C2ABB65AAE3BDE428BC6EA09B632CC9BA6F24` |
| **Desktop Lite** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop\VisualRefinementQA\harmonia-desktop.exe` | `34,136,576` | `Subsystem=2` (GUI-only), `Icons=1`, `Responding=True`, custom title bar verified | `BE450C68075779CBEBBD7584CD84742FD7F2BF19244077DE40AC7399D18E2C1A` |
| **Desktop Server** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\VisualRefinementQA\harmonia-desktop.exe` | `39,322,624` | `Subsystem=2` (GUI-only), `Icons=1`, `Responding=True`, clean shutdown (0 orphans remaining after exit) | `5AD8FCABA57767BB0B8B7D102AEC369628EA04B816608B9A5D39CF9E889A3EF5` |
| **Android Full** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\VisualRefinementQA\harmonia-android-full-release.apk` | `11,985,070` | `dev.harmonia.android`, label `Harmonia`, `arm64-v8a`, R8, `apksigner` OK, `27` JNI exports | `1AE89E2C6DBC0094E102550D837483720011603B92CED6F662F9C135D149B5BA` |
| **Android Lite** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android\VisualRefinementQA\harmonia-android-lite-release.apk` | `11,842,266` | `dev.harmonia.android.lite`, label `Harmonia Lite`, `arm64-v8a`, R8, `apksigner` OK, `19` JNI exports | `2F28B57AA7EDD06D050435E32E876D4871AE7DFCF2CF98CEC0075BDFD4BE3C00` |

Both Android output directories also include `output-metadata.json`.  
Android APK signing certificate SHA-256: `0e69fd9b8f0dfce5c912d5c0c9664650ae7ef6b0e79d7f8b5ad436a251732e08` (Android Debug keystore).

---

## 7. Automated & Manual Verification Matrix

| Suite / Check | Result | Details |
|---|---|---|
| `harmonia-shared` unit tests | **PASS** | `32 passed; 0 failed` |
| `harmonia --lib` server unit tests | **PASS** | `9 passed; 0 failed` |
| `harmonia-desktop --bins --tests` | **PASS** | `58 passed; 0 failed; 1 ignored` (`benchmark_desktop_play_subsystems`) |
| `harmonia-desktop --features lite --test lite_integration` | **PASS** | `6 passed; 0 failed` |
| `harmonia-desktop --features embedded-server --test embedded_server_integration` | **PASS** | `4 passed; 0 failed` |
| Android Full Rust (`--lib --test android_ui_listview_tests`) | **PASS** *(see P3)* | `16 passed; 0 failed` + `2 passed; 0 failed` (`--test-threads=1`) |
| Android Lite Rust (`--features lite --lib --test android_ui_listview_tests --test lite_integration_tests`) | **PASS** | `17 passed; 0 failed` + `2 passed; 0 failed` + `5 passed; 0 failed` |
| Android Gradle (`:app:testFullDebugUnitTest :app:testLiteDebugUnitTest`) | **PASS** | `BUILD SUCCESSFUL in 47s` (48 tasks) |
| Android Release APK build (`arm64-v8a`, R8, Cargo NDK) | **PASS** | `BUILD SUCCESSFUL in 12m 2s` (104 tasks) |
| Desktop Client / Lite / Server Release builds | **PASS** | All 3 built offline, `Subsystem=2`, `Icons=1` |
| Desktop `--verify-screenshots` (Lite) | **PASS** | Exit `0`, 17 PNG captures across `1366x768`, `1600x900`, `1280x720` |
| Desktop Live Custom Title Bar & Theme visual check | **PASS** *(see P2)* | Zero duplicate native title bar; crisp Soft White & Graphite Dark rendering |
| Physical ARM64 Android device runtime QA | **NOT VERIFIED** | `adb devices -l` returned empty device list |

---

## 8. Key Screenshots Inspected

- `C:\Users\alex-\.gemini\antigravity\brain\bdae0763-08c4-4f5d-9f95-66c4acf74dd1\screenshots\live_lite_graphite_dark_titlebar.png` — Live Desktop Lite window (Soft White active, Settings 21-slot editor, seamless custom Windows title bar with `Lite` badge, no duplicate native chrome).
- `C:\Users\alex-\.gemini\antigravity\brain\bdae0763-08c4-4f5d-9f95-66c4acf74dd1\screenshots\verify_lite\v4_12_settings_1366x768.png` — Graphite Dark Settings with 5 preset cards, 21 color slots, HSV picker, HEX/RGB/HSL inputs.
- `C:\Users\alex-\.gemini\antigravity\brain\bdae0763-08c4-4f5d-9f95-66c4acf74dd1\screenshots\verify_lite\v4_01_home_1366x768.png` — Graphite Dark Home view with custom title bar and empty-library card.
- `C:\Users\alex-\.gemini\antigravity\brain\bdae0763-08c4-4f5d-9f95-66c4acf74dd1\screenshots\verify_lite\v4_06_tracks_playback_1366x768.png` — Tracks view with active nav highlight and player bar.
- `C:\Users\alex-\.gemini\antigravity\brain\bdae0763-08c4-4f5d-9f95-66c4acf74dd1\screenshots\verify_lite\v4_08_queue_1600x900.png` — Queue drawer open at `1600x900` with hairline divider.
- `C:\Users\alex-\.gemini\antigravity\brain\bdae0763-08c4-4f5d-9f95-66c4acf74dd1\screenshots\verify_lite\v4_13_settings_compact_1280x720.png` — Compact `1280x720` Settings view confirming responsive fit of all 5 presets and 21 color slots.

---

## 9. Issues & Known Limitations (P0–P3)

- **P0 (Critical):** None.
- **P1 (High):** None.
- **P2 (Medium) — Desktop HSL `S%`/`L%` display missing `* 100.0`:**
  - Location: `F:\Harmonia\desktop\src\main.rs:7241-7242`.
  - Observed visually in `live_lite_graphite_dark_titlebar.png` (`#253244` showed `H°=215, S%=0, L%=0`) and `v4_12_settings_1366x768.png` (`#78BFE8` showed `H°=202, S%=1, L%=1`).
  - Root cause: `rgb_to_hsl` returns saturation and lightness in `0.0..=1.0`, and Desktop calls `.round()` without multiplying by `100.0`.
  - Note: Android (`F:\Harmonia\android\src\lib.rs:10533-10534`) correctly uses `(hsl_s * 100.0).round()` and `(hsl_l * 100.0).round()`.
  - Recommended fix (2 lines in next patch): multiply `hsl_s` and `hsl_l` by `100.0` before `.round()` in `desktop/src/main.rs:7241-7242`.
- **P3 (Low) — Parallel test flake in `android_light_themes_appearance_modes_and_motion_wiring`:**
  - Panicked once at `src\lib.rs:11237` under parallel execution; passed cleanly on isolated rerun and with `--test-threads=1`.
- **P3 (Low) — Pre-existing compiler warnings:**
  - `harmonia`: 4 warnings (deprecated `XNonce::from_slice`, dead fields).
  - `harmonia-desktop`: 4 warnings (default) / 8 warnings (`embedded-server`), dead code.
  - `harmonia-android`: 1 warning (Full) / 15 warnings (Lite), unused mut / unreachable code in `#[cfg(feature = "lite")]`.
- **Known Limitation — No Physical ARM64 Android Device:**
  - `adb devices -l` reported zero connected devices. Android APKs are verified via unit tests, Cargo NDK release build, R8 shrink, `apksigner`, `aapt2`, and `llvm-nm`, but runtime UI/touch/motion testing on physical hardware remains unverified.

---

## 10. Cleanup & Disk Usage

Cleaned temporary build caches and archives:
- `F:\Harmonia\target`
- `F:\Harmonia\android\target`
- `F:\Harmonia\android\app\build`
- `F:\Harmonia\android\.gradle`
- `F:\Harmonia\android\app\src\full\jniLibs` & `F:\Harmonia\android\app\src\lite\jniLibs`
- `$env:TEMP\skia-binaries-*.tar.gz`

**Volume `F:` free space:** `59.12 GB` (before) -> **`87.96 GB`** (after cleanup, `+28.84 GB` reclaimed).


---

## Addendum (2026-12-23): Simplified Unrestricted "Accent / Background" Customization & HSL % Fix

Per user feedback, the 21-slot UI grid in `GlassThemeEditor` (Desktop) and `TouchThemeEditor` (Android) was replaced with a clean two-button **`Accent / Background` (`Акцент / Фон`)** selector directly above the unrestricted HSV/HEX/RGB/HSL picker. All restrictions preventing saving bright, dark, or low-contrast user-selected colors were removed:

- `shared/src/theme.rs`: `apply_candidate_color` auto-infers light/dark polarity from `bg_main` luminance (`>= 0.45` -> Light) and sets `allow_low_contrast = true`; `commit_preview` and `save_custom_palette` never block user colors. Added `unrestricted_accent_and_background_commit_and_save_even_with_low_contrast` unit test.
- `desktop/ui/components/glass_theme_editor.slint` & `android/ui/components/touch_theme_editor.slint`: simplified to clean **Accent / Background** buttons + full unrestricted palette (keeping all 5 built-in presets, Appearance Mode, Reduce Motion, and saved palettes).
- `desktop/src/main.rs`: fixed P2 bug where `S%` / `L%` printed `hsl_s.round()` / `hsl_l.round()` (`0`/`1`) instead of multiplying by `100.0` (`0–100`).
- **Backup:** `F:\Harmonia\backuped_01.12\simple_unrestricted_theme_20261223_220244`
- **Tests:** `harmonia-shared` `33/33`, `harmonia-desktop` `58/58` (+`1` ignored) / `lite_integration` `6/6` / `embedded_server_integration` `4/4`, Android Full `16/16 + 2/2`, Android Lite `17/17 + 2/2 + 5/5`.

| Edition | Path (`VisualRefinementQA\`) | Size (Bytes) | SHA-256 |
|---|---|---:|---|
| Desktop Client | `Harmonia Desktop Client\Desktop\VisualRefinementQA\harmonia-desktop.exe` | 33,784,320 | `7D2E264F8A579D68A423E655C8C08FE4DF2DBB21B9F30BD31D1B34A980A551E0` |
| Desktop Lite | `Harmonia Desktop Lite\Desktop\VisualRefinementQA\harmonia-desktop.exe` | 34,151,424 | `E3A0427528E9F0BF481F6AEFD6C328D5DBA78ED7AC6DCE30FFBA02D5691DCFF0` |
| Desktop Server | `Harmonia Desktop Server\Desktop\VisualRefinementQA\harmonia-desktop.exe` | 39,341,568 | `CCAE872793A6D7E62020B72DFD5BCBC8447F2383E4D22642EA550ADA2A381749` |
| Android Full | `Harmonia Android Full\Android\VisualRefinementQA\harmonia-android-full-release.apk` | 11,973,894 | `D2771403E6A946B05BCA168798682F9E9B0C3D99446583A77B8A7E2DDE8C9F5A` |
| Android Lite | `Harmonia Android Lite\Android\VisualRefinementQA\harmonia-android-lite-release.apk` | 11,829,322 | `D68033A4BBB05873B4008D8CC7C9C79246CF2F643C9A8D07ED89D93F2A27DBF3` |

Temporary Cargo/Gradle build caches cleaned; **Volume `F:` free space: `87.92 GB`**.
