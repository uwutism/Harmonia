# Harmonia — Stage 1: Desktop Skia Renderer & Liquid Glass Proof of Concept Report

**Date:** 2026-12-04  
**Workspace:** `F:\Harmonia`  
**Output Target:** `F:\Harmonia\builded_by_qwen\SkiaPOC\release\harmonia-desktop.exe`  
**Final Verdict:** **SUCCESS**

---

## 1. Executive Summary & Verdict Rationale

Enabling Slint `1.19.1` with `features = ["renderer-skia"]` on Harmonia Desktop delivers true GPU-accelerated `backdrop-blur`, native `inner-shadow-*` catchlights/recessed depth, `@linear-gradient` border catchlights, layered depth, and native `160 Hz` VSync smoothness over Direct3D 12 (`wgpu-30`) on Windows, with **zero functional regressions** across library sync, search, artwork loading, queue operations, shuffle/repeat transitions, or chunked `HTTP 206 Partial Content` streaming.

Visual inspection and side-by-side PNG captures (`Blur: ON` vs `Blur: OFF`) confirm that **all four required blur container topologies**—floating player panel, modal dialog overlay, rounded containers (`clip: false` and `clip: true`), and clipped/nested blur containers—render cleanly on Desktop Skia without broken black boxes or corner halos.

Two operational constraints discovered and verified during the POC are explicitly documented below:
1. **Windows Toolchain Requirement (`x86_64-pc-windows-msvc`):** `skia-bindings v0.157.0` does **not** publish prebuilt `skia-binaries` for `x86_64-pc-windows-gnu` (HTTP `404` on `curl` download), and a full Skia source build on Windows fails without Developer Mode due to symlink extraction (`os error 1314`) and missing `clang`. Compiling with the already-installed `stable-x86_64-pc-windows-msvc` + Visual Studio 2022 BuildTools resolves prebuilt binaries (`10,163,094` bytes) cleanly and links without touching `Cargo.lock` crate versions.
2. **Scoped Animated Blur Cost:** Static views (`refresh_lazy`, idle POC, connected library at rest) consume `0.0%` CPU and `0.0%` GPU. Continuously animating background lighting across 6 stacked blur surfaces at `159 FPS` raises GPU 3D engine utilization to `7.95%` average (and `9.09%` with the translucent modal overlay open). Production themes should keep `backdrop-blur` scoped to floating layers (`GlassPlayer`, modals, context menus, floating strips) and drive background animations intentionally rather than spinning all surfaces permanently.

**Conclusion:** **`SUCCESS`** — Ready to proceed to Desktop Liquid Glass theme/UI migration planning in Stage 2 (adopting MSVC builds on Windows and retaining `SLINT_BACKEND=winit-femtovg` fallback if desired).

---

## 2. Backup Ledger & Modified File Inventory

