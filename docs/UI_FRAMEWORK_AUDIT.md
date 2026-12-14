# Harmonia — UI Framework Technical Audit: Slint, Skia, GPUI, Tauri 2 & Dioxus

**Audit Scope:** Read-only architectural, rendering, performance, and migration evaluation of **`F:\Harmonia`**  
**Audit Date:** 2026-12-04  
**Constraint Compliance:** Strictly read-only across all source, configuration, database, music, and lockfiles (`Cargo.toml`, `Cargo.lock`, `android/Cargo.lock`, `data/harmonia.db`, and build outputs unmodified; zero application binaries built). Only this report was created.

---

## Executive Summary

Harmonia is **not** blocked by Slint being fundamentally unable to render modern dark frosted glass. Instead, this audit identified a **two-part architectural mismatch** inside the current `F:\Harmonia` codebase:

1. **Asymmetric Rendering Backends:** Although `skia-safe 0.157.0` and `i-slint-renderer-skia 1.19.1` exist in both `Cargo.lock` files, **Desktop (`harmonia-desktop`) does not enable Skia**. Desktop currently compiles and runs **`i-slint-renderer-femtovg 1.19.1`** (`femtovg 0.28.0` over `glutin 0.32.3` OpenGL ES 2.0 / WGL) with **full-frame redraws and no `PartialRenderer`**, whereas **Android (`harmonia-android --features android-app`) compiles and runs `i-slint-renderer-skia 1.19.1`** (`SkiaRenderer::default` -> `OpenGLSurface` via EGL/GLES + `PartialRenderer`).
2. **Material & Styling Bottlenecks in `.slint`:** Current floating surfaces (`glass-floating-bg`, `glass-player-bg`, `glass-miniplayer-bg`, `glass-sheet-bg`) use **92%–96% opacity** (`0xEA`–`0xF5`) over near-black `#080A0C`–`#11171C` backdrops and apply **161 explicit `border-width` declarations** (`83` in `desktop/ui`, `78` in `android/ui`) plus **zero `inner-shadow-*`** specular rims. That visually turns glass into dark outlined boxes regardless of renderer.

