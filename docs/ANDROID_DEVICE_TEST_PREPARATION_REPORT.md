# Harmonia — Android Build Environment and Device Readiness Report

**Date:** 2026-11-26  
**Project Root:** `D:\harmonia`  
**Status:** **`DEVICE NOT CONNECTED`**  

> The Android debug APK compiled cleanly from current source and passed signature, manifest, and permission checks (`READY FOR DEVICE INSTALLATION` from a build standpoint), but **no Android device or emulator is attached via ADB**, so installation and hardware runtime verification remain pending user connection and explicit authorization.

---

## 1. Environment Diagnosis & SDK / JDK / NDK Status

All checks were performed read-only without installing, downloading, updating, or modifying global tools.

| Component | Default Shell / PATH State | Project Discovery / Installed Location | Version / Notes |
|---|---|---|---|
| **Java / `javac` (PATH)** | `C:\Program Files\Common Files\Oracle\Java\javapath\java.exe`, `javac.exe` | **JDK 27** (`27+35-2325`) | Incompatible with Android SDK `d8` build-tools 34 unless overridden by JDK 17. |
| **`JAVA_HOME` (Compatible)** | Unset in default shell env | `C:\Users\alex-\tools\jdk-17.0.20.1+1` | Auto-discovered by `android/scripts/android-env.ps1` and `android/app/build.gradle.kts` (`discoverCompatibleJavaHome`, JDK 17–20). |
| **Android SDK (`ANDROID_HOME` / `ANDROID_SDK_ROOT`)** | Unset in default shell env | `C:\Users\alex-\AppData\Local\Android\Sdk` | Configured in `android/local.properties` (`sdk.dir`) and auto-discovered by `android-env.ps1`, `android/build.rs`, and `build.gradle.kts`. |
| **Android NDK (`ANDROID_NDK_HOME`)** | Unset in default shell env | `C:\Users\alex-\AppData\Local\Android\Sdk\ndk\26.3.11579264` | Configured in `local.properties` (`ndk.dir`) and `build.gradle.kts` (`ndkVersion = "26.3.11579264"`). |
| **Installed SDK Platforms & Build-Tools** | — | `platforms\android-34` (`android.jar`), `build-tools\34.0.0` (`aapt`, `aapt2`, `apksigner`, `zipalign`) | Matches `compileSdk = 34` and `targetSdk = 34` (`minSdk = 26`). |
| **NDK Host Toolchain** | — | `ndk\26.3.11579264\toolchains\llvm\prebuilt\windows-x86_64\bin` | Uses LLVM NDK toolchain: `aarch64-linux-android26-clang(.cmd)`, `aarch64-linux-android26-clang++(.cmd)`, and `llvm-ar.exe`. Legacy GNU binutils `aarch64-linux-android-ar` is not present (not required by `cargo-ndk 4.1.2` + NDK r26 LLVM). |
| **Rust & Targets** | Installed in default toolchain | `rustc 1.100.0` (`2026-11-09`), `cargo 1.100.0` (`2026-11-05`) | Installed targets: `aarch64-linux-android`, `x86_64-linux-android`, `x86_64-pc-windows-gnu`. |
| **`cargo-ndk`** | Installed on PATH | `cargo-ndk 4.1.2` | Functional. |
| **Gradle Wrapper / CLI** | `where.exe gradle` not found; no `gradlew` / `gradlew.bat` in `D:\harmonia\android` | `C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat` (`gradle/wrapper/gradle-wrapper.properties` references `gradle-8.9-bin.zip`) | Cached offline under `~/.gradle/wrapper/dists`. Wrapper bootstrap scripts (`gradlew` / `gradlew.bat`) are absent from `D:\harmonia\android/`. |
| **AGP & Kotlin** | — | `android/build.gradle.kts` | Android Gradle Plugin `8.5.2`, Kotlin Android plugin `2.0.20`. |
| **ADB** | `where.exe adb` not found on PATH | `C:\Users\alex-\AppData\Local\Android\Sdk\platform-tools\adb.exe` | `Android Debug Bridge version 1.0.41` (`Version 37.0.1-15733141`). |

