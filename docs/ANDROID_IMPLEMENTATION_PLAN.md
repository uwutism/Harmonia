# Harmonia Android — Implementation Plan

Generated after source-level inspection of the workspace (`Cargo.toml`, `shared/`, `server/`, `desktop/`, `docs/`) and local Android build environment.

---

## 1. Existing Workspace & Protocol Audit

### 1.1 Reusable Workspace Assets
- **`harmonia-shared` (`D:\harmonia\shared\`)**: Provides `ApiClient`, `SharedError`, core models (`Artist`, `Album`, `Track`, `LibraryStatus`, `LibraryInfo`, `LibraryCounts`, `Event`, `TrackWithArtists`), and Pairing v2.1 structs (`PairingPayload`, `PairingSession`, `PairingRequest`, `PendingPairingRequest`, `Device`, `PairingApproval`, `DeliveryAck`, `EncryptedDelivery`).
- **TLS / Networking Compatibility**: `Cargo.lock` resolves `harmonia-shared`'s `reqwest 0.13.5` with pure-Rust `rustls`, `tokio-rustls`, `rustls-platform-verifier`, and `rustls-platform-verifier-android`. No C OpenSSL cross-compilation is needed for Android. HTTPS requires calling `rustls_platform_verifier::android::init_hosted` with the Android `Context` before TLS requests; HTTP over Tailscale (`100.x.y.z:8083`) or loopback works directly.
- **Audio Formats & Range Streaming (`server/src/api/mod.rs`, `server/src/audio/streaming.rs`)**:
  - `/api/v1/stream/{track_id}` validates static or device bearer auth (`Authorization: Bearer <token>` header or `?token=`), parses `Range: bytes=...`, and streams 256 KiB chunks with `206 Partial Content`, `Content-Range`, `Accept-Ranges: bytes`, and MIME types (`flac`, `mp3`, `wav`, `aac`, `m4a`, `ogg`, `opus`).
  - Harmonia Android uses authenticated `Authorization: Bearer <token>` headers rather than `?token=` query strings for REST/HTTP Range requests and artwork downloads.
- **Artwork & Search Endpoints (`server/src/api/mod.rs`)**:
  - `/api/v1/artwork/{album_id}` serves **album cover art only** (no dedicated artist image endpoint exists). Client views show album art on `Album` rows/details and derive primary album art for `Artist` rows when available, falling back cleanly to geometric vector icons.
  - `/api/v1/search?q=...` returns `Vec<Track>`; client filters albums and artists locally from loaded/cached library data alongside server track search results.
- **WebSocket Sync (`server/src/api/mod.rs:563`)**:
  - `/api/v1/ws` emits `{"type":"hello","revision":<n>}` on connect followed by JSON `Event` messages (`library.updated`, `album.*`, `artist.*`, `track.*`, etc.).

### 1.2 Observed Pairing v2.1 Protocol Inconsistency (Documented Before Coding)
Inspection of `server/src/api/pairing.rs`, `desktop/src/main.rs`, and `docs/PAIRING_DELIVERY_RELIABILITY_REPORT.md` confirms a crucial contract constraint:

1. Phone submits `POST /api/v1/pairing/requests` with `PairingRequest { pairing_id, pairing_code, device_name, device_type, public_key }` and receives `{ "id": "<request-id>", "status": "pending" }`. No capability exists yet.
2. Desktop calls `POST /api/v1/pairing/requests/{id}/approve`. The server generates a random 256-bit `delivery_capability`, stores only its SHA-256 hash (`delivery_capability_hash`), encrypts the bearer token (`X25519` + `HKDF-SHA256` + `XChaCha20-Poly1305` with `DeliveryAad`), and returns `PairingApproval { device_id, status, delivery_capability, delivery_expires_at }` **exclusively in Desktop's approve HTTP response**.
3. Server endpoints `GET /api/v1/pairing/requests/{id}` (poll) and `POST /api/v1/pairing/requests/{id}/ack` **both enforce `Authorization: Bearer <delivery_capability>`** (`capability_from_header` + `validate_delivery_capability`), returning `401 invalid delivery capability` when `delivery_capability_hash IS NULL` (`pending`) or whenever the capability is absent/mismatched.
4. **Gap in existing Desktop UI (`desktop/src/main.rs:1010`)**:
   ```rust
   let _ = client.approve_pairing_request(&id).await;
   ```
   Desktop currently drops `PairingApproval.delivery_capability` instead of displaying it as an out-of-band approval code / second QR handoff. Because `server/` and existing Desktop UI must not be modified in this task, Android cannot bypass `delivery_capability` during polling without modifying the server.

**Android Design Resolution (100% Protocol Compliant)**:
- Android implements **exact Pairing Delivery Reliability v2.1** (`X25519`, `HKDF-SHA256` `info="harmonia-pairing-v2\0{req_id}\0{dev_id}"`, 16-byte salt, 24-byte nonce `XChaCha20-Poly1305`, exact `DeliveryAad` byte layout).
- After `POST /api/v1/pairing/requests`, Android moves into `AwaitingApprovalAndCapability`, lets the user scan/paste the one-time approval `delivery_capability` issued by Desktop (or triggers polling once `delivery_capability` is provided), handles `401` / `404` / `409` / `410` (`expired`) cleanly, decrypts the ciphertext, persists the decrypted bearer token in Android Keystore-backed secure storage **before** calling `POST /api/v1/pairing/requests/{id}/ack`, and zeroizes ephemeral pairing secrets afterward.

---

## 2. Android Build Environment Audit

| Component | Status | Observed Version / Details |
|---|---|---|
| Rust toolchain | Installed | `rustc 1.100.0`, `cargo 1.100.0` (`stable-x86_64-pc-windows-gnu` active) |
| Rust Android targets | **Missing** | Only `x86_64-pc-windows-gnu` installed; `aarch64-linux-android` not installed |
| Cargo Android tools | **Missing** | `cargo-ndk` and `cargo-apk` not installed |
| Android SDK | Partially installed | `platforms/android-34`, `build-tools/34.0.0`, `cmdline-tools/latest`, `platform-tools/adb.exe`, `system-images/android-34` at `C:\Users\alex-\AppData\Local\Android\Sdk` |
| Android NDK | **Missing** | `Sdk\ndk` directory is empty; `ANDROID_NDK_HOME` unset |
| JDK | Installed (version mismatch note) | `C:\Program Files\Java\jdk-27` (`java 27`); Gradle `8.9-bin` + AGP `8.5.2` typically expect JDK 17/21 |
| Slint Android crate | Not in offline cache | `slint 1.19.1` supports `backend-android-activity-06` (`target_os = "android"`), but `i-slint-backend-android-activity-1.19.1` is absent from local `.cargo/registry/cache` |
| Cached local Gradle libs | Partially cached | AGP `8.5.2`, Kotlin `2.0.20`, `com.google.zxing:core:3.4.1`, `androidx.core-ktx:1.13.1`, `androidx.activity-ktx:1.9.2`, `androidx.lifecycle-runtime-ktx:2.8.6` |
| Cached local Cargo crates | Offline ready for host/logic | `slint 1.19.1`, `x25519-dalek 3.0.0`, `chacha20poly1305 0.11.0`, `hkdf 0.13.0`, `sha2 0.11.1`, `hex 0.4.3`, `rand 0.10.4`, `tokio 1.54.1`, `tokio-tungstenite 0.29.0`, `symphonia 0.5.5`, `cpal 0.18.2`, `image 0.25.10`, `jni 0.22.4`, `ndk 0.9.0`, `android-activity 0.6.1` |

Because downloading/installing NDK, Rust targets, or crates without authorization is prohibited, the crate uses a clean split:
1. **Standalone Android workspace (`D:\harmonia\android\Cargo.toml`)** depending on `harmonia-shared = { path = "../shared" }` without mutating root `Cargo.toml` / `Cargo.lock`.
2. **Real `android-app` feature gate** (`slint/backend-android-activity-06`, `cdylib` `android_main` entry, JNI bridges) for `aarch64-linux-android` via `cargo ndk -t arm64-v8a`.
3. **Full Windows host preview + verification harness** (`harmonia-android-preview` binary + unit/integration test suite) reusing the **exact same** mobile Slint UI, theme, localization, pairing crypto/state machine, streaming/Range player core, bounded cache, WebSocket sync, and isolated screenshot renderer.

---

## 3. Target Mobile Architecture

```text
harmonia-android (D:\harmonia\android\)
├── Cargo.toml                  # Standalone crate (cdylib + rlib + host preview/verify bin)
├── build.rs                    # slint-build compilation of ui/mobile_app.slint
├── src/
│   ├── lib.rs                  # Android cdylib entry (`android_main`), shared app controller
│   ├── i18n.rs                 # Russian default + English localization + prefs persistence
│   ├── crypto_v2.rs            # X25519, HKDF-SHA256, DeliveryAad, XChaCha20-Poly1305 (v2.1)
│   ├── storage.rs              # SecureTokenStore trait + sealed vault + Keystore JNI hook
│   ├── pairing.rs              # QR validation, capability poll, pre-ACK persist, ACK, recovery
│   ├── playback.rs             # Streaming HTTP Range reader, Symphonia probe, Queue & controls
│   ├── sync.rs                 # WebSocket reconnect client + revision diff tracking
│   ├── cache.rs                # Bounded LRU artwork + offline metadata snapshot cache
│   ├── bridge.rs               # JNI bridges (Keystore, AudioService, MediaSession, QR Scanner)
│   ├── snapshot.rs             # Multi-resolution PNG renderer (matches Desktop helper)
│   └── bin/
│       └── android_preview.rs  # Isolated `--verify-screenshots` runner (portrait & landscape)
├── ui/
│   ├── theme.slint             # Graphite (#080A0D..#202A34) × Vivid Sky Blue (#55BDF0..#8AD9FF)
│   ├── types.slint             # Mobile Slint view models
│   ├── strings.slint           # Reactive RU/EN dictionary
│   ├── components/             # Touch controls, nav bar, mini-player, glass sheets, dialogs
│   └── views/                  # Home, Search, Library (Albums/Artists/Tracks), Details,
│                               # Expanded Player, Queue, Devices, Pairing, Settings
└── app/                        # Gradle 8.9 / AGP 8.5.2 / Kotlin 2.0.20 project
    └── src/main/
        ├── AndroidManifest.xml
        ├── java/dev/harmonia/android/
        │   ├── HarmoniaActivity.kt       # NativeActivity / window insets + permissions
        │   ├── KeystoreSecureStorage.kt  # AndroidKeyStore AES-GCM token vault
        │   ├── HarmoniaAudioService.kt   # ForegroundService, MediaSession, Exo/MediaPlayer, focus
        │   └── QrScannerActivity.kt      # Camera2 + ZXing pure-offline QR scanner
        └── res/
```

---

## 4. Planned Execution Stages Remaining

1. **Stage 2 — Foundation**: Author `android/Cargo.toml`, `build.rs`, mobile `HarmoniaTheme` palette (`#080A0D`..`#202A34`, `#55BDF0`..`#8AD9FF`), mobile UI shell (`BottomNavBar`, safe insets, floating mini-player), and Gradle/Kotlin skeleton (`android/app/`).
2. **Stage 3 — Library UI**: Implement `Home`, `Search` (debounced + cancellation), `Albums` + `AlbumDetails`, `Artists` + `ArtistDetails`, `Tracks`, `Devices`, and `Settings` (`ru` default + instant `en` switch + metadata preserved).
3. **Stage 4 — Pairing v2.1 & Keystore**: Implement `crypto_v2.rs`, `pairing.rs`, `storage.rs`, `KeystoreSecureStorage.kt`, and `QrScannerActivity.kt`.
4. **Stage 5 — Playback & Background Audio**: Implement `playback.rs` (HTTP Range `bytes=`, Symphonia decode check, queue add/remove/reorder/clear + confirmation) and `HarmoniaAudioService.kt` (`ForegroundService`, `MediaSession`, audio focus, noisy/headphone pause, lock-screen controls).
5. **Stage 6 — Sync & Cache**: Implement `sync.rs` (WebSocket reconnect + revision sync + duplicate suppression) and `cache.rs` (bounded LRU artwork & offline metadata).
6. **Stage 7 — Verification**: Format check, comprehensive offline unit & isolated mock/server tests (Pairing v2.1 crypto/AAD/expiry/ACK, API auth/Range/WS, Playback/Queue), host build, real UI screenshot captures into `D:\harmonia\docs\android\screenshots\` (portrait & landscape, both `ru` & `en`), and truthful `docs/ANDROID_IMPLEMENTATION_REPORT.md` documenting all blockers (`aarch64-linux-android`, NDK, `cargo-ndk`, JDK compatibility, device hardware runtime).