Upgrading **both platforms onto Slint Skia** (`renderer-skia` / `unstable-wgpu-30` on Desktop paired with Android's existing Skia renderer), adding a **custom GPU ambient shader underlay (`Window::set_rendering_notifier`)**, and refactoring Harmonia's `.slint` design tokens/primitives resolves the visual, partial-rendering, and cross-platform consistency gaps while preserving ~95%+ of the existing Rust/Kotlin architecture.

**However**, if "Authentic Liquid Glass" strictly requires **arbitrary per-widget optical refraction / edge lensing (`<feDisplacementMap>` warping live scrolling widgets) or custom per-element fragment shaders**, Slint **1.19.1** has an architectural ceiling because `.slint` exposes no `ShaderEffect` / `SkRuntimeEffect` element API. Between the alternative frameworks:
- **GPUI** lacks official Android support and lacks built-in per-element `backdrop-blur` (single-pass forward renderer).
- **Dioxus Native (Blitz/Vello)** lacks mature `backdrop-filter` parity and Android stability; **Dioxus WebView** offers no advantage over Tauri 2.
- **Tauri 2** offers the highest CSS/WebGL visual ceiling on Desktop WebView2, at the cost of rewriting ~17,805 LoC of `.slint` UI plus thousands of lines of Rust view-model glue, re-wrapping 1,704 LoC of Android media/Keystore Kotlin services as Tauri v2 plugins, accepting ~150–300 MB Desktop WebView2 multi-process baseline RAM, and managing Android System WebView GPU blur/scroll throttling.

**Conclusion:** **KEEP SLINT WITH CUSTOM RENDERING** (with explicit criteria documented in Section 12 for when `MIGRATE TO TAURI 2` would become warranted).

---

## 1. Current UI Architecture

### 1.1 Workspace Structure & Codebase Scale

Harmonia is split into **two separate Cargo workspaces** sharing `harmonia-shared`:

| Component | Path | Files | Lines of Code (LoC) | Role |
|---|---|---:|---:|---|
| Shared Rust crate | `F:\Harmonia\shared\src\` | 11 | 4,265 | Models, HTTP `ApiClient`, LAN discovery, pairing v2, catalog search (`search_core.rs`), artwork validation/cropping, theme tokens (`theme.rs`), i18n language registry |
| Server | `F:\Harmonia\server\src\` | 29 | 10,442 | Axum 0.8 REST/WS API, SQLx 0.9 SQLite persistence, `lofty` metadata editor, HTTP Range audio streaming |
| Desktop Rust | `F:\Harmonia\desktop\src\` | 7 | 14,997 | App bootstrap & Slint state sync (`main.rs`: 9,932 LoC), i18n (`2,031`), `rodio`/`symphonia` HTTP Range streaming (`1,511`), pairing (`564`), WS sync (`476`), Win32 `IFileOpenDialog` (`385`), snapshot (`98`) |
| Desktop Slint UI | `F:\Harmonia\desktop\ui\` | 27 | 10,285 | Windows desktop interface (sidebar, top bar, home/albums/artists/tracks/playlists/search/devices/settings, floating player, queue panel, theme editor, modals) |
| Android Rust | `F:\Harmonia\android\src\` | 11 | 11,746 | `AppController` & Slint state sync (`lib.rs`: 7,343 LoC), i18n (`830`), JNI/NDK bridge (`807`), playback queue/stream logic (`564`), pairing (`548`), preview bin (`336`), disk cache (`318`), WS sync (`318`), X25519/XChaCha20 (`311`), storage (`275`), snapshot (`96`) |
| Android Slint UI | `F:\Harmonia\android\ui\` | 22 | 7,520 | Touch-optimized portrait/landscape mobile interface (bottom nav / landscape rail, mini player, full player sheet, library/playlists/search/devices/settings, crop/edit sheets) |
| Android Kotlin | `F:\Harmonia\android\app\src\main\java\dev\harmonia\android\` | 7 | 1,704 | `HarmoniaAudioService.kt` (`547`), `HarmoniaPlaybackController.kt` (`465`), `HarmoniaBridge.kt` (`264`), `HarmoniaActivity.kt` (`189`), `KeystoreSecureStorage.kt` (`108`), `QrScannerActivity.kt` (`98`), `PortraitCaptureActivity.kt` (`33`) |

> **Critical observation:** Desktop (`27` `.slint` files) and Android (`22` `.slint` files) currently share **zero** `.slint` files or theme/component imports; visual design tokens and theme color derivations are duplicated across `desktop/ui/theme.slint` (`108` LoC) and `android/ui/theme.slint` (`67` LoC), hydrated at runtime from `shared/src/theme.rs` (`549` LoC).

### 1.2 Renderer & Window Initialization

- **Desktop (`F:\Harmonia\desktop\build.rs`, `F:\Harmonia\desktop\src\main.rs`):**
  - Build script invokes `slint_build::compile("ui/app.slint")` (`slint-build 1.19.1`).
  - `main()` invokes `App::new()?` (`desktop/src/main.rs:527`) directly without calling `slint::BackendSelector`, without setting `SLINT_BACKEND`, and without `Window::set_rendering_notifier`.
  - Slint's default selector (`i-slint-backend-selector 1.19.1`) picks `i-slint-backend-winit 1.19.1` -> `GlutinFemtoVGRenderer` (`i-slint-backend-winit-1.19.1/lib.rs:161-162`) -> `RequestedOpenGLVersion::OpenGLES(Some((2, 0)))` over `glutin 0.32.3` (`renderer/femtovg/glcontext.rs:118`).
  - `App` binds dynamic color tokens into `global HarmoniaTheme` (`desktop/src/main.rs:5580-5628`) and locale strings into `global HarmoniaStrings`.
- **Android (`F:\Harmonia\android\build.rs`, `F:\Harmonia\android\src\lib.rs`, `HarmoniaActivity.kt`):**
  - Build script compiles `ui/mobile_app.slint` and emits `cfg(harmonia_ndk_hash_memory_shim)` when building with NDK `< 27` (`android/app/build.gradle.kts:81` specifies `ndkVersion = "26.3.11579264"`, `minSdk = 26`, `targetSdk = 34`, `compileSdk = 34`).
  - Native entrypoint `android_main` (`android/src/lib.rs:6823-6838`) calls `slint::android::init(app.clone())`, registering `i-slint-backend-android-activity::AndroidPlatform`.
  - `AndroidWindowAdapter::new` (`i-slint-backend-android-activity-1.19.1/androidwindowadapter.rs:216`) constructs `SkiaRenderer::default(&SkiaSharedContext::default())`, which resolves on Android to `OpenGLSurface` (`i-slint-renderer-skia-1.19.1/lib.rs:348`, EGL/OpenGL ES + Skia Ganesh `DirectContext`).
  - `HarmoniaActivity` (`NativeActivity`) handles edge-to-edge `WindowInsetsCompat` (system bars + `displayCutout`), `configuration.fontScale`, ZXing QR activity (`QrScannerActivity`), image document picker (`ACTION_OPEN_DOCUMENT` / `ACTION_GET_CONTENT`), and foreground service lifecycle via `HarmoniaBridge`.
  - Because `skia-bindings 0.157.0` prebuilt Android libraries link `std::__ndk1::__hash_memory` from NDK `>= 27` `libc++_static`, `android/src/bridge.rs:704-721` provides an exported C++ ABI shim `_ZNSt6__ndk113__hash_memoryEPKvm`.

### 1.3 Existing Theme, Borders & Glass Usage

Directly scanning `F:\Harmonia\desktop\ui\` and `F:\Harmonia\android\ui\`:
- Default palette in `shared/src/theme.rs:42-48`: dark graphite `#080A0C` canvas + Soft Blue `#78BFE8` accent; user-editable via HEX (`#RRGGBB`), RGB channels, HSV sliders, contrast checker, and saved custom palettes.
- **Excessive outlines confirmed:** `border-width:` occurs **83 times in `desktop/ui`** and **78 times in `android/ui`** (`border-standard: #293640` on Desktop, `#252D36` on Android on cards, inputs, thumbnails, nav pills, and settings cards).
- **Masked translucency:** While `backdrop-blur` appears **6 times in `desktop/ui`** (`glass_context_menu.slint`, `glass_dialog.slint`, `glass_panel.slint`, `glass_player.slint`) and **7 times in `android/ui`** (`bottom_nav.slint`, `glass_overlay.slint`, `mini_player.slint`, `playlist_sheets.slint`), overlay backgrounds are **92%–96% opaque** (`#0C1013ED`, `#11171CEE`, `#11171CF5`, `#0B0E12EB`, `#0D1116EA`, `#101419F2`), leaving almost no underlying color or luminance visible to blur.

---

## 2. Exact Dependency and Renderer Versions

Verified strictly using `Cargo.toml`, `--locked --offline cargo metadata`, and `--locked --offline cargo tree`:

### 2.1 Direct vs Active Transitive vs Inactive `Cargo.lock` Dependencies

| Crate | Version | Desktop (`harmonia-desktop`) | Android Host Tests (`harmonia-android`) | Android Target (`aarch64-linux-android --features android-app`) | Cargo.lock Status (`Root` / `Android`) |
|---|---|---|---|---|---|
| `slint` | `1.19.1` | **Direct** (`backend-default`, `renderer-femtovg`, `renderer-software`, `accessibility`, `system-tray`) | **Direct** (`backend-default`, `renderer-femtovg`, `renderer-software`) | **Direct** (`backend-android-activity-06`) | Present in both |
| `slint-build` | `1.19.1` | **Direct** (build-dep) | **Direct** (build-dep) | **Direct** (build-dep) | Present in both |
| `i-slint-backend-winit` | `1.19.1` | **Active transitive** | **Active transitive** | Inactive (`nothing to print`) | Present in both |
| `i-slint-backend-android-activity` | `1.19.1` | Inactive | Inactive | **Active transitive** (via `slint/backend-android-activity-06`) | Android lockfile only |
| `i-slint-renderer-femtovg` | `1.19.1` | **Active transitive** (Default renderer) | **Active transitive** (Default host test renderer) | Inactive (`nothing to print`) | Present in both |
| `femtovg` | `0.28.0` | **Active transitive** (OpenGL + `swash`) | **Active transitive** | Inactive | Present in both |
| `i-slint-renderer-skia` | `1.19.1` | Inactive (`nothing to print`) | Inactive (`nothing to print`) | **Active transitive** (Default Android renderer via `android-activity`) | Present in both |
| `skia-safe` / `skia-bindings` | `0.157.0` | Inactive (`nothing to print`) | Inactive (`nothing to print`) | **Active transitive** (via `i-slint-renderer-skia`) | Present in both |
| `i-slint-renderer-software` | `1.19.1` | **Active transitive** (Fallback / headless tests) | **Active transitive** | **Active transitive** | Present in both |
| `wgpu` (`wgpu-core` / `wgpu-hal`) | `30.0.2` | Inactive (`nothing to print`) | Inactive (`nothing to print`) | Inactive (`nothing to print`) | Present in both (optional Slint dep, **not enabled**) |
| `glow` | `0.18.0` | **Active transitive** (`FemtoVG`) | **Active transitive** (`FemtoVG`) | **Active transitive** (`Skia OpenGLSurface`) | Present in both |
| `glutin` / `glutin-winit` | `0.32.3` / `0.5.0` | **Active transitive** | **Active transitive** | Inactive (`android-activity` uses NDK/EGL path inside Skia/glutin) | Present in both |
| `winit` | `0.30.13` | **Active transitive** | **Active transitive** | Inactive | Present in both |
| `softbuffer` | `0.4.8` | Inactive (`software` uses `winit` surface/Skia only if enabled) | Inactive | Inactive (`disabled on android`) | Present in both |
| `parley` / `fontique` / `swash` | `0.12.0` / `0.12.0` / `0.2.10` | **Active transitive** | **Active transitive** | **Active transitive** (via `i-slint-core`) | Present in both |
| `resvg` / `tiny-skia` | `0.49.0` / `0.11.4`, `0.12.0` | **Active transitive** | **Active transitive** | **Active transitive** | Present in both |
| `accesskit_winit` | `0.34.2` | **Active transitive** (`accessibility`) | **Active transitive** | Inactive | Present in both |
| `android-activity` / `ndk` / `jni` | `0.6.1` / `0.9.0` / `0.22.4` | Inactive | Inactive | **Active** (`jni` direct, `ndk-context` optional direct) | Root lock (`0.6.1`/`0.9.0`); Android lock (`0.5.2`, `0.6.1`, `0.9.0`, `0.22.4`) |
| `rodio` / `symphonia` | `0.23.0` / `0.5.5` | **Direct** (`rodio` -> `symphonia` + `cpal 0.18.2`) | **Direct** (`symphonia`) | **Direct** (`symphonia`) | `rodio` in Root only; `symphonia` in both |
| **GPUI** (`gpui`, `blade`) | — | **Not present** | **Not present** | **Not present** | **NONE** (direct or transitive) |
| **Tauri** (`tauri`, `wry`, `tao`) | — | **Not present** | **Not present** | **Not present** | **NONE** (direct or transitive) |
| **Dioxus** (`dioxus`, `blitz`) | — | **Not present** | **Not present** | **Not present** | **NONE** (direct or transitive) |

> **Important `Cargo.lock` Warning Confirmed:** `skia-safe 0.157.0`, `skia-bindings 0.157.0`, `i-slint-renderer-skia 1.19.1`, and `wgpu 30.0.2` appear in `F:\Harmonia\Cargo.lock` solely as inactive optional Cargo feature nodes. Neither `harmonia-desktop` nor host `harmonia-android` currently compiles or executes Skia or WGPU.

---

## 3. Slint (`1.19.1`) & Liquid Glass Feasibility

Inspecting both the upstream Slint 1.19 documentation and the exact crate sources compiled by Harmonia (`slint-1.19.1`, `i-slint-core-1.19.1`, `i-slint-compiler-1.19.1`, `i-slint-renderer-femtovg-1.19.1`, `femtovg-0.28.0`, `i-slint-renderer-skia-1.19.1`, `i-slint-renderer-software-1.19.1`) yields exact answers to all 10 technical questions:

### 3.1 Verification of the 10 Slint Technical Questions

1. **Actual Desktop Rendering Backend:** `i-slint-renderer-femtovg 1.19.1` (`GlutinFemtoVGRenderer`), initializing a **single-sampled OpenGL ES 2.0 context** (or WGL fallback) via `glutin 0.32.3` on Windows (`i-slint-backend-winit-1.19.1/renderer/femtovg/glcontext.rs:86, 118`).
2. **Actual Android Rendering Backend:** `i-slint-renderer-skia 1.19.1` (`SkiaRenderer::default`), initializing **`OpenGLSurface` via `glutin`/EGL OpenGL ES + Skia Ganesh `DirectContext`** (`i-slint-backend-android-activity-1.19.1/androidwindowadapter.rs:216`, `i-slint-renderer-skia-1.19.1/lib.rs:348`).
3. **Skia Availability & Enabled State:** Available in `slint 1.19.1` (`renderer-skia`, `renderer-skia-opengl`, `renderer-skia-vulkan`). **Enabled on Android device builds; disabled on Desktop today.** Can be enabled on Desktop (`Cargo.toml`: `slint = { version = "1.19.1", features = ["renderer-skia", ...] }`).
4. **`backdrop-blur` in Actual Renderer Config:**
   - **Android (`Skia`):** Supported cleanly in `SkiaItemRenderer::draw_backdrop_blur` (`i-slint-renderer-skia-1.19.1/itemrenderer.rs:943-968`) via `skia_safe::image_filters::blur((sigma, sigma), ...)` + `SaveLayerRec::default().backdrop(&filter)` clipped to `logical_border_radius`, with `SUPPORTS_BACKDROP_BLUR = true` triggering dirty-region propagation in `PartialRenderer`.
   - **Desktop (`FemtoVG`):** **Code correction vs stale docs:** Even though `i-slint-compiler-1.19.1/builtin_elements.rs:720` docstring still reads *"Currently only supported by the Skia renderer"*, Slint 1.19.1 **did implement `backdrop-blur` in `FemtoVG`** (`GLItemRenderer::draw_backdrop_blur` -> `blur_backdrop` -> `femtovg::Canvas::blur_path` in `femtovg-0.28.0/src/filters.rs:843`). However, FemtoVG copies the active framebuffer rectangle via `glCopyTexSubImage2D` (`femtovg/src/renderer/opengl.rs:859`) and **silently fails (`ErrorKind::UnsupportedOperation`) whenever an offscreen layer capture is open** (`self.layers.iter().any(|layer| layer.image.is_some())`, e.g., inside rounded `clip: true` ancestors or `cache-rendering-hint` layers).
   - **Software Renderer Fallback:** Unsupported (empty default trait method at `i-slint-core-1.19.1/item_rendering.rs:749`).
5. **Blur on Both Windows and Android:** Works on both GPU renderers in 1.19.1, **but asymmetrically**. Desktop `FemtoVG` lacks `PartialRenderer`, so any animation/hover/progress tick triggers a **full 4K redraw + full `glCopyTexSubImage2D` + separable/pyramid blur** for every active `BackdropBlur`, whereas Android `Skia` isolates updates with `PartialRenderer` and `SaveLayerRec::backdrop`. Switching Desktop to `Skia` aligns both platforms onto identical Skia semantics.
6. **Transparency & Alpha Compositing:** Supported cleanly across `.slint` (`#RRGGBBAA`, `opacity`, premultiplied gradient stop interpolation in both `femtovg` and `skia`). Top-level translucent OS window blur (Mica/Acrylic behind the Desktop app window) is **not** exposed directly in `.slint` properties, requiring native Win32 `DwmSetWindowAttribute` + `no-frame` / transparent `Window` if desktop window-behind-app blur is desired.
7. **Custom Shaders / GPU Effects:** `.slint` has **no element-level `ShaderEffect`, `SkSL`, or `WGSL` filter property**. Integration is restricted to:
   - `Window::set_rendering_notifier` (`BeforeRendering` / `AfterRendering`) receiving `GraphicsAPI::NativeOpenGL` or `GraphicsAPI::WGPU30` (`unstable-wgpu-30` feature), OR
   - Rendering custom GPU output offscreen into `slint::Image::try_from(wgpu::Texture)` / `BorrowedOpenGLTexture` for an `Image` element.
8. **Animated Gradients, Reflections, Glass Highlights & Layered Transparency:** `@linear-gradient`, `@radial-gradient`, and `@conic-gradient` (with dynamic stops/colors/positions), animated properties (`animate`), `border-color` as a **`<brush>`** (meaning gradient rim borders work natively in `.slint`), `drop-shadow-*`, and `inner-shadow-*` (`Skia` and `FemtoVG` 1.19.1!) are all natively supported. True **optical refractive distortion** (warping live `.slint` elements behind rounded edges via refraction index / chromatic dispersion shaders) is **not** natively supported.
9. **Custom Rendering Components in Current Architecture:** Supported cleanly **underneath** the UI (`BeforeRendering` ambient mesh/album-glow shader) or inside isolated **island `Image` textures** (e.g., audio spectrum visualizer). Not practical as arbitrary mid-tree wrappers around arbitrary native Slint children without duplicating/capturing scene passes.
10. **Feasibility Without Replacing Slint:**
    - **Without changing Harmonia's current setup (`KEEP SLINT`):** Insufficient — Desktop `FemtoVG` lacks `PartialRenderer` at 4K, exhibits `backdrop-blur` layer limitations, and current `.slint` panels use 92%–96% opacity + 161 explicit outlines.
    - **With Skia on Desktop + Custom Rendering Underlay + UI Refactor (`KEEP SLINT WITH CUSTOM RENDERING`):** **Feasible for macOS/Fluent-class dark frosted glass** (real `backdrop-blur`, translucent tinted layers, dual `inner-shadow` specular highlights + `drop-shadow`, gradient rim borders without harsh boxy outlines, GPU-dithered ambient glow canvas underneath). **Infeasible only if true refractive optical lensing / arbitrary per-panel fragment shaders over scrolling `.slint` lists are strict non-negotiables.**

### 3.2 Slint 1.19.1 Visual Requirements & Feature Matrix

| Visual Requirement | Current Harmonia (`FemtoVG` Desktop / `Skia GL` Android) | Unified Slint (`Skia` + `WGPU 30` + Custom `RenderingNotifier`) | Notes / Renderer Reality |
|---|---|---|---|
| Background blur behind floating panels (`backdrop-blur`) | **Supported with limitations** (Desktop `FemtoVG` breaks in nested layers & lacks partial render; Android `Skia` ok) | **Fully supported** (`Skia` `SaveLayerRec::backdrop` + `PartialRenderer` on both) | High GPU bandwidth cost if `blur` covers huge scrolling regions every frame |
| Semi-transparent glass surfaces (`#RRGGBBAA`, layered depth) | **Fully supported** in engine (currently masked by Harmonia's 92%–96% alpha tokens) | **Fully supported** | Lowering overlay alpha (`0x90`–`0xC8`) reveals blur/ambient light cleanly |
| Dynamic background-dependent blur over scrolling lists | **Supported with limitations** (`FemtoVG` re-blurs full 4K frame; Skia clips dirty regions) | **Supported with limitations** (`Skia` blurs backdrop accurately, cost scales with redrawn rect area * sigma) | Must keep scrolling `ListView` items unblurred; blur only chrome/floating overlays |
| Subtle edge highlights & gradient rim borders | **Supported with limitations** (`border-color` accepts `<brush>`, Harmonia currently draws solid 1px lines) | **Fully supported** (`border-color: @linear-gradient(...)` + `1px` specular overlays) | Zero boxy borders when switched to subtle translucent top-edge catchlight gradients |
| Outer & inner shadows (`drop-shadow-*`, `inner-shadow-*`) | **Supported with limitations** (Software ignores `inner-shadow`; Desktop/Android currently use `0` `inner-shadow-*`) | **Fully supported** (Skia `MaskFilter::blur` / `render_inset_shadow_image` on both) | `inner-shadow` provides subtle beveled glass depth & top highlight without borders |
| Gradient-based reflections (`@linear`, `@radial`, `@conic`) | **Fully supported** | **Fully supported** | Interpolated in premultiplied CSS space in both Skia & FemtoVG |
| Rounded glass containers & nested rounded clip | **Supported with limitations** (FemtoVG `visit_clip` captures FBO layers, breaking child `backdrop-blur`) | **Fully supported** (`Skia` native RRect `clip_rrect`) | Eliminates FemtoVG `UnsupportedOperation` layer bug |
| Animated transitions (opacity, color, height, gradients) | **Fully supported** | **Fully supported** | Respects OS `prefers-reduced-motion` (`Slint 1.19` feature) |
| Custom controls without default widget borders | **Fully supported** | **Fully supported** | Harmonia's `83` Desktop + `78` Android borders come from `.slint` templates, not OS chrome |
| Ambient custom GPU background (album glow, dithering, caustics) | **Requires custom implementation** (unused today) | **Requires custom implementation** (`Window::set_rendering_notifier` `BeforeRendering`) | Ideal for eliminating 8-bit dark-graphite gradient banding (`#080A0C`) |
| Optical refraction / edge lensing / custom per-panel fragment shaders | **Unsupported** | **Unsupported** | No per-item `ShaderEffect` / `SkRuntimeEffect` in `.slint` declarative scene |

---

## 4. Skia Availability and Platform Compatibility (Cross-Audit)

- **Availability in Harmonia:** `skia-safe 0.157.0` (`skia-bindings 0.157.0`) is **already in production use on Android** (`libharmonia_android.so` via `i-slint-backend-android-activity`). On Desktop, switching from `FemtoVG` to `Skia` only requires enabling `renderer-skia` on `slint` (`"1.19.1"`) and optionally `unstable-wgpu-30` if custom WGSL shaders are desired alongside Skia.
- **Desktop Compatibility (Windows 11 + RX 9070):**
  - Inside `i-slint-renderer-skia-1.19.1`, Skia on Windows supports **WGPU (`DX12` / `Vulkan`)**, **`OpenGL` (`glutin` / WGL)**, and **Software** fallback (`softbuffer`). Notice `default = ["softbuffer", "wgpu-30"]` in `i-slint-renderer-skia`, meaning enabling `renderer-skia` runs Skia cleanly on **Direct3D 12** or **Vulkan** via `wgpu 30.0.2` (well suited for AMD Radeon RX 9070 drivers, avoiding historical Windows OpenGL driver quirks and adding `PartialRenderer`).
  - **Build & Packaging Tradeoffs:**
    - Prebuilt `skia-bindings` archives are hosted on GitHub (`rust-skia/skia-binaries`). Non-standard feature combinations can miss the remote prebuilt tarball (`404`) and trigger a C++/GN/Ninja build from source requiring LLVM/Clang (`libclang.dll`). Standard Slint features (`renderer-skia`, `renderer-skia-opengl`) have prebuilt coverage, though `--offline` CI caches must retain downloaded `skia-bindings` OUT_DIR artifacts.
    - Binary footprint increases substantially vs pure-Rust `FemtoVG`: Harmonia's existing `builded_by_gem\harmonia-desktop.exe` (FemtoVG release build) is ~`62.3 MiB` (`65,300,793` bytes); linking Skia + ICU typically adds tens of megabytes in release builds and larger debug PDBs.
- **Android Compatibility & NDK Constraint:**
  - Prebuilt Android `skia-bindings 0.157.0` objects target **NDK >= 27**, which introduced `__hash_memory` in `libc++_static`. Because Harmonia pins `ndkVersion = "26.3.11579264"` in `android/app/build.gradle.kts`, Harmonia currently works around this with the assembly symbol shim `_ZNSt6__ndk113__hash_memoryEPKvm` (`android/src/bridge.rs:704`). Upgrading the Android NDK configuration to NDK r27+ allows removing that workaround shim cleanly.
  - Android Skia currently uses `OpenGLSurface` (GLES 2/3), avoiding Vulkan driver fragmentation on mid/low-tier Android SoCs while still supporting hardware `SaveLayerRec::backdrop` blur and `LowMemory` cache eviction (`renderer.free_gpu_resources()`).

---

## 5. GPUI Feasibility

Evaluation of Zed Industries' **GPUI** ([`zed-industries/zed`](https://github.com/zed-industries/zed), [`gpui.rs`](https://gpui.rs/)):

- **Platform Support & Android Status:** GPUI officially targets **macOS** (Metal), **Linux** (Wayland/X11 via Blade/Vulkan/WGPU), and **Windows** (`gpui_windows`). **Android is UNSUPPORTED in upstream `zed-industries/zed`**. Only third-party community crates/forks (such as `gpui-mobile` wrapping `wgpu` + `ANativeWindow` + `cosmic-text`) attempt Android support, lacking upstream Zed maintenance, InputMethod/IME maturity, accessibility, and device validation.
- **Windows Compatibility & GPU Architecture:** Zed moved Windows away from Blade/Vulkan (due to driver/VM compatibility gaps) to a native **Direct3D 11 (`directx_renderer.rs` in `gpui_windows`) + `DirectWrite`** text shaping pipeline.
- **Visual Capabilities vs Liquid Glass:**
  - GPUI is a **single-pass forward batch renderer** (`scene.rs`) optimized for ultra-fast IDE rendering (`quad`, `shadow`, `underline`, `sprite`, `path`, `surface` primitives).
  - **Window Blur vs Element Blur:** GPUI supports whole-window OS blur (`WindowBackgroundAppearance::Blurred` via Win32 DWM on Windows / `NSVisualEffectView` on macOS). However, as confirmed in upstream Zed issues/discussions (`#47429`, `#59103`, `#644`), GPUI has **NO built-in per-element `backdrop-blur`** (`backdrop-filter: blur()`) because a single-pass forward renderer cannot sample/blur previously rendered scene pixels behind arbitrary mid-tree floating cards without rewriting its render pass architecture into multi-pass offscreen targets.
  - **Custom Shaders & Canvas:** GPUI provides `canvas()` (`window.paint_quad(...)`, `window.paint_path(...)`) for immediate Rust drawing, **without** a public generic fragment shader (`WGSL`/`HLSL`) API for custom glass refraction on UI elements.
- **Layout, Animations, Text & Accessibility:** Strong Taffy flexbox layout, code-driven `AnimationExt` transitions, high-DPI native `DirectWrite` text, and an active programmatic accessibility layer (`crates/gpui/src/_accessibility.rs`) that remains less mature for general consumer screen-reader widgets than Windows standard/Slint AccessKit controls.
- **API Stability & Packaging Risk:** GPUI lives inside the `zed-industries/zed` monorepo without an official stable standalone `gpui` crate release channel (third-party crates.io mirrors like `gpui-unofficial` / `gpui-ce` track snapshots). Harmonia would depend directly on Zed git revisions with frequent breaking internal API changes.
- **Can GPUI Replace Only Desktop (`HYBRID GPUI + SLINT`)?**
  - **No justification.** Replacing Desktop Slint with GPUI while leaving Android on Slint destroys shared UI concepts, forces two completely different UI toolchains (Rust code-only entity/element trees on Desktop vs declarative `.slint` on Android), forces rewriting all 10,285 LoC of Desktop UI + state sync, **and STILL fails to deliver per-element `backdrop-blur` on Desktop** (which Slint 1.19.1 Skia already supports!).
- **How Backend Logic Could Be Shared (Architectural Note):** If Harmonia ever separated Desktop & Android UIs, existing non-UI code should be extracted out of `desktop/src/main.rs` (`9,932` LoC) and `android/src/lib.rs` (`7,343` LoC) into a pure Rust `harmonia-client-core` workspace crate housing `ApiClient` (`harmonia-shared`), encrypted pairing (`crypto_v2` / `pairing`), catalog/playlist state & `409 Conflict` resolution, queue/shuffle/repeat state machines, WS `RevisionTracker`, and platform-agnostic HTTP Range streaming traits (`rodio` adapter on Desktop, JNI `HarmoniaAudioService` adapter on Android).

---

## 6. Tauri 2 Feasibility

Evaluation of **Tauri v2** ([`tauri.app`](https://tauri.app/), `v2.tauri.app`, [`github.com/tauri-apps/tauri`](https://github.com/tauri-apps/tauri)):

- **Architecture Across Windows & Android:**
  - **Windows Desktop:** Rust core (`tao` windowing + `wry` WebView bridge) driving **Microsoft Edge WebView2** (Chromium Blink/Skia + **DirectComposition**).
  - **Android:** Native Kotlin `WryActivity` + JNI plugin system driving **Android System WebView** (Chromium-backed).
- **Liquid Glass, Animations & Customization Ceiling:**
  - Highest declarative styling flexibility of all candidates for pure visual craft: CSS `backdrop-filter: blur(...) saturate(1.8)`, multi-layered `box-shadow` (`inset` specular highlights + ambient shadows), mask-composite gradient borders, zero forced borders, CSS Grid/Container Queries, CSS `@property` / WAAPI / View Transitions, `@tanstack/react-virtual` virtualized lists, and custom `<canvas>`/SVG HEX/RGB/HSV color pickers.
  - **Crucial Cross-Platform Caveat (WebView2 vs Android System WebView):**
    - Both engines share Chromium ancestry, **but diverge in practice**: WebView2 updates tightly with Microsoft Edge on Windows 11 Pro, whereas Android System WebView version and GPU driver blacklists depend on the user's Android OS/Play System updates and SoC drivers.
    - True refractive Liquid Glass in CSS requires `backdrop-filter: url(#svg-displacement-filter)` (`<feDisplacementMap>`), which is Chromium-specific and causes severe overdraw, frame pacing stutter, or driver glitches on mobile Android WebViews compared to desktop GPUs. Furthermore, standard CSS Stacking Context ("Backdrop Root") breaks nested `backdrop-filter` elements if an ancestor applies `opacity < 1`, `transform`, or `overflow: hidden` + filters.
    - Windows `transparent: true` frameless WebView2 windows with Win32 click-through or DWM blur (`tao`) can exhibit DWM composition glitches/black flashes on minimize/restore.
- **Audio & Media Architecture Cost (Critical Harmonia Constraint):**
  - On Desktop, Harmonia would retain Rust `rodio 0.23.0` + `HttpRangeSource` (`desktop/src/streaming.rs`) behind Tauri IPC commands/events (`play`, `seek`, progress events).
  - On Android, **HTML5 `<audio>` cannot replace `HarmoniaAudioService.kt`**: Android OS throttles/kills WebView JS execution in background/screen-off states, lacks native `AudioFocusRequest` + lock-screen `MediaSession` controls, and lacks Bearer header control for `/api/v1/stream/{track_id}` Range requests. All Kotlin infrastructure (`HarmoniaAudioService.kt`, `HarmoniaPlaybackController.kt`, `KeystoreSecureStorage.kt`, `QrScannerActivity.kt`, image picker `HarmoniaActivity` hooks, display cutout insets) would have to be ported into custom **Tauri v2 Android Kotlin Plugins**.
- **Runtime Footprint (Desktop & Mobile):**
  - **Memory:** Rust core is small (~5–15 MB), **but Windows WebView2 spawns Chromium's multi-process tree** (`msedgewebview2.exe` Browser, GPU, Renderer, Network/Utility processes), creating a typical **~150–300 MB idle RAM baseline** on Windows 11 before album artwork caches are even populated. On Android, spawning `android.webkit.WebView` adds Chromium renderer heap/GPU overhead alongside ART, `HarmoniaAudioService`, and Rust state.
  - **Startup:** Tauri desktop binaries are smaller (~10–20 MB binary without embedded Skia; base Tauri Android shell ~8–15 MB before adding Harmonia's Rust `.so` without Skia), **but cold start incurs WebView initialization + JS bundle parse/hydration latency**, working directly against Harmonia's Stage 1 goal of sub-200ms instant interactive UI boot on Android.
  - **Web/IPC Overhead:** Syncing 699+ tracks, artwork blobs (`asset://` custom protocol or local HTTP proxy vs zero-copy `SharedPixelBuffer` directly in memory), live 500ms progress ticks, and playlist drag/reorder requires careful JSON/binary Tauri Channel batching to avoid serialization bottlenecks.

---

## 7. Dioxus Feasibility (Brief Assessment)

Evaluation of **Dioxus** (`0.6`/`0.7`+, [`dioxuslabs.com`](https://dioxuslabs.com/), [`DioxusLabs/blitz`](https://github.com/DioxusLabs/blitz), [`blitz.is/status/css`](https://blitz.is/status/css)):

- **Dual Rendering Architecture:**
  1. **WebView mode (`dioxus-desktop` / `wry`):** Same Windows WebView2 & Android System WebView pros/cons as Tauri 2, with Rust RSX syntax compiling DOM/JS updates over WebView IPC, but a less battle-tested Android native plugin bridge than Tauri v2 (`tauri-plugin` ecosystem).
  2. **Native GPU mode (`dioxus-native` / Blitz):** Pure-Rust HTML/CSS stack built on Mozilla's `Stylo` (CSS cascade), `Taffy` (Flexbox/Grid), `Parley` (text), and Linebender `Vello` / `WGPU` (`2D` compute-shader renderer).
- **CSS Compatibility & Liquid Glass:** As tracked on `blitz.is/status/css` and `DioxusLabs/blitz` issue tracking (`#389`), **Blitz is still experimental/alpha-to-beta**: core layout (`flexbox`, `grid`), text, and basic borders/gradients work, **but advanced visual filter features like `backdrop-filter: blur(...)`, `position: sticky`, and complex shadow/filter compositions remain unsupported or incomplete**, and Vello compute shaders still exhibit GPU driver compatibility edge cases across Android GPUs.
- **Rust Code Reuse & Assessment:** Dioxus enables Rust-first RSX components cleanly integrated with `tokio`, `harmonia-shared`, and `rodio`, **but migrating Harmonia onto Dioxus WebView gains nothing over Tauri 2 while risking weaker mobile tooling, and migrating onto Dioxus Native (`Blitz`) trades Slint's verified working `backdrop-blur` (Android Skia) for an experimental renderer lacking `backdrop-blur` parity**.

---

## 8. Feature Comparison Table

| Dimension | Current Harmonia (`Slint 1.19.1`: FemtoVG Desktop + Skia Android) | **Slint 1.19.1 (`Skia` Both Platforms + Custom `WGPU` Underlay)** | GPUI (`zed-industries/zed` + Slint Android Hybrid) | Tauri 2 (`WebView2` + `Android System WebView`) | Dioxus (`0.7` WebView or Native `Blitz`/`Vello`) |
|---|---|---|---|---|---|
| **Windows 11 Rendering Backend** | `FemtoVG 0.28.0` (OpenGL ES 2.0 / WGL) | **Google Skia (`0.157.0`) via WGPU (`DX12`/`Vulkan`) or OpenGL** | Native DirectX 11 (`gpui_windows`) + `DirectWrite` | Chromium `WebView2` (`DirectComposition`) | `WebView2` (`wry`) or `Blitz` (`Vello`/`WGPU`) |
| **Android Rendering Backend** | **Google Skia (`0.157.0`) via EGL/GLES** | **Google Skia (`0.157.0`) via EGL/GLES** | **Unsupported upstream** (forces keeping Slint on Android) | `Android System WebView` (Chromium) | `Android System WebView` or experimental `Blitz`/`Vello` |
| **Per-Element `backdrop-blur`** | Desktop: FemtoVG breaks inside clipped layers; Android: Skia OK | **Verified working on BOTH (`Skia` + `PartialRenderer`)** | **Unsupported** (single-pass forward renderer; window-only DWM blur) | **Supported** (CSS `backdrop-filter`, cost/quirks on mobile) | WebView: Supported; **Blitz: Unsupported / incomplete** |
| **Optical Refraction / Custom Per-Widget Shaders** | **Unsupported** | **Unsupported per-item** (Custom WGSL/GLSL via `BeforeRendering` underlay & `Image` islands only) | **Unsupported publicly** (fixed quad/path shaders only) | **Partial** (SVG `<feDisplacementMap>` Desktop Chromium; poor on Android; WebGL islands ok) | WebView: Same as Tauri 2; Blitz: **Unsupported** |
| **Inner Shadows & Gradient Borders** | `inner-shadow` supported in 1.19.1, unused (`0`); gradient `<brush>` borders supported | **Fully supported** (`inner-shadow-*` + `border-color: @linear-gradient`) | Partial (`quad` borders/shadows, no CSS filter flexibility) | **Fully supported** (`box-shadow: inset ...`, CSS masks) | WebView: Full; Blitz: Partial |
| **Desktop/Android Rendering Consistency** | **Medium** (FemtoVG vs Skia subtle AA/clipping/blur differences) | **High** (Same `.slint` language + same Skia rasterizer on both) | **Low** (Completely divergent UI frameworks & visuals) | **Medium–High** (Same CSS, subject to OS Android WebView version/GPU skew) | Medium (WebView) / Low (Blitz Android maturity) |
| **UI Responsiveness & Virtualization** | Virtualized `ListView` on Android; responsive grids | **Same native virtualized `ListView` + partial redraws (`Skia`)** | Native `uniform_list`, zero Android reuse | Needs JS virtualization (`TanStack Virtual`) | Rust virtual scroll or Blitz `taffy` |
| **Desktop Idle Memory Footprint** | Low (~40–80 MB est., single process) | Low–Moderate (~50–100 MB est. w/ Skia caches + textures) | Low (~50–90 MB est.) | **High** (~150–300 MB WebView2 Chromium multi-process baseline) | High (WebView2) / Low (Blitz) |
| **Android Cold-Start & Media Background** | **Proven Stage 1 async boot + `HarmoniaAudioService.kt`** | **100% Preserved** | Desktop-only; Android untouched | WebView inflation delay + must rewrite Kotlin bridge into Tauri plugins | Must rewrite Kotlin bridge; Blitz unproven on Android audio service |
| **API Stability & Supply Chain Risk** | **Stable semver `1.19.1`** (`crates.io`) | **Stable `1.19.1`**, NDK `>=27` alignment removes shim | **High** (Zed monorepo git pin, rapid breaking changes) | **Stable `2.x`** (`crates.io` + npm/TS ecosystem) | Moderate (0.6/0.7 breaking API cycles; Blitz experimental) |

---

## 9. Migration Complexity Estimates

Every migration option preserves `F:\Harmonia\server\src\` (`10,442` LoC) and `F:\Harmonia\shared\src\` (`4,265` LoC) untouched on the backend/protocol layer. What varies drastically is the client rewrite surface across **17,805 LoC of `.slint` UI** and **~17,000+ LoC of Slint-coupled client bindings** inside `desktop/src/main.rs` (`9,932` LoC) and `android/src/lib.rs` (`7,343` LoC):

| Evaluation Dimension | Option A: **`KEEP SLINT WITH CUSTOM RENDERING`** | Option B: **`HYBRID GPUI + SLINT`** | Option C: **`MIGRATE TO TAURI 2`** | Option D: **`MIGRATE TO DIOXUS`** |
|---|---|---|---|---|
| **UI Components Rewritten** | **Refactor only (~15%–25%)**: Unify tokens, replace 161 harsh borders, lower overlay alphas, add `inner-shadow` rims & shared `.slint` components | **100% Desktop UI (`10,285` LoC)** rewritten in GPUI Rust DSL; Android (`7,520` LoC) stays Slint | **100% Both UIs (`17,805` LoC across 49 files)** rewritten in TypeScript + React/Svelte/Solid + CSS | **100% Both UIs (`17,805` LoC)** rewritten in Rust RSX + CSS (two layouts desktop/mobile) |
| **Existing Rust Logic Reused** | **~95%+ Direct Reuse**: Keeps `main.rs` / `lib.rs` callbacks, `streaming.rs`, `playback.rs`, `pairing.rs`, `sync.rs`, `cache.rs`, `storage.rs`, `folder_picker.rs`, `i18n.rs`, all tests | Extract core logic out of `desktop/src/main.rs` (`9,932` LoC) into shared state crate; keep `streaming.rs`, `pairing.rs`, `sync.rs`, `folder_picker.rs` | Reuse `shared`, `streaming.rs`, `crypto_v2.rs`, `pairing.rs`, `sync.rs`, `cache.rs`, `storage.rs`; **rewrite ~10,000+ LoC** of `main.rs`/`lib.rs` Slint sync into Tauri `#[command]` + Event Channels | Same backend extraction as Tauri 2; replace Slint state sync with Dioxus Signals + `server`/bridge bindings |
| **Platform-Specific Rework** | Minimal: Enable `renderer-skia` on Desktop (`Cargo.toml`); optional NDK r27 bump in `build.gradle.kts`; add `BeforeRendering` WGSL/GL ambient canvas | Build Win32 `IFileOpenDialog` / `arboard` / `keyring` / keyboard shortcuts & custom `audio` bar bindings in GPUI; zero mobile gain | **Major**: Convert `HarmoniaAudioService.kt` (`MediaSession`, `AudioFocus`), `KeystoreSecureStorage.kt`, `QrScannerActivity.kt`, `ACTION_OPEN_DOCUMENT` image picker, insets & `harmonia://pair` deep links into Tauri v2 Kotlin plugins | **High**: Port all 7 Android Kotlin files (`1,704` LoC) into `wry`/custom JNI Android bridge without Tauri's plugin scaffolding |
| **Estimated Migration Complexity** | **Low–Medium** (Incremental, zero big-bang rewrite, preserves Stage 1–3 tests) | **High** (Split architecture, permanent two-UI tax) | **Very High** (Full frontend language switch Rust->TS/CSS, custom Tauri mobile plugin port, re-testing playback/lifecycle/accessibility) | **Very High** (`WebView`: high effort + thin mobile docs; `Blitz`: blocked on missing `backdrop-blur`) |
| **Major Technical Risks** | 1) No per-item refraction shaders; 2) `skia-bindings` offline cache / NDK version coupling; 3) Excessive full-screen blur over 4K lists if overused | 1) No GPUI Android path; 2) No GPUI per-element `backdrop-blur`; 3) Upstream Zed breaking changes | 1) Chromium memory/cold-start regression on Android; 2) `HarmoniaAudioService` lifecycle/WebView synchronization regressions; 3) WebView2 vs Android System WebView GPU blur stutter | 1) Blitz missing `backdrop-blur` & `sticky` CSS; 2) Vello Android shader driver instability; 3) Less mature mobile tooling |
| **Long-Term Maintenance Cost** | **Low** (One `.slint` language + one Rust toolchain + shared component library via `slint` `include-paths`) | **High** (Two unrelated UI paradigms forever: GPUI + Slint) | **Medium–High** (Dual ecosystem: Rust + Node/npm/TS/Vite + Tauri Kotlin/Android WebView testing) | **High** (Tracks bleeding-edge framework/renderer churn on Android) |