### Configuration Inspection Summary
- `android/Cargo.toml`: `android-app = ["dep:ndk-context", "slint/backend-android-activity-06"]` (default feature list empty so host builds stay clean).
- `android/build.rs`: Automatically discovers NDK dir (`ANDROID_NDK_HOME`, `ANDROID_NDK_ROOT`, `ANDROID_NDK`, `local.properties`, SDK `ndk/*`) and emits `harmonia_ndk_hash_memory_shim` when NDK major `< 27` (applies to NDK 26).
- `android/scripts/android-env.ps1`: Successfully resolves JDK 17, `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_NDK_HOME`, and `ANDROID_JAR` without hardcoding user-specific paths.
- `android/app/build.gradle.kts`: Exports discovered SDK/NDK/JDK 17 env into `cargoNdkDebug` / `cargoNdkRelease` (default ABI `arm64-v8a`, `--lib --features android-app --offline --locked`), wired into `mergeDebugJniLibFolders`.

---

## 2. Current Client Source Verification (Read-Only Audit)

All checks below reflect direct inspection of current `D:\harmonia\shared\` and `D:\harmonia\android\` sources with **zero source modifications**:

1. **Shared Models & `artist_ids` Compatibility:**
   - `shared/src/models.rs` defines `Track` with `#[serde(default)] pub artist_ids: Vec<Uuid>`.
   - `android/Cargo.toml` depends on `harmonia-shared = { path = "../shared" }`, so Android deserializes payloads both with and without `artist_ids`.
   - **Observed Gap (No Source Edit Applied):** `android/src/lib.rs` does not yet read `track.artist_ids` in `artist_name_for_track`, `artist_id_for_track`, or artist detail filtering (still derives track artist from `track.album_id -> album.album_artist_id`). Compilation albums / featured artists rely on `album_artist_id` until client resolution is wired to `track.artist_ids`.
2. **Pairing v2.1 Crypto & Delivery Capability Handling:**
   - `android/src/crypto_v2.rs` validates QR payload (`version == 2`, `http://` scheme, 64-hex `pairing_code`, non-expired `expires_at`), derives `X25519` shared secret, expands via `HKDF-SHA256`, decrypts via `XChaCha20-Poly1305` with canonical `DeliveryAad`, zeroizes `ClientKeyPair` on drop, and redacts secret bytes in `Debug`.
   - `android/src/pairing.rs` seals `PendingPairingRecord` via `SecureStore` (`KeystoreSecureStorage` AES-256-GCM), polls `GET /api/v1/pairing/requests/{id}` with `Authorization: Bearer <delivery_capability>` header only, checks expiration, persists `StoredCredentials` **strictly before** sending `POST /api/v1/pairing/requests/{id}/ack`, and clears pending pairing state afterwards.
   - `android/ui/views/pairing_sheet.slint` provides QR scan, pasted QR fallback, and manual 64-hex capability input (`capability-hex`) + poll/retry/reset controls.
3. **Bearer Authentication & HTTPS/WSS Rejection:**
   - All API calls (`harmonia-shared::ApiClient`), WebSocket upgrades (`android/src/sync.rs::build_ws_request`), track streams (`HarmoniaAudioService.kt`), and artwork requests (`lib.rs`, `HarmoniaAudioService.kt`) pass tokens exclusively in `Authorization: Bearer <token>` HTTP headers.
   - `https://` and `wss://` URLs are explicitly rejected without silent downgrade in `crypto_v2::parse_pairing_qr`, `sync::build_ws_request`, `lib::validate_plain_http_url` (with localized RU/EN `unsupported_tls_message`), and `HarmoniaAudioService::startStreamWorker`. Cleartext HTTP over Tailscale/LAN is permitted via `android/app/src/main/res/xml/network_security_config.xml` (`cleartextTrafficPermitted="true"`).
4. **Background Playback Service, MediaSession & Notification Controls:**
   - `HarmoniaBridge.kt` and `bridge.rs` cache a long-lived `ApplicationContext` (`Global<JObject<'static>>`) initialized in both `HarmoniaActivity.onCreate` and `HarmoniaAudioService.onCreate` so callbacks survive `NativeActivity` pause/destruction.
   - `HarmoniaAudioService.kt` runs `MediaPlayer` setup (`setDataSource` with `Authorization: Bearer` headers, `prepareAsync`) and controls on a dedicated `HandlerThread("HarmoniaAudioWorker")` guarded by atomic `streamGeneration`, handles audio focus (`AUDIOFOCUS_GAIN` / transient duck / pause), fetches `EXTRA_ARTWORK_URL` with `Authorization: Bearer` on an `ExecutorService` thread into `MediaMetadata.METADATA_KEY_ALBUM_ART` and notification `setLargeIcon(...)` without breaking playback on artwork errors, and exposes MediaSession / notification `Prev` / `Play-Pause` / `Next` controls.
   - `android/src/lib.rs::handle_platform_playback_event` advances queue (`next_track()`, `prev_track()`, `dispatch_play`) directly in Rust before scheduling non-blocking `slint::invoke_from_event_loop` UI updates. Redundant concurrent `symphonia` 64 KiB stream probing has been removed from `dispatch_play`.
