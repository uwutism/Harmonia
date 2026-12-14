# Active Pairing QR Recognition Fix Report

**Status:** Desktop and Android code fixes implemented and locally built/verified (`D:\harmonia`). Real-device camera scanning against a live desktop display has **not** been tested yet (no APK installed on a phone; production server `harmonia.exe` PID `32060` left running untouched).

---

## 1. Root Cause Addressed

Per [ACTIVE_QR_RECOGNITION_DIAGNOSTIC_REPORT.md](file:///D:/harmonia/docs/ACTIVE_QR_RECOGNITION_DIAGNOSTIC_REPORT.md), active pairing recognition failed inside ZXing (`DecoderThread.decode`) before any app URI handling due to two compounding issues:

1. **Desktop QR Density + Fractional Scaling + Bilinear Smoothing:**
   - Active `harmonia://pair?payload=<base64url>` URIs (~330–342 bytes) produce **QR Version 13–14** (`69×69` to `73×73` modules; `77×77` to `81×81` grid units with the 4-module quiet zone).
   - Previously, Harmonia Desktop rendered a `648 × 648` SVG into `224 × 224` logical pixels (`2.765 px/mod`) using Slint's default smooth texture filtering (`ImageRendering::Smooth`). Fractional scaling caused `2 px`/`3 px` module-width distortion, `0.5 px` centering/subpixel shifts thinned dark 1-module bars to `1–2 px`, and `150%` DPI (`336×336`) caused direct ZXing `FormatException` / `NotFoundException` on V13/V14 grids.
2. **Android ZXing Acquisition & Framing Defaults:**
   - `QrScannerActivity` and `PortraitCaptureActivity` left ZXing Embedded `4.3.0` on `FocusMode.AUTO` (single-shot `"auto"` AF polled every `2000 ms` rather than continuous autofocus), did not pass `DecodeHintType.TRY_HARDER`, used `CenterCropStrategy` (cropping 20–40% of horizontal sensor pixels in portrait orientation), and inset `marginFraction = 0.1` (`80%` square crop).

---

## 2. Exact Files Modified

| Side | File | Purpose |
|---|---|---|
| Desktop (Rust) | `D:\harmonia\desktop\src\main.rs` | Replace fractional SVG rasterization with DPI-aware integer-aligned `SharedPixelBuffer<Rgb8Pixel>` QR generation, dynamic `scale_factor` tracking, and DPI/payload/quiet-zone unit tests. |
| Desktop (Slint) | `D:\harmonia\desktop\ui\app.slint` | Add `in-out property <length> qr_size: 324px` and pass `qr-size` into `DevicesView`. |
| Desktop (Slint) | `D:\harmonia\desktop\ui\views\devices_view.slint` | Enlarge displayed QR image area to `max(324px, root.qr-size)` (inside `356px+` quiet frame), apply `image-rendering: pixelated`, and use `HarmoniaTheme.space-lg` padding. |
| Android (Kotlin) | `D:\harmonia\android\app\src\main\java\dev\harmonia\android\QrScannerActivity.kt` | Enable ZXing `DecodeHintType.TRY_HARDER` via `ScanOptions` while keeping `ScanOptions.QR_CODE`-only scanning and existing result dispatch untouched. |
| Android (Kotlin) | `D:\harmonia\android\app\src\main\java\dev\harmonia\android\PortraitCaptureActivity.kt` | Configure `CameraSettings.FocusMode.CONTINUOUS` with `auto` fallback (`isAutoFocusEnabled = true`), switch preview scaling to `FitCenterStrategy`, and widen framing crop (`marginFraction = 0.05`). |

No other source, manifest, Gradle, database, or server files were modified.

---

## 3. Desktop Rendering Changes and DPI Behavior

- **Direct Binary Integer-Aligned Pixel Generation (`desktop/src/main.rs`):**
  - Replaced SVG rasterization in `render_qr_image_for_scale(uri, scale_factor)` with `render_qr_pixel_buffer(uri, scale_factor)` using `qrcode::QrCode::new(uri.as_bytes())` (preserving the full untouched `harmonia://pair?payload=<base64url>` payload, Byte encoding, and `EcLevel::M`) and writing directly into `slint::SharedPixelBuffer::<slint::Rgb8Pixel>`.
  - Layout calculation (`compute_qr_layout`):
    - Enforces `QR_QUIET_ZONE_MODULES = 4` (`grid_modules = qr_modules + 8`, i.e., `81` for Version 14).
    - Minimum logical canvas: `QR_MIN_LOGICAL_SIZE = 324.0` logical pixels (`min_phys_canvas = (324.0 * scale).round()`).
    - Minimum physical module pitch: `min_module_px = (4.0 * scale).round().max(4.0)` (`4..8` px/module).
    - `px_per_module = (min_phys_canvas / grid_modules).max(min_module_px)` guarantees an **integer number of physical pixels per QR module**.
    - Pure binary contrast: `#000000` dark modules (`Rgb8Pixel { r: 0, g: 0, b: 0 }`) centered on `#FFFFFF` light/quiet-zone background (`Rgb8Pixel { r: 255, g: 255, b: 255 }`), with zero gray anti-aliased boundary pixels.
  - Added DPI change resync inside `approval_timer` (`1s` UI tick) so if a user drags Harmonia Desktop onto a different-DPI monitor while `show_qr` is active, `render_qr_image_for_scale` re-renders at the new `app.window().scale_factor()`.
  - Cleared cached `active_qr_uri` cleanly whenever QR display hides (`show_qr = false`); no payloads or secrets are logged.

- **Verified Windows DPI Mapping for Active 81-Module (Version 14) QR:**

| Windows DPI | `scale_factor` | `px_per_module` | Physical Image Buffer | Logical Slint Size (`qr-size`) | Outer Quiet Container (`+ 32 lp`) | Physical Scaling Ratio |
|---|---|---|---|---|---|---|
| **100%** | `1.00` | **4 px** | `324 × 324 px` | `324 × 324 lp` | `356 × 356 lp` | `1:1` exact |
| **125%** | `1.25` | **5 px** | `405 × 405 px` | `324 × 324 lp` | `356 × 356 lp` | `1:1` exact |
| **150%** | `1.50` | **6 px** | `486 × 486 px` | `324 × 324 lp` | `356 × 356 lp` | `1:1` exact |
| **175%** | `1.75` | **7 px** | `567 × 567 px` | `324 × 324 lp` | `356 × 356 lp` | `1:1` exact |
| **200%** | `2.00` | **8 px** | `648 × 648 px` | `324 × 324 lp` | `356 × 356 lp` | `1:1` exact |

- **Behavior for V13 (`77×77`) and V15 (`85×85`):**
  - V13 (`77` grid units) renders centered inside `324/405/486/567/648 px` (`4/5/6/7/8` exact integer `px/module`) with extra symmetric white quiet margin (`>= 4` modules on every side).
  - V15 (`85` grid units, e.g., unusually long hostnames) keeps `4/5/6/7/8 px/module` cleanly (`340/425/510/595/680 px`, `340 × 340 lp`, container `372 × 372 lp`, fitting within `DevicesView`'s `376 lp` minimum two-column card width at `880 lp`).

- **Slint UI & Quality Gate Compliance (`desktop/ui/app.slint`, `desktop/ui/views/devices_view.slint`):**
  - Verified against Slint `1.19.1` (`i-slint-compiler-1.19.1\builtin_elements.rs:896`, `i-slint-renderer-femtovg-1.19.1\images.rs:367`): `image-rendering: pixelated` is a supported built-in Slint `<ImageRendering>` property that binds `femtovg::ImageFlags::NEAREST` (`GL_NEAREST`) to disable bilinear filtering.
  - Checked against `anti-slop-audit` items 1–11 and `HARMONIA_DESIGN_SYSTEM.md`: uses existing `HarmoniaTheme` tokens (`qr-quiet-bg`, `radius-input`, `accent-border`, `space-lg`), introduces zero green or off-scale values, preserves dark `#000000` modules on `#FFFFFF` quiet surface, and keeps responsive fit across `1024px+` / `1280×720` / `1366×768` (`356px <= 376px` at two-column breakpoint `880px` and `<= 718px` single-column).

---

## 4. Android Autofocus and ZXing Changes

- **`QrScannerActivity.kt`:**
  - Keeps QR-only scanning (`ScanOptions.QR_CODE`), portrait lock (`setOrientationLocked(true)`), `setBeepEnabled(false)`, and unchanged `ScanContract` -> `HarmoniaBridge.nativeOnQrScanned` handling.
  - Enables `DecodeHintType.TRY_HARDER` via `addExtra(DecodeHintType.TRY_HARDER.name, true)` (verified in `DecodeHintManager.parseDecodeHints(Intent)` bytecode: maps `"TRY_HARDER"` key presence to `(DecodeHintType.TRY_HARDER, Boolean.TRUE)`, lowering `FinderPatternFinder` row-skip stride to `3 px` on the background `DecoderThread` with no UI-thread impact and no multi-format overhead).
- **`PortraitCaptureActivity.kt`:**
  - Overrides `onCreate(savedInstanceState)` and configures `DecoratedBarcodeView` **after** `super.onCreate(savedInstanceState)` (so `CaptureManager.initializeFromIntent` does not reset `CameraSettings`).
  - Sets `CameraSettings.FocusMode.CONTINUOUS` with `isContinuousFocusEnabled = true` and `isAutoFocusEnabled = true` (verified in ZXing `4.3.0` `CameraConfigurationUtils.setFocus` bytecode: selects `"continuous-picture"` where supported and safely falls back to `"continuous-video"`, `"auto"` with `AutoFocusManager` periodic AF, `"macro"`, or `"edof"` on devices without continuous focus).
  - Sets `barcodeView.previewScalingStrategy = FitCenterStrategy()` and `barcodeView.marginFraction = 0.05` (prevents `CenterCropStrategy` from cropping 20–40% of horizontal sensor resolution on tall portrait screens while widening the capture crop square from 80% to 90%).

---

## 5. Build and Test Results

| Check / Build | Command | Outcome | Notes |
|---|---|---|---|
| Workspace formatting | `cargo fmt --all -- --check` (after `cargo fmt --all`) | **Passed** (`exit 0`) | Verified clean after final formatting. |
| Shared unit tests | `cargo test -p harmonia-shared --offline --locked` | **Passed** (`8 passed, 0 failed`) | Covers QR Base64URL/deep-link round-trip and pairing models. |
| Desktop checks | `cargo check -p harmonia-desktop --offline --locked` | **Passed** (`exit 0`) | Clean check on `harmonia-desktop` + updated `.slint` files. |
| Desktop unit tests | `cargo test -p harmonia-desktop --offline --locked` | **Passed** (`17 passed, 0 failed`) | Includes `qr_tests::active_qr_pixel_alignment_across_windows_dpis` (all 5 DPIs `100%..200%`, binary pixel check, 4-module quiet zone, bit-for-bit matrix verification) and `qr_tests::qr_layout_preserves_min_size_and_integer_modules_for_v13_and_v15`. |
| Desktop build | `cargo build -p harmonia-desktop --offline --locked` | **Passed** (`exit 0`, `24.50s`) | Rebuilt `D:\harmonia\target\debug\harmonia-desktop.exe` (`603,723,283` B, `2026-11-26 17:32:48`, SHA-256 `86644E5BB7578D2D79BA619DF532DB196CCE1AEF1B50D96E8FB5D37B0E6C3141`) after user-approved graceful stop of stale Desktop `PID 360`. |
| Scratch DPI / ZXing `3.4.1` decode verification | `QrDecodeProbe` against rendered `100%/125%/150%/175%/200%` V14 PGMs (`324..648` px) | **Passed** (`5/5` normal & `TRY_HARDER`) | All 5 DPI rasters decoded full `342 B` `EC=M` payload cleanly. |
| Android Rust fmt & tests | `.\scripts\android-env.ps1 cargo fmt --check` & `cargo test --tests --offline --locked` | **Passed** (`exit 0`; `7` lib unit + `12` `android_core_tests`) | All QR event, deep-link, crypto v2, vault, and playback tests pass. |
| Android ARM64 native lib | `.\scripts\android-env.ps1 -- cargo ndk -t arm64-v8a -o app/src/main/jniLibs build --lib --features android-app --offline --locked` | **Passed** (`exit 0`) | `arm64-v8a` `libharmonia_android.so` built cleanly (`376,078,760` B unstripped in `jniLibs`; `50,975,880` B packaged in APK `lib/arm64-v8a/libharmonia_android.so`). |
| Android Debug APK build | `.\scripts\android-env.ps1 -- C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat --offline :app:assembleDebug` | **Passed** (`BUILD SUCCESSFUL in 29s`) | Executed `compileDebugKotlin`, `dexBuilderDebug`, `mergeProjectDexDebug`, `packageDebug`. |
| APK signature & dex/metadata check | `apksigner.bat verify`, `aapt2.exe dump badging`, `dexdump.exe` | **Passed** | V2 signature verified (`CN=Android Debug`); `package='dev.harmonia.android' versionCode='1' versionName='0.1.0' sdkVersion='26' targetSdkVersion='34' native-code='arm64-v8a' 'x86_64'`; verified compiled `PortraitCaptureActivity.onCreate` (`CONTINUOUS`, `FitCenterStrategy`, `setMarginFraction`) and `QrScannerActivity` (`TRY_HARDER`) in `classes3.dex`. |

---

## 6. Android Debug APK Artifact

- **Path:** `D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk`
- **Size:** `137,760,199` bytes
- **Modification Timestamp:** `2026-11-26 17:27:22`
- **SHA-256:** `1CF06BFF651E9AA095671C95718605D4758AABD0896B442A2AFFF1147B662240`

---

## 7. Pairing Protocol & Server Preservation Confirmation

- **Untouched components verified:** `harmonia://pair?payload=...` deep-link scheme, unpadded Base64URL payload encoding, Pairing v2.1 flow, X25519 / HKDF-SHA256 / XChaCha20-Poly1305, session expiry rules, `shared/`, `server/`, `android/src/` (`KeystoreSecureStorage` JNI ClassLoader fix in `bridge.rs`), tokens/credentials, and database schema were **not** modified.
- Production server process `PID 32060` (`D:\harmonia\target\debug\harmonia.exe`) remained running untouched (`SERVER_RUNNING=True`), and no pairing sessions or pairing requests were created.

---

## 8. Remaining Real-Device Verification Steps

Offline unit tests and desktop/ZXing simulations confirm module geometry and decoder settings, but **physical camera recognition cannot be declared fixed until verified on real hardware**:

1. Launch the rebuilt Harmonia Desktop binary (`D:\harmonia\target\debug\harmonia-desktop.exe`), connect with existing settings, and open **Devices -> Start Pairing** to display an active pairing QR.
2. Manually install `D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk` onto the OnePlus test device (`adb install -r ...`).
3. Open **Pair Device -> Scan QR** and point the camera at the Desktop pairing QR across normal handheld distance (`~15–30 cm`) at your active Windows DPI (`100%`–`200%`), confirming:
   - Continuous autofocus locks sharply without 2-second stalls,
   - ZXing decodes the `harmonia://pair?payload=...` QR and transitions directly into pending approval without errors,
   - End-to-end Pairing v2.1 approval + `KeystoreSecureStorage` credential save completes cleanly.
4. *(Optional diagnostics if needed)* Capture `adb logcat -s CameraManager CameraPreview AutoFocusManager DecoderThread` during scan to verify `continuous-picture` mode and preview framing resolution (`1080p`).
