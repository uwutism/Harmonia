# Active QR Code Recognition Diagnostic Report

**Status:** Read-only root-cause investigation completed (`D:\harmonia`). No source, manifest, Gradle, config, build, or database state in the repository was modified. No live pairing payloads, codes, capabilities, tokens, or secrets are included.

---

## 1. Executive Summary

The Android scanner (`QrScannerActivity` -> `PortraitCaptureActivity` via `zxing-android-embedded:4.3.0` / `com.google.zxing:core:3.4.1`) recognizes invalid/test QR codes and fails silently on active Harmonia Desktop pairing QR codes **before ZXing's `barcodeResult` callback ever fires** — i.e., during frame acquisition, binarization, and QR symbol detection/decoding (`NotFoundException` / `FormatException` / `ChecksumException` inside `DecoderThread.decode`), **not** in Harmonia's post-decode URI parser (`harmonia://pair?payload=...`), JNI bridge, or `PairingController::submit_qr`.

Two compounding factors explain why short invalid/test QR codes decode easily while active pairing QR codes fail:

1. **Primary structural driver (Desktop payload density + small non-integer SVG rasterization + default smooth texture filtering):**
   - Active pairing QR codes encode a **~330–342 byte** URI (`harmonia://pair?payload=<base64url>`). Mixed-case unpadded Base64URL forces QR **Byte mode** inside `qrcode::QrCode::new` (`EcLevel::M`), producing a **Version 14 (`73 × 73` modules; `81 × 81` SVG units with 4-module quiet zone)** — or **Version 13 (`69 × 69`)** for slightly shorter LAN/whole-second timestamps — instead of Version 2–3 (`25 × 25` to `29 × 29`) typical of short test QRs.
   - `DevicesView` renders that `648 × 648` `crispEdges` SVG inside **`224 × 224` logical pixels** (`2.765` px/module at `100%` DPI, `3.457` at `125%`, `4.148` at `150%`) with **default `ImageRendering::Smooth` (bilinear GPU filtering)**. Non-integer scaling introduces **`2 px` vs `3 px` module-width jitter (`50%` distortion)** on 1-module bars, and **any `0.5 px` smooth bilinear shift** (such as centering `256 px` inside an odd half-panel width) turns **`62 / 224` (`28%`)** of timing-row pixels gray and shrinks dark 1-module runs to `1–2 px` vs `3–4 px` light gaps.
   - Empirical reproduction against the exact Desktop crates (`qrcode 0.15.0` + `usvg`/`resvg 0.49.0`) and Android decoder (`com.google.zxing:core:3.4.1`) proved that **even at 1:1 lossless pixel capture (zero camera blur, zero tilt)**:
     - The active V14/V13 `224×224` raster with `0.5 px` smooth shift fails `100%` (`NotFound:finderOrDetect`, both normal and `TRY_HARDER`).
     - The V13 `336×336` raster (`150%` Windows DPI) fails `100%` directly (`FormatException`, both normal and `TRY_HARDER`).
     - Resampling the `224×224` V14 raster at `480 px` (`0°` tilt) causes grid-beat aliasing that fails `NotFound:finderOrDetect` even at `blur σ = 0.0–0.9 px`.
     - Every short V2/V3 test QR (`6.05–6.79` px/module) decoded **`OK` across 100% of direct, `0.5 px`-shifted, DPI-scaled, tilted, and blurred (`σ <= 2.2 px`) cases**.

2. **Compounding Android acquisition & decoder configuration (`QrScannerActivity.kt` / ZXing `4.3.0`):**
   - `QrScannerActivity` uses stock `PortraitCaptureActivity : CaptureActivity` and `ScanOptions` with only `desiredBarcodeFormats = QR_CODE`. It does **not** set `FocusMode.CONTINUOUS` (leaving ZXing at default `FocusMode.AUTO` = single-shot `"auto"` AF polled every **`2000 ms`** via `AutoFocusManager`), does **not** set `DecodeHintType.TRY_HARDER` (`FinderPatternFinder` skips up to `6` rows on an `864 px` square 1080p crop), and keeps `FitCenterStrategy` on `SurfaceView`.
   - Because `224 lp` is physically small on a monitor (`~4.0–6.2 cm`), users hold the phone closer (`~10–20 cm`), where slow/missed `"auto"` focus adds mild optical blur (`σ ≈ 1.2–1.8 px`) that collapses dense V14 detection (`2.77–4.0` camera px/mod) while leaving sparse V2/V3 test QRs (`6.0–6.8` px/mod) cleanly decodable.

