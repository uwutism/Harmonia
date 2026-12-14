# Harmonia — Android UI Redesign & Responsive Layout Stabilization Report

**Date:** 2026-12-04  
**Workspace:** `F:\Harmonia` (`android/`)  
**UI Engine:** Slint `1.19.1` (Android Skia OpenGL ES / Host Skia Preview)  
**Target Output Directory:** `F:\Harmonia\builded_by_qwen\Android_UI`  
**Overall Delivery Status:** **COMPLETE** (with explicit physical-device verification notes in Section 9)

---

## 1. Executive Requirement Matrix

| Workstream / Requirement | Status | Verification Evidence |
| --- | --- | --- |
| Pre-edit inspection & safety boundary compliance | **COMPLETE** | Inspected all `android/` `.slint`, Kotlin, XML, Rust, Slint `1.19.1` `androidwindowadapter.rs` / `SlintAndroidJavaHelper.java`, and Desktop Stage 4 theme tokens before editing. Zero edits in `desktop/`, `server/`, `shared/`, `data/`, `music/`, `target-staged/`, or prior build folders. |
| Verified timestamped SHA-256 backup | **COMPLETE** | Backed up 56 pre-edit files (including baseline `app-debug.apk` and `jniLibs/*.so`) to `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\` with `SHA256_MANIFEST.txt` (`SHA256_MISMATCH=0`). |
| Responsive layout, edge-to-edge insets, cutout & IME keyboard fixes | **COMPLETE** | Resolved Slint `decorView` listener collision by observing `android.R.id.content` (`HarmoniaActivity.kt`), added `android:windowSoftInputMode="adjustResize"`, transparent edge-to-edge system bars & `shortEdges` cutout mode (`values/styles.xml`, `values-v28`, `values-v29`), forwarded `ime()` via `HarmoniaBridge.nativeOnSystemInsets` -> `bridge.rs` -> `HarmoniaMobileApp.ime-bottom`. |
| Mobile Liquid Glass × Graphite × Soft Blue redesign | **COMPLETE** | Updated [theme.slint](file:///F:/Harmonia/android/ui/theme.slint), added [glass_surface.slint](file:///F:/Harmonia/android/ui/components/glass_surface.slint) (`MobileGlassRim`, `MobileGlassSurface`), upgraded `apply_theme_to_mobile_window` in [lib.rs](file:///F:/Harmonia/android/src/lib.rs), and redesigned all shell chrome, controls, views, and sheets without per-row blur on `ListView` / grid cards. Zero green UI accents. |
| Navigation, clearance, tab persistence & overflow stabilization | **COMPLETE** | Mounted tabs persistently (`visible: root.active-tab == N`), replaced double-counted `nav-bottom-h` / static `84px` opaque spacers with full-height stage scrolling behind frosted bars + dynamic `mini-player.height` clearance, eliminated Library's `54px` sort-row jump with constant-height `sub-toolbar`, and fixed `360dp` overflows in Library tabs/sort chips, TopAppBar connection badge, playlist action rows, and Theme Editor. |
| Automated unit, UI, lint & formatting checks | **COMPLETE** | Rust `cargo test --locked --offline`: **30 passed, 0 failed, 0 ignored** (`11` unit + `17` core + `2` UI/structural); Kotlin JUnit `:app:testDebugUnitTest`: **13 passed, 0 failed, 0 skipped** (`11` playback + `2` insets); `cargo clippy --locked --offline`: exit `0`; `rustfmt --check` on `bridge.rs` & `android_preview.rs`: exit `0`. |
| Multi-resolution screenshot capture & visual inspection | **COMPLETE** | Captured and inspected 32 PNGs via `harmonia-android-preview` across `360×800`, `360×780`, `360×640`, `393×873`, `412×915`, `432×960`, `580×1280`, landscape `915×412` & `800×400` (with `44dp` cutout), `fontScale=1.35`, IME keyboard open/closed, and bottom-scrolled `ListView`. |
| Android APK build via `cargo-ndk` + artifact preservation | **COMPLETE** | Built `F:\Harmonia\builded_by_qwen\Android_UI\harmonia-android-debug.apk` (`154,006,279` bytes, SHA-256 `07CFCEC45E46F7011E9787FEC4B80C089F8EE8B53F7FDEF4F47D72635E4F0B82`) via real `:app:cargoNdkDebug` (`arm64-v8a` + `x86_64`) and restored baseline `android\app\build\outputs\apk\debug\app-debug.apk`. |

---

## 2. Backup Snapshot and Integrity Verification

- **Backup Directory:** `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\`
- **Manifest:** `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\SHA256_MANIFEST.txt` (`56` files, `0` SHA-256 mismatches)
- **Previous Snapshots & Staged Binaries Untouched:** All prior backups under `F:\Harmonia\backuped_01.12\` and pre-existing builds (`builded_by_qwen\Android\`, `Desktop\`, `Desktop_Skia\`, `SkiaPOC\`, `target-staged\`) remain untouched and verified byte-identical.

Selected pre-edit baseline hashes from `SHA256_MANIFEST.txt`:

- `android\ui\theme.slint` (`1,945` bytes)
- `android\ui\mobile_app.slint` (`31,599` bytes)
- `android\src\lib.rs` (`290,992` bytes)
- `android\src\bridge.rs` (`27,484` bytes)
- `android\app\build\outputs\apk\debug\app-debug.apk` (`148,418,751` bytes, SHA-256 `94E148F510764C505E09AAA405F5295E9CE252F2F0F3D9F7B792FA32AD72521A`)

---

## 3. Root-Cause Findings from Inspection

Inspection of `android/` alongside Slint `1.19.1`'s Android backend (`SlintAndroidJavaHelper.java:493-553`, `androidwindowadapter.rs:284-315,640-723`) identified the concrete causes of the layout instability, clipping, and visual mismatches:

1. **System Insets & IME Listener Conflict (`HarmoniaActivity.kt` vs `SlintAndroidJavaHelper.java`):**  
   `HarmoniaActivity.onCreate` registered `ViewCompat.setOnApplyWindowInsetsListener(window.decorView, ...)` synchronously, after which Slint's `SlintAndroidJavaHelper` posted `attachInputView()` (`rootView().setOnApplyWindowInsetsListener(...)` on `decorView.getRootView()`), overwriting Harmonia's listener after boot. As a result, orientation changes, display cutout updates, nav-bar mode changes, and IME keyboard transitions stopped updating `HarmoniaMobileApp` insets. Furthermore, `AndroidManifest.xml` omitted `android:windowSoftInputMode="adjustResize"`, and `styles.xml` lacked transparent bars and `shortEdges` cutout mode.
2. **Double-Counted Bottom Clearance & Opaque Bottom Dead-Space (`mobile_app.slint`, `library_view.slint`):**  
   `content-host` ended at `root.height - root.header-h - root.nav-bottom-h`, yet passed `scroll-clearance` including `nav-bottom-h` again to `ScrollView`s, creating excess bottom blank space on portrait screens while preventing lists from scrolling beneath translucent chrome. Meanwhile `FloatingMiniPlayer` positioned at `root.mini-h` rather than measuring `mini-player.height` directly, causing overlap under elevated `fontScale`, and `LibraryView` Tracks (`ListView`) appended a separate `84px` sibling `Rectangle` below `ListView`, cutting off the track list abruptly instead of extending it beneath frosted bars.
3. **Tab-Switch Subtree Destruction & Sort-Row Vertical Jump (`mobile_app.slint`, `library_view.slint`):**  
   Top-level navigation used conditional `if root.active-tab == N:` blocks, destroying scroll state and recreating 699-item models/views on every tab switch. Inside Library, `if root.sub-tab == 0 || root.sub-tab == 2:` dynamically inserted/removed a `42px+` sort bar, shifting content downward on Albums/Tracks and upward on Artists/Playlists.
4. **360dp Horizontal Overflows & Static Font/Grid Math (`library_view.slint`, `touch_theme_editor.slint`, `mini_player.slint`, `player_sheet.slint`, `views/*.slint`):**  
   Bulky `TouchButton` `min-width: 72px` tabs forced Library's 4 Russian sub-tabs past `360dp`, `ThemeEditor` placed 3 action buttons (`Сохранить`, `Отменить`, `По умолчанию`) and the palette-name input row horizontally past `296dp` inner card width, `TopAppBar`'s `connection-badge` had no max-width cap on `360dp`, queue badges hardcoded `width: 18px`, playlist track rows packed 3×`44px` buttons against track titles, and several headings and album grid `card-h` formulas (`+ 54px`) ignored `HarmoniaTheme.font-scale`.
5. **Pre-Stage-4 Visual Styling (`theme.slint`, components & sheets):**  
   UI surfaces used `~94%` opaque fills (`0xEA..0xF5`) and ~78 explicit `#252D36` borders instead of Harmonia's Desktop Liquid Glass system (near-black ambient depth, borderless tonal elevation, `GlassSpecularRim`-style directional catchlights, recessed inputs, Soft-Blue `#78BFE8` restraint, and selective blur).

---

## 4. Architecture & Implementation Changes

### A. Android System Insets, Display Cutouts & Soft Keyboard (Kotlin / XML / Rust Bridge)

- Created [HarmoniaWindowInsetsHelper.kt](file:///F:/Harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaWindowInsetsHelper.kt) with pure pixel-to-dp conversion (`computeLogicalInsets`) merging `max(systemBars, displayCutout)` per edge alongside `ime().bottom` with finite/non-negative guards.
- Updated [HarmoniaActivity.kt](file:///F:/Harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt) to attach both `ViewCompat.setOnApplyWindowInsetsListener` and `WindowInsetsAnimationCompat.Callback` onto `android.R.id.content` (avoiding Slint's `decorView.getRootView()` override), apply `LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES` on API 28+, enforce dark-bar contrast icons via `WindowInsetsControllerCompat`, and forward `top/bottom/left/right/imeBottom`.
- Added `android:windowSoftInputMode="adjustResize"` in [AndroidManifest.xml](file:///F:/Harmonia/android/app/src/main/AndroidManifest.xml) and edge-to-edge transparent bar styles across [styles.xml](file:///F:/Harmonia/android/app/src/main/res/values/styles.xml), [values-v28/styles.xml](file:///F:/Harmonia/android/app/src/main/res/values-v28/styles.xml), and [values-v29/styles.xml](file:///F:/Harmonia/android/app/src/main/res/values-v29/styles.xml).
- Extended [HarmoniaBridge.kt](file:///F:/Harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt), [bridge.rs](file:///F:/Harmonia/android/src/bridge.rs), and [lib.rs](file:///F:/Harmonia/android/src/lib.rs) with `nativeOnSystemInsets` / `SafeAreaInsets.ime_bottom` -> `HarmoniaMobileApp.ime-bottom` while preserving `nativeOnSafeInsets` backwards compatibility.

### B. Mobile Liquid Glass Material System (Slint UI + Theme Sync)

- Upgraded [theme.slint](file:///F:/Harmonia/android/ui/theme.slint) and `apply_theme_to_mobile_window` in [lib.rs](file:///F:/Harmonia/android/src/lib.rs) with tiered near-black graphite (`#07090C`), static radial ambient lighting (`ambient-glow-primary`/`secondary`), translucent floating glass layers (`glass-header-bg`, `glass-miniplayer-bg`, `glass-nav-bg`, `glass-sheet-bg`, `glass-dialog-bg`), tonal cards (`glass-card-bg`, `glass-elevated`, `glass-chip-bg`), directional catchlight rim stops (`glass-rim-top`, `glass-rim-modal`, `glass-rim-accent`, `glass-rim-tail`, `glass-sheen-*`), recessed input shadows (`inner-shadow-recessed`), and toggleable `blur-enabled` (`blur-floating: 20px`, `blur-modal: 24px`).
- Added reusable [glass_surface.slint](file:///F:/Harmonia/android/ui/components/glass_surface.slint) providing `MobileGlassRim` and `MobileGlassSurface` (`base` / `card` / `elevated` / `floating` / `modal`).
- Applied GPU blur discipline: `backdrop-blur` is restricted to `top-bar`, `FloatingMiniPlayer`, `MobileNavigationBar`, and sheets/dialogs; `MobileAlbumCard`, `MobileArtistRow`, and `MobileTrackRow` in [media_cards.slint](file:///F:/Harmonia/android/ui/components/media_cards.slint) use zero `backdrop-blur` (verified by unit assertion).

### C. Responsive Shell, Layout Stability & Component Redesign

- **Full-Height Translucent Shell ([mobile_app.slint](file:///F:/Harmonia/android/ui/mobile_app.slint)):** Replaced destructive tab branching with persistent mounted routes (`visible: root.active-tab == N`), expanded `content-host` full-height beneath frosted `top-bar`, `FloatingMiniPlayer`, and `MobileNavigationBar`, bound `mini-occupied-h` directly to `mini-player.height`, passed unified `top-clearance` and `bottom-clearance` (`nav-bottom-h + mini-occupied-h + 14px`, or `ime-bottom + 16px` when `keyboard-active`), hid `BottomNav`/`MiniPlayer` automatically while typing with IME open, and capped `top-bar` connection badge via `badge-cap`.
- **Zero-Jump Library & Virtualized `ListView` ([library_view.slint](file:///F:/Harmonia/android/ui/views/library_view.slint)):** Built compact segmented glass tabs (`LibrarySegTab`) + overflow edge fade so all 4 RU/EN tabs fit simultaneously on `>=360dp` at standard scale and scroll cleanly at `fontScale=1.35`; locked contextual `sub-toolbar` to constant height across `Albums/Artists/Tracks/Playlists` (`0px` vertical jump); moved `mini-clearance` onto the final virtualized `ListView` item (`trailing-clearance`) while preserving `tracks-list := ListView` single-`for`-child virtualization; fixed `alb-grid` / `pl-grid` trailing gap math, `art-alb-grid` `font-scale` height, and `36px` playlist track action buttons.
- **Controls, Views & IME-Safe Modals:** Upgraded [bottom_nav.slint](file:///F:/Harmonia/android/ui/components/bottom_nav.slint), [mini_player.slint](file:///F:/Harmonia/android/ui/components/mini_player.slint), [glass_overlay.slint](file:///F:/Harmonia/android/ui/components/glass_overlay.slint), [touch_button.slint](file:///F:/Harmonia/android/ui/components/touch_button.slint), [touch_input.slint](file:///F:/Harmonia/android/ui/components/touch_input.slint), [touch_select.slint](file:///F:/Harmonia/android/ui/components/touch_select.slint), [touch_theme_editor.slint](file:///F:/Harmonia/android/ui/components/touch_theme_editor.slint), [home_view.slint](file:///F:/Harmonia/android/ui/views/home_view.slint), [search_view.slint](file:///F:/Harmonia/android/ui/views/search_view.slint), [devices_view.slint](file:///F:/Harmonia/android/ui/views/devices_view.slint), [settings_view.slint](file:///F:/Harmonia/android/ui/views/settings_view.slint), [player_sheet.slint](file:///F:/Harmonia/android/ui/views/player_sheet.slint), [queue_sheet.slint](file:///F:/Harmonia/android/ui/views/queue_sheet.slint), [pairing_sheet.slint](file:///F:/Harmonia/android/ui/views/pairing_sheet.slint), and [playlist_sheets.slint](file:///F:/Harmonia/android/ui/views/playlist_sheets.slint). Preserved all Stage 3 swipe gestures, clickable multi-artist credits, absence of a volume slider on Now Playing, dynamic queue badge sizing, stacked narrow Theme Editor buttons, and IME-floating `AddToPlaylistSheet` / `PlaylistEditSheet` positioning.

---

## 5. Inventory of Modified and Created Files

Zero files were changed outside `F:\Harmonia\android\`.

| Status | Relative Path | Size (Bytes) | Final SHA-256 |
| --- | --- | --- | --- |
| Modified | `android\ui\theme.slint` | 4,841 | `118B69AD7BB5EDD47C636EDFC6FF5EC1E5D733F6A98A16CA070B8D5C9AA87B37` |
| Created | `android\ui\components\glass_surface.slint` | 4,572 | `026A587FBBB3744D8239EEDDA25C8A2546346060D0A9BA3A93011C3FC3AC40CE` |
| Modified | `android\ui\mobile_app.slint` | 37,390 | `13DB8860D459DBC7D76A352121267545B655B2113FFC7E3EF0BE6DA4F445514A` |
| Modified | `android\ui\components\bottom_nav.slint` | 9,756 | `BF153DF14F6E8F94FB744BA2A546F2E30714C93E84282562534B1CEE196AFCBF` |
| Modified | `android\ui\components\mini_player.slint` | 6,931 | `1AC315BDCFC3FE24548530891C304F06F68D4AD3E066A9E8933828F2E5972397` |
| Modified | `android\ui\components\glass_overlay.slint` | 10,097 | `C544840C2503214080CE82776344E8CEBC563299540DB59553B05AB3115AA616` |
| Modified | `android\ui\components\media_cards.slint` | 15,340 | `202088F451C11A0DE07A4DBF671818FC46330624B3A39F28DF28377C120CE694` |
| Modified | `android\ui\components\touch_button.slint` | 6,324 | `FEDE99017681E80B29BA1E60ECE00231F20B4EFFD8CB645A7CF4D455D94887F4` |
| Modified | `android\ui\components\touch_input.slint` | 4,147 | `1AFA2A41A0D878E42E509A88B7243C5A41DB49E27ACCA6CD176AA26EF9DFAF58` |
| Modified | `android\ui\components\touch_select.slint` | 4,926 | `E5943FA75B96227E43DD7E2E66AAC91FED8DEB2818FCC0977F2F12D51710BA0B` |
| Modified | `android\ui\components\touch_theme_editor.slint` | 14,538 | `163E2073A1CFF5E238F8851B764130F755D2DDBE4482B37FA83607E2EF3FBC15` |
| Modified | `android\ui\views\home_view.slint` | 11,635 | `93B68612708918A03045C39449300D71B22CDBEA6FDB0B0E51AF1A5298EDE0C1` |
| Modified | `android\ui\views\search_view.slint` | 16,332 | `CBEE816BD3DFC5BCE62582D3FB715B82F79DFD70A1DAD26983A667D9BE65EF19` |
| Modified | `android\ui\views\library_view.slint` | 63,593 | `97AB7B58A2A7FCBB7AD83498F208AA879E1972FF2F5EB6F54562C7CE0813DE98` |
| Modified | `android\ui\views\devices_view.slint` | 7,859 | `C1015921E5786C86CD6550DF3B71BF4E601389D93AAD60192123B5062C0C6875` |
| Modified | `android\ui\views\settings_view.slint` | 13,943 | `2B818A5920860CE7A61E767E8DB88FB8BB1DA46E7F2CCF16030F3AACA6BA98ED` |
| Modified | `android\ui\views\player_sheet.slint` | 40,836 | `9FE547007013DFA8A0CDDE9BF251CEBD2758507B7F4F9E0489E3C187C5E60D3C` |
| Modified | `android\ui\views\queue_sheet.slint` | 10,940 | `C864554A59490513E726CA7B59FC0A387EA4FCA75CF7D59B927B5C670DA49BEC` |
| Modified | `android\ui\views\pairing_sheet.slint` | 17,661 | `8F2BFBDB9A96034C84F07C727FBC8A8F4A83CE5F2088D009853137DC25E4245E` |
| Modified | `android\ui\views\playlist_sheets.slint` | 28,240 | `F5C716031599F573C8E7914A7EC597E8D8922DDB6C9A6A511153D3C5B52A3FEC` |
| Modified | `android\src\bridge.rs` | 28,218 | `9F464B07E4D7A1333A26229A2B18F37ED426C3843A042C5A6917D8B9FB7DA195` |
| Modified | `android\src\lib.rs` | 293,026 | `811BDAE2987ABE529891517185FB2908D64A869EA7E5757BE34AA5EB697C4F81` |
| Modified | `android\src\bin\android_preview.rs` | 20,730 | `B95723F331EFA8294795936837D14924857CAB6412FA50EBC9C237A1D6063B40` |
| Modified | `android\tests\android_ui_listview_tests.rs` | 38,444 | `7C6332B216533E1102CDE7541C36E457B2B9E321070E260875A59F8758DDA02A` |
| Modified | `android\app\src\main\AndroidManifest.xml` | 2,784 | `4A4D89B8431A71932C530F59C5CE8161AF6B15BA0EA5F36E7253A0E327284D5E` |
| Modified | `android\app\src\main\res\values\styles.xml` | 383 | `3B99DEE6B14A72F80707EE116671ED2159459F2B43D65B67446CA2D18E04B80A` |
| Created | `android\app\src\main\res\values-v28\styles.xml` | 600 | `5C5F8C9A72C6048048DBADC2B48FE07F3D7139619335CE47300FBAF0DCFA6A58` |
| Created | `android\app\src\main\res\values-v29\styles.xml` | 600 | `1249EEA0F71EF353D2D03D59371A8D01306C36C7F75D73B5E3F9837F550F1E5F` |
| Modified | `android\app\src\main\java\dev\harmonia\android\HarmoniaActivity.kt` | 9,966 | `9BAA6148258724D0D0B64748DB74E9DED5D903B894A075550C8B997971E23A13` |
| Modified | `android\app\src\main\java\dev\harmonia\android\HarmoniaBridge.kt` | 8,385 | `567EF73ADD2D704D355802ABA0CF0A7C0D108E6414C613E4EAEAB4B09A976957` |
| Created | `android\app\src\main\java\dev\harmonia\android\HarmoniaWindowInsetsHelper.kt` | 1,551 | `052C921CEF53B4906DB1AB4CA0F74136B5DE6939E47731450F3B82EF4E0D8D6A` |
| Created | `android\app\src\test\java\dev\harmonia\android\HarmoniaWindowInsetsHelperTest.kt` | 2,425 | `157913801581B541B5FF5FA18122F4298D70345DE8C5257B0755A1F4F1A05C9B` |

---

## 6. Multi-Resolution Screenshot Capture & Visual Inspection

All 32 screenshots were rendered via `harmonia-android-preview` against an isolated loopback mock catalog server (`6` artists, `8` albums, `48` tracks, `3` playlists, `2` devices, PNG artwork covers) into scratch directory:
`C:\Users\alex-\.gemini\antigravity\brain\dc1b832e-1e99-4d76-acdc-7bef972a00ff\scratch\android_ui_shots\`

| Logical Resolution | Physical PNG Size | States Captured & Visually Inspected | Result |
| --- | --- | --- | --- |
| `412×915` | `618×1373` | Home (`01`), Search (`02`), Albums (`03`), Album Detail (`04`), Artists (`05`), Artist Detail (`06`), Tracks (`07`), Player (`08`, `19`), Queue (`09`), Devices (`10`), Pairing (`11`, `12`), Settings RU/EN (`13`, `14`), Auth Error (`15`), Empty Unpaired (`16`) | **PASS** |
| `393×873` | `590×1310` | Virtualized Tracks `ListView` scrolled to final track #48 (`Black Sands`) (`23`), Now Playing (`30`) | **PASS** — final item clears `FloatingMiniPlayer` + `BottomNav`; underlying rows blur through glass. |
| `360×800` | `540×1200` | Albums (`21`), Artists at `fontScale=1.35` (`22`), Settings IME open (`28`), Settings dirty Theme Editor scrolled (`29`), Confirm Dialog (`31`), Add-to-Playlist IME floating (`32`) | **PASS** — all 4 RU tabs + sort pills fit cleanly at 1.0x; overflow fade & scrolled sheet clearance verified. |
| `360×780` | `540×1170` | Home portrait (`24`) | **PASS** |
| `360×640` | `540×960` | Compact Now Playing (`20`) | **PASS** |
| `432×960` | `648×1440` | Library Playlists (`25`) | **PASS** |
| `580×1280` | `870×1920` | Tablet / foldable portrait 3-column Albums Grid (`26`) | **PASS** |
| `915×412` | `1373×618` | Landscape side rail Home (`17`) & two-column Player (`18`) | **PASS** |
| `800×400` | `1200×600` | Cutout Landscape (`inset-left=44`, `inset-right=16`, `inset-bottom=16`) Tracks + MiniPlayer (`27`) | **PASS** — rail & content clear cutout cleanly. |

Two visual issues found during first screenshot inspection (`Недавние` / `Плейлисты` edge clipping at `360×800`, and `AddToPlaylistSheet` stretching under the IME zone instead of floating cleanly above the keyboard) were fixed and verified by re-running the full 32-shot suite.

---

## 7. Test, Static Lint & Formatting Results

All checks below ran cleanly after final edits:

| Suite / Check | Command | Observed Result |
| --- | --- | --- |
| Rust unit tests (`harmonia-android` lib) | `cargo test --locked --offline` | **11 passed; 0 failed; 0 ignored** (`0.30s`) |
| Rust integration tests (`android_core_tests`) | `cargo test --locked --offline` | **17 passed; 0 failed; 0 ignored** (`2.06s`) |
| Rust UI, ListView, responsive, inset, IME & gesture tests (`android_ui_listview_tests`) | `cargo test --locked --offline` | **2 passed; 0 failed; 0 ignored** (`0.30s`) |
| Kotlin JUnit unit tests (`HarmoniaPlaybackControllerTest` + `HarmoniaWindowInsetsHelperTest`) | `gradle.bat :app:testDebugUnitTest --offline "-Pharmonia.skipCargoNdk=true"` | **13 passed; 0 failed; 0 errors; 0 skipped** (`11 + 2`) |
| Clippy lint (`harmonia-android`) | `cargo clippy --locked --offline` | Exit **`0`**, zero errors (10 pre-existing lint warnings in untouched helpers/build script, 1 pre-existing `ptr_arg` notice in `android_preview.rs`) |
| Formatting (`bridge.rs`, `android_preview.rs`) | `rustfmt --check src\bridge.rs src\bin\android_preview.rs` | Exit **`0`** |
| Green hex audit (`android\ui\**`) | `Select-String` (`#00FF00\|#22C55E\|#10B981\|#34D399\|#4ADE80`) | Only 1 match: HSV Hue slider rainbow gradient in [touch_theme_editor.slint](file:///F:/Harmonia/android/ui/components/touch_theme_editor.slint#L118); **0** green UI accents. |

---

## 8. Build Artifact & Safety Confirmation

- **Final APK Path:** `F:\Harmonia\builded_by_qwen\Android_UI\harmonia-android-debug.apk`
- **APK File Size:** `154,006,279` bytes (`146.87 MiB`)
- **APK SHA-256:** `07CFCEC45E46F7011E9787FEC4B80C089F8EE8B53F7FDEF4F47D72635E4F0B82`
- **Native Libraries Built via `:app:cargoNdkDebug` & Embedded:**
  - `lib/arm64-v8a/libharmonia_android.so` (`70,013,528` bytes stripped inside APK)
  - `lib/x86_64/libharmonia_android.so` (`81,440,608` bytes stripped inside APK)
- **Pre-Existing Build & Environment Preservation:**
  - `F:\Harmonia\builded_by_qwen\Android\harmonia-android-debug.apk`: untouched (`156,642,383` bytes, `2026-12-02T15:34:50`, SHA-256 `537DDFEB...78FE9397`)
  - `F:\Harmonia\builded_by_qwen\Desktop\harmonia-desktop.exe`: untouched (`71,448,916` bytes, SHA-256 `82043615...94225A1`)
  - `F:\Harmonia\builded_by_qwen\Desktop_Skia\release\harmonia-desktop.exe`: untouched (`52,244,992` bytes, SHA-256 `C5D43A9F...985DB`)
  - `F:\Harmonia\builded_by_qwen\SkiaPOC\release\harmonia-desktop.exe`: untouched (`51,661,312` bytes, SHA-256 `4578D38C...A0E4EC`)
  - `F:\Harmonia\android\app\build\outputs\apk\debug\app-debug.apk`: restored byte-identical from backup (`148,418,751` bytes, SHA-256 `94E148F510764C505E09AAA405F5295E9CE252F2F0F3D9F7B792FA32AD72521A`)

---

## 9. Manual Real-Device Verification Scope

Headless preview, unit tests, and Kotlin JUnit tests verify all UI state, Slint rendering, responsive geometry, and inset calculations off-device; the following behaviors still require manual sign-off on physical Android hardware (per project rules, no APK installation or deployment was performed here):

1. Live Android `WindowInsetsAnimationCompat` keyboard slide-in curve across OEM ROMs (`adjustResize` + `android.R.id.content` listener).
2. Physical punch-hole display cutouts (`LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES`), rounded screen corners, and system 3-button vs gesture navigation bar transitions across OEM densities (`360–580dp`).
3. 60–120Hz scrolling cadence under Skia OpenGL ES with frosted `FloatingMiniPlayer` and `MobileNavigationBar` backdrop blur active on device GPUs.
4. Physical swipe gesture feel on Now Playing and live `QrScannerActivity` / `HarmoniaAudioService` media focus integration.

---

## 10. Rollback Instructions

1. Restore all 56 original files from `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\` preserving relative paths under `F:\Harmonia\`.
2. Delete the newly created files:
   - `F:\Harmonia\android\ui\components\glass_surface.slint`
   - `F:\Harmonia\android\app\src\main\res\values-v28\styles.xml`
   - `F:\Harmonia\android\app\src\main\res\values-v29\styles.xml`
   - `F:\Harmonia\android\app\src\main\java\dev\harmonia\android\HarmoniaWindowInsetsHelper.kt`
   - `F:\Harmonia\android\app\src\test\java\dev\harmonia\android\HarmoniaWindowInsetsHelperTest.kt`
3. Verify restored file checksums against `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\SHA256_MANIFEST.txt`.
4. Optionally delete `F:\Harmonia\builded_by_qwen\Android_UI\` if reclaiming artifact disk space.