All pre-edit originals were copied (preserving relative paths from `F:\Harmonia`) into:  
`F:\Harmonia\backuped_01.12\skia_poc_20261204_093000\`  
Checksums recorded in `F:\Harmonia\backuped_01.12\skia_poc_20261204_093000\SHA256_MANIFEST.txt`.

| Relative Path | Change Type | Original SHA-256 | Current SHA-256 | Purpose |
|---|---|---|---|---|
| `desktop\Cargo.toml` | Modified | `3083778B099E0E517733AC99C574F2C8438E57031930F98E4905EA731EBAB2A1` | `BDE253C7072345960FF933AAB808D16883192BED9EA9CF2EF46139401A335F3E` | Enable `slint = { version = "1.19.1", features = ["renderer-skia"] }` |
| `Cargo.lock` | Modified | `83CDF2FBA2F2CBC92B37D06A76CD10033B72188DD47F6260FB1A239C293CE460` | `6451D85FECC4ECB7938DC280773C87B5AD27AF67358200106D472435C3F7DF67` | Activate existing `i-slint-renderer-skia` / `softbuffer/drm` feature edges (zero version bumps; `42` unified diff lines) |
| `desktop\src\main.rs` | Modified | `D6FEACC7211E1919430F9550EF810BC31E62D39A2EC9DD7A2D8C565FB875024E` | `91CC5F82521FDE32094BCE386951A61B14F14D5DF1B3B475812F1B707B042688` | Localization setter for `nav_skia_poc`; isolated launch flags (`--poc`, `--poc-animate`, `--poc-modal`, `--poc-noblur`, `HARMONIA_START_TAB`, `HARMONIA_VERIFY_POC`) |
| `desktop\src\i18n.rs` | Modified | `8D071EB7D1E592BEC4312554E17367180F1D5F2E1604F9BD2203C004B48044CB` | `BAE77F10736DA7B3FE76519577691E627B1688B73E2B9429894F92D6006814B2` | Add bilingual `nav_skia_poc` (`"Тест Liquid Glass"` / `"Liquid Glass POC"`) |
| `desktop\ui\strings.slint` | Modified | `D7E3E6C2E099EA6F081530EDC0203FB89A835A84B7D48083D7778A569F5433D6` | `1EFB0BC8B0837A20A402B861648AC5332E466409297E8783AB8B6D7264D58D92` | Expose `nav_skia_poc` global reactive string |
| `desktop\ui\components\sidebar.slint` | Modified | `CB467FFD02C9029D8503F3CA3BAE6EF8DD34A52819197B0C34BFAF907EED2230` | `E533178F0E9409E8493D1E8605149883F8C4EF53407169CD76210A9732B75B4E` | Add compact `22px` `"POC"` trigger pill inside the brand header (`0px` added vertical height so `1280×720` / `1366×768` sidebars never clip) |
| `desktop\ui\app.slint` | Modified | `E4B5E736022797ED64EAB1C166B1342D9AD19B621D4C26F69646389291EBEED6` | `47FFF2B825A14F1563E14182301D510581B39C6FC4D934DD78D22D279230B4AF` | Mount isolated `SkiaPocView` at `active_tab == 8` with `poc_animate`, `poc_modal_open`, `poc_blur_enabled` |
| `desktop\ui\views\skia_poc_view.slint` | Created (new) | — (new isolated file) | `9CFC6201FCD2F7B0B2F8B16FAB1B4105616B543274551CC0B2AE84F9F2CF1D73` | Isolated Liquid Glass POC stage covering all 10 visual attributes and all 4 container topologies |

**Untouched Scope Verified:**
- Production binaries: `F:\Harmonia\builded_by_qwen\Desktop\harmonia-desktop.exe` (`71,448,916` bytes, `2026-12-02 15:33:47`, SHA-256 `820436150FA6707D96CF5A1726E9C5B00894985ED6ADE9FDFC128B65494225A1`), `builded_by_gem/`, `target-staged/` untouched.
- Production server/data/clients: `server/`, `shared/`, `android/`, `data/harmonia.db`, `music/` untouched; running host processes `harmonia` (`PID 6588`) and `harmonia-desktop` (`PID 6492`) remained running untouched throughout testing.

---

## 3. Cargo, Slint & Toolchain Configuration

### 3.1 `desktop/Cargo.toml` Configuration
```toml
slint = { version = "1.19.1", features = ["renderer-skia"] }
```
- Retains Slint default features (`backend-default` -> `Winit`, `renderer-femtovg`, `renderer-software`, `accessibility`, `system-tray`) alongside `renderer-skia`.
- Does **not** enable experimental `unstable-wgpu-30` APIs.
- Keeps FemtoVG compiled so runtime fallback/A-B switching works immediately via `SLINT_BACKEND=winit-femtovg`.

### 3.2 Windows Toolchain Behavior (`gnu` vs `msvc`)
- Existing `F:\Harmonia\builded_by_qwen\Desktop\harmonia-desktop.exe` targets `x86_64-pc-windows-gnu` (PE strings contain `libgcc_s` and `api-ms-win-crt*`, `VCRUNTIME140` absent).
- When running `cargo check -p harmonia-desktop` under the machine's default `stable-x86_64-pc-windows-gnu`:
  - `skia-bindings v0.157.0` requested:
    `https://github.com/rust-skia/skia-binaries/releases/download/0.157.0/skia-binaries-30669978c3f39a73e8a7-x86_64-pc-windows-gnu-d3d-ganesh-gl-jpegd-jpege-pdf.tar.gz` -> **`curl: (22)` HTTP `404`**.
  - Falling back to source build panicked unpack with `os error 1314` (`Клиент не обладает требуемыми правами`) symlinking `bazel/external/fontations/Cargo.toml`, with no `clang.exe` on `PATH`.