> **Hardware Verification Note:** No Android device was connected via ADB (`adb devices -l` empty), and live Desktop GUI DPI / OnePlus camera preview logs could not be sampled directly. Source analysis plus offline `qrcode`/`resvg`/`zxing:core:3.4.1` reproduction establishes the rendering + density + focus mechanism; two non-invasive on-device/screenshot checks are specified in Section 6 to confirm the exact dominant trigger on the test rig.

---

## 2. Desktop QR Generation Findings

### 2.1 Code Locations & Payload Construction
- Pairing flow entry (`desktop/src/main.rs:1174-1201`): constructs `PairingPayload` (`version: 2`, `server_url`, `pairing_id`, `pairing_code`, `expires_at`), calls `pairing::build_pairing_qr_uri(&payload)` (`desktop/src/pairing.rs:308-311`), and renders the returned URI string via `render_qr_image(&qr_uri)` (`desktop/src/main.rs:3062-3066`).
- URI serialization (`shared/src/pairing.rs`): serializes `PairingPayload` to compact JSON, encodes it as **unpadded RFC 4648 Base64URL** (`A-Za-z0-9-_`), and formats `harmonia://pair?payload=<base64url>`.
- QR matrix & SVG generation (`desktop/src/main.rs:3062-3066`):
  ```rust
  fn render_qr_image(json: &str) -> Result<slint::Image, String> {
      let code = qrcode::QrCode::new(json.as_bytes()).map_err(|e| e.to_string())?;
      let svg = code.render::<qrcode::render::svg::Color>().build();
      slint::Image::load_from_svg_data(svg.as_bytes()).map_err(|e| e.to_string())
  }
  ```
- QR crate defaults (`qrcode-0.15.0`):
  - `QrCode::new` calls `Self::with_error_correction_level(data, EcLevel::M)` (`qrcode-0.15.0/src/lib.rs:83-85`).
  - `render::<qrcode::render::svg::Color>().build()` uses default `quiet_zone = true` (`4` modules per side), default `module_size = (8, 8)` SVG units (`qrcode-0.15.0/src/render/mod.rs:27-29, 86-97`), `#000` foreground on `#fff` background `<path>` elements, and `shape-rendering="crispEdges"` (`qrcode-0.15.0/src/render/svg.rs:46-62`).

### 2.2 Measured QR Parameters & Session Length Variation
Measured directly with `qrcode = "0.15.0"` on synthetic non-secret payloads matching Harmonia's exact schema and observed DB field lengths (`36`-char UUID `pairing_id`, `64`-char hex `pairing_code`, and `35`-char nanosecond RFC3339 `expires_at` recorded in `harmonia.db`):

| Payload Variant | JSON / Base64URL / URI Length | Mode | EC Level | QR Version | Matrix (`modules`) | SVG Grid (incl. 4-mod quiet) | SVG Viewport (`width × height`) | `px/module` at `224 lp` | `px/module` at 150% DPI (`336 px`) |
|---|---|---|---|---|---|---|---|---|---|
| Short invalid (`"invalid-qr-test"`) | `15 B` URI | Byte | `M` | **V2** | `25 × 25` | `33 × 33` | `264 × 264` | **6.788** | **10.182** |
| Short test URL (`"https://example.com/pair"`) | `24 B` URI | Byte | `M` | **V2** | `25 × 25` | `33 × 33` | `264 × 264` | **6.788** | **10.182** |
| Short scheme (`"harmonia://pair?payload=dGVzdA"`) | `30 B` URI | Byte | `M` | **V3** | `29 × 29` | `37 × 37` | `296 × 296` | **6.054** | **9.081** |
| Active LAN / 25-char sec timestamp (synthetic) | `229 / 306 / 330 B` | Byte | `M` | **V13** | `69 × 69` | `77 × 77` | `616 × 616` | **2.909** | **4.364** |
| Active Tailscale IP `http://100.78.60.25:8083` + 35-char ns timestamp (synthetic) | `238 / 318 / 342 B` | Byte | `M` | **V14** | `73 × 73` | `81 × 81` | `648 × 648` | **2.765** | **4.148** |
| Same active 342 B URI with hypothetical `EcLevel::L` | `342 B` | Byte | `L` | **V12** | `65 × 65` | `73 × 73` | `584 × 584` | **3.068** | **4.603** |

