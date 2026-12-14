# Harmonia — Android QR Scanner Diagnostic Report

**Date:** 2026-11-26  
**Project Root:** `D:\harmonia`  
**Device:** OnePlus `PJZ110` (`3B15AV01LE500000`, Android `17` / SDK `37`, `arm64-v8a`)  
**Status:** **`ROOT CAUSE IDENTIFIED — READ-ONLY DIAGNOSIS COMPLETE (NO SOURCE OR APK CHANGES MADE)`**

> Per restrictions, no source files were edited, no pairing requests were created or approved, no QR secrets/tokens/capabilities were exposed, and the installed APK was untouched.

---

## 1. Executive Summary

Harmonia Android **does** ship an embedded in-app QR scanner (`QrScannerActivity` wrapping `com.journeyapps:zxing-android-embedded:4.3.0`), and it does **not** use an external camera intent or launch a web browser itself.

However, scanning Desktop's Pairing v2.1 QR code opened **`http://100.78.60.25:8083` in the browser (`com.heytap.browser`)** because:

1. **System Camera Link Extraction + JSON Payload URL + Missing Deep Link (`Primary Cause of Browser Redirect`):**
   - Desktop's QR payload encodes a raw JSON string containing `"server_url":"http://100.78.60.25:8083"`.
   - When the phone's **system Camera app (`com.oplus.camera`, Task `#6903`)** scanned the QR code, ColorOS's native QR detector parsed the embedded `http://100.78.60.25:8083` URL substring inside the JSON text and launched **`com.heytap.browser` (`Task #6905`)** via `ACTION_VIEW`.
   - [AndroidManifest.xml](file:///d:/harmonia/android/app/src/main/AndroidManifest.xml) defines **no** deep link or `ACTION_VIEW` `<intent-filter>` (only `MAIN`/`LAUNCHER` on `HarmoniaActivity`), and the QR format is raw JSON rather than a `harmonia://` URI, so external camera scans cannot route to Harmonia.
2. **In-App Scanner UX / Orientation Friction (`Observed in Logcat During Embedded Scanner Runs`):**
   - Live ADB logs confirm Harmonia's in-app `CaptureActivity` (`dev.harmonia.android/com.journeyapps.barcodescanner.CaptureActivity`) **was** launched multiple times (`14:19:02`, `14:20:45`, `14:21:13`, `14:22:33`), yet **0 pairing requests** reached the server (`pairing_requests = 0`, `shared_prefs/` empty) while all **3 Desktop sessions** (`14:17:37`, `14:18:37`, `14:19:27` UTC+7) expired after their 90-second TTL.
   - Merged APK manifest inspection + WindowManager logs prove `CaptureActivity` forces **landscape (`screenOrientation=6` / `sensorLandscape`, `3168x1440`)**, Desktop renders the ~215-byte QR code at a compact **`164×164 px`** against `#F2F5F8` off-white quiet background, and backing out of `CaptureActivity` leaves Rust's `PairingUiStatus::Scanning` without a cancel callback.

---

## 2. In-App QR Scanner Architecture & Navigation Flow

Inspected across [pairing_sheet.slint](file:///d:/harmonia/android/ui/views/pairing_sheet.slint#L159-L189), [android/src/lib.rs](file:///d:/harmonia/android/src/lib.rs#L1778-L1844), [android/src/bridge.rs](file:///d:/harmonia/android/src/bridge.rs#L194-L384), [HarmoniaBridge.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt#L48-L55), and [QrScannerActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt#L1-L55):

1. Tapping **"Сканировать QR-код"** triggers `ui.on_pairing_scan_qr` (`lib.rs:1778`).
2. Rust sets `PairingUiStatus::Scanning`, stores `SCANNED_QR_CALLBACK` (which invokes `ui.set_pairing_qr_json(...)` and `ui.invoke_pairing_submit_qr(...)` via `slint::invoke_from_event_loop`), and calls `bridge::launch_qr_scanner()`.
3. `HarmoniaBridge.launchQrScanner(ctx)` launches `QrScannerActivity` (`Intent.FLAG_ACTIVITY_NEW_TASK`).
4. `QrScannerActivity.onCreate` checks `Manifest.permission.CAMERA` (requesting it if denied), then calls `scanLauncher.launch(options)` using ZXing Embedded `ScanContract` (`desiredBarcodeFormats = ScanOptions.QR_CODE`, `setPrompt("Scan Harmonia Desktop pairing QR")`, `setBeepEnabled(false)`, `setOrientationLocked(false)`).
5. `ScanContract` opens `dev.harmonia.android/com.journeyapps.barcodescanner.CaptureActivity` (`com.google.zxing.client.android.SCAN`) **inside Harmonia's own task and process** (no external camera intent is sent).
6. Upon scan completion, `QrScannerActivity.scanLauncher` calls `HarmoniaBridge.nativeOnQrScanned(contents)` only if `contents` is non-blank, then calls `finish()`.

### Decoder Dependencies & Current Build Check
- [android/app/build.gradle.kts](file:///d:/harmonia/android/app/build.gradle.kts#L121-L122) declares:
  - `com.journeyapps:zxing-android-embedded:4.3.0`
  - `com.google.zxing:core:3.4.1`
- Confirmed present and live-executing inside installed APK `dev.harmonia.android` (`v0.1.0`) via both `aapt2 dump xmltree` on [app-debug.apk](file:///d:/harmonia/android/app/build/outputs/apk/debug/app-debug.apk) and live Android `logcat` (`PID 29358` and `PID 5471`).

---

## 3. QR Payload Format & Intent / Deep-Link Analysis

### Desktop QR Payload Structure (Redacted)
In [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L1175-L1182) (`PairingPayload` in [shared/src/pairing.rs](file:///d:/harmonia/shared/src/pairing.rs#L8-L15)):
```json
{
  "version": 2,
  "server_url": "http://100.78.60.25:8083",
  "pairing_id": "<REDACTED_UUID>",
  "pairing_code": "<REDACTED_64_HEX>",
  "expires_at": "<RFC3339_TIMESTAMP>"
}
```
Rendered via `qrcode::QrCode` SVG in [devices_view.slint](file:///d:/harmonia/desktop/ui/views/devices_view.slint#L210-L225) at `164×164 px` inside a `188×188 px` rectangle with background `#F2F5F8` ([theme.slint:50](file:///d:/harmonia/desktop/ui/theme.slint#L50)).

### Intended Handling vs `AndroidManifest.xml`
- **Intended Handling:** Either the **in-app ZXing scanner** (`QrScannerActivity` -> `CaptureActivity` -> `nativeOnQrScanned`) OR **manual QR JSON paste** (`pairing_paste_qr_label` -> `submit-qr` in [pairing_sheet.slint](file:///d:/harmonia/android/ui/views/pairing_sheet.slint#L171-L189)).
- **`AndroidManifest.xml` Check ([source](file:///d:/harmonia/android/app/src/main/AndroidManifest.xml) + merged APK `aapt2 dump xmltree`):**
  - `dev.harmonia.android.HarmoniaActivity` (`exported=true`, `launchMode=singleTop`): only `android.intent.action.MAIN` + `CATEGORY_LAUNCHER`.
  - `dev.harmonia.android.QrScannerActivity` (`exported=false`): no `<intent-filter>`.
  - `com.journeyapps.barcodescanner.CaptureActivity` (merged from AAR): `screenOrientation=6` (`sensorLandscape`), `clearTaskOnLaunch=true`, `stateNotNeeded=true`, no `<intent-filter>`.
  - **Zero** `ACTION_VIEW` / `CATEGORY_BROWSABLE` / `harmonia://` / `http://` deep-link intent filters exist.

---

## 4. Redacted Device & DB Evidence

### Phone Tasks & Redacted Logcat Findings (`3B15AV01LE500000`)
- **Active recent task stack observed at `14:19:02` and `14:21:35`:**
  - `Task #6902` / `#6906` (`dev.harmonia.android`), **`Task #6903` (`com.oplus.camera`)**, **`Task #6905` (`com.heytap.browser`, `PID 30711`)**, confirming the OnePlus System Camera opened the embedded `http://100.78.60.25:8083` URL in ColorOS Browser.
- **In-app scanner logcat & events (`PID 29358` & `PID 5471`):**
  ```text
  11-26 14:20:45.284 29358 29358 D ActivityThread: ComponentInfo{dev.harmonia.android/com.journeyapps.barcodescanner.CaptureActivity} checkFinished=false 2
  11-26 14:20:55.675 29358 29358 D ActivityClient: activity finished by caller: ... dev.harmonia.android.QrScannerActivity.scanLauncher$lambda$0:23
  11-26 14:21:13.725  2895  5014 I ActivityTaskManager: START u0 {act=com.google.zxing.client.android.SCAN ... cmp=dev.harmonia.android/com.journeyapps.barcodescanner.CaptureActivity ...}
  11-26 14:21:20.201  2895  5011 I ActivityRecordExtImpl: ... com.journeyapps.barcodescanner.CaptureActivity ... mBounds=Rect(0, 0 - 3168, 1440) mDisplayRotation=ROTATION_90
  11-26 14:22:33.606  2895  5034 I wm_create_activity: [...,dev.harmonia.android/com.journeyapps.barcodescanner.CaptureActivity,com.google.zxing.client.android.SCAN,...]
  ```
- **Zero app crashes or `RustStdoutStderr` errors:** `logcat -b crash` shows zero entries after `14:00`. `QrScannerActivity` finished cleanly without sending a pairing request (`shared_prefs/` remained empty).
- **Production DB Pairing Session State (Read-Only Non-Secret Check):**
  - `pairing_sessions`: `3` sessions (`14:17:37`, `14:18:37`, `14:19:27` UTC+7), all **`pending`** and all **now expired** (`90s` TTL ended by `14:20:57` UTC+7).
  - `pairing_requests`: **`0`** (`CaptureActivity` did not deliver any scanned QR payload to the server).

---

## 5. Summary of Root Cause & Contributing Defects

1. **Why scanning opened the browser (`Primary External Camera Cause`):**
   - Pointing the **OnePlus system camera (`com.oplus.camera`)** at a JSON QR code containing `"server_url":"http://100.78.60.25:8083"` causes ColorOS's QR recognizer to match `http://100.78.60.25:8083` as a web URL and open **`com.heytap.browser`**. Harmonia has no `harmonia://` deep-link scheme or `ACTION_VIEW` `<intent-filter>` to intercept system-camera scans.
2. **Why the in-app scanner also failed to complete a scan (`Secondary In-App Defects`):**
   - `CaptureActivity` in the merged manifest forces **landscape orientation (`screenOrientation=6` / `sensorLandscape`)**, rotating the preview (`3168x1440`, `ROTATION_90`), while Desktop renders a dense ~215-byte QR code at just `164×164 px` on `#F2F5F8`, making ZXing `4.3.0` difficult to lock focus and decode when holding the phone upright.
   - `QrScannerActivity.kt:17-24` does not invoke any cancel callback when `result.contents` is null/blank, leaving `PairingUiStatus::Scanning` active when backing out of the scanner.

---

## 6. Relevant Source Files

- [android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt) (`CaptureActivity` launch, landscape behavior, silent cancel)
- [android/app/src/main/AndroidManifest.xml](file:///d:/harmonia/android/app/src/main/AndroidManifest.xml) (no `ACTION_VIEW` / `harmonia://` deep link; `CaptureActivity` inherits `screenOrientation=6`)
- [android/app/build.gradle.kts](file:///d:/harmonia/android/app/build.gradle.kts#L121-L122) (`zxing-android-embedded:4.3.0` dependency)
- [android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt#L48-L55) (`launchQrScanner` + `nativeOnQrScanned`)
- [android/src/lib.rs](file:///d:/harmonia/android/src/lib.rs#L1778-L1800) (`on_pairing_scan_qr` & `SCANNED_QR_CALLBACK`)
- [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L1175-L1182) & [desktop/ui/views/devices_view.slint](file:///d:/harmonia/desktop/ui/views/devices_view.slint#L210-L225) (plain JSON with raw `http://` URL rendered at `164×164 px` on `#F2F5F8`)

---

## 7. Safest Proposed Fix *(Awaiting User Authorization — Not Implemented)*

1. **Switch QR Payload Envelope to `harmonia://pair?...` Deep Link + Support Both Formats in Clients:**
   - Encode Desktop's `PairingPayload` using a custom `harmonia://` URI (e.g. `harmonia://pair?payload=<base64url(json)>` — zero bearer tokens or delivery capabilities are ever in the QR, only the 90s ephemeral session fields) so **system cameras no longer match `http://...` inside JSON as a browser webpage**.
   - Register `<intent-filter>` (`ACTION_VIEW`, `BROWSABLE`, `android:scheme="harmonia"`, `android:host="pair"`) on [HarmoniaActivity](file:///d:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt) (`onCreate` / `onNewIntent`), delivering scanned `harmonia://pair?...` URIs straight into `HarmoniaBridge.nativeOnQrScanned`.
   - Keep `crypto_v2::parse_pairing_qr` accepting **both** `harmonia://pair?...` and raw v2 JSON for full compatibility (including manual paste).
2. **Fix In-App Scanner Orientation, Cancel Handling & Desktop QR Readability:**
   - Subclass `PortraitCaptureActivity : CaptureActivity()` (or override `CaptureActivity` `screenOrientation="portrait"` via manifest `tools:replace`) and set `setOrientationLocked(true)` + `captureActivity = PortraitCaptureActivity::class.java` in `QrScannerActivity.kt` so scanning works naturally upright.
   - Add a `nativeOnQrScanCancelled()` callback in `QrScannerActivity.kt` when `result.contents` is null/blank so `PairingUiStatus::Scanning` clears cleanly on exit.
   - Enlarge Desktop's QR container in [devices_view.slint](file:///d:/harmonia/desktop/ui/views/devices_view.slint#L210-L225) (`164px` -> `224px` inside `248px` `#FFFFFF` quiet border) so ZXing decodes instantaneously.

**Note on current sessions:** All 3 prior pairing sessions (`#1`–`#3`) have expired (`expires_at <= 14:20:57` UTC+7), so once authorized (or when re-testing), Desktop will need a new **"Создать QR-код"** click.

**Diagnosis complete — stopped cleanly and awaiting user authorization before making any edits.**