- Switching build invocation to the already-installed **`stable-x86_64-pc-windows-msvc`** (`rustc 1.100.0 (0ef1bc386 2026-11-09)`) + **Visual Studio 2022 BuildTools** (`VC\Tools\MSVC\14.44.35207`):
  - Prebuilt archive `skia-binaries-30669978c3f39a73e8a7-x86_64-pc-windows-msvc-d3d-ganesh-gl-jpegd-jpege-pdf.tar.gz` (`10,163,094` bytes) downloaded (`HTTP 200`) and linked cleanly into `F:\Harmonia\builded_by_qwen\SkiaPOC\release\harmonia-desktop.exe` (`51,661,312` bytes, SHA-256 `4578D38C9DE009D1A0B66991FEACA06D5D01985E7D3D4E1D7229FE65C5A0E4EC`).

---

## 4. Runtime Renderer & GPU API Verification

Target workstation hardware & display verified on host:
- **OS:** Windows 11 Pro
- **CPU:** AMD Ryzen 5 7500F (`12` logical processors)
- **RAM:** 32 GB
- **GPU:** AMD Radeon RX 9070 (16 GB VRAM, driver `32.0.32029.2010`)
- **Display:** `3840×2160` @ `160 Hz`

Runtime backend confirmation across both binaries (`SLINT_DEBUG_PERFORMANCE=refresh_lazy,console`, PE binary strings, and `Get-Process` loaded modules):

| Verification Vector | Baseline (`builded_by_qwen\Desktop\harmonia-desktop.exe`) | Skia POC (`SkiaPOC\release\harmonia-desktop.exe`) |
|---|---|---|
| **Slint Runtime Banner** | `Slint: Build config: release; Backend: FemtoVG renderer with OpenGL backend` | `Slint: Build config: release; Backend: Skia renderer (skia backend wgpu; surface: 32 bpp)` |
| **Crate Feature Resolution (`i-slint-renderer-skia 1.19.1`)** | — | `wgpu-30` compiled with Windows default `dx12` backend (`WGPUSurface`); `skia-safe` compiled with `d3d` + `gl`; **no `unstable-wgpu-30`** |
| **Executable PE String Markers** | `opengl32.dll`, `libgcc_s` | `d3d12.dll`, `dxgi.dll`, `opengl32.dll`, `VCRUNTIME140.dll` |
| **Live Loaded Graphics DLLs** | `D3D10Warp.dll`, `d3d11.dll`, `dxgi.dll`, `opengl32.dll` | `D3D10Warp.dll`, `D3D12Core.dll`, `D3DCOMPILER_47.dll`, `D3DSCache.dll`, `d3d11.dll`, `d3d12.dll`, `dxgi.dll`, `opengl32.dll` |
| **Runtime Fallback Check (`SLINT_BACKEND=winit-femtovg`)** | Always FemtoVG OpenGL | Switches cleanly to `Slint: Build config: release; Backend: FemtoVG renderer with OpenGL backend` without rebuilding |

Presence of `D3D12Core.dll`, `d3d12.dll`, `D3DSCache.dll`, `dxgi.dll`, and `skia backend wgpu` confirms **Direct3D 12 (`wgpu::Backend::Dx12` + Skia Ganesh D3D context)** is active at runtime on Windows.

---

## 5. Liquid Glass POC Design & Container Verification

**Isolated Route:** `desktop/ui/views/skia_poc_view.slint` (`active_tab == 8`, toggled via compact `"POC"` pill in `GlassSidebar` header or `--poc` / `HARMONIA_START_TAB=8`). Existing production screens (`Home`, `Search`, `Albums`, `Artists`, `Tracks`, `Playlists`, `Devices`, `Settings`) were left structurally and visually untouched.