- **Why active sessions vary only slightly (V13–V14):** Because `pairing_id` (`36 B`), `pairing_code` (`64 B`), and JSON keys are fixed-width, only `server_url` length (`~23–30 B`) and `expires_at` subsecond digits (`25 B` vs `35 B`) shift payload size slightly (`330–342+ B`). Mixed-case Base64URL (`a-z`, `A-Z`, `0-9`, `-`, `_`) prevents QR Alphanumeric compaction, so active sessions with nanosecond `expires_at` consistently hit **Version 14** (`EcLevel::M` Byte capacity limits: V12 = `287 B`, V13 = `331 B`, V14 = `362 B`, V15 = `412 B`). Note that a longer hostname `server_url` would push above `362 B` into **Version 15 (`77 × 77` modules, `2.635 px/mod` at `224 lp`)**.

### 2.3 UI Layout, Clipping, Quiet Zone, Contrast & Rasterization Checks
- **UI hierarchy (`desktop/ui/app.slint:154-275, 486-521`, `desktop/ui/components/sidebar.slint:190`, `desktop/ui/components/glass_panel.slint`, `desktop/ui/views/devices_view.slint:208-227`):**
  - Main window defaults to `1366 × 768` (`min-width: 1024px`, `min-height: 660px`); sidebar is `228px` (`196px` when `< 1340px`).
  - Inside `DevicesView`, the QR card renders inside a centered container:
    - Outer `Rectangle`: `width: 256px; height: 256px`, `background: #FFFFFF` (`HarmoniaTheme.qr-quiet-bg`), `border-width: 1.5px`, `border-color: #55BDF080` (`HarmoniaTheme.accent-border`).
    - Inner `Image`: `x: 16px; y: 16px; width: 224px; height: 224px; image-fit: contain`.
  - **No clipping / good quiet zone & contrast:** The `#000` / `#fff` SVG already carries a 4-module white border (`~11.1 lp`), plus `16 lp` white padding (`16 + 11.1 ≈ 27.1 lp` ≈ `~9.8` quiet modules per side) separating the matrix cleanly from the `1.5 px` translucent cyan border and dark `#151A20` UI. Contrast in the QR region itself is full `#000000` on `#FFFFFF`.
- **Scaling & GPU rasterization defect (`i-slint-core-1.19.1/graphics/image.rs:1830-1879`, `svg.rs`, `resvg-0.49.0/src/path.rs:70`, `usvg-0.49.0/src/tree/mod.rs:119`):**
  - Slint computes `scalable_render_size` as `224.0 * scale_factor`, and `usvg`/`resvg` disables shape anti-aliasing (`paint.anti_alias = false`) because `qrcode` sets `shape-rendering="crispEdges"`.
  - Scaling `648 × 648` down by a non-integer ratio (`224 / 648 = 0.3457` at `1.0x`, `280 / 648 = 0.4321` at `1.25x`, `336 / 648 = 0.5185` at `1.5x`) produces **quantization jitter on every module boundary**:
    - V14 `224 × 224`: timing-row 1-module dark and light runs alternate between **`[2..3]` px** (`50%` width variance).
    - V14 `280 × 280` (`125%` DPI) & `336 × 336` (`150%` DPI): 1-module runs alternate between **`[3..4]` px** and **`[4..5]` px**.
    - Contrast with V2 `224 × 224`: timing-row runs are uniformly **`[6..6]` px** with plenty of pixel margin.
  - Because `devices_view.slint:219-225` **does not set `image-rendering: pixelated`**, FemtoVG uploads and samples the rasterized QR texture with `ImageRendering::Smooth` (bilinear GPU filtering). Whenever `HorizontalLayout { alignment: center; }` places the `256px` box at a half-pixel offset (any odd half-panel inner width `(W - 256)/2` ends in `.5px`, or non-1:1 compositor transform), bilinear smoothing degrades `224 × 224` V14 across `62 / 224` (`28%`) pixels of the timing row, collapsing 1-module dark widths to **`[1..2]` px** against **`[3..4]` px** light gaps.

---

## 3. Android ZXing & Post-Decode Pipeline Findings

