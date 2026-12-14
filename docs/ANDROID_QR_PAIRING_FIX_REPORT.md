# Harmonia — Android & Desktop QR Pairing Fix Report

**Date:** 2026-11-26  
**Project Root:** `D:\harmonia`  
**Status:** **`IMPLEMENTED & VERIFIED IN SOURCE + TEST SUITES + SIGNED DEBUG APK (NOT INSTALLED ON DEVICE)`**

> Per strict operational constraints: `server/` source files, `config.toml`, SQLite database/migrations, firewall/Tailscale configuration, `Cargo.toml`, and `Cargo.lock` were **not** modified; production server `harmonia.exe` (`PID 24712`) and running `harmonia-desktop.exe` (`PID 31844`) were **not** stopped or restarted; no production pairing session was created; and no APK was installed onto phone `3B15AV01LE500000`.

---

## 1. Executive Summary

All three fixes identified in [ANDROID_QR_SCANNER_DIAGNOSTIC_REPORT.md](file:///d:/harmonia/docs/ANDROID_QR_SCANNER_DIAGNOSTIC_REPORT.md) have been implemented and verified:

1. **Deep-Link URI Format & Dual-Format Parser (`Fix A`):**
   - Desktop now encodes ephemeral Pairing v2.1 session metadata as `harmonia://pair?payload=<unpadded-base64url>` instead of raw JSON containing a plain `http://` URL, preventing external phone camera apps from opening the server URL in a mobile web browser.
   - Android (`HarmoniaActivity` + `HarmoniaBridge` + `crypto_v2::parse_pairing_qr`) accepts `ACTION_VIEW` deep links matching exact scheme `harmonia` and host `pair`, buffers cold-start deep links until Slint callbacks are registered, deduplicates repeated intent/payload delivery, and preserves strict validation plus backward compatibility with legacy raw v2 JSON.
2. **Embedded Portrait Scanner & Cancel/Error Handling (`Fix B`):**
   - Added [PortraitCaptureActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/PortraitCaptureActivity.kt) extending ZXing's `CaptureActivity` and locked both `QrScannerActivity` and `PortraitCaptureActivity` to `android:screenOrientation="portrait"` (`setOrientationLocked(true)`).
   - Wired explicit JNI callbacks (`nativeOnQrScanCancelled`, `nativeOnQrScanError`, `nativeOnDeepLink`, `nativeOnQrScanned`) so backing out cleanly resets `PairingUiStatus::Scanning` -> `Idle` and camera permission/initialization failures surface cleanly as `PairingUiStatus::Failed(...)`.
3. **Desktop QR Presentation Upgrade (`Fix C`):**
   - Updated [theme.slint](file:///d:/harmonia/desktop/ui/theme.slint#L50) (`qr-quiet-bg: #FFFFFF`) and [devices_view.slint](file:///d:/harmonia/desktop/ui/views/devices_view.slint#L208-L227) to render the QR `Image` at **`224×224 px`** inside a **`256×256 px`** pure `#FFFFFF` quiet-zone container (`16 px` quiet border, matching Harmonia's `8 px` layout grid).

---

## 2. Shared & Desktop Pairing URI Codec (`Fix A`)

### Shared Protocol Codec ([shared/src/pairing.rs](file:///d:/harmonia/shared/src/pairing.rs#L5-L225))
- **Constants:**
  - `PAIRING_DEEP_LINK_SCHEME = "harmonia"`
  - `PAIRING_DEEP_LINK_HOST = "pair"`
  - `PAIRING_DEEP_LINK_QUERY_KEY = "payload"`
- **Strict RFC 4648 Unpadded Base64URL (`base64url_encode`, `base64url_decode`):**
  - Implemented directly in `harmonia-shared` using zero external dependency additions (`Cargo.toml` / `Cargo.lock` untouched for `--offline --locked`).
  - `base64url_decode` explicitly rejects `=` padding, standard Base64 `+` / `/`, whitespace, invalid remainder length (`len % 4 == 1`), and non-canonical non-zero trailing unused bits per RFC 4648 §3.5.
- **URI Encoding & Strict Extraction (`encode_pairing_qr_uri`, `decode_pairing_qr_uri_to_json`, `extract_pairing_payload_json`):**
  - `encode_pairing_qr_uri(&PairingPayload)` serializes only the existing 5 ephemeral fields (`version`, `server_url`, `pairing_id`, `pairing_code`, `expires_at`), Base64URL-encodes the JSON bytes without padding, and builds `harmonia://pair?payload=...` via `url::Url`.
  - `decode_pairing_qr_uri_to_json` enforces exact scheme `harmonia`, exact host `pair`, empty userinfo/password/port/fragment, empty or `/` path, a single query parameter named `payload`, non-empty unpadded Base64URL bytes, and valid UTF-8 JSON.
  - `extract_pairing_payload_json` routes `{...}` inputs for legacy v2 JSON backward compatibility and enforces strict `harmonia://pair?payload=...` parsing for all other inputs.

### Desktop QR Generator ([desktop/src/pairing.rs](file:///d:/harmonia/desktop/src/pairing.rs#L309), [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L1182-L1184))
- Added `pairing::build_pairing_qr_uri(&payload)` wrapping `harmonia_shared::encode_pairing_qr_uri`.
- Updated `on_start_pairing` in [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L1182-L1184) to pass the encoded `harmonia://pair?payload=<base64url>` string to `render_qr_image`.

---

## 3. Android Deep-Link Handling & Parser (`Fix A`)

### Manifest Deep-Link Registration ([AndroidManifest.xml](file:///d:/harmonia/android/app/src/main/AndroidManifest.xml#L24-L45))
- Kept `HarmoniaActivity` with `android:exported="true"` and `android:launchMode="singleTop"`.
- Added an `ACTION_VIEW` `<intent-filter>` with `CATEGORY_DEFAULT`, `CATEGORY_BROWSABLE`, `android:scheme="harmonia"`, and `android:host="pair"`.

### Activity & JNI Dispatch ([HarmoniaActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt), [HarmoniaBridge.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt))
- `HarmoniaActivity` handles deep links in both `onCreate` and `onNewIntent(intent)` via `handlePairingIntent(incoming)`.
- `handlePairingIntent` validates:
  1. Non-null intent without `Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY` (prevents old deep links from re-firing when resuming from Recents).
  2. Not already marked handled via `EXTRA_PAIRING_HANDLED`.
  3. Exact `Intent.ACTION_VIEW` action, `uri.scheme == "harmonia"`, and `uri.host == "pair"`.
- Dispatches via `HarmoniaBridge.dispatchPairingDeepLink(data)` -> `nativeOnDeepLink(uri.toString())` without logging any payload contents.

### Android Rust Validation & Cold-Start Buffering ([crypto_v2.rs](file:///d:/harmonia/android/src/crypto_v2.rs#L114), [bridge.rs](file:///d:/harmonia/android/src/bridge.rs#L14-L65), [lib.rs](file:///d:/harmonia/android/src/lib.rs#L1966-L2077))
- `crypto_v2::parse_pairing_qr` normalizes input with `harmonia_shared::extract_pairing_payload_json(raw)` before running all existing Pairing v2.1 checks (version `2`, plain `http://` server URL, non-empty `pairing_id`, 32-byte/64-char hex `pairing_code`, valid non-expired RFC 3339 `expires_at`).
- `bridge::QrEventHub` buffers cold-start deep links (`MAX_PENDING_QR_EVENTS = 16`) until `wire_callbacks` registers `bridge::set_qr_event_callback`, then replays buffered events immediately onto the Slint UI loop.
- `apply_qr_event` ([lib.rs](file:///d:/harmonia/android/src/lib.rs#L1995-L2051)) opens `PairingSheet` (`ui.set_pairing_open(true)`) on deep-link launch, populates `pairing_qr_json`, triggers `invoke_pairing_submit_qr`, and ignores duplicate intent/payload deliveries for `from_deep_link` or active/connected sessions via `RuntimeState.last_handled_qr`.

---

## 4. Embedded Android QR Scanner Fixes (`Fix B`)

- **Portrait Lock:** Created [PortraitCaptureActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/PortraitCaptureActivity.kt) (`class PortraitCaptureActivity : CaptureActivity()`) and registered both `.QrScannerActivity` and `.PortraitCaptureActivity` in [AndroidManifest.xml](file:///d:/harmonia/android/app/src/main/AndroidManifest.xml) with `android:screenOrientation="portrait"` (`exported=false`, `stateNotNeeded=true`). Updated [QrScannerActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt) to set `setCaptureActivity(PortraitCaptureActivity::class.java)` and `setOrientationLocked(true)`.
- **No External Browser/Camera:** `QrScannerActivity` continues to launch ZXing Embedded (`ScanContract`) strictly in-app.
- **Explicit Result / Cancel / Error Transitions:**
  - Non-blank QR -> `HarmoniaBridge.nativeOnQrScanned(contents)` -> `QrEvent::Scanned` -> `PairingUiStatus::Submitting`.
  - Null scan result / Back navigation / `isFinishing` without prior outcome -> `HarmoniaBridge.nativeOnQrScanCancelled()` -> `QrEvent::Cancelled` -> resets `PairingUiStatus::Scanning` cleanly to `PairingUiStatus::Idle`.
  - Blank QR, denied `CAMERA` permission, or `ScanContract` exception -> `HarmoniaBridge.nativeOnQrScanError(message)` -> `QrEvent::Error` -> `PairingUiStatus::Failed(message)`.
  - Guarded with `outcomeDispatched` in `QrScannerActivity` so duplicate callbacks are not emitted, while `on_pairing_scan_qr` clears `last_handled_qr` so explicit retries are never blocked.

---

## 5. Desktop QR Presentation Updates (`Fix C`)

- [desktop/ui/theme.slint](file:///d:/harmonia/desktop/ui/theme.slint#L50): changed `qr-quiet-bg` from `#F2F5F8` to `#FFFFFF`.
- [desktop/ui/views/devices_view.slint](file:///d:/harmonia/desktop/ui/views/devices_view.slint#L208-L227): enlarged the `PairingPanelBody` QR frame from `188×188 px` (`164×164 px` `Image` with `12 px` padding) to **`256×256 px`** (**`224×224 px`** `Image` with `16 px` quiet-zone padding, retaining `HarmoniaTheme.qr-quiet-bg`, `HarmoniaTheme.accent-border`, `HarmoniaTheme.radius-input`, and `image-fit: contain`).
- Verified layout clearances cleanly in `DevicesView` two-column (`>= 880 px`, minimum `404 px` card / `372 px` content width vs `256 px` QR box) and stacked modes, using only centralized `HarmoniaTheme` tokens with zero ad-hoc hex colors in view code.

---

## 6. Security & Backward-Compatibility Guarantees Verified

- **No Secrets in QR:** QR URI carries only serialized `PairingPayload` (`version`, `server_url`, `pairing_id`, `pairing_code`, `expires_at`); zero operator Bearer tokens, device tokens, delivery capabilities, or decryption keys are included.
- **No Unvalidated `http://` Exposure:** Plain `http://100.78.60.25:8083` stays inside the Base64URL-encoded JSON query parameter, eliminating spurious browser link matching by system camera apps while retaining `http://`-only server policy inside `crypto_v2::parse_pairing_qr`.
- **Strict Rejection Without Weakening Pairing v2.1:** Invalid schemes (`http://`, `https://`), wrong hosts (`harmonia://other`), unexpected authority/path/fragments, missing/empty/duplicate query parameters, padded (`=`), non-URL-safe (`+`, `/`), non-canonical trailing bits, invalid UTF-8, expired timestamps, TLS `server_url`, and bad `pairing_code` hex lengths are all rejected.
- **Backward Compatibility:** Raw Pairing v2 JSON (`{...}`) continues to parse cleanly in `crypto_v2::parse_pairing_qr` (preserving manual QR paste support).

---

## 7. Modified & Created Files Inventory

### Modified Files
- [shared/src/pairing.rs](file:///d:/harmonia/shared/src/pairing.rs) (`base64url_encode`, `base64url_decode`, `encode_pairing_qr_uri`, `decode_pairing_qr_uri_to_json`, `extract_pairing_payload_json`, constants, `PairingQrUriError`, unit tests)
- [desktop/src/pairing.rs](file:///d:/harmonia/desktop/src/pairing.rs) (`build_pairing_qr_uri` helper + unit test)
- [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L1182-L1184) (use `pairing::build_pairing_qr_uri(&payload)` in `on_start_pairing`)
- [desktop/ui/theme.slint](file:///d:/harmonia/desktop/ui/theme.slint#L50) (`qr-quiet-bg: #FFFFFF`)
- [desktop/ui/views/devices_view.slint](file:///d:/harmonia/desktop/ui/views/devices_view.slint#L208-L227) (`224×224 px` QR `Image` inside `256×256 px` `#FFFFFF` quiet-zone box)
- [android/src/crypto_v2.rs](file:///d:/harmonia/android/src/crypto_v2.rs#L114-L310) (accept `harmonia://pair?payload=...` and raw JSON via `extract_pairing_payload_json`, unit tests)
- [android/src/bridge.rs](file:///d:/harmonia/android/src/bridge.rs) (`QrEvent`, `QrEventHub` cold-start buffering, `nativeOnDeepLink`, `nativeOnQrScanCancelled`, `nativeOnQrScanError`, unit test)
- [android/src/lib.rs](file:///d:/harmonia/android/src/lib.rs) (`RuntimeState.last_handled_qr`, `apply_qr_event`, `handle_qr_event_on_ui`, global callback wiring, reset/rescan handling, unit tests)
- [android/app/src/main/AndroidManifest.xml](file:///d:/harmonia/android/app/src/main/AndroidManifest.xml#L24-L57) (`ACTION_VIEW` `harmonia://pair` intent filter on `HarmoniaActivity`, portrait orientation on `QrScannerActivity` and `PortraitCaptureActivity`)
- [android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt) (`onCreate` + `onNewIntent` validated deep-link dispatch & history/handled guards)
- [android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt) (`dispatchPairingDeepLink`, `nativeOnDeepLink`, `nativeOnQrScanCancelled`, `nativeOnQrScanError`)
- [android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt) (`PortraitCaptureActivity`, orientation lock, distinct success/cancel/error callbacks)

### Created Files
- [android/app/src/main/java/dev/harmonia/android/PortraitCaptureActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/PortraitCaptureActivity.kt)
- [docs/ANDROID_QR_PAIRING_FIX_REPORT.md](file:///d:/harmonia/docs/ANDROID_QR_PAIRING_FIX_REPORT.md) (this report)

### Verified Untouched Files
- `Cargo.toml`, `Cargo.lock`, `android/Cargo.toml`, `android/Cargo.lock`, `server/config.toml`, and all files under `server/` were not modified.

---

## 8. Unit & Integration Test Verification Results

### Workspace (`D:\harmonia`)
- `cargo fmt --all -- --check` — **passed (exit 0)**
- `cargo check --workspace --all-targets --offline --locked` — **passed (exit 0)**
- `cargo test --workspace --offline --locked` — **all passed (exit 0)**:
  - `harmonia-shared` (`src/lib.rs`): **8 passed, 0 failed** (including RFC 4648 unpadded Base64URL roundtrip, padding/alphabet/non-canonical bit rejection, URI encode/extract roundtrip, raw JSON fallback, wrong scheme/host/path/fragment/malformed URI rejection)
  - `harmonia-desktop` (`src/main.rs`): **15 passed, 0 failed** (including `desktop_qr_generation_uses_unpadded_harmonia_deep_link_without_secrets`)
  - `harmonia` (`src/lib.rs`, `src/main.rs`, `tests/integration_tests.rs`): **6 + 6 + 19 passed, 0 failed**

### Android Rust Crate (`D:\harmonia\android`)
- `cargo fmt -- --check` — **passed (exit 0)**
- `cargo check --all-targets --offline --locked` — **passed (exit 0)**
- `cargo test --offline --locked` — **all passed (exit 0)**:
  - `harmonia-android` (`src/lib.rs`): **7 passed, 0 failed**:
    - `bridge::tests::qr_event_hub_buffers_cold_start_deep_link_until_callback_registered`
    - `crypto_v2::qr_pairing_tests::accepts_harmonia_deep_link_uri_and_legacy_raw_json`
    - `crypto_v2::qr_pairing_tests::rejects_wrong_scheme_host_padded_base64_or_malformed_deep_link`
    - `qr_event_tests::scanner_success_submits_without_reopening_sheet_and_updates_status`
    - `qr_event_tests::scanner_cancellation_resets_scanning_status_to_idle`
    - `qr_event_tests::scanner_error_transitions_out_of_scanning_to_failed`
    - `qr_event_tests::deep_link_opens_pairing_sheet_and_deduplicates_repeated_intent_delivery`
  - `harmonia-android` (`src/bin/android_preview.rs`): **0 tests, 0 failed**
  - `harmonia-android` (`tests/android_core_tests.rs`): **12 passed, 0 failed**

---

## 9. Android ARM64 Build, APK Assembly, Merged Manifest & Signature Verification

Executed in `D:\harmonia\android` with `.\scripts\android-env.ps1` (`JAVA_HOME=C:\Users\alex-\tools\jdk-17.0.20.1+1`, `ANDROID_NDK_HOME=C:\Users\alex-\AppData\Local\Android\Sdk\ndk\26.3.11579264`):

1. **Native ARM64 Library (`cargo ndk -t arm64-v8a -o app/src/main/jniLibs build --lib --features android-app --offline --locked`):**
   - **Succeeded (exit 0)** -> [libharmonia_android.so](file:///d:/harmonia/android/app/src/main/jniLibs/arm64-v8a/libharmonia_android.so) (`375,647,680` bytes).
2. **Gradle Debug APK (`gradle.bat --offline :app:assembleDebug`):**
   - **Succeeded (`BUILD SUCCESSFUL in 36s`)** -> [app-debug.apk](file:///d:/harmonia/android/app/build/outputs/apk/debug/app-debug.apk) (`86,770,839` bytes).
3. **Merged APK Manifest (`aapt2 dump xmltree app-debug.apk --file AndroidManifest.xml`):**
   - Confirmed `dev.harmonia.android.HarmoniaActivity` (`exported=true`, `launchMode=1`/`singleTop`) includes `<intent-filter>` with `android.intent.action.VIEW`, `CATEGORY_DEFAULT`, `CATEGORY_BROWSABLE`, `android:scheme="harmonia"`, and `android:host="pair"`.
   - Confirmed `dev.harmonia.android.QrScannerActivity` (`exported=false`, `screenOrientation=1`/`portrait`) and `dev.harmonia.android.PortraitCaptureActivity` (`exported=false`, `stateNotNeeded=true`, `screenOrientation=1`/`portrait`, `windowSoftInputMode=0x00000003`).
4. **APK Signature (`apksigner verify --verbose --print-certs app-debug.apk`):**
   - **Verifies** (`APK Signature Scheme v2: true`, signer DN `CN=Android Debug`, SHA-256 `0e69fd9b8f0dfce5c912d5c0c9664650ae7ef6b0e79d7f8b5ad436a251732e08`).

---

## 10. Runtime Notes & Next Steps (Awaiting User Authorization)

- **Production Server:** `harmonia.exe` (`PID 24712`, `D:\harmonia\target\debug\harmonia.exe`) remained running untouched throughout all changes.
- **Desktop Executable Lock Note:** `cargo build -p harmonia-desktop --offline --locked` compiled cleanly, while overwriting `D:\harmonia\target\debug\harmonia-desktop.exe` failed at link/copy time (`os error 5` / Access Denied) solely because the user's pre-existing authenticated `harmonia-desktop.exe` (`PID 31844`) is open and locking the `.exe` on disk. Once the running Desktop window is closed, `cargo build -p harmonia-desktop --offline --locked` can write the updated binary cleanly.
- **Phone APK:** Installed APK on `3B15AV01LE500000` was not modified.
- **Ready Upon Authorization:**
  1. Close the running `harmonia-desktop.exe` (`PID 31844`) and run `cargo build -p harmonia-desktop --offline --locked`.
  2. Install [app-debug.apk](file:///d:/harmonia/android/app/build/outputs/apk/debug/app-debug.apk) onto `3B15AV01LE500000` (e.g. `adb -s 3B15AV01LE500000 install -r ...`).
  3. Resume real Pairing v2.1 E2E testing across both the portrait in-app scanner and external-camera `harmonia://pair` deep link.