### 5.1 Design Capabilities Demonstrated
- **Semi-transparent dark graphite surfaces:** Balanced `#0D121899`, Ultra Clear `#0D121866`, Deep Smoked `#0A0E13C8`, Floating Player `#0B10169C`, Modal `#0E141CAC` (zero green anywhere; Soft Blue `#78BFE8` / `#9AD5F5` / `#B9E5FA` accent only).
- **Real `backdrop-blur`:** Interactive `Blur: ON/OFF` toggle (`16px`, `22px`, `24px`, `32px`), validated directly by PNG A/B comparison (`skia_poc_01_stage_1366x768.png` vs `skia_poc_03_noblur_1366x768.png`), clearly blurring high-contrast titles (`MASTER 24/96`, `WARM ANALOG`, `STUDIO MIX 03`, Row 3 album tiles) underneath glass layers.
- **Inner shadows & catchlights:** `inner-shadow-offset-y: 1px–1.5px`, `inner-shadow-blur: 6px–16px`, `inner-shadow-color: #FFFFFF22–#FFFFFF80` supported natively by Skia (`skia_renderer`), plus `@linear-gradient` directional specular borders and angled glass sheen layers.
- **Layered depth & shadows:** Multi-layer `drop-shadow-blur: 14px–36px`, soft scrims (`#05070A72`), animated radial background orbs (`@radial-gradient` drifting via `sin`/`cos` of `animation-tick()`), smooth `150ms–160ms` hover/active transitions, and crisp `#F2F5F8` / `#B0BAC5` typography.

### 5.2 Explicit Four-Container Blur Topology Audit

| Container Case | Configuration Tested | Observed Visual Result (from PNG Captures) |
|---|---|---|
| **A. Floating Player Panel** | `border-radius: 20px`, `background: #0B10169C`, `backdrop-blur: 22px`, `drop-shadow-blur: 28px`, `inner-shadow-blur: 14px`, floating directly above Row 3 colorful album mosaic tiles | **Works cleanly.** Vivid orange/cobalt/rose tile gradients and `"Nocturne Glass Study"` / `"Amber Horizon Session"` titles beneath dissolve into smooth frosted refraction while `#F2F5F8` controls remain razor-sharp. |
| **B. Modal / Dialog Overlay** | Centered dialog (`border-radius: 22px`, `background: #0E141CAC`, `backdrop-blur: 26px`, `drop-shadow-blur: 36px`, `inner-shadow-blur: 16px`) over `#05070A72` scrim atop blurred Case C/D cards | **Works cleanly.** Modal frosts both underlying translucent cards (`Case C1/C2`, `Case D1/D2`) and background chroma beneath with crisp `22px` rounded corner clipping and no edge bleed. |
| **C. Rounded Containers (`C1` vs `C2`)** | Side-by-side `border-radius: 24px`, `backdrop-blur: 22px`: **`C1`** unclipped (`clip: false`) with `drop-shadow`; **`C2`** with **`clip: true`** + angled sheen child | **Both work cleanly.** Neither leaks rectangular corner blur artifacts outside the `24px` curve; `C2` clips the angled glass sheen and blurred backdrop strictly along the rounded perimeter. |
| **D. Clipped & Nested Containers (`D1` & `D2`)** | **`D1`:** Child `backdrop-blur: 22px` (`14px` radius) inside `clip: true` multi-stop gradient parent (`18px` radius). **`D2`:** Nested blur (`16.5px` radius `12px`) inside outer `backdrop-blur: 22px` (`16px` radius) | **Both work cleanly.** In `D1`, child blur frosts the parent gradient inside `clip: true` without black boxes. In `D2`, Slint's `SaveLayerFlags::INIT_WITH_PREVIOUS` allows the inner glass pill to sample and re-blur the already-blurred outer surface cleanly. |

---

## 6. Performance Benchmarks: FemtoVG (Release) vs Skia POC (Release)

All measurements ran on the same host (`12` logical CPUs, RX 9070, `3840×2160 @ 160 Hz`) against an isolated loopback mock catalog (`25` artists, `50` 256×256 PNG albums, `699` tracks, `1` playlist, `2` devices, `4s` 44.1kHz stereo WAV) with isolated `%TMP%`/`%TEMP%`, `HARMONIA_PREFS_PATH`, and `HARMONIA_NO_KEYRING=1`.

### 6.1 Core Comparison Table (Identical Workloads)