### 3.1 Scanner Setup & Decoder Hints
- **Dependencies (`android/app/build.gradle.kts:121-122`):** `com.journeyapps:zxing-android-embedded:4.3.0` and `com.google.zxing:core:3.4.1`.
- **Activity & Manifest (`android/app/src/main/AndroidManifest.xml:46-58`, `PortraitCaptureActivity.kt:1-9`, `QrScannerActivity.kt:19-29, 59-66`):**
  - `QrScannerActivity` launches `ScanContract()` targeting `PortraitCaptureActivity` (empty `CaptureActivity` subclass locked to `portrait`), Inflates stock `zxing_barcode_scanner.xml` (`BarcodeView` using `SurfaceView`, `ViewfinderView`, status `TextView`).
  - `ScanOptions` configures ONLY:
    - `setCaptureActivity(PortraitCaptureActivity::class.java)` -> `SCAN_FORMATS = "QR_CODE"` (`desiredBarcodeFormats = [BarcodeFormat.QR_CODE]`)
    - `setPrompt(...)`, `setBeepEnabled(false)`, `setOrientationLocked(true)`.
  - **Missing hints & normal-only scan type (`DefaultDecoderFactory`, `DecoratedBarcodeView.initializeFromIntent`):**
    - `SCAN_TYPE = 0` (`Decoder` normal black-on-white only; no `InvertedDecoder` / `MixedDecoder`).
    - **`DecodeHintType.TRY_HARDER` is NOT set.** Without `TRY_HARDER`, `FinderPatternFinder.find` sets vertical scanline stride `iSkip = max(3, (3 * height) / 388)` (e.g. `6 px` on an `864 px` crop), vs `3 px` with `TRY_HARDER`.
    - No `CHARACTER_SET` hint is set; Byte mode falls back to ISO-8859-1 / UTF-8 heuristic (`DecodedBitStreamParser.decodeByteSegment`), which matches pure ASCII `harmonia://pair?payload=...` identically byte-for-byte.

### 3.2 Camera Focus, Preview Scaling & Framing Crop
Inspected directly from disassembled `zxing-android-embedded:4.3.0` bytecode (`CameraSettings`, `CameraManager`, `CameraConfigurationUtils`, `AutoFocusManager`, `CameraPreview`, `DisplayConfiguration`, `FitCenterStrategy`, `DecoderThread`, `SourceData`):
- **Focus mode (`CameraSettings` -> `CameraConfigurationUtils.setFocus` -> `AutoFocusManager`):**
  - `CameraSettings` initializes `focusMode = FocusMode.AUTO`, `autoFocusEnabled = true`, `continuousFocusEnabled = false`, `barcodeSceneModeEnabled = false`, `meteringEnabled = false`.
  - `CameraConfigurationUtils.setFocus` maps `FocusMode.AUTO` strictly to `"auto"` (NOT `"continuous-picture"` / `"continuous-video"`).
  - `AutoFocusManager` calls legacy `Camera.autoFocus(...)` once and reschedules after **`2000 ms`** (`2000L` delay in `autoFocusAgainLater`). Between 2-second AF triggers or at close range (`< 15–20 cm`), the lens remains defocused.
- **Framing & luminance extraction (`CameraPreview.calculateFrames` / `calculateFramingRect`, `SourceData.createSource`):**
  - Because `useTextureView = false`, `CameraPreview` uses `FitCenterStrategy` (`DisplayConfiguration` default).
  - `calculateFramingRect` insets the intersection of container and preview surface by `marginFraction = 0.1` (`80%` centered square).
  - `DecoderThread.decode` rotates NV21 (`RawImageData.rotateCameraPreview(90)`), crops `previewFramingRect` (`scalingFactor = 1`), builds `PlanarYUVLuminanceSource`, wraps in **`HybridBinarizer`** (`8×8` pixel local threshold blocks, `MIN_DYNAMIC_RANGE = 24`), and invokes `MultiFormatReader.decodeWithState(bmp)`.

