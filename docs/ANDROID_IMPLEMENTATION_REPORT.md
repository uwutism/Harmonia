# Harmonia Android — Implementation & Verification Report

Generated at: 2026-11-26  
Workspace root: `D:\harmonia\android\`  
Planning reference: [ANDROID_IMPLEMENTATION_PLAN.md](file:///D:/harmonia/docs/ANDROID_IMPLEMENTATION_PLAN.md)

---

## 1. Honest Component Status Matrix

This report strictly separates functionality verified by live host execution, Android NDK + Gradle multi-ABI APK packaging, and live Android 14 emulator launch/UI testing (`pc_remote_test` AVD, `x86_64`) from hardware-specific features not yet exercised against a live server/device (physical `arm64-v8a` device runtime, hardware camera QR scan, and background audio stream playback).

| Component / Capability | Status | Evidence & Scope |
|---|---|---|
| Standalone `harmonia-android` Cargo workspace (`Cargo.toml`, `Cargo.lock`, `harmonia-shared` integration) | **IMPLEMENTED AND VERIFIED** | Resolves & compiles cleanly both offline (`cargo check --all-targets --offline`, `0` errors, `0` warnings) and cross-compiled for `aarch64-linux-android` via `cargo ndk` without altering root `D:\harmonia\Cargo.toml` or `D:\harmonia\Cargo.lock`. |
| Visual identity (`theme.slint`) — Black Graphite (`#080A0D`..`#202A34`), Vivid Sky Blue (`#55BDF0`..`#8AD9FF`), Selective Liquid Glass | **IMPLEMENTED AND VERIFIED** | Rendered and visually inspected across 18 live Slint mobile UI screenshots (`0` green, `0` neon cyan, `0` purple gradients). |
| Mobile UI architecture (`mobile_app.slint`, 11 custom components & 8 views/sheets, portrait `412×915` & landscape `915×412`) | **IMPLEMENTED AND VERIFIED** | Home, Search, Library (Albums, Artists, Tracks, Sort bar, Album Details, Artist Details), Mini-Player, Expanded Player, Queue Sheet, Devices, Pairing v2.1 Sheet, Track Action Sheet, Confirmation Dialogs, Auth/Offline/Empty states verified visually. |
| Russian default & instant runtime RU ↔ EN localization (`i18n.rs`, `strings.slint`) | **IMPLEMENTED AND VERIFIED** | Russian default (`Locale::Ru`), Russian plural rules tested across `0/1/2/5/11/21/22`, live RU → EN toggle without restart captured visually (`13_settings_ru` vs `14_settings_en`), preference JSON persistence verified. |
| Pairing Delivery Reliability v2.1 client cryptography & state machine (`crypto_v2.rs`, `pairing.rs`) | **IMPLEMENTED AND VERIFIED** | QR validation, X25519 + HKDF-SHA256 + `DeliveryAad` + XChaCha20-Poly1305 token decryption, tampered AAD/ciphertext rejection, retryable `pending`/`401` polling, expiry/`410` & `rejected` handling, Bearer header transport (never URL query), and **strict save-before-ACK** verified via integration test against loopback mock HTTP server. |
| Sealed credential storage (`storage.rs`) — `SealedHostVault` & `MemorySecureStore` | **IMPLEMENTED AND VERIFIED** | XChaCha20-Poly1305 host vault roundtrip, tamper detection (`Corrupted`), clean deletion, zero plaintext tokens in vault or `AppPreferences`. |
| Android Keystore AES-256-GCM implementation (`KeystoreSecureStorage.kt`, `AndroidKeystoreStore`, `bridge.rs` JNI `0.22.4`) | **VERIFIED ON EMULATOR LAUNCH (HARDWARE TEE UNTESTED)** | Kotlin `AndroidKeyStore` AES-256-GCM + `jni 0.22.4` compiled & exercised cleanly on `pc_remote_test` cold startup (`HarmoniaMobileApp` loaded saved credentials cleanly with zero crashes); hardware StrongBox/TEE persistence during pairing remains untested on physical device. |
| HTTP Range streaming & Symphonia probe (`playback.rs`) + authoritative queue/transport state (`PlaybackState`) | **IMPLEMENTED AND VERIFIED** | Loopback `206 Partial Content` Range streaming with `Authorization: Bearer` header only (never `?token=`), multi-window seeking, `401`/`404` handling, live RIFF/WAV Symphonia metadata probe (`44100 Hz`, `2 ch`), queue add/remove/reorder, shuffle, repeat (`Off/All/One`), and seek clamping verified in automated tests. |
| Android foreground audio service (`HarmoniaAudioService.kt`), `MediaSession`, notification controls, JNI callbacks | **COMPILED & PACKAGED (NOT STREAM-TESTED)** | Kotlin `Service` (`foregroundServiceType="mediaPlayback"`) using native `Notification.Builder` + `Notification.MediaStyle()`, `Authorization: Bearer` headers, `MediaSession`, `HarmoniaBridge.kt` JNI calls, and bidirectional `bridge::set_audio_event_callback` wired into `AppController`; compiled & packaged in APK, audio stream playback against a live server not runtime-tested yet. |
| WebSocket real-time sync (`sync.rs`) | **IMPLEMENTED AND VERIFIED** | `ws://`/`wss://` client using `Authorization: Bearer` header (never query string), `RevisionTracker` duplicate & stale-revision suppression, exponential backoff (`1s..15s`), foreground flag pause, and live handshake test verified. |
| Bounded LRU local cache (`cache.rs`) | **IMPLEMENTED AND VERIFIED** | Offline metadata snapshot JSON + bounded artwork disk cache (default 32 MiB cap, deterministic 128 B eviction test passed) + offline Home fallback banner. |
| Camera QR scanner integration (`QrScannerActivity.kt`, `HarmoniaActivity.kt`, `AndroidManifest.xml`) | **ACTIVITY VERIFIED ON EMULATOR (CAMERA UNTESTED)** | `HarmoniaActivity` (`NativeActivity`, edge-to-edge `WindowInsets`, `POST_NOTIFICATIONS` permission flow) verified live on Android 14 emulator; ZXing Embedded (`4.3.0`) `QrScannerActivity` compiled & merged cleanly into APK, physical camera capture not runtime-tested. |
| Android NDK cross-compilation (`libharmonia_android.so`), Gradle APK build (`app-debug.apk`), signature, ELF symbols & emulator launch | **BUILT AND VERIFIED ON EMULATOR** | `cargo ndk -t arm64-v8a -t x86_64 -P 26` built release `.so`s cleanly (with conditional NDK `<27` `__hash_memory` shim for `skia-bindings`), Gradle `8.9` (`JDK 17.0.20.1+1`) packaged `app-debug.apk` (`86,770,839` bytes), `apksigner` & `llvm-nm` verified both ABIs, and `HarmoniaActivity` launched and navigated live on `pc_remote_test` Android 14 (`x86_64`) emulator (`PID 1908`, zero crashes). Physical `arm64-v8a` device runtime not yet tested. |