| Metric | FemtoVG Baseline (`Desktop\harmonia-desktop.exe`) | Skia POC (`SkiaPOC\release\harmonia-desktop.exe`) | Notes / Delta |
|---|---|---|---|
| **Binary Size** | `71,448,916` bytes (`68.14 MiB`) | `51,661,312` bytes (`49.27 MiB`) | **`-27.7%` (`-18.87 MiB`)** (includes MSVC CRT vs GNU MinGW static runtime differences) |
| **Cold Startup (window visible)** | `276.4 ms`, `273.9 ms`, `273.4 ms` (mean **`274.5 ms`**) | Run 0: **`747.2 ms`** (`981.2 ms` on prior cold shader init)<br>Warm shader cache runs: `299.7 ms`, `296.1 ms` | First launch compiles/warms D3D12 shader cache (`D3DSCache.dll`); warm startups sit within `~23 ms` (`+8%`) of FemtoVG |
| **Idle RAM (disconnected, settled)** | Working Set: **`141.6 MiB`** (peak `147.5 MiB`)<br>Private: **`314.5 MiB`** | Working Set: **`132.9 MiB`** (peak `132.9 MiB`)<br>Private: **`250.2 MiB`** | **`-8.7 MiB` WS**, **`-64.3 MiB` Private** |
| **Idle CPU (`refresh_lazy`)** | `0.0%` system (`0.0%` 1-core) | `0.0%` system (`0.0%` 1-core) | Equal (`0%`) at rest |
| **Idle GPU (`refresh_lazy`)** | `0.0%` avg / `0.0%` max | `0.0%` avg / `0.0%` max | Equal (`0%`) at rest |
| **Full-Speed Idle FPS** | `33, 31, 30, 31, 31` (**`~31.2 FPS`**) | `139, 160, 161, 159, 160` (**`~155.8 FPS`, `160 Hz` VSync**) | **`~5.0×` higher throughput** (unlocks 160 Hz headroom) |
| **Library-Loaded RAM (50 alb / 699 trk + scroll)** | Working Set: **`196.9 MiB`** (peak `198.1 MiB`)<br>Private: **`357.2 MiB`** | Working Set: **`188.2 MiB`** (peak `190.0 MiB`)<br>Private: **`299.3 MiB`** | **`-8.7 MiB` WS**, **`-57.9 MiB` Private** |
| **Full-Speed Library Scroll/Hover FPS** | `31–32 FPS` (`[31,31,32,31,31,32,32,32,31,32,31]`) | `103–161 FPS` (`[103,159,160,160,149,147,149,149,148,159,161]`) | **`~4.8×` faster frame pacing** under synthetic mouse/wheel activity |
| **Library Full-Speed GPU / CPU** | GPU: **`0.77%` avg / `0.95%` max**<br>CPU: `~0.0%` sampled (`GetProcessTimes` low delta) | GPU: **`4.24%` avg / `4.46%` max**<br>CPU: `3.68%` total (`44.2%` of 1 core) | Higher per-second work reflects **`5×` more frames/sec** (`~150 FPS` vs `31.5 FPS`) under `refresh_full_speed` |
| **Open Dialog + Multi-View Script (`--verify-screenshots --auto-connect`, 17 PNGs)** | Elapsed `14.42s`, exit `0`<br>FPS: `27–32`<br>Peak WS: **`320.4 MiB`** / Peak Priv: `863.9 MiB`<br>GPU: `0.67%` avg / `0.93%` max | Elapsed `13.82s`, exit `0`<br>FPS: `50–160`<br>Peak WS: **`379.3 MiB`** / Peak Priv: `1007.7 MiB`<br>GPU: `25.93%` avg / `60.62%` max | Note: `refresh_full_speed` + 17 WGPU texture `take_snapshot()` readbacks explain peak GPU/Private burst vs FemtoVG's `~29 FPS` |

### 6.2 Liquid Glass POC Specific Workloads (`active_tab == 8`, Skia Release)

| Scenario | Refresh Mode | FPS Observed | Working Set / Private | CPU (System / 1-Core) | GPU 3D Utilization (avg / max) |
|---|---|---|---|---|---|
| **POC Static (`--poc`)** | `refresh_lazy` | `27` init -> **`0` steady** | `138.7 MiB` / `251.9 MiB` | `0.0%` / `0.0%` | **`0.0%` / `0.0%`** |
| **POC Animated Lighting (`--poc --poc-animate`)** (6 blur panels) | `refresh_lazy` | `108` -> **`157–160 FPS`** | `140.1 MiB` / `256.4 MiB` | `2.91%` / `34.9%` | **`7.95%` / `8.01%`** |
| **POC Animated + Open Modal (`--poc --poc-animate --poc-modal`)** | `refresh_lazy` | `110` -> **`158–160 FPS`** | `139.9 MiB` / `254.1 MiB` | `3.20%` / `38.4%` | **`9.09%` / `9.11%`** |
| **POC Connected Static (`refresh_full_speed`)** | `refresh_full_speed` | `83` -> **`156–160 FPS`** | `201.3 MiB` / `304.4 MiB` | `3.77%` / `45.3%` | **`8.06%` / `8.11%`** |