5. **WebSocket Cancellation, Reconnection & WindowInsets Lifecycle:**
   - `android/src/sync.rs::WsSyncHandle` cancels existing loops immediately via `tokio::sync::watch` + `AbortHandle`s on `stop()`/`restart()` (called from `disconnect`, `on_test_connection`, and `start_ws_sync`) and uses bounded exponential backoff (`1s`..`15s cap`) plus monotonic 64-key `RevisionTracker`.
   - `HarmoniaActivity.kt` forwards `onStart`/`onResume`/`onStop` to `HarmoniaBridge.nativeOnForegroundChanged` -> `AppController::on_lifecycle_changed` (`set_foreground`), and dynamically delivers `WindowInsets` (`systemBars | displayCutout`) to `HarmoniaBridge.nativeOnSafeInsets` -> `INSETS_CALLBACK` -> Slint `inset_*`.
6. **Secrets & Logs Audit:**
   - Verified no hardcoded Tailscale IPs (`100.78.60.25`), bearer tokens (`hrm_*`), `?token=` query params, or secret logging (`Log.` / `println!` / `eprintln!`) exist in `android/src/`, `android/app/src/main/java/`, `android/app/src/main/res/`, `android/ui/`, or packaged `assets/`. `StoredCredentials` redacts `bearer_token` in `Debug` and zeroizes on drop.

---

## 3. Build Results, Exact Commands & APK Inspection

### Commands Executed (All Strictly Offline & Locked)
1. **NDK Native Library Build (arm64-v8a):**
   ```powershell
   .\scripts\android-env.ps1 cargo ndk -t arm64-v8a build --lib --features android-app --offline --locked
   ```
   - **Result:** Exit `0` (`Finished 'dev' profile [unoptimized + debuginfo] target(s) in 3m 15s`).
   - Compiled `i-slint-backend-android-activity v1.19.1`, `i-slint-renderer-skia v1.19.1`, `harmonia-shared`, and `harmonia-android`.
2. **Gradle Debug APK Build (Auto-running `:app:cargoNdkDebug` + Resource/DEX/Packaging):**
   ```powershell
   .\scripts\android-env.ps1 cmd /c "C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat --offline :app:assembleDebug"
   ```
   - **Result:** Exit `0` (`BUILD SUCCESSFUL in 44s`, `37 actionable tasks: 7 executed, 30 up-to-date`).
   - `:app:cargoNdkDebug` built and copied `arm64-v8a/libharmonia_android.so` into `D:\harmonia\android\app\src\main\jniLibs`, `:app:mergeDebugJniLibFolders`, `:app:stripDebugDebugSymbols`, and `:app:packageDebug` generated the current signed APK cleanly.

### Resulting APK Verification Metadata

| Property | Verified Value |
|---|---|
| **Exact Path** | `D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk` |
| **File Size** | `86,770,839` bytes (`~82.75 MiB`) |
| **Build Timestamp** | `2026-11-26 13:43:14` (built from current source; replaced prior `06:30:59` build cleanly) |
| **Package Name (`applicationId`)** | `dev.harmonia.android` |
| **Version Code / Version Name** | `1` / `0.1.0` |
| **Min SDK / Target SDK / Compile SDK** | `26` (Android 8.0) / `34` (Android 14) / `34` |
| **Launchable Activity** | `dev.harmonia.android.HarmoniaActivity` (`android.app.lib_name = harmonia_android`) |
| **ABIs Inside APK (`native-code`)** | `arm64-v8a` (`lib/arm64-v8a/libharmonia_android.so`: `50,907,272` bytes stripped inside APK; `375,667,440` bytes unstripped in `jniLibs\arm64-v8a` @ `13:42:11`) and `x86_64` (`lib/x86_64/libharmonia_android.so`: `28,871,512` bytes inside APK from pre-existing `jniLibs\x86_64` @ `06:30:18` — **stale** for `x86_64` emulators; fresh for real `arm64-v8a` phones). |
| **Debug Signature (`apksigner verify`)** | `Verifies` — APK Signature Scheme v2: `true`; Signer #1 DN: `C=US, O=Android, CN=Android Debug` (RSA 2048); Cert SHA-256: `0e69fd9b8f0dfce5c912d5c0c9664650ae7ef6b0e79d7f8b5ad436a251732e08`. |
| **Declared Permissions (`aapt2 dump permissions`)** | `INTERNET`, `ACCESS_NETWORK_STATE`, `CAMERA` (`hardware.camera` optional), `WAKE_LOCK`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `POST_NOTIFICATIONS`, `dev.harmonia.android.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION`. |