### 3.3 URI & Post-Decode Handling (`harmonia://pair?payload=...`)
Verified across the entire post-decode chain that **nothing restricts URI length, scheme, or Base64URL characters**:
- `QRCodeReader.decode` & `DecodedBitStreamParser.decodeByteSegment` (`core:3.4.1`): reads arbitrary-length Byte segments (up to `version` bit capacity) into `String`; no URL filtering.
- `CaptureManager$1.barcodeResult` -> `CaptureManager.returnResult`: pauses camera immediately, closes `PortraitCaptureActivity`, returns raw `SCAN_RESULT` string via Activity Result.
- `QrScannerActivity` (`scanLauncher`) -> `HarmoniaBridge.nativeOnQrScanned(contents)` -> `bridge.rs:514-531` -> `lib.rs:1794-1833, 2054-2082` -> `pairing.rs:133-145` -> `crypto_v2.rs` (`parse_pairing_qr` -> `harmonia_shared::extract_pairing_payload_json`): accepts `harmonia://pair?payload=<base64url>` directly.
- Because the user sees **live camera preview remain open with zero error banner and no transition**, execution never reaches `CaptureManager$1.barcodeResult` — **100% confirming failure inside ZXing `DecoderThread.decode` (`MultiFormatReader.decodeWithState` returning `null` after catching `ReaderException`)**.

---

## 4. Comparison: Recognized (Test/Invalid) vs Unrecognized (Active Pairing) QR

| Characteristic | Recognized Test / Invalid QRs | Unrecognized Active Pairing QR (Observed Metadata) |
|---|---|---|
| Example content (safe metadata) | Plain text or short test URL (`15–30 B`) | `harmonia://pair?payload=<306–318 B Base64URL>` (`330–342 B`) |
| Character set / QR Mode | ASCII / Byte mode | ASCII `harmonia://pair?payload=` + `[A-Za-z0-9-_]` -> Byte mode |
| QR Version & Matrix | **V2 (`25×25`) – V3 (`29×29`)** | **V13 (`69×69`) – V14 (`73×73`)** |
| EC Level & SVG Size | `M`; `264×264` – `296×296` units | `M`; `616×616` – `648×648` units |
| Quiet Zone | `4` SVG modules + `16 lp` container (`~27 lp`) | `4` SVG modules + `16 lp` container (`~27 lp`) |
| Desktop Size & Module Pitch | `224×224` lp -> **`6.05–6.79` px/mod** (`100%` DPI) | `224×224` lp -> **`2.77–2.91` px/mod** (`100%`), **`4.15–4.36` px/mod** (`150%`) |
| `resvg` `crispEdges` Module Uniformity | Exact `[6..6]` px (`224×224`) | Non-integer **`[2..3]` px (`50%` jitter)** at `224×224`; **`[4..5]` px** at `336×336` |
| `0.5 px` Smooth Filtering Effect | `[5..6]` px dark runs (`14/224` gray px) — still **OK** | **`[1..2]` px dark vs `[3..4]` px light** (`62/224` gray px) — **FAILS** |
| Empirical 1:1 Direct Decode (`core:3.4.1`) | **PASS 100%** (all DPIs + `halfshift`) | **FAILS directly** on V14/V13 `224_halfshift` (`NotFound:finderOrDetect`) & V13 `336×336` (`FormatException`) |
| Empirical Camera Sim (`darkBG=30`, `rot=0°/2.5°`) | **PASS 100%** at `224..480 px`, `σ=0.0..1.8` (`V2` passes `σ=2.2`) | **`224.pgm`** fails `qrPx=480, rot=0°, σ=0.0..0.9` (`NotFound`) & fails `qrPx=224` at `σ≥1.2` (`ChecksumEx`/`NotFound`); **`324/405` integer rasters** pass 100% at `qrPx=320..480, σ=0.0..1.8` |
| ZXing Decoder Result in App | `CaptureManager$1.barcodeResult` fires -> closes scanner (`submit_qr` rejects invalid payload cleanly) | `MultiFormatReader` throws `NotFoundException` (`Decoder` catches & drops silently, requests next frame) |

---

## 5. Exact Failure Point in the Pipeline