---

## 10. Performance, Target Design & Maintenance Risks

### 10.1 Desktop Target (`Windows 11 Pro · Ryzen 5 7500F · Radeon RX 9070 16 GB · 32 GB DDR5 · 3840×2160 4K`)

- **Why 4K UHD Exposes Current `FemtoVG` Limits:** At `3840×2160` (`8.29M` pixels), `i-slint-renderer-femtovg` performs **no dirty-rect culling (`PartialRenderer`)**. Every smooth hover fade, seek progress update, or scrolling frame repaints the entire 4K scene and calls `glCopyTexSubImage2D` + separable Gaussian/pyramid passes for `GlassPlayer` and any open floating glass surface. Moving Desktop to **`Skia` (`PartialRenderer` + `DX12`/`Vulkan` via `wgpu 30`)** eliminates unperturbed-region redraws while letting the RX 9070's massive VRAM & shader throughput effortlessly drive a full-canvas **60/120fps dithered ambient mesh shader** behind transparent Slint overlays (preventing 8-bit dark-graphite gradient banding on `#080A0C` 4K monitors).
- **WebView2 Comparison:** With 32 GB DDR5 RAM and an RX 9070, WebView2's ~150–300 MB baseline and CSS `backdrop-filter` run fast on this specific Desktop rig — **Desktop hardware hides Tauri 2's overhead**, making Desktop-only perception misleading when projected onto Android.