---

## 4. ADB Device Readiness

Executed:
```powershell
& "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe" devices -l
```
- **Daemon:** Started cleanly on `tcp:5037`.
- **Connected Devices:** **None (`List of devices attached` is empty).**
- **Consequence:** Live hardware device details (model, manufacturer, OS/API level, ABI, storage, USB debugging authorization) cannot yet be read.

---

## 5. Runtime Device Test Plan *(Proposed — Not Yet Executed)*

Once an `arm64-v8a` Android device (Android 8.0+ / API 26+) is connected via USB debugging or wireless ADB and user authorization is given:

1. **ADB Verification & APK Installation:**
   - Verify authorized `arm64-v8a` device via `adb devices -l` and inspect read-only props (`ro.product.model`, `ro.product.manufacturer`, `ro.build.version.release`, `ro.build.version.sdk`, `ro.product.cpu.abi`, free `/data` space).
   - Install APK cleanly: `adb install -r D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk`.
2. **First Launch & Localization:**
   - Launch Harmonia (`dev.harmonia.android/.HarmoniaActivity`); grant notification permission when prompted (Android 13+).
   - Confirm Russian (`ru`) default UI, check Settings language toggle (`Русский` / `English`), verify status bar / navigation bar / cutout safe-area insets render cleanly across portrait/rotation.
3. **Tailscale Server Connection (`100.78.60.25:8083`) & URL Scheme Validation:**
   - Confirm device Tailscale VPN is active and can reach `100.78.60.25:8083`.
   - Enter `https://100.78.60.25:8083` in Settings as negative test -> verify immediate localized rejection without downgrading to HTTP.
   - Enter `http://100.78.60.25:8083` cleanly (wait to connect via Pairing v2.1 flow below; never enter static tokens in chat or URL query strings).
4. **Pairing v2.1 Full End-to-End Flow (`Desktop -> Server -> Android`):**
   - On Harmonia Desktop (`Devices & Pairing`), confirm **Advertised Server URL for QR** is set to `http://100.78.60.25:8083` (verify loopback URL warns/blocks if `127.0.0.1`), click **Start Pairing** to generate v2 QR.
   - On Android, open Pairing sheet (`Connect` / `Devices`), scan QR via `QrScannerActivity` (or paste QR JSON locally), enter device name, submit -> confirm Android transitions to **Waiting for Approval**.
   - On Desktop, inspect Pending Requests list -> click **Approve** -> verify dedicated Delivery Capability UI displays 64-hex capability + live `MM:SS` countdown.
   - Enter the 64-hex capability manually on Android (`capability-hex`) and tap Poll -> verify Android receives encrypted payload, unseals via X25519+HKDF+XChaCha20-Poly1305, persists token in Android Keystore, sends `POST .../ack`, closes Pairing sheet, and transitions to Connected.
5. **Capability Expiry & Authorization Enforcement:**
   - Trigger a second pairing request, wait past `delivery_expires_at` (`120s` window) -> verify Desktop clears displayed capability automatically on expiry and Android polling reports expired status cleanly (`410`).
   - Verify non-matching / malformed capability is rejected cleanly (`401` / format error) without corrupting stored credentials.
6. **Bearer Authentication & Device Permissions:**
   - Verify library loads in authenticated session while Desktop shows the newly paired device under Authorized Devices (`devices`).
   - Disconnect (`Settings -> Disconnect`), verify Keystore credentials clear and WS stops cleanly; re-pair before playback tests.
   - Verify Android device holds read-only library/playback access (no write/admin mutations or unintended permissions requested).
7. **Library, Search, Artists, Albums, Tracks & Artwork:**
   - Browse Albums, Artists, Tracks, Home Recently Added / Recently Played; check Unicode/Cyrillic search (`Search` tab) and verify cached offline results persist when airplane mode/network drops.
   - Check multi-artist/compilation tracks behavior honestly against current album-artist resolution (note `artist_ids` UI support is not yet implemented on Android).
   - Check clear-cache action and bounded artwork loading in `Settings`.