*(Note: during non-lazy `refresh_full_speed` + animated modal on the first intermediate build before final layout tightening, `poc_animate_modal_fullspeed` similarly measured `158–160 FPS` at `9.43%` GPU; all final-binary metrics above were re-measured after the final build.)*

---

## 7. Observed Limitations, Artifacts & Architecture Caveats

1. **First-Launch Shader Compilation Jitter:** Initial D3D12 shader/pipeline warm-up pushed the very first cold launch window appearance to `747.2 ms` (`981.2 ms` on an empty cache), dropping to `296–299 ms` on subsequent launches (`D3DSCache.dll`).
2. **Slint `cache-rendering-hint` Incompatibility With `backdrop-blur`:** Verified in `i-slint-renderer-skia-1.19.1/itemrenderer.rs:1136-1142` (`// A cached layer would hide the backdrop from the blur`), any item setting `cache-rendering-hint: true` while wrapping `backdrop-blur` falls back to uncached child traversal; conversely, blurring *on top of* unrelated cached layers requires careful tree ordering.
3. **Animation Power Envelope:** Because every active animated blur pass executes `SaveLayer` + Gaussian filtering across underlying surfaces per VSync, an idle-time-continuous ambient animation at `160 Hz` uses `~8–9%` RX 9070 GPU continuously (`~0.0%` when animations pause or `animate-light == false`). Production UIs should animate only on hover/focus transitions, active scrim reveals, or toggleable visual modes.
4. **High-Sigma Edge Attenuation:** Near container edges (`24px–32px` blur), Skia's clipped Gaussian filter produces a very gentle edge darkening/vignette (`visible along the left/bottom borders of Case A and Case C1`). This is aesthetically natural rather than an artifact, though designers should account for `1px` bright specular borders (`#FFFFFF34`) to keep boundaries crisp.
5. **Layout Sizing Note (Slint `HorizontalLayout`, non-Skia):** In `skia_poc_view.slint`, `Case C1` rendered narrower (`~28%`) than `Case C2` (`~72%`) inside an equal `horizontal-stretch: 1` row because unwrapped `Text.preferred-width` dominates Slint flex distribution unless explicit fractional widths or explicit `max-width` constraints are applied.
6. **Build Toolchain Alignment:** Shipping Skia on Windows requires switching CI/release build scripts from `x86_64-pc-windows-gnu` to `x86_64-pc-windows-msvc` (no changes to Linux/Android required; Android already uses Skia).
7. **Pre-Existing Repo Formatting Note:** `cargo +stable-x86_64-pc-windows-msvc fmt --check` shows pre-existing unformatted lines across untouched Rust files (`folder_picker.rs`, `shared/theme.rs`, etc.), unrelated to this POC.

---

## 8. Regression & Functional Test Verification

Every check below ran **after** the final edit and Release build (`2026-12-04 09:43:49`):

1. **Unit & Integration Test Suite (`cargo +stable-x86_64-pc-windows-msvc test --locked -p harmonia-desktop`):**
   - Result: **`54 passed; 0 failed; 1 ignored`** (`0.25s`, zero filtered/relaxed assertions; the single ignored test is the pre-existing manual hardware benchmark `player_and_library_tests::benchmark_desktop_play_subsystems`).
   - Verified subsystems include: `HttpRangeSource` chunked `206` reads/seeks/cancellation/LRU eviction, real WAV/MP3 seeking while playing and paused, bounded audio/artwork cache eviction, queue + shuffle + repeat modes (`off`/`track`/`album`), catalog metadata editing, folder validation/persistence, offline Cyrillic search, album sorting, pairing v3 + keyring isolation, QR scaling across DPIs, and WebSocket revision sync.