```
Desktop PairingPayload (~238 B JSON)
  -> Base64URL URI (~342 B)
  -> qrcode::QrCode::new (EcLevel::M => Version 14, 73x73 modules, 81x81 w/ quiet zone)
  -> resvg scales 648x648 crispEdges SVG to 224x224 lp (x scale_factor)
       [DEFECT A: 2.765 px/mod => alternating 2px/3px bars; 150% DPI V13 336x336 fails FormatException directly]
  -> Slint FemtoVG uploads & draws w/ ImageRendering::Smooth (no pixelated hint)
       [DEFECT B: any 0.5px centering/subpixel shift halves dark 1-mod bars to 1-2px => NotFoundException even at 1:1]
  -> OnePlus Camera (FocusMode.AUTO 2s interval, no TRY_HARDER, close-range AF/resampling onto 864x864 / 576x576 crop)
       [DEFECT C: close-range defocus sigma>=1.2px + camera resampling against 2px/3px SVG beat fails FinderPatternFinder / Detector]
  => FAILED HERE: ZXing DecoderThread.decode -> MultiFormatReader.decodeWithState -> NotFoundException / FormatException
     (Never reaches CaptureManager$1.barcodeResult -> QrScannerActivity -> HarmoniaBridge -> crypto_v2::parse_pairing_qr)
```

- **Why `FinderPatternFinder` / `Detector` reject V14:**
  - `FinderPatternFinder.foundPatternCross` allows max single-element deviation of `moduleSize / 2.0f` (`1.38 px` at `2.77 px/mod`) from the `1:1:3:1:1` finder ratio. Thinning dark runs to `1–2 px` or blurring adjacent modules immediately exceeds `±50%`, returning `NotFoundException` (`finderOrDetect`).
  - `Detector.processFinderPatternInfo` estimates `moduleSize` and `dimension = (dist/moduleSize) + 7` (`core:3.4.1`). On V13/V14 (`69`/`73` modules vs V2 `25`), a small `±2–3%` bias from `2px/3px` / `4px/5px` module-boundary jitter shifts computed dimension by `±2..4` (`dim % 4 == 3` -> `NotFoundException`, or wrong provisional `Version` -> `FormatException` in alignment/version bits, as observed directly on `336×336`).
  - `Decoder.decode(BinaryBitmap)` (`zxing_more.txt:1565-1572`) catches `Exception` and returns `null`, causing `DecoderThread` to emit `zxing_decode_failed` and request the next frame indefinitely.

---

## 6. Root Cause & Controlled Device Verification