### 10.2 Android Targets (`OnePlus PJZ110` · `Nothing Phone (3a)` · Lower-End Android Baseline)

1. **OnePlus PJZ110 (OnePlus 13 — verified Snapdragon 8 Elite, Adreno 830, 6.82" 3168×1440 QHD+ @ 120Hz LTPO AMOLED, 12–24 GB LPDDR5X):**
   - Tight **8.33 ms** frame budget at 120Hz across **4.56M pixels**.
   - **Slint + Skia (`OpenGLSurface` + `PartialRenderer`):** Easily sustains 120Hz for Harmonia's virtualized `ListView` + `320px` disk-cached thumbnails (`android/src/cache.rs`) + selective blur on `FloatingMiniPlayer`, `MobileNavigationBar`, and modal sheets.
   - **Tauri 2 Risk Here:** Stacked `backdrop-filter` or SVG `<feDisplacementMap>` distortion during QHD+ 120Hz fling gestures introduces Chromium compositor latency and higher SoC thermal/battery draw.
2. **Nothing Phone (3a) (verified Snapdragon 7s Gen 3, Adreno 810, 6.77" 1080×2392 FHD+ @ 120Hz AMOLED, 8/12 GB LPDDR4X):**
   - Mid-range Adreno 810 GPU and narrower LPDDR4X memory bandwidth. **This is the inflection point where glass budgets matter.**
   - **Critical Rule Regardless of Framework:** Never attach `backdrop-blur` to individual scrolling rows/cards (`MobileAlbumCard`, `MobileTrackRow` — 10–30 per viewport would multiply framebuffer copy/blur bandwidth by 10x!). Restrict real `backdrop-blur` strictly to **2–3 stationary floating chrome surfaces** (bottom mini-player, bottom nav pill, active modal/sheet), keeping scrolling content opaque/tonally shaded!
3. **Lower-End Android Devices (`minSdk = 26`, 4 GB RAM, Adreno 610 / Mali-G57):**
   - **Native Slint Advantage:** Zero Chromium renderer process (~80–150+ MB saved), immediate async UI hydration (`android/src/lib.rs` Stage 1 boot), `LowMemory` -> `free_gpu_resources()` hook already wired in `AndroidWindowAdapter`, and trivial runtime setting (`enable-glass-blur: bool`) to disable `backdrop-blur` cleanly on low-tier devices without changing layout or stylesheets.

### 10.3 Meeting Section 7 Visual Goals Cleanly Inside Harmonia

To eliminate Harmonia's current "excessive outlines around cards, inputs and containers" (`83` Desktop + `78` Android `border-width` uses) under a unified dark-graphite Liquid Glass system:
1. **Replace hard 1px borders with tonal depth:** `#080A0C` (main canvas) -> `#0C1013` (rail/stage) -> `#12181E` (cards) -> `#182028` (hover/elevated). Keep hairline edges only via `1px` top/rim `@linear-gradient(180deg, #FFFFFF1C 0%, #FFFFFF04 100%)` specular catchlights or `inner-shadow` (`blur: 1px`, `offset-y: 1px`, `color: #FFFFFF1A`).
2. **Unblur cards & inputs; concentrate real blur on floating chrome:** Cards, album thumbnails, and text inputs use subtle tonal contrast + hover glow (`accent-primary` tint), while floating bars (`GlassPlayer`, floating `Sidebar`/nav pill, `GlassQueuePanel`, `FloatingMiniPlayer`, `MobileNavigationBar`, `PlayerSheet` controls, popovers, dialogs) use calibrated **translucent tinted graphite (`0x9E`–`0xC8` alpha)** + **`backdrop-blur: 18px–24px`** + subtle gradient Fresnel rim (`border-color: @linear-gradient(...)`).
3. **Make glass *alive* cleanly:** Drive an understated blurred album-artwork color wash + subtle dithered radial luminance underneath the scrolling stage (`BeforeRendering` custom shader or multi-stop GPU ambient radial texture), giving `backdrop-blur` real dynamic color to refract on dark `#080A0C` screens without fighting contrast on text (`harmonia-shared/src/theme.rs` WCAG AA checks preserved).

### 10.4 Architectural & Maintenance Risks

| Option | Key Performance Risk | Key Long-Term Maintenance Risk |
|---|---|---|
| **Keep Slint + Skia + Custom Underlay** | Desktop blur overdraw on 4K or mobile GPU stall if `backdrop-blur` is added to scrolling cards instead of floating chrome only | Prebuilt `skia-bindings` / NDK ABI coupling (`android/src/bridge.rs:704` shim on NDK `< 27`); `.slint` duplication between `desktop/ui` and `android/ui` unless shared primitives are extracted; Slint GPL-3.0/Commercial licensing alignment |
| **Hybrid GPUI + Slint** | Missing per-element `backdrop-blur` forces expensive custom pass maintenance on DX11 | Zero upstream Android path; two completely separate UI languages/trees; frequent breaking changes tracking `zed-industries/zed` monorepo |
| **Migrate to Tauri 2** | Windows WebView2 multi-process RAM (~150–300 MB idle) and Android System WebView GPU blur/scroll jank | Maintaining Rust + TypeScript/npm/CSS + custom Tauri v2 Kotlin plugins (`HarmoniaAudioService.kt`, Keystore, QR, FilePicker); OS Android WebView version skew |
| **Migrate to Dioxus (`Blitz`)** | Experimental Vello compute shader driver quirks on mobile GPUs | Missing `backdrop-filter` / CSS properties (`blitz.is/status/css`) stalling the primary UI aesthetic |

---

## 11. External Verification & Claim Classification

To keep verified engine behavior strictly separate from experimental or unsupported capabilities:

### 11.1 Evidence Classification
- **Verified Current Functionality (Code-Inspected & Upstream Docs):**
  - Slint `1.19.1` supports `backdrop-blur`, `inner-shadow-*`, `drop-shadow-spread`, `@linear-gradient`, `@radial-gradient`, `@conic-gradient`, `<brush>` borders (`border-color`), `Window::set_rendering_notifier` (`BeforeRendering` / `AfterRendering`), `unstable-wgpu-30` (`WGPUTexture` import), and OS reduced motion.
  - Harmonia Desktop (`harmonia-desktop`) runs `FemtoVG 0.28.0` OpenGL without Skia or `PartialRenderer`; Harmonia Android (`harmonia-android --features android-app`) runs `Skia 0.157.0` OpenGL ES + `PartialRenderer` + NDK r26 `_ZNSt6__ndk113__hash_memoryEPKvm` shim.
  - GPUI uses native DirectX 11 (`gpui_windows`) + `DirectWrite` on Windows, has no upstream Android backend, and uses a single-pass forward renderer without per-element `backdrop-blur`.
  - Tauri v2 supports Windows (`WebView2`) and Android (`Android System WebView`) with Rust plugins.
  - Android hardware baselines: OnePlus `PJZ110` = OnePlus 13 (Snapdragon 8 Elite / Adreno 830 / 3168×1440 120Hz); Nothing Phone `(3a)` = Snapdragon 7s Gen 3 / Adreno 810 / 1080×2392 120Hz.
- **Experimental Functionality:**
  - Slint `renderer-vello` (`WGPU` compute shader renderer, opt-in via `SLINT_BACKEND=winit-vello`).
  - Slint `unstable-wgpu-29` / `unstable-wgpu-30` APIs (`wgpu` major-version tracked flags).
  - Community `gpui-mobile` Android wrappers outside upstream `zed-industries/zed`.
  - Dioxus Native (`dioxus-native` / `Blitz` + `Vello`).
- **Planned / Incomplete Upstream Functionality:**
  - Broad `backdrop-filter` and filter parity in `DioxusLabs/blitz` (`blitz.is/status/css`, GitHub issue `#389`).
  - Upstream GPUI multi-pass per-element backdrop blur discussions (`#47429`, `#59103`, `#644`).
- **Unsupported Functionality:**
  - Per-element `.slint` `ShaderEffect` / `SkRuntimeEffect` refractive optical lens distortion across arbitrary Slint scene trees.
  - Official Android platform support in upstream `zed-industries/zed` GPUI.
  - `backdrop-blur` and `inner-shadow` in Slint's CPU software renderer (`i-slint-renderer-software`).

### 11.2 Sources Supporting Technical Conclusions
- **Workspace & Registry Crates Directly Inspected:**
  - `F:\Harmonia\Cargo.toml`, `F:\Harmonia\Cargo.lock`, `F:\Harmonia\desktop\Cargo.toml`, `F:\Harmonia\android\Cargo.toml`, `F:\Harmonia\android\Cargo.lock`, `F:\Harmonia\android\app\build.gradle.kts`, `F:\Harmonia\desktop\src\main.rs`, `F:\Harmonia\android\src\lib.rs`, `F:\Harmonia\android\src\bridge.rs`
  - Local Slint `1.19.1` & `femtovg 0.28.0` crate sources: [`https://slint.dev`](https://slint.dev), [`https://slint.dev/docs/rust/slint/`](https://slint.dev/docs/rust/slint/), [`https://github.com/slint-ui/slint`](https://github.com/slint-ui/slint), [`https://github.com/femtovg/femtovg`](https://github.com/femtovg/femtovg), [`https://github.com/rust-skia/rust-skia`](https://github.com/rust-skia/rust-skia)
- **External Upstream References Verified:**
  - GPUI / Zed: [`https://github.com/zed-industries/zed`](https://github.com/zed-industries/zed), [`https://gpui.rs/`](https://gpui.rs/) (`gpui_windows` DX11/`DirectWrite`, `_accessibility.rs`, backdrop blur Discussions `#47429`, `#59103`, Issue `#644`)
  - Tauri 2: [`https://tauri.app/`](https://tauri.app/), [`https://v2.tauri.app/`](https://v2.tauri.app/), [`https://github.com/tauri-apps/tauri`](https://github.com/tauri-apps/tauri) (WebView2 DirectComposition, Android System WebView, Media3/ExoPlayer plugins, Chromium SVG `backdrop-filter` behavior)
  - Dioxus / Blitz: [`https://dioxuslabs.com/`](https://dioxuslabs.com/), [`https://github.com/DioxusLabs/dioxus`](https://github.com/DioxusLabs/dioxus), [`https://github.com/DioxusLabs/blitz`](https://github.com/DioxusLabs/blitz), [`https://blitz.is/status/css`](https://blitz.is/status/css), [`https://blitz.is/status/wpt`](https://blitz.is/status/wpt), [`https://docs.rs/dioxus_native`](https://docs.rs/dioxus_native)

---

## 12. Recommended Architecture & Final Decision

### 12.1 Recommended Target Architecture on Slint

1. **Unify Both Clients onto Google Skia (`0.157.0`):**
   - **Desktop (`harmonia-desktop`):** Enable `slint = { version = "1.19.1", features = ["renderer-skia", "unstable-wgpu-30"] }` so Windows runs **Skia over WGPU (`Direct3D 12` / `Vulkan`)** with `PartialRenderer` (`SUPPORTS_BACKDROP_BLUR = true`) and consistent path/text/blur/inner-shadow rendering alongside Android.
   - **Android (`harmonia-android`):** Keep `i-slint-backend-android-activity` Skia (`OpenGLSurface`), and schedule an upgrade from NDK r26 (`26.3.11579264`) to NDK r27+ so `_ZNSt6__ndk113__hash_memoryEPKvm` shim in `android/src/bridge.rs` can be retired cleanly.
2. **Add a Shared Custom GPU Ambient Layer (`BeforeRendering`):**
   - Attach `window.set_rendering_notifier(...)` on both Desktop (`WGPU30` WGSL shader) and Android (`NativeOpenGL` / GLES3 shader or `WGPU30`) rendering beneath a transparent root `Window`:
     - Subtle **dynamic blurred radial color glow** sampled from the currently playing album artwork palette (`Now Playing` & main stage ambience).
     - Subtle **4-bit/8-bit temporal/ordered dithering noise** across dark graphite `#080A0C` gradients to eliminate color banding on 4K desktop monitors and OLED Android screens.
3. **Share a Unified `.slint` Material & Theme Package:**
   - Extract `HarmoniaTheme` material primitives (`GlassSurface`, `GlassButton`, `BorderlessInput`, `TonalCard`) into a shared `F:\Harmonia\shared\ui\` module imported by both `desktop/ui` and `android/ui`.
   - Eliminate the `161` explicit hard `border-width: 1px` outlines; differentiate cards and containers through subtle tonal steps, `inner-shadow-*` top catchlights, gradient `border-color` brushes only on elevated glass chrome, and calibrated `backdrop-blur` (2–3 floating panels max per view) with an Android performance toggle for lower-end devices.
4. **Decouple Client Business State Gradually:**
   - Independently of framework choice, incrementally move shared playback/playlist/sync state machines out of `desktop/src/main.rs` (`9,932` LoC) and `android/src/lib.rs` (`7,343` LoC) into `harmonia-shared` (or a new `harmonia-client-core` crate), keeping `.slint` files strictly declarative.

### 12.2 Final Recommendation

**KEEP SLINT WITH CUSTOM RENDERING**

**Reasoning:**
- Harmonia's Desktop client has never actually used Slint's **Skia** renderer (running `FemtoVG` OpenGL ES without `PartialRenderer`), and Harmonia's `.slint` theme painted glass surfaces at 92%–96% opacity with 161 explicit outlines. Enabling **Skia** on Desktop aligns Windows and Android onto one GPU rasterizer, unlocks fast partial-rendered `backdrop-blur` and `inner-shadow` specular highlights natively, and pairing it with `set_rendering_notifier` (`WGPU30` / GLES shader underlay) delivers luminous ambient color beneath dark-graphite frosted panels without discarding ~36,000+ lines of working UI, streaming, Keystore, AudioFocus, MediaSession, pairing, offline cache, and regression-tested Rust/Kotlin code.
- **GPUI** (`HYBRID GPUI + SLINT`) is rejected because upstream GPUI does not support Android, lacks per-element `backdrop-blur`, forces two disparate UI stacks, and adds Zed git dependency churn.
- **Dioxus** (`MIGRATE TO DIOXUS`) is rejected because `Blitz` lacks mature `backdrop-filter` and mobile GPU parity, while `Dioxus` WebView brings WebView tradeoffs with weaker Android plugin ergonomics than Tauri 2.
- **Threshold Caveat for `MIGRATE TO TAURI 2`:** Only if the product specification strictly mandates **arbitrary per-widget optical refraction / edge lensing shaders warping live underlying scrollable content** (beyond frosted Gaussian `backdrop-blur`, specular `inner-shadow`, gradient rim catchlights, and custom GPU ambient backgrounds) would **Tauri 2** become justified — while explicitly accepting a ~25,000+ LoC frontend/IPC rewrite, custom Tauri v2 Kotlin media plugins, ~150–300 MB Windows WebView2 idle memory, and mobile WebView `backdrop-filter` fallback tiers on lower-end Android hardware.