---

## 2. Scope & Workspace Isolation Compliance

All project modifications are strictly isolated under `D:\harmonia\android\` and `D:\harmonia\docs\android\`:
- Root `D:\harmonia\Cargo.toml` and `D:\harmonia\Cargo.lock` were **not** modified.
- `D:\harmonia\server\`, `D:\harmonia\shared\`, `D:\harmonia\desktop\`, production configs/databases, Tailscale/firewall settings, and the 16 existing Desktop verification screenshots in `D:\harmonia\desktop\docs\screenshots\` remain completely untouched.
- Screenshot verification used a dedicated ephemeral isolated server (`127.0.0.1:18089`, synthetic music & DB in `%LOCALAPPDATA%/...` temp artifact scratch folder) rather than the production server (`100.78.60.25:8083`).

---

## 3. Repository & File Inventory

### 3.1 Rust Core & Mobile Preview (`D:\harmonia\android\`)
- [Cargo.toml](file:///D:/harmonia/android/Cargo.toml) — standalone workspace package (`harmonia-android` `cdylib` + `rlib`, `harmonia-android-preview` binary, pure-Rust `rustls` networking via `harmonia-shared`, zero OpenSSL).
- [build.rs](file:///D:/harmonia/android/build.rs) — Slint UI compiler invocation (`ui/mobile_app.slint`).
- [src/lib.rs](file:///D:/harmonia/android/src/lib.rs) — shared mobile application state controller (`AppController`, `RuntimeState`), live RU/EN synchronization (`apply_locale_to_window`), debounced/generation-guarded search, Home/Library/Album/Artist/Device/Playback wiring, Pairing v2.1 flow orchestration, WebSocket revision loop, artwork decode & LRU cache integration, and `android_main` entry (`#[cfg(all(target_os = "android", feature = "android-app"))]`).
- [src/i18n.rs](file:///D:/harmonia/android/src/i18n.rs) — `Locale::{Ru, En}` (`Ru` default), complete localized UI strings dictionary, Russian `1/2/5` & `11-19` pluralization rules, connection & pairing state formatters, and non-secret `AppPreferences` JSON persistence.
- [src/crypto_v2.rs](file:///D:/harmonia/android/src/crypto_v2.rs) — Security v2 QR validation (`parse_pairing_qr`), `ClientKeyPair` (ephemeral X25519 with explicit `Zeroize`/`Drop`), HKDF-SHA256 key derivation (`harmonia-pairing-v2`), `DeliveryAad`, and XChaCha20-Poly1305 decryption (`decrypt_delivery_token`).
- [src/storage.rs](file:///D:/harmonia/android/src/storage.rs) — `SecureStore` trait (`load_credentials`, `save_credentials`, `clear_credentials`, pending pairing checkpoint vault), `MemorySecureStore` (with fault injection), `SealedHostVault`, and Android TEE wrapper `AndroidKeystoreStore`.
- [src/pairing.rs](file:///D:/harmonia/android/src/pairing.rs) — `PairingController` (`submit_qr`, `attach_capability`, `poll_and_complete`, sealed `PendingPairingRecord` recovery, strict save-before-ACK ordering, expiration/`410`/rejection handling).
- [src/playback.rs](file:///D:/harmonia/android/src/playback.rs) — `HttpRangeMediaSource` (authenticated `Authorization: Bearer` `Range: bytes=...` chunked streaming & `Seek`), `probe_range_stream_metadata` (Symphonia codec probe), `PlaybackState` queue/shuffle/repeat/seek state machine, and platform dispatch.
- [src/sync.rs](file:///D:/harmonia/android/src/sync.rs) — `build_ws_request` (Bearer header auth only), `RevisionTracker` deduplication, exponential reconnect backoff, foreground sleep/wake awareness (`spawn_sync_loop`).
- [src/cache.rs](file:///D:/harmonia/android/src/cache.rs) — `LocalCache` (32 MiB bounded LRU artwork cache + offline `CachedLibrarySnapshot` persistence).
- [src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs) — JNI callers & native entrypoints (`Java_dev_harmonia_android_HarmoniaBridge_nativeOnSafeInsets`, `nativeOnQrScanned`, `nativeOnPlaybackEvent`) plus desktop preview stubs.
- [src/snapshot.rs](file:///D:/harmonia/android/src/snapshot.rs) & [src/bin/android_preview.rs](file:///D:/harmonia/android/src/bin/android_preview.rs) — RGBA→PNG writer and host verification screenshot suite runner (`--verify-screenshots`).
- [tests/android_core_tests.rs](file:///D:/harmonia/android/tests/android_core_tests.rs) — 9 offline/loopback automated unit & integration tests.

### 3.2 Mobile Slint UI (`D:\harmonia\android\ui\`)
- Core tokens & dictionaries: [theme.slint](file:///D:/harmonia/android/ui/theme.slint), [types.slint](file:///D:/harmonia/android/ui/types.slint), [strings.slint](file:///D:/harmonia/android/ui/strings.slint), [mobile_app.slint](file:///D:/harmonia/android/ui/mobile_app.slint)
- Reusable touch components: [icons.slint](file:///D:/harmonia/android/ui/components/icons.slint), [touch_button.slint](file:///D:/harmonia/android/ui/components/touch_button.slint), [touch_input.slint](file:///D:/harmonia/android/ui/components/touch_input.slint), [media_cards.slint](file:///D:/harmonia/android/ui/components/media_cards.slint), [bottom_nav.slint](file:///D:/harmonia/android/ui/components/bottom_nav.slint), [mini_player.slint](file:///D:/harmonia/android/ui/components/mini_player.slint), [glass_overlay.slint](file:///D:/harmonia/android/ui/components/glass_overlay.slint)
- Views & modal sheets: [home_view.slint](file:///D:/harmonia/android/ui/views/home_view.slint), [search_view.slint](file:///D:/harmonia/android/ui/views/search_view.slint), [library_view.slint](file:///D:/harmonia/android/ui/views/library_view.slint), [devices_view.slint](file:///D:/harmonia/android/ui/views/devices_view.slint), [settings_view.slint](file:///D:/harmonia/android/ui/views/settings_view.slint), [player_sheet.slint](file:///D:/harmonia/android/ui/views/player_sheet.slint), [queue_sheet.slint](file:///D:/harmonia/android/ui/views/queue_sheet.slint), [pairing_sheet.slint](file:///D:/harmonia/android/ui/views/pairing_sheet.slint)

### 3.3 Android Gradle & Kotlin Layer (`D:\harmonia\android\`)
- [settings.gradle.kts](file:///D:/harmonia/android/settings.gradle.kts), [build.gradle.kts](file:///D:/harmonia/android/build.gradle.kts), [gradle.properties](file:///D:/harmonia/android/gradle.properties), [gradle-wrapper.properties](file:///D:/harmonia/android/gradle/wrapper/gradle-wrapper.properties), [app/build.gradle.kts](file:///D:/harmonia/android/app/build.gradle.kts) (`AGP 8.5.2`, `Kotlin 2.0.20`, `compileSdk 34`, `minSdk 26`, `ndkVersion 26.3.11579264`, `abiFilters = ["arm64-v8a", "x86_64"]`), [local.properties](file:///D:/harmonia/android/local.properties)
- [AndroidManifest.xml](file:///D:/harmonia/android/app/src/main/AndroidManifest.xml), [styles.xml](file:///D:/harmonia/android/app/src/main/res/values/styles.xml), [strings.xml](file:///D:/harmonia/android/app/src/main/res/values/strings.xml), [network_security_config.xml](file:///D:/harmonia/android/app/src/main/res/xml/network_security_config.xml), [ic_launcher.xml](file:///D:/harmonia/android/app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml)
- [HarmoniaActivity.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt), [HarmoniaBridge.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt), [KeystoreSecureStorage.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/KeystoreSecureStorage.kt), [HarmoniaAudioService.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/HarmoniaAudioService.kt), [QrScannerActivity.kt](file:///D:/harmonia/android/app/src/main/java/dev/harmonia/android/QrScannerActivity.kt)
- **Built Android Artifacts**:
  - Stripped native libraries (inside APK): `lib/arm64-v8a/libharmonia_android.so` (`26,477,016` bytes; unstripped release copy in [jniLibs/arm64-v8a/libharmonia_android.so](file:///D:/harmonia/android/app/src/main/jniLibs/arm64-v8a/libharmonia_android.so): `38,473,680` bytes) and `lib/x86_64/libharmonia_android.so` (`28,871,512` bytes; unstripped release copy in [jniLibs/x86_64/libharmonia_android.so](file:///D:/harmonia/android/app/src/main/jniLibs/x86_64/libharmonia_android.so): `38,369,216` bytes)
  - Debug APK: [app-debug.apk](file:///D:/harmonia/android/app/build/outputs/apk/debug/app-debug.apk) (`86,770,839` bytes)

---

## 4. Security & Pairing v2.1 Verification Notes

- **Observed Existing Desktop Gap**: As documented in [ANDROID_IMPLEMENTATION_PLAN.md](file:///D:/harmonia/docs/ANDROID_IMPLEMENTATION_PLAN.md#L21-L35), `desktop/src/main.rs:1010` currently discards `PairingApproval.delivery_capability`, whereas `server/src/api/pairing.rs` enforces `Authorization: Bearer <delivery_capability>` on both `GET /api/v1/pairing/requests/{id}` and `POST /api/v1/pairing/requests/{id}/ack`. Harmonia Android does **not** weaken server verification and provides an explicit UI handoff field in `PairingSheet` for the 64-hex capability alongside camera/manual QR input.
- **Zero Plaintext Credential Leaks**: REST calls, artwork downloads, HTTP Range stream requests, WebSocket upgrades, and pairing polls/ACKs send bearer credentials/capabilities exclusively in the `Authorization: Bearer` header (verified in tests `pairing_controller_v2_1_header_only_retry_and_save_before_ack`, `http_range_stream_auth_seek_and_symphonia_decode`, `websocket_bearer_auth_and_revision_dedup`, and `HarmoniaAudioService.kt`).
- **Save-before-ACK & Zeroization**: `PairingController` persists decrypted credentials in `SecureStore` **before** issuing `/ack`, aborts `/ack` if storage fails (tested via `MemorySecureStore::set_fail_on_save`), and wipes ephemeral X25519 keys via `Zeroize` / `Drop` plus deleting the sealed pending checkpoint on completion/expiry/rejection.

---

## 5. Verification Command Results

Executed after the final Rust, JNI, Kotlin, and Gradle edits:

1. **Formatting & Static Check (Windows host, offline, sandboxed)**:
   - `cargo fmt --manifest-path D:\harmonia\android\Cargo.toml -- --check` → exit code `0`.
   - `cargo check --manifest-path D:\harmonia\android\Cargo.toml --all-targets --offline` → exit code `0` (`Finished dev profile in 41.35s`).
2. **Unit & Integration Test Suite (`cargo test --manifest-path D:\harmonia\android\Cargo.toml --offline`, executed cleanly after final edit)**:
   - Latest run (`9 passed; 0 failed; 0 ignored`, finished in `0.09s` test execution):
     - `playback_state_queue_reorder_shuffle_repeat_and_seek` — ok
     - `pairing_qr_validation_accepts_v2_and_rejects_invalid_or_expired` — ok
     - `russian_default_plurals_and_locale_persistence` — ok
     - `crypto_v2_delivery_roundtrip_and_aad_ciphertext_rejection` — ok
     - `websocket_bearer_auth_and_revision_dedup` — ok
     - `http_range_stream_auth_seek_and_symphonia_decode` — ok
     - `pairing_controller_v2_1_header_only_retry_and_save_before_ack` — ok
     - `sealed_host_vault_roundtrip_tamper_detection_and_clear` — ok
     - `local_cache_snapshot_and_bounded_lru_eviction` — ok
3. **Android NDK Cross-Compilation (`arm64-v8a` + `x86_64`, API 26, release)**:
   - `cargo ndk -t arm64-v8a -t x86_64 -P 26 -o app\src\main\jniLibs build --release --features "android-app,slint/backend-android-activity-06"` (with command-scoped `JAVA_HOME=C:\Users\alex-\tools\jdk-17.0.20.1+1`, `ANDROID_HOME`/`ANDROID_SDK_ROOT`, `ANDROID_NDK_HOME=...ndk\26.3.11579264`, `ANDROID_PLATFORM=android-34`, `ANDROID_BUILD_TOOLS_VERSION=34.0.0`, `ANDROID_JAR`, `ANDROID_D8_JAR`) → exit code `0` (`1m 40s` `arm64-v8a`, `1m 04s` `x86_64`).
   - Startup `dlopen` fix verified: initial emulator launch surfaced `java.lang.UnsatisfiedLinkError: cannot locate symbol "_ZNSt6__ndk113__hash_memoryEPKvm"` from prebuilt `libskia.a` (built against NDK `>=27` `libc++`). Adding the conditional NDK `<27` shim in `build.rs` + `bridge.rs` eliminated the undefined symbol across both `arm64-v8a` and `x86_64`.
4. **Gradle APK Packaging, Signature, ELF Symbols & Emulator Launch Verification**:
   - `gradle.bat assembleDebug --no-daemon --console=plain` (Gradle `8.9`, command-scoped `JDK 17.0.20.1+1`, `ndkVersion = "26.3.11579264"`) → `BUILD SUCCESSFUL in 12s`.
   - Packaged artifact: `D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk` (`86,770,839` bytes), verified ZIP entries: `lib/arm64-v8a/libharmonia_android.so` (`26,477,016` B), `lib/x86_64/libharmonia_android.so` (`28,871,512` B), `classes.dex` (`6,020,376` B), `classes2.dex` (`26,540` B), `classes3.dex` (`35,084` B), `AndroidManifest.xml` (`8,252` B), `resources.arsc` (`73,752` B).
   - `apksigner.bat verify --print-certs ...app-debug.apk` → verified (`Signer #1 certificate DN: C=US, O=Android, CN=Android Debug`, SHA-256 `0e69fd9b8f0dfce5c912d5c0c9664650ae7ef6b0e79d7f8b5ad436a251732e08`).
   - `llvm-nm.exe -D --defined-only` verified exported dynamic symbols in both `arm64-v8a` and `x86_64` `.so`s (`ANativeActivity_onCreate`, `android_main`, `_ZNSt6__ndk113__hash_memoryEPKvm`, and all 3 `Java_dev_harmonia_android_HarmoniaBridge_nativeOn*` callbacks), and zero undefined `__hash_memory` symbols.
   - Live emulator test (`pc_remote_test`, Android 14 / API 34 `x86_64`, `-gpu swiftshader_indirect`): `adb install -r` succeeded; `am start -W -n dev.harmonia.android/.HarmoniaActivity` reached `COLD` launch (`TotalTime: 1088 ms`), stayed alive at `PID 1908` across touch navigation from Home (`Главная`) to Settings (`Настройки`), rendered Skia GLES + `SkFontMgr` cleanly in `logcat`, and shut down cleanly after capture. Physical `arm64-v8a` device execution, hardware camera QR capture, and audio playback remain untested on hardware.
5. **Isolated Visual Verification Runner (`harmonia-android-preview --verify-screenshots D:\harmonia\docs\android\screenshots` against isolated `127.0.0.1:18089` test server)**:
   - Captured earlier against `harmonia-android-preview` (`18` verified PNG screenshots across portrait `412×915` / landscape `915×412`, RU default + live EN toggle; `.slint` UI layout files remain unchanged since capture).
   - Note on isolated server data (`05_library_artists_ru_portrait_412x915.png`): when indexing synthetic multi-track WAVs on Windows, the unmodified `server` indexer inserted multiple `Arctic Echo` artist entries (`12 исполнителей`); Harmonia Android faithfully renders what `GET /api/v1/artists` returns.

---

## 6. Screenshot Catalog (`D:\harmonia\docs\android\screenshots\`)

- [01_home_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/01_home_ru_portrait_412x915.png) — Home view (RU default, recently played, albums grid, Floating Mini-Player, Bottom Navigation Bar)
- [02_search_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/02_search_ru_portrait_412x915.png) — Live search results (`1 результат`, track result with artwork)
- [03_library_albums_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/03_library_albums_ru_portrait_412x915.png) — Library Albums grid + flickable Sort chips
- [04_album_details_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/04_album_details_ru_portrait_412x915.png) — Album details hero + Play/Shuffle/Queue buttons + tracklist
- [05_library_artists_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/05_library_artists_ru_portrait_412x915.png) — Artists directory
- [06_artist_details_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/06_artist_details_ru_portrait_412x915.png) — Artist details with albums & tracks
- [07_library_tracks_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/07_library_tracks_ru_portrait_412x915.png) — Library tracks with active playing indicator
- [08_player_expanded_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/08_player_expanded_ru_portrait_412x915.png) — Full-screen Expanded Player sheet
- [09_queue_sheet_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/09_queue_sheet_ru_portrait_412x915.png) — Reorderable Queue sheet with Clear confirmation trigger
- [10_devices_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/10_devices_ru_portrait_412x915.png) — Authorized Devices screen (showing both active `Pixel 8 Pro` and revoked `Galaxy Tab Old` seeded via isolated API)
- [11_pairing_scanner_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/11_pairing_scanner_ru_portrait_412x915.png) — Pairing Security v2.1 sheet (Scanner CTA + QR JSON + capability input)
- [12_pairing_waiting_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/12_pairing_waiting_ru_portrait_412x915.png) — Pairing Waiting for Approval state with Request ID
- [13_settings_ru_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/13_settings_ru_portrait_412x915.png) — Settings view (RU, Android Keystore indicator, cache size, disconnect CTA)
- [14_settings_en_live_switch_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/14_settings_en_live_switch_portrait_412x915.png) — Instant runtime switch to English without restart
- [15_auth_error_state_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/15_auth_error_state_portrait_412x915.png) — Semantic error state (`401 Unauthorized`)
- [16_empty_unpaired_home_portrait_412x915.png](file:///D:/harmonia/docs/android/screenshots/16_empty_unpaired_home_portrait_412x915.png) — Unpaired / empty onboarding state
- [17_home_landscape_915x412.png](file:///D:/harmonia/docs/android/screenshots/17_home_landscape_915x412.png) — Landscape Home with left vertical navigation rail
- [18_player_landscape_915x412.png](file:///D:/harmonia/docs/android/screenshots/18_player_landscape_915x412.png) — Landscape two-column Expanded Player

---

## 7. Rebuild, Install & Follow-Up Notes

1. **Rebuild `arm64-v8a` and `x86_64` Native Libraries (`cargo ndk` with command-scoped JDK 17 + Android SDK env)**:
   ```powershell
   Set-Location D:\harmonia\android
   $sdk = "$env:LOCALAPPDATA\Android\Sdk"
   $env:JAVA_HOME = "C:\Users\alex-\tools\jdk-17.0.20.1+1"
   $env:PATH = "$env:JAVA_HOME\bin;$env:PATH"
   $env:ANDROID_HOME = $sdk
   $env:ANDROID_SDK_ROOT = $sdk
   $env:ANDROID_NDK_HOME = "$sdk\ndk\26.3.11579264"
   $env:ANDROID_PLATFORM = "android-34"
   $env:ANDROID_BUILD_TOOLS_VERSION = "34.0.0"
   $env:ANDROID_JAR = "$sdk\platforms\android-34\android.jar"
   $env:ANDROID_D8_JAR = "$sdk\build-tools\34.0.0\lib\d8.jar"
   cargo ndk -t arm64-v8a -t x86_64 -P 26 -o app\src\main\jniLibs build --release --features "android-app,slint/backend-android-activity-06"
   ```
2. **Assemble & Install Debug APK**:
   ```powershell
   $env:JAVA_HOME = "C:\Users\alex-\tools\jdk-17.0.20.1+1"
   $env:PATH = "$env:JAVA_HOME\bin;$env:PATH"
   & "C:\Users\alex-\.gradle\wrapper\dists\gradle-8.9-bin\90cnw93cvbtalezasaz0blq0a\gradle-8.9\bin\gradle.bat" assembleDebug --no-daemon --console=plain
   & "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe" install -r D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk
   ```
3. **Runtime Notes & Follow-Ups**:
   - `D:\harmonia\android\local.properties` sets `sdk.dir` and `ndk.dir`; Gradle `8.9` currently notes `ndk.dir` deprecation (`[CXX5106]`) while still matching `ndkVersion = "26.3.11579264"` in `app/build.gradle.kts`.
   - `harmonia-shared` uses `reqwest 0.13.5` with `rustls-platform-verifier` enabled by default for HTTPS TLS certificate verification; if connecting to HTTPS endpoints on Android (as opposed to LAN HTTP), initialize `rustls-platform-verifier`'s Android Kotlin/Maven component and `init_with_env`/`init_with_refs` in a dedicated follow-up.
   - Desktop Pairing UI follow-up: to display `PairingApproval.delivery_capability` on Harmonia Desktop cleanly so phones can scan or copy it out-of-band without server changes, expose `delivery_capability` in Desktop's approval dialog in a dedicated Desktop follow-up task.