### Root Cause
Active pairing recognition fails because **high-density Version 14 (`73×73`) QR codes rendered into a small `224×224` lp container with fractional `resvg` scaling (`2.765 px/module`) and `ImageRendering::Smooth` bilinear filtering** suffer severe 1-module quantization/thinning distortion **before leaving the desktop screen**, and that degraded grid is then **sampled by Android ZXing without `FocusMode.CONTINUOUS` or `TRY_HARDER`** (where small monitor display size encourages close-range capture and autofocus lag/defocus easily exceeds ZXing's `±50%` finder tolerance on `< 3 px/mod` modules). Sparse invalid/test QRs (`V2–V3`, `6.05–6.79 px/mod`) have `>2.2×` larger module geometry and remain immune to both the Desktop raster aliasing and mild close-range defocus.

### Controlled On-Device Checks to Isolate Dominant Trigger on Test Hardware
Because neither the PC display DPI/position nor the OnePlus Camera1 driver parameters could be measured directly (`adb devices` offline):
1. **Desktop Screenshot / Zoom A-B Check:** Zoom the Desktop pairing QR image `2×` in an image viewer (or render a clean `405×405` crisp PNG on screen) and scan with the unmodified APK.
   - If scanning immediately succeeds, **Desktop's `224×224` fractional SVG + Smooth texture filtering** was the primary blocker.
   - If scanning still fails until pulling the phone further back (`~25–35 cm`), **OnePlus `"auto"` AF close-focus limit / `FocusMode.AUTO` (`2000 ms`)** is also actively blocking lock at normal handheld distance.
2. **ADB Camera Parameter Capture:** While `PortraitCaptureActivity` is open on the phone, run `adb logcat -s CameraManager CameraPreview AutoFocusManager CameraConfiguration` to record exact selected `Preview` resolution (`1920×1080` vs `1280×720`) and initial/current `focus-mode` parameters.

---

## 7. Recommended Minimal Fixes (Not Implemented)

1. **Desktop QR Sizing & Crisp Integer Rasterization (`desktop/ui/views/devices_view.slint`, `desktop/src/main.rs`):**
   - Increase the QR display size in `devices_view.slint` from `224px × 224px` (inside `256px` box) to at least **`324px–400px`** (e.g. `360px` card / `328px` image or responsive larger container, yielding `>= 4.0 px/module` for Version 14) and **add `image-rendering: pixelated;`** on the `Image` element so GPU compositing never blurs dark modules at half-pixel alignments.
   - In `render_qr_image` (`desktop/src/main.rs:3062-3066`), render QR SVGs or an integer-scaled pixel buffer (`SharedPixelBuffer<Rgb8Pixel>` / exact `module_dimensions(N, N)` or crisp integer canvas multiple per `code.width() + 8`) rather than arbitrary fractional downscaling from `648×648`.
   - *(Optional capacity headroom)* Evaluate `EcLevel::L` (`~7%` recovery, shrinks 342 B from V14 `73×73` to **V12 `65×65`**, increasing module size by `+12%`) only if physical display space remains tight; fixing size + crisp integer rendering preserves `EcLevel::M` (`15%`) while making V14 decode reliably across `σ = 0.0–1.8 px` blur.
2. **Android Scanner Focus & Decoder Hints (`android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt` & `PortraitCaptureActivity.kt`):**
   - Replace stock empty `CaptureActivity` / default `CameraSettings` with a custom layout/subclass setting **`cameraSettings.focusMode = CameraSettings.FocusMode.CONTINUOUS`** (`continuous-picture` AF instead of 2-second `"auto"` AF polling).
   - Enable **`options.addExtra("TRY_HARDER", true)`** (reduces `FinderPatternFinder` row-skip to `3 px` on large crops) and optionally `SCAN_TYPE = 2` (`MIXED_SCAN`) / `CameraSettings.isMeteringEnabled = true`.

---

## 8. Files & Artifacts Inspected
- **Desktop:** `D:\harmonia\desktop\src\main.rs`, `D:\harmonia\desktop\src\pairing.rs`, `D:\harmonia\shared\src\pairing.rs`, `D:\harmonia\desktop\Cargo.toml`, `D:\harmonia\shared\Cargo.toml`, `D:\harmonia\Cargo.lock`, `D:\harmonia\desktop\ui\app.slint`, `D:\harmonia\desktop\ui\views\devices_view.slint`, `D:\harmonia\desktop\ui\theme.slint`, `D:\harmonia\desktop\ui\components\sidebar.slint`, `D:\harmonia\desktop\ui\components\glass_panel.slint`.
- **Android App & Native Rust:** `D:\harmonia\android\app\build.gradle.kts`, `D:\harmonia\android\app\src\main\AndroidManifest.xml`, `D:\harmonia\android\app\src\main\java\dev\harmonia\android\QrScannerActivity.kt`, `D:\harmonia\android\app\src\main\java\dev\harmonia\android\PortraitCaptureActivity.kt`, `D:\harmonia\android\app\src\main\java\dev\harmonia\android\HarmoniaActivity.kt`, `D:\harmonia\android\app\src\main\java\dev\harmonia\android\HarmoniaBridge.kt`, `D:\harmonia\android\Cargo.toml`, `D:\harmonia\android\src\lib.rs`, `D:\harmonia\android\src\bridge.rs`, `D:\harmonia\android\src\pairing.rs`, `D:\harmonia\android\src\crypto_v2.rs`.
- **Dependencies & Empirical Verification (Registry / Gradle Cache / Scratch):** `qrcode-0.15.0` (`src/lib.rs`, `src/types.rs`, `src/render/mod.rs`, `src/render/svg.rs`), `i-slint-core-1.19.1` (`graphics/image.rs`, `graphics/image/svg.rs`), `i-slint-renderer-femtovg-1.19.1` (`itemrenderer.rs`, `images.rs`), `usvg-0.49.0`, `resvg-0.49.0` (`src/lib.rs`, `src/path.rs`), `zxing-android-embedded:4.3.0` bytecode & layout (`zxing_barcode_scanner.xml`, `CaptureManager`, `CameraPreview`, `DisplayConfiguration`, `FitCenterStrategy`, `CenterCropStrategy`, `AutoFocusManager`, `CameraConfigurationUtils`, `DefaultDecoderFactory`, `DecoderThread`, `SourceData`, `DecodeHintManager`, `ViewfinderView`), `com.google.zxing:core:3.4.1` (`QRCodeReader`, `FinderPatternFinder`, `Detector`, `HybridBinarizer`, `DecodedBitStreamParser`), and isolated `scratch/qr_probe` + `scratch/QrDecodeProbe.java` test outputs (`rust_probe_out.txt`, `java_probe_out.txt`).