8. **Streaming, Seeking & Queue Progression:**
   - Stream `FLAC`, `MP3`, `M4A/AAC`, `OGG`, `WAV` tracks cleanly over `http://100.78.60.25:8083/api/v1/stream/{id}`.
   - Seek forward/backward across track scrub bar -> confirm smooth HTTP Range recovery without duplicate stream error banners.
   - Enqueue multiple tracks, toggle Shuffle and Repeat (`Off` / `One` / `All`), skip Prev/Next, and verify automatic progression at track completion.
9. **Background Playback & Lock-Screen Controls:**
   - Background the app (Home button), turn screen off, and swipe `HarmoniaActivity` from Recents -> confirm audio continues smoothly via `HarmoniaAudioService`.
   - Exercise Play, Pause, Next, and Previous from lock screen / media notification shade with `HarmoniaActivity` closed/recreated -> confirm queue advances reliably and recreated Activity immediately reflects current track, elapsed time, and play/pause state.
10. **MediaSession Metadata & Audio Focus:**
    - Inspect lock screen / notification artwork bitmap (`EXTRA_ARTWORK_URL`) and title/artist/album/duration metadata.
    - Trigger transient interruption (alarm/call/assistant audio focus loss) and unplug/disconnect Bluetooth/headphones -> confirm expected pause/duck/resume behavior.
11. **WebSocket Live Sync & Background/Foreground Lifecycle:**
    - With Android connected and on screen, trigger a server library rescan or file addition -> verify Android auto-refreshes revision and catalog cleanly without UI freeze.
    - Move Android to background (`onStop` -> `set_foreground(false)`) and return (`onStart`/`onResume` -> `set_foreground(true)`) -> verify WS suspends in background and resumes on foreground return without orphan tasks.
12. **Network Interruption & Recovery:**
    - Toggle Wi-Fi/Tailscale off briefly during playback and idle WS -> verify WS reconnects cleanly with backoff upon network return without duplicating connections (`disconnect` / `Test Connection` cycles stay single-instance).

---

## 6. Missing Prerequisites, Caveats & Executed vs Proposed Distinction

### Executed & Verified in This Task
- **Environment & source audit:** Verified all SDK/NDK/JDK/Rust/Gradle/ADB paths and current `android/` + `shared/` sources (`No source code modified`).
- **Offline NDK & Debug APK build:** Built fresh `arm64-v8a` `libharmonia_android.so` and signed `app-debug.apk` cleanly (`cargo ndk` + `gradle --offline :app:assembleDebug`).
- **APK binary inspection:** Verified `aapt2` metadata/permissions, ZIP native libraries, and `apksigner` v2 debug signature.
- **ADB probe:** Verified ADB `37.0.1-15733141` runs cleanly (`0 devices` attached).

### Not Executed / Missing Prerequisites
- **No ADB-connected Android device or emulator** is currently present (`adb devices -l` empty).
- **Real device runtime execution (all 12 manual test flows in Section 5):** Not executed; awaiting device connection and user authorization.
- **Minor non-blocking environment / packaging caveats observed:**
  1. `JAVA_HOME` (JDK 17), `ANDROID_HOME`, `adb`, and `gradle` are not on default global `PATH`/env (handled reliably via `android/scripts/android-env.ps1` and `build.gradle.kts`, and Gradle wrapper scripts `gradlew`/`gradlew.bat` are not committed).
  2. `android/app/src/main/jniLibs/x86_64/libharmonia_android.so` (`06:30:18`) was not rebuilt because Phase 3 targeted `-t arm64-v8a`; testing on an `x86_64` emulator later requires `-Pharmonia.abis=arm64-v8a,x86_64` (or `arm64-v8a` device testing directly uses the freshly built `arm64-v8a` binary).
  3. `android/src/lib.rs` does not yet map `track.artist_ids` into artist views (wire field `#[serde(default)] artist_ids` in `harmonia-shared` deserializes safely without errors).

---

## 7. Exact Next Steps (Awaiting User Authorization)

1. Connect an `arm64-v8a` Android phone (Android 8.0+ / API 26+) with **USB Debugging** enabled (or start an `arm64-v8a` emulator), accept the RSA debugging prompt on the phone, and confirm active Tailscale access to `100.78.60.25:8083`.
2. Explicitly authorize device installation (`adb install -r D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk`) and launch/live verification against the prepared test plan.
3. If an `x86_64` emulator is used instead of a physical `arm64-v8a` phone, rebuild both ABIs cleanly before installation (`.\scripts\android-env.ps1 cmd /c "C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat --offline -Pharmonia.abis=arm64-v8a,x86_64 :app:assembleDebug"`).