2. **Automated Multi-Viewport Visual Verification (`--verify-screenshots --auto-connect`):**
   - Production suite (`17` PNGs across `1280×720`, `1366×768`, `1600×900`): **`exit 0`** (`13.82s`). Visually inspected `skia_02_albums_grid_1366x768.png`, `skia_07_context_menu_1366x768.png`, `skia_15_home_compact_1280x720.png`, `skia_17_connect_dialog_1366x768.png`: zero clipped sidebar footers after moving the POC badge into the brand header, clean album/track lists, clean context menu, and clean modal dialogs.
   - POC visual capture (`HARMONIA_VERIFY_POC=1`): **`exit 0`**, captured and inspected `skia_poc_01_stage_1366x768.png` (Blur ON), `skia_poc_02_modal_1366x768.png` (Modal overlay), and `skia_poc_03_noblur_1366x768.png` (Blur OFF control).
3. **Live Release GUI Streaming & Playback Smoke Check (`HARMONIA_VERIFY_SHUFFLE_REPEAT=1` + Sparse `140 MiB` Virtual WAV):**
   - Served track 0 above `MAX_AUDIO_CACHE_BYTES` (`128 MiB`) to force live GUI `HttpRangeSource` playback inside `SkiaPOC\release\harmonia-desktop.exe`.
   - Observed stdout:  
     `VERIFY_SHUFFLE_REPEAT_DONE playing=true queue_len=2 shuffle=true repeat=album queue_index=Some(1)`
   - Observed server log: **`11` HTTP `Range` requests (`HTTP 206 Partial Content`)**: `bytes=0-262143`, `bytes=262144-524287`, `bytes=524288-786431`, ..., confirming chunked HTTP Range streaming, play/next, shuffle, repeat transitions, and queue state work end-to-end under the Skia Release binary.

---

## 9. Rollback Instructions

### Option A — Instant Runtime Rollback (No Rebuild)
Launch the Desktop executable with Slint's built-in selector override:
```powershell
$env:SLINT_BACKEND = "winit-femtovg"
F:\Harmonia\builded_by_qwen\SkiaPOC\release\harmonia-desktop.exe
```
*(Verified live: prints `Slint: Build config: release; Backend: FemtoVG renderer with OpenGL backend`.)*

### Option B — Full Source & Lockfile Rollback
Restore exact byte-identical pre-POC originals from `F:\Harmonia\backuped_01.12\skia_poc_20261204_093000\` and remove the isolated view & build folder:
```powershell
$bk = "F:\Harmonia\backuped_01.12\skia_poc_20261204_093000"
foreach ($rel in @("desktop\Cargo.toml", "Cargo.lock", "desktop\src\main.rs", "desktop\src\i18n.rs", "desktop\ui\app.slint", "desktop\ui\components\sidebar.slint", "desktop\ui\strings.slint")) {
    Copy-Item -Path (Join-Path $bk $rel) -Destination (Join-Path "F:\Harmonia" $rel) -Force
}
Remove-Item -Path "F:\Harmonia\desktop\ui\views\skia_poc_view.slint" -Force
Remove-Item -Path "F:\Harmonia\builded_by_qwen\SkiaPOC" -Recurse -Force
```

---

## 10. Final Stage 2 Recommendation

**Verdict: `SUCCESS`**

1. **Adopt `renderer-skia` on Harmonia Desktop** for Stage 2 Liquid Glass redesign using `slint = { version = "1.19.1", features = ["renderer-skia"] }` (retaining `Winit`, keeping `winit-femtovg` available for runtime fallback, and **avoiding** `unstable-wgpu-30`).
2. **Switch Desktop Windows build pipelines cleanly to `x86_64-pc-windows-msvc`** (`stable-x86_64-pc-windows-msvc` + VS BuildTools) so prebuilt `skia-bindings` archives resolve rapidly without MinGW 404 failures or symlink source builds.
3. **Enforce disciplined glass usage in Stage 2 themes:**
   - Replace opaque floating chrome (`#11171CEE` / `#151B22FA`) with translucent graphite fills (`#0D121899`–`#0E141CAC`) paired with real `backdrop-blur` (`18px–26px`), `inner-shadow-*` catchlights, and `@linear-gradient` edge highlights.
   - Keep `cache-rendering-hint` disabled on elements containing `backdrop-blur`, keep continuous idle animations paused when quiescent (`0%` idle GPU), and preserve the existing `#080A0C` / `#78BFE8` Soft Blue contrast hierarchy.
