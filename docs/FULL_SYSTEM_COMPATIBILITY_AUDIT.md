# Harmonia — Full System Compatibility Audit (Server + Desktop + Android)

**Project Root:** `D:\harmonia`  
**Audit Date:** 2026-11-26  
**Scope:** Read-only source, schema, build, and test compatibility audit across Server (`server/`), Shared (`shared/`), Desktop (`desktop/`), and Android (`android/`). No source files, schemas, dependencies, lockfiles, or runtime/network configurations were modified.

---

## A. Executive Summary

**Overall System Status: `PARTIALLY COMPATIBLE`**

All three Harmonia components share a mostly consistent REST JSON data model (`harmonia-shared`) and a cryptographically sound Pairing Security v2.1 design between **Server** (`server/src/crypto.rs`, `server/src/api/pairing.rs`) and **Android** (`android/src/crypto_v2.rs`, `android/src/pairing.rs`). However, the three components **cannot currently operate together as one complete end-to-end production system**:

1. **Pairing v2.1 is broken end-to-end on Desktop (P0):** `desktop/src/main.rs` (`app.on_approve_pairing`) calls `approve_pairing_request(&id)` and immediately discards the returned `PairingApproval` (`let _ = ...`), and `desktop/ui/views/devices_view.slint` provides no UI to reveal `delivery_capability` or `delivery_expires_at`. Because the Server enforces header-only `Authorization: Bearer <delivery_capability>` on both polling and ACK, Android can never obtain the capability needed to complete pairing in a real Desktop–Server–Android workflow.
2. **Android APK compilation fails under its documented default feature flag (P0):** `android/Cargo.toml` defines `android-app = ["dep:ndk-context"]` without enabling `slint/backend-android-activity-06`. Checking `aarch64-linux-android` with `--features android-app` fails with 74 errors (`E0433 cannot find android in slint`, `E0425 cannot find function load_image_from_embedded_data`); it only succeeds when explicitly adding `slint/backend-android-activity-06` and setting `JAVA_HOME`, `ANDROID_HOME`/`ANDROID_SDK_ROOT`, `ANDROID_NDK_HOME`, and `ANDROID_JAR`.
3. **Desktop lacks real-time WebSocket sync and HTTP Range streaming (P1):** Desktop never connects to `/api/v1/ws` (relying solely on manual refresh) and buffers full audio files into unbounded `temp_dir` files using `reqwest::Client::new()`.
4. **TLS (`https://` / `wss://`) will fail or panic on Android (P1):** `reqwest` pulls in `rustls-platform-verifier`, but neither `android/app/build.gradle.kts` nor `android/src/bridge.rs` includes/initializes the Kotlin verifier class (`org.rustls.platformverifier.CertificateVerifier`), and `tokio-tungstenite` lacks any TLS feature (`ws://` only). Plain `http://` + `ws://` (matching `network_security_config.xml` and default `100.78.60.25:8083`) is required today.
5. **Cross-cutting functional gaps (P1):** Multi-artist credits (`track_artists` / `/api/v1/tracks/{id}`) are ignored by both clients; SQLite `LIKE` search is case-sensitive for Cyrillic/Unicode despite `ru` being the default client locale; paired device tokens share identical API privileges with static operator tokens (including approving/revoking other devices); Android `HarmoniaAudioService` ignores artwork URLs, relies on `NativeActivity`'s `ndk_context` for background track transitions, and duplicates HTTP stream requests via an unused `symphonia` probe.

---

## B. Compatibility Matrix

| Feature | Server | Desktop | Android | Overall |
|---|---|---|---|---|
| **Authentication** | Static `api_tokens` + hashed device tokens via `Authorization: Bearer` or `?token=`; disables all auth if `api_tokens` is empty; no admin vs device role separation | Sends `Authorization: Bearer` via `ApiClient` + manual headers; stores static token in OS keyring | Sends `Authorization: Bearer` on REST, artwork, stream, WS; receives device token via Pairing v2.1; `https://` unverified/panics (`rustls-platform-verifier` uninitialized) | **Partially Compatible** |
| **Library** | Serves `/library`, `/library/revision`, `/library/status`, `/artists`, `/albums`, `/albums/{id}/tracks`, `/tracks`, `/tracks/{id}` | Loads `/library`, `/artists`, `/albums`, `/tracks`, `/albums/{id}/tracks`; ignores `track_artists` & `/tracks/{id}` | Loads `/library/revision`, `/artists`, `/albums`, `/tracks` + local JSON snapshot (`LocalCache`); ignores `track_artists` & `/tracks/{id}` | **Compatible with Minor Issues** |
| **Search** | `GET /api/v1/search?q=...` returns `Vec<TrackRow>`; SQLite `LIKE` (ASCII-only case-folding, **case-sensitive Cyrillic**); no album title matching | Calls server `/search` for tracks + filters albums/artists locally; clears tracks offline (no offline track fallback) | Calls server `/search` for tracks (with local fallback on failure/offline) + filters albums/artists locally | **Partially Compatible** |
| **Artwork** | Serves `/api/v1/artwork/{id}` (`png`/`webp`/`gif`/`bmp`/`jpeg`) | Downloads via `Bearer` header to unbounded `temp_dir/harmonia_artwork/` (`.png` or `.jpg`); no invalidation on update | Downloads via `Bearer` header into `32 MiB` bounded LRU cache; decodes `png`/`jpeg`/`webp` only (`gif`/`bmp` unsupported); **not shown in `HarmoniaAudioService` notification** | **Compatible with Minor Issues** |
| **Streaming** | `GET /api/v1/stream/{track_id}` supports full GET and RFC HTTP `Range` (`200`/`206`/`416`) across `flac`/`mp3`/`wav`/`aac`/`m4a`/`ogg`/`opus` + `octet-stream` | Full-file download into `temp_dir` (no HTTP Range) + `rodio 0.23.0` (`flac`/`mp3`/`mp4`/`vorbis`/`wav`; fails on `opus`/`wma`/`ape`/`alac`/`aiff`) | Dual path: Android `MediaPlayer.setDataSource` with `Bearer` header **plus** concurrent 64 KiB `HttpRangeMediaSource` + `symphonia` probe; false `stream_error` possible on `.opus`/codec mismatch | **Partially Compatible** |
| **Pairing v2.1** | Complete v2.1 state machine (`create_session` 90s, `submit_request`, `approve_request` 120s + 64-hex `delivery_capability`, idempotent `EncryptedDelivery`, `/ack` wipes ciphertext) | Generates v2 QR & lists pending requests, **but discards `PairingApproval.delivery_capability`** (`let _ =`) and has no capability display UI | Complete QR parser, X25519 + HKDF-SHA256 + XChaCha20-Poly1305 decryption with identical `DeliveryAad::bytes()`, save-before-ACK, manual capability input | **Not Compatible (Blocked on Desktop)** |
| **WebSocket** | `GET /api/v1/ws` sends `{"type":"hello","revision":N}` + `Event` broadcasts on library scan/FS watch/upload/CRUD | **Not implemented** (zero WS client code; manual refresh only) | Implemented (`tokio-tungstenite`) with `Bearer` header, `"hello"` + `RevisionTracker` dedup; **no `wss://` TLS**; `set_foreground` never called; orphan loop on disconnect/reconnect | **Partially Compatible (Desktop Missing)** |
| **Device management** | `GET /api/v1/devices`, `PATCH /api/v1/devices/{id}`, `DELETE /api/v1/devices/{id}`; updates `last_seen_at` per authenticated request | Lists, renames, revokes devices cleanly | Lists devices on refresh and Devices tab (read-only); requires device token to access `/api/v1/devices` | **Compatible** |
| **Secure storage** | Stores only SHA-256 hashes of device tokens, pairing codes, and capabilities; clears ciphertext on expiry/ACK | Stores static token in OS keyring via `keyring 4.2.0` (`harmonia`/`api_token`), plaintext `preferences.json` for locale/recent IDs (never persists `server_url`) | Stores bearer token + mid-pairing `PendingPairingRecord` via `KeystoreSecureStorage.kt` (`AndroidKeyStore` AES-256-GCM) on Android, `SealedHostVault` on host | **Compatible** |
| **Background playback** | N/A | Local desktop `rodio::Player` queue (`advance_queue` on 250ms UI timer while app running) | `HarmoniaAudioService` foreground service + `MediaSession` + `AudioFocusRequest` + notification controls; breaks/degrades when `HarmoniaActivity` is destroyed (stale `ndk_context` / event loop), runs `setDataSource` on main thread, missing notification artwork | **Partially Compatible** |

---

## C. Confirmed Incompatibilities

### 1. `[P0]` Desktop Discards `PairingApproval.delivery_capability`, Blocking All Pairing v2.1 Completions
- **Severity:** `P0` (Critical blocker)
- **Owner:** `Gemini`
- **Exact files & symbols/routes:**
  - Server: `server/src/api/pairing.rs:484-583` (`approve_request`), `:295-301` (`get_request_status`), `:379-385` (`ack_request`), route `POST /api/v1/pairing/requests/{id}/approve`
  - Shared: `shared/src/pairing.rs:59-64` (`PairingApproval { device_id, status, delivery_capability, delivery_expires_at }`)
  - Desktop: `desktop/src/main.rs:1000-1013` (`app.on_approve_pairing`), `desktop/ui/views/devices_view.slint:127-190` (`PairingPanelBody`)
  - Android: `android/src/pairing.rs:196-217` (`PairingController::poll_and_complete`), `android/ui/views/pairing_sheet.slint:192-249`
- **Expected behavior:** When Desktop approves a pending pairing request, Desktop receives `PairingApproval` containing the one-time 64-hex `delivery_capability` and `delivery_expires_at` (120s window) and presents the capability to the user (text/copyable code or second QR) so Android can pass `Authorization: Bearer <delivery_capability>` to `GET /api/v1/pairing/requests/{id}` and `POST /api/v1/pairing/requests/{id}/ack`.
- **Actual behavior:** `desktop/src/main.rs:1010` writes `let _ = client.approve_pairing_request(&id).await;`, silently discarding `delivery_capability`. `devices_view.slint` has no property, banner, or modal to display it. Android remains stuck at `PairingOutcome::RequestApprovedPendingCapability` / `401 Unauthorized`.
- **Required correction:** Capture the `PairingApproval` result in `desktop/src/main.rs` (`on_approve_pairing`), expose `delivery_capability` (plus countdown/expiry) cleanly in a dedicated copyable/QR UI element in `desktop/ui/views/devices_view.slint` until dismissed or expired, and localize its labels in `desktop/src/i18n.rs`.

### 2. `[P0]` Android `android-app` Cargo Feature Fails Compilation Without Extra Manual Feature + Env Overrides
- **Severity:** `P0` (Build system blocker)
- **Owner:** `Gemini`
- **Exact files & symbols:** `android/Cargo.toml:16-24` (`[features] android-app`), `android/src/lib.rs:2009-2026` (`android_main`), `C:\Users\alex-\.cargo\registry\...\i-slint-backend-android-activity-1.19.1\build.rs:30`
- **Expected behavior:** Building `harmonia-android` for `aarch64-linux-android` with `--features android-app` (plus `ANDROID_HOME` / `ANDROID_NDK_HOME`) compiles the `cdylib` cleanly.
- **Actual behavior:** `android/Cargo.toml:20` only defines `android-app = ["dep:ndk-context"]` and omits `"slint/backend-android-activity-06"`. Running `cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked` fails with 74 errors (`E0433: cannot find android in slint`, `E0425: cannot find function load_image_from_embedded_data in module sp`). Even when passing `slint/backend-android-activity-06` manually, `i-slint-backend-android-activity` panics with `No Android platforms found` unless `ANDROID_JAR` (and `JAVA_HOME`) are explicitly exported alongside `ANDROID_HOME` and `ANDROID_NDK_HOME`.
- **Required correction:** Update `android/Cargo.toml` so `android-app` enables `"slint/backend-android-activity-06"` cleanly under `target_os = "android"` (or provide a checked-in build script/Gradle cargo-ndk integration that sets `ANDROID_JAR`, `JAVA_HOME`, and features reliably).

### 3. `[P1]` Desktop Has Zero WebSocket Real-Time Sync Implementation
- **Severity:** `P1`
- **Owner:** `Gemini`
- **Exact files & symbols/routes:** `server/src/api/mod.rs:563-597` (`ws_upgrade`, `handle_ws`, `/api/v1/ws`), `shared/src/models.rs:69-75` (`Event`), `desktop/src/main.rs` (0 WebSocket references), `android/src/sync.rs:61-168` (`spawn_sync_loop`)
- **Expected behavior:** Both Desktop and Android connect to `/api/v1/ws`, consume `{"type":"hello","revision":N}` and subsequent `Event` messages (`library.updated`, `artist.*`, `album.*`, `track.*`), and refresh library state automatically without user intervention.
- **Actual behavior:** Desktop never opens `/api/v1/ws` and never calls `client.revision()`. Changes triggered by FS watch, Android/API uploads, or server CRUD are invisible on Desktop until the user manually clicks Refresh/Scan. (Note: neither client synchronizes playback state across devices — only library metadata events are broadcast by the server, which is expected for this architecture.)
- **Required correction:** Add a reconnect-capable WebSocket listener task (`Authorization: Bearer` header, never `?token=`) in `desktop/src/main.rs` that handles `"hello"` and monotonic revision `Event` refreshes matching `android/src/sync.rs`.

### 4. `[P1]` Android TLS (`https://` and `wss://`) Fails Due to Missing `rustls-platform-verifier` Setup and Missing `tokio-tungstenite` TLS Feature
- **Severity:** `P1`
- **Owner:** `Gemini`
- **Exact files & symbols:** `shared/Cargo.toml:12`, `android/Cargo.toml:26,28`, `android/app/build.gradle.kts:46-51`, `android/src/bridge.rs:36-52`, `android/src/sync.rs:61-80,113`, `rustls-platform-verifier-0.7.1/src/verification/android.rs:19-20`
- **Expected behavior:** Android `parse_pairing_qr` (`android/src/crypto_v2.rs:128`) and `build_ws_request` (`android/src/sync.rs:66`) explicitly accept `https://` and `wss://` server URLs. Both REST (`reqwest`) and WebSocket (`tokio-tungstenite`) should validate TLS certificates on Android when `https://` is configured.
- **Actual behavior:**
  - `reqwest 0.13.5` uses `rustls-platform-verifier 0.7.1`, which looks up `org.rustls.platformverifier.CertificateVerifier` via JNI and requires Android initialization (`rustls_platform_verifier::android::init_with_env` / AAR dependency). Neither `android/app/build.gradle.kts` nor `android/src/bridge.rs`/`lib.rs` includes or initializes it.
  - `android/Cargo.toml:26` declares `tokio-tungstenite = "0.29.0"` with default features only (no `rustls-tls-*` or `native-tls`), so `wss://` handshakes fail.
  - Only cleartext `http://` + `ws://` (permitted by `network_security_config.xml:4`) currently function.
- **Required correction:** If `https://` / `wss://` is supported (e.g., Tailscale MagicDNS HTTPS certs), add the `rustls-platform-verifier` Android Gradle library dependency, initialize `rustls_platform_verifier::android` in Rust startup, and enable a matching `rustls-tls-*` feature on `tokio-tungstenite` (or explicitly disable HTTPS schemes until wired).

### 5. `[P1]` Server Lacks Privilege Separation Between Static Operator Tokens and Paired Device Tokens
- **Severity:** `P1`
- **Owner:** `Qwen` (with coordination from `Gemini` on device-list permissions -> `Both`)
- **Exact files & symbols/routes:** `server/src/api/mod.rs:92-139` (`auth_check`), `server/src/api/pairing.rs:705-725` (`validate_device_token`)
- **Expected behavior:** Only an operator/Desktop token (`config.api_tokens`) should administer pairing sessions, view pending pairing requests, approve/reject requests, rename/revoke other devices, or mutate/delete library items and trigger scans; paired mobile device tokens should be scoped to library reads, artwork, streaming, WS events, and self-status.
- **Actual behavior:** `auth_check` treats any non-revoked paired device token (`devices.token_hash`) identically to static `config.api_tokens`. Any paired Android client can call `POST /api/v1/pairing/sessions`, `POST /api/v1/pairing/requests/{id}/approve`, `DELETE /api/v1/devices/{id}`, `POST /api/v1/library/scan`, `POST /api/v1/upload`, and `DELETE /api/v1/{artists,albums,tracks}/{id}`. Additionally, if `[auth].tokens` in `config.toml` is empty (`tokens.is_empty()`), `auth_check` bypasses authentication on all routes even when bound to `0.0.0.0`.
- **Required correction:** Distinguish operator/admin auth vs read-only device auth in `auth_check` (e.g., require static operator token or explicit device role for pairing admin, device revocation, library scan/upload/CRUD mutations, while allowing paired devices to read `GET /api/v1/devices` if Android's Devices tab keeps displaying peers).

### 6. `[P1]` Android Background Playback & `NativeActivity` Context Lifecycle Fragility
- **Severity:** `P1`
- **Owner:** `Gemini`
- **Exact files & symbols:** `android/app/src/main/java/dev/harmonia/android/HarmoniaAudioService.kt:67-80, 91-96, 104-129, 155-215`, `android/src/bridge.rs:36-52, 162-268, 319-336`, `android/src/lib.rs:1751-1832`
- **Expected behavior:** Notification Next/Prev controls and end-of-track transitions (`onCompletion`) reliably advance the queue even when `HarmoniaActivity` is backgrounded or destroyed by Android while `HarmoniaAudioService` runs in the foreground; notification metadata shows album artwork; `MediaPlayer` setup avoids blocking the service main looper.
- **Actual behavior:**
  - Queue ownership lives purely in Rust (`AppController`), and `HarmoniaAudioService` delegates `next`/`prev`/`completed` back into Rust via `HarmoniaBridge.nativeOnPlaybackEvent` -> `slint::invoke_from_event_loop` -> `bridge::audio_play`, which depends on `ndk_context::android_context()` (`NativeActivity` pointer) and an active Slint UI event loop. When `HarmoniaActivity` is paused or destroyed while music plays, `invoke_from_event_loop` may stall until surface resume or `ndk_context` may be invalid/uninitialized.
  - `HarmoniaAudioService.onStartCommand` calls `mp.setDataSource(applicationContext, Uri.parse(streamUrl), headers)` on the main thread before `prepareAsync()`.
  - `playback.rs:543-560` and `HarmoniaBridge.kt:46,58` pass `EXTRA_ARTWORK_URL`, which `HarmoniaAudioService.kt` declares at line `45` and never reads — notifications and `MediaSession` display no cover art.
- **Required correction:** Move queue advancement/audio control or an `IBinder`/application-context holder so background playback and notification Next/Prev/Completed do not depend on a live `NativeActivity` UI loop; offload media preparation/artwork fetch (with `Authorization: Bearer`) to a service worker coroutine/executor and populate `MediaMetadata.METADATA_KEY_ALBUM_ART`.

### 7. `[P1]` Search Inconsistency: SQLite Cyrillic/Unicode Case Sensitivity & Divergent Offline Behavior
- **Severity:** `P1`
- **Owner:** `Both` (`Qwen` for server search, `Gemini` for client consistency)
- **Exact files & symbols/routes:** `server/src/database/mod.rs:550-565` (`search_tracks`), `server/src/api/mod.rs:494-507` (`GET /api/v1/search`), `desktop/src/main.rs:429-462` (`on_search`), `android/src/lib.rs:871-957` (`execute_search_now`)
- **Expected behavior:** With Russian (`ru`) as default UI language, searching for Cyrillic track/artist names (e.g., `"альбом"` vs `"Альбом"`) should match case-insensitively and consistently across songs, albums, and artists, with offline fallback on both clients.
- **Actual behavior:**
  - SQLite's built-in `LIKE` operator is only case-insensitive for ASCII (`A–Z`), **not Unicode/Cyrillic** (`А–Я` vs `а–я`), while Desktop and Android filter albums and artists locally using Rust Unicode `.to_lowercase().contains(...)`. As a result, a lowercase Cyrillic search finds matching Albums and Artists locally while `GET /api/v1/search` misses uppercase Cyrillic track titles/artist names.
  - `GET /api/v1/search` searches only tracks (`title` and `track_artists`), never album titles.
  - On Desktop (`desktop/src/main.rs:430-460`), when `server_url` is set and network search fails or is disconnected, `search_tracks` is cleared instead of falling back to cached `s.tracks`, whereas Android (`android/src/lib.rs:914-950`) falls back cleanly to `offline_tracks`.
- **Required correction:** Normalize case on the server in Rust or via a SQLite Unicode case-insensitive collation/search column (and optionally return albums/artists from `/search` or unify client fallback logic); add local offline track filtering to Desktop's `on_search`.

### 8. `[P1]` Multi-Artist Credits (`track_artists` & `/api/v1/tracks/{id}`) Ignored by Both Clients
- **Severity:** `P1`
- **Owner:** `Both` (or `Gemini` clients / `Qwen` track list enrichment)
- **Exact files & symbols/routes:** `server/src/storage/scanner.rs:34-52, 155-161` (`split_artists`), `server/src/api/mod.rs:424-456` (`list_tracks`, `get_track` -> `TrackDetail`), `shared/src/models.rs:30-45, 77-82` (`Track`, `TrackWithArtists`), `desktop/src/main.rs:78-96, 560-569, 1615-1630`, `android/src/lib.rs:127-142, 437-451, 1260-1273`
- **Expected behavior:** Featured/compilation track artists indexed by `scanner::split_artists` into `track_artists` appear on tracks and under artist detail views.
- **Actual behavior:** `GET /api/v1/tracks` returns `Vec<TrackRow>` without `artist_ids` (even though unused `server/src/models/track.rs:27` had `artist_ids: Vec<Uuid>`), and neither Desktop nor Android ever calls `ApiClient::track(id)` (`GET /api/v1/tracks/{id}`). Both clients resolve a track's artist strictly via `track.album_id -> album.album_artist_id`, causing compilation albums without matching `album_artist_id` or multi-artist tracks to lose artist credits and fail to show under featured artists' track lists.
- **Required correction:** Include `artist_ids: Vec<Uuid>` in server `TrackRow`/tracks response (coordination in `shared/src/models.rs`), or fetch/cache `/api/v1/tracks/{id}` / `/api/v1/artists/{id}/tracks` so both clients display and filter multi-artist credits properly.

### 9. `[P1]` Streaming Architecture & Audio Format Support Mismatches
- **Severity:** `P1`
- **Owner:** `Both` (`Gemini` for Desktop/Android playback, `Qwen` for MIME map)
- **Exact files & symbols/routes:**
  - Server: `server/src/storage/filesystem.rs:26-46` (`is_audio_file`), `server/src/audio/streaming.rs:88-97`
  - Desktop: `desktop/Cargo.toml:11` (`rodio = "0.23.0"`), `desktop/src/main.rs:1849-1865, 2535-2556` (`download_track`)
  - Android: `android/Cargo.toml:41` (`symphonia`), `android/src/lib.rs:1070-1100` (`dispatch_play_and_probe`), `HarmoniaAudioService.kt:176-215`
- **Expected behavior:** Formats indexed by the server should play smoothly over HTTP Range streams without duplicate downloads or false error banners.
- **Actual behavior:**
  - Server indexes `wma`, `ape`, `alac`, `aiff`, `aif`, `opus`, `aac`, `m4a`, `ogg`, `wav`, `mp3`, `flac` (`filesystem.rs:31-45`), but `streaming.rs:96` serves `.wma/.ape/.alac/.aiff/.aif` with `Content-Type: application/octet-stream`.
  - Desktop's `download_track` does not stream via HTTP Range at all — it creates a fresh `reqwest::Client::new()` per track, downloads the entire file into `temp_dir/harmonia_{id}.{ext}`, never cleans up disk cache, and uses `rodio` default features (`flac`, `mp3`, `mp4`, `vorbis`, `wav` — lacking `opus`, `alac`, `aiff`, `wma`, `ape`).
  - Android plays audio through `MediaPlayer.setDataSource` **while concurrently** launching `probe_range_stream_metadata` (`HttpRangeMediaSource` + `symphonia` with `flac, mp3, aac, pcm, vorbis, isomp4, ogg, wav`), opening two parallel HTTP connections per track and raising `st.stream_error` in the UI if `symphonia` cannot decode formats (e.g., `.opus`, `.alac`) that Android `MediaPlayer` handles natively — or vice versa.
- **Required correction:** Remove or decouple the duplicate `symphonia` probe on Android (relying on `MediaPlayer` / ExoPlayer error callbacks cleanly or routing full decoding through one engine), add missing `alac`/`aiff`/MIME mappings where supported, and upgrade Desktop from whole-file temp buffering to pooled client / HTTP Range or bounded cache eviction.

### 10. `[P2]` Pairing QR Carries Desktop's Local `server_url` (`127.0.0.1` Hazard) + Fragile Manual Capability Timeout UX
- **Severity:** `P2`
- **Owner:** `Both`
- **Exact files & symbols:** `desktop/src/main.rs:124-129, 951-957`, `server/src/api/pairing.rs:26-28, 134`, `android/ui/views/pairing_sheet.slint:192-249`
- **Expected behavior:** Scanning Desktop's QR code from an external phone yields a LAN/Tailscale-reachable `server_url` and lets the user complete approval cleanly.
- **Actual behavior:** `desktop/src/main.rs:953` copies Desktop's own `server_url` into the QR `PairingPayload`. When running Desktop on the same Windows host as the Server via `http://127.0.0.1:8083`, the QR tells Android to connect to Android's own loopback `127.0.0.1:8083`, failing immediately. In addition, Pairing session lifetime is `90s` (`pairing.rs:134`) and approved delivery expiry is `120s` (`pairing.rs:27`), with Android requiring manual entry of a 64-hex capability string (`pairing_sheet.slint:215-228`).
- **Required correction:** Allow configuring/overriding an externally advertised URL (or expose server LAN/Tailscale addresses via an authenticated endpoint) when building QR payloads, and render the `delivery_capability` on Desktop as a scannable QR + copy button once Fix #1 is implemented.

### 11. `[P2]` Android Safe-Area Insets Stale at Startup, `set_foreground` Unused, and Orphaned WebSocket on Disconnect
- **Severity:** `P2`
- **Owner:** `Gemini`
- **Exact files & symbols:** `android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt:36-48`, `android/src/bridge.rs:25-30, 270-299`, `android/src/lib.rs:234-238, 972-1021, 1469-1481, 1517-1532`
- **Expected behavior:** Dynamic window insets update Slint layout safely whenever `WindowInsets` arrive; WebSocket pauses in background via `set_foreground(false)`, stops cleanly on `disconnect`, and restarts when credentials/URL change via `test_connection`.
- **Actual behavior:** `build_android_app` reads `bridge::current_safe_insets()` once at startup (`lib.rs:234`), so delayed Android `OnApplyWindowInsetsListener` updates modify `LAST_INSETS` without updating Slint UI properties. `AppController::set_foreground` (`lib.rs:1018`) is dead code; `disconnect` (`lib.rs:1469`) never sets `sync_active = false`; and `on_test_connection` (`lib.rs:1517`) never calls `start_ws_sync()` if WebSocket was not running previously.
- **Required correction:** Propagate `nativeOnSafeInsets` updates into the Slint event loop via `invoke_from_event_loop`; hook `onStart`/`onStop` (or `native-activity` `Pause`/`Resume`) to `set_foreground`; manage `sync_active` lifecycle cleanly on disconnect and reconnect.

### 12. `[P2]` Desktop Persistence & Playback Feature Parity Gaps + Minor Server Bugs
- **Severity:** `P2`
- **Owner:** `Both`
- **Exact files & symbols:**
  - Desktop: `desktop/src/main.rs:124-129, 142, 251-253, 1815-1820`, `desktop/src/i18n.rs:116-160` (`server_url` not saved to `preferences.json`; `art_cache_dir` and `audio_cache` in `temp_dir` grow without eviction in normal mode; no shuffle or repeat modes despite `android/src/playback.rs` implementing both)
  - Shared: `shared/src/client.rs:168-188` (`stream_url`, `artwork_url`, `ws_url` embed `?token=` query params — safely unused by both clients, but a footgun if ever called)
  - Server: `server/src/storage/scanner.rs:106-110, 189` (`result.albums_added += 1;` runs unconditionally on every scanned track even when reusing an existing album; artist/album lookup in `find_or_create_artist`/`find_or_create_album` can split `"Unknown Artist"` vs `"Unknown Artist"` consistently but `albums_added` overcounts on every multi-track album scan); `server/src/uploads.rs:22-43` (`safe_file_name` replaces non-ASCII characters including Cyrillic with `_`)
- **Required correction:** Persist `server_url` in `desktop` preferences, add cache bounds to Desktop artwork/audio storage, remove `?token=` from `shared/src/client.rs` URL helpers or mark deprecated, only increment `albums_added` when `find_or_create_album` inserts a new row, and support UTF-8 safe filenames in `uploads::safe_file_name`.

### 13. `[P3]` Shared Schema Duplication & Lockfile Dependency Duplication
- **Severity:** `P3`
- **Owner:** `Both` (`Qwen` for `server`, `Gemini` for `android`)
- **Exact files:** `Cargo.toml`, `server/Cargo.toml`, `server/src/models/{artist,album,track}.rs`, `server/src/database/mod.rs`, `Cargo.lock`, `android/Cargo.lock`, `android/Cargo.toml:42`
- **Expected behavior:** Server and clients ideally share wire DTO definitions via `harmonia-shared`; image decoders cover all formats served by `/api/v1/artwork/{id}`.
- **Actual behavior:** `server` defines independent database/API serialization structs (`ArtistRow`, `AlbumRow`, `TrackRow`, `PairingSession`, `PairingApproval`, `EncryptedDelivery`, `Event`, `LibraryStatus`) and leaves unused response structs in `server/src/models/{artist,album,track}.rs`. Root `Cargo.lock` duplicates `reqwest` (`0.12.28` test-only vs `0.13.5`) and `rand` (`0.9.5` vs `0.10.4`), and `android/Cargo.lock` duplicates `rand` (`0.9.5` vs `0.10.4`). `android/Cargo.toml:42` enables `["png", "jpeg", "webp"]` on `image` while `/api/v1/artwork/{id}` can serve `gif` and `bmp`.
- **Required correction:** Align `server` integration tests on `reqwest 0.13`, optionally re-use `harmonia-shared` wire types on `server` or remove dead `server/src/models/*` structs, and add `"gif", "bmp"` to `android/Cargo.toml`'s `image` features if needed.

---

## D. Shared Contract Verification

### Crate & Workspace Structure
- **Root workspace (`D:\harmonia\Cargo.toml:1-4`):** `members = ["server", "shared", "desktop"]`, `resolver = "2"`. `android` is **not** a member of the root workspace; `android/Cargo.toml:1` declares `[workspace]` independently with its own `android/Cargo.lock`.
- **Does Desktop use `harmonia-shared`?** **Yes** (`desktop/Cargo.toml:7`: `harmonia-shared = { path = "../shared" }`).
- **Does Android use `harmonia-shared`?** **Yes** (`android/Cargo.toml:23`: `harmonia-shared = { path = "../shared" }`).
- **Does Server use `harmonia-shared`?** **No** (`server/Cargo.toml` does not depend on `harmonia-shared`; Server maintains separate structs in `server/src/database/mod.rs`, `server/src/models/events.rs`, and `server/src/api/pairing.rs`).

### Genuinely Shared Models & Client Primitives (`shared/src/`)
Despite Server not linking `harmonia-shared`, wire JSON compatibility holds across all shared structs:
- **Catalog & Sync (`shared/src/models.rs`):** `Artist` ↔ `ArtistRow`, `Album` ↔ `AlbumRow`, `Track` ↔ `TrackRow`, `TrackWithArtists` ↔ `TrackDetail` (unused by clients), `LibraryStatus`, `LibraryInfo` / `LibraryCounts` ↔ `/api/v1/library`, `Event` ↔ `server/src/models/events.rs::Event`. UUIDs serialize as hyphenated lowercase strings (`uuid::Uuid` ↔ `uuid::fmt::Hyphenated`).
- **Pairing (`shared/src/pairing.rs`):** `PAIRING_VERSION = 2`, `PairingPayload`, `PairingSession`, `PairingRequest` ↔ `PairingRequestInput`, `PendingPairingRequest`, `Device`, `PairingApproval`, `DeliveryAck`, `EncryptedDelivery`.
- **HTTP Wrapper (`shared/src/client.rs`):** `ApiClient` provides shared REST/pairing methods (`health`, `library`, `revision`, `artists`, `albums`, `tracks`, `album_tracks`, `artist_albums`, `search`, `scan`, `create_pairing_session`, `submit_pairing_request`, `pairing_status`, `ack_pairing_request`, `pending_pairing_requests`, `approve_pairing_request`, `reject_pairing_request`, `devices`, `revoke_device`, `rename_device`). Unused query-token helpers (`stream_url`, `artwork_url`, `ws_url`) are safely bypassed by both clients in favor of `Authorization: Bearer` headers.

### 15-Area Contract Comparison Table

| Area | Server (`server/`) | Desktop (`desktop/`) | Android (`android/`) | Status |
|---|---|---|---|---|
| **API base URL** | `http://{host}:{port}/api/v1/*` (`config.rs`, `api/mod.rs`) | Env/UI input, defaults `http://100.78.60.25:8083`, `ApiClient` appends `/api/v1` (not persisted) | Empty by default, persisted in `StoredCredentials` / `AppPreferences`, `ApiClient` appends `/api/v1` | Compatible (Desktop missing persistence) |
| **Authentication** | Static `api_tokens` OR `devices.token_hash` via `Authorization: Bearer` or `?token=`; open if `api_tokens` empty | `Authorization: Bearer` header; static token in OS keyring | `Authorization: Bearer` header; device token in Android Keystore (`AES/GCM`) / `SealedHostVault`; `https://` broken | Partially Compatible |
| **Library response** | `GET /library` → `LibraryInfo`; `GET /library/revision` → `{revision}`; `POST /library/scan` → counts | Calls `/library`, `/artists`, `/albums`, `/tracks` | Calls `/library/revision`, `/artists`, `/albums`, `/tracks` | Compatible |
| **Artist model** | `ArtistRow` (`id: Hyphenated, name, sort_name, biography, image_path, created_at, updated_at`) | `harmonia_shared::Artist` (`id: Uuid`, identical fields) | `harmonia_shared::Artist` (`id: Uuid`, identical fields) | Compatible |
| **Album model** | `AlbumRow` (`id, title, release_date, year, album_artist_id, cover_path, description, album_type, created_at, updated_at`) | `harmonia_shared::Album` (identical fields) | `harmonia_shared::Album` (identical fields) | Compatible |
| **Track model** | `Vec<TrackRow>` on `/tracks`; `TrackDetail` (`track` + `artists`) on `/tracks/{id}` | `harmonia_shared::Track` (never calls `/tracks/{id}`) | `harmonia_shared::Track` (never calls `/tracks/{id}`) | Compatible on wire; missing `track_artists` |
| **Search response** | `GET /search?q=` → `Vec<TrackRow>` (SQLite `LIKE` — case-sensitive Cyrillic; `400` if empty `q`) | Server `/search` for tracks + local Unicode `.to_lowercase()` for albums/artists; no offline track fallback | Server `/search` for tracks (with local fallback) + local Unicode `.to_lowercase()` for albums/artists | Partially Compatible |
| **Artwork response** | `GET /artwork/{id}` → raw `png`/`webp`/`gif`/`bmp`/`jpeg` bytes or `404` | Manual `Authorization: Bearer` `GET` → `temp_dir` `.png`/`.jpg` | Manual `Authorization: Bearer` `GET` → `32 MiB` LRU cache; `image` decodes `png`/`jpeg`/`webp` only; missing on notification | Compatible with Minor Issues |
| **Streaming endpoint** | `GET /stream/{track_id}` (`flac`, `mp3`, `wav`, `aac`, `m4a`, `ogg`, `opus`, or `octet-stream`) | Manual `Bearer` full-file download to `temp_dir` + `rodio` | `MediaPlayer.setDataSource` with `Bearer` + concurrent `symphonia` `Range` probe | Partially Compatible |
| **Range requests** | Full HTTP `Range: bytes=...` → `206`, `Content-Range`, `Accept-Ranges: bytes`, `416` | Not used (plain full `GET`) | `HttpRangeMediaSource` probes `0-65535` + `256 KiB` chunks (`206`), but playback delegates Range to Android `MediaPlayer` | Partially Compatible |
| **WebSocket protocol** | `GET /ws` → `"hello"` (`revision`) + `Event { type, revision, timestamp, data }` | Not implemented | `tokio-tungstenite` with `Authorization: Bearer`, `"hello"` + `RevisionTracker`; no `wss://` TLS; lifecycle gaps | Partially Compatible (Desktop Missing) |
| **Device registration** | Created inside `approve_request`; `/devices` & `/devices/{id}` CRUD | Calls `/devices`, `/devices/{id}` PATCH & DELETE | Calls `GET /devices` (read-only view) | Compatible (lacks role scoping) |
| **Pairing request** | Public `POST /pairing/requests` checks `code_hash`, 90s session expiry, non-empty name, 32-byte hex `public_key` | Generates v2 QR (`server_url`, `pairing_id`, `pairing_code`, `expires_at`) & lists `/pending`; approves/rejects | Parses/validates QR, generates X25519 keypair, posts `PairingRequest` (`device_type: "android"`), saves sealed checkpoint | Compatible on wire; QR loopback hazard |
| **Pairing status** | `GET /pairing/requests/{id}` requires `Authorization: Bearer <delivery_capability>`, 120s window, `410` expired, idempotent `EncryptedDelivery` | **Broken:** discards `delivery_capability` at `approve_pairing_request` | `poll_and_complete` passes `Bearer <capability>`, checks expiry, decrypts via X25519+HKDF+XChaCha20-Poly1305 | Blocked on Desktop |
| **Pairing ACK** | `POST /pairing/requests/{id}/ack` requires `Bearer <capability>`, clears ciphertext, idempotent `delivery_acknowledged` | N/A (Android side) | Strictly calls `store.save_credentials()` before `ack_pairing_request()`, then clears pending blob | Compatible (`Server` ↔ `Android`) |

### Pairing v2.1 Cryptographic & Protocol Verification (Server ↔ Android)
- **QR payload:** Both use `harmonia_shared::PairingPayload` (`version: 2`, `server_url`, `pairing_id`, `pairing_code`, `expires_at`).
- **Key exchange:** Both use X25519 over `x25519-dalek v3.0.0` (32-byte hex-encoded public keys: Server `EphemeralSecret`, Android `StaticSecret` wrapped in zeroizing `ClientKeyPair`).
- **KDF (`HKDF-SHA256`):** Both expand 32-byte OKM via `hkdf v0.13.0` + `sha2 v0.11.1` with random 16-byte `salt` and identical `info = b"harmonia-pairing-v2\0" || pairing_request_id || "\0" || device_id`.
- **Cipher & Nonce:** Both use `XChaCha20Poly1305` (`chacha20poly1305 v0.11.0`) with random 24-byte `XNonce`.
- **Canonical AAD (`DeliveryAad::bytes`):** Exact byte-for-byte match between `server/src/crypto.rs:32-47` and `android/src/crypto_v2.rs:24-38`: `b"harmonia-pairing-v2" + 0x00 + 2u32.to_le_bytes() + 0x00 + pairing_request_id + 0x00 + pairing_session_id + 0x00 + device_id + 0x00 + delivery_expires_at`.
- **Encodings & Serialization:** `EncryptedDelivery` matches 1:1 (`encrypted_payload`, `payload_nonce`, `payload_salt`, `ephemeral_public_key` all lowercase hex).
- **Secrets & Lifecycle Invariants:** Server never stores plaintext device tokens or `delivery_capability` (SHA-256 hashed via `crypto::hash_token`); Server wipes ciphertext on ACK (`410` on expired delivery). Android persists decrypted credentials via `SecureStore::save_credentials` strictly before calling `/ack` (`android/src/pairing.rs:294-305`), verified by `pairing_controller_v2_1_header_only_retry_and_save_before_ack`.

---

## E. End-to-End Scenario Matrix

| Scenario | Classification | Evidence & Findings |
|---|---|---|
| **Scenario 1 — Desktop connection** | `VERIFIED BY SOURCE AUDIT ONLY` | Server auth & library routes pass in `server/tests/integration_tests.rs` (`auth_enforced_when_tokens_configured`, `scan_idempotent_crud_and_stream`), and `desktop/src/main.rs:232-389` matches `/health`, `/library`, `/albums`, `/artists`, `/tracks` via `Authorization: Bearer`. No automated Desktop↔Server test exists; custom `server_url` is not persisted across restarts. |
| **Scenario 2 — Android connection** | `PARTIALLY IMPLEMENTED` | `android/src/lib.rs:663-795` calls `ApiClient` with `Authorization: Bearer` and caches `CachedLibrarySnapshot`; `http://` works cleanly with `network_security_config.xml`. However, `https://` will fail/panic (`rustls-platform-verifier` uninitialized), no live Server↔Android runtime check was executed, and `android-app` builds require explicit feature + SDK flags. |
| **Scenario 3 — Device pairing** | `BLOCKED` | Server lifecycle (`pairing_lifecycle_and_device_token_auth`, `pairing_capability_security`) and Android controller (`pairing_controller_v2_1_header_only_retry_and_save_before_ack`) pass isolated tests with 100% matching crypto/AAD/header rules, **but Desktop `on_approve_pairing` (`desktop/src/main.rs:1010`) throws away `delivery_capability`** and `devices_view.slint` has no way to hand it to Android. |
| **Scenario 4 — Music playback** | `PARTIALLY IMPLEMENTED` | Server `/api/v1/stream/{track_id}` (`200`/`206`/`416`) passes integration tests, and Android `HttpRangeMediaSource` + `symphonia` passes mock Range tests (`android_core_tests`). On live Android, playback runs through Android `MediaPlayer` concurrently with a redundant `symphonia` probe (`lib.rs:1070-1099`), risking codec-mismatch error banners and failing background Next/Prev when `HarmoniaActivity` is destroyed; Desktop buffers whole files instead of streaming and lacks `opus`/`wma`/`ape`/`alac`/`aiff`. |
| **Scenario 5 — Library update** | `PARTIALLY IMPLEMENTED` | Server WS (`"hello"` + `Event`) and Android `spawn_sync_loop` + `RevisionTracker` work in isolation (`sync_events_carry_type_and_revision`, `websocket_bearer_auth_and_revision_dedup`), **but Desktop has `NOT IMPLEMENTED` WebSocket sync** (`desktop/src/main.rs` has zero WS logic), and Android lacks `wss://` TLS support and live WS E2E verification. |
| **Scenario 6 — Network interruption** | `PARTIALLY IMPLEMENTED` | `android/src/sync.rs` implements `1s..15s` exponential backoff and `LocalCache` offline snapshot fallback; `network_security_config.xml` allows HTTP Tailscale IP (`100.78.60.25:8083`). Desktop has no WS reconnect loop, Android `set_foreground` is never called, and neither client was tested across real Tailscale drops. |
| **Scenario 7 — Application restart** | `PARTIALLY IMPLEMENTED` | Android `KeystoreSecureStorage.kt` / `SealedHostVault` + `android_preferences.json` and Desktop `keyring` + `preferences.json` implement persistence (`sealed_host_vault_roundtrip_tamper_detection_and_clear`, `russian_default_plurals_and_locale_persistence`). Live Android `KeystoreSecureStorage` startup was not runtime-tested, and Desktop drops unsaved `server_url` changes back to `100.78.60.25:8083` and requires manual Connect (unless `--auto-connect`). |
| **Scenario 8 — Multiple devices** | `PARTIALLY IMPLEMENTED` | Server supports concurrent static `api_tokens` + hashed `devices` rows (`validate_device_token`, `list_devices`), and both clients display `/api/v1/devices`. End-to-end onboarding of Android alongside Desktop is blocked by Scenario 3, and paired device tokens currently carry the same mutation/admin rights as operator tokens. |

---

## F. Build and Test Results

All commands were executed non-destructively with `--offline --locked` (no `Cargo.lock` edits, no dependency downloads).

| Directory | Command | Exit Code | Observed Result & Counts |
|---|---|---|---|
| `D:\harmonia` | `cargo fmt --check` | `0` | Formatting clean across `server`, `shared`, `desktop` |
| `D:\harmonia` | `cargo check --workspace --all-targets --offline --locked` | `0` | Compiled/checked `harmonia`, `harmonia-shared`, `harmonia-desktop` (`Finished in 1m 56s`; compiler warnings in `server`: unused `models/*`, `count_album_tracks`, `list_genres`, `list_track_genres`, `safe_path`, `revision_table`, unread `ArtistInput`/`AlbumInput` fields, deprecated `XNonce::from_slice`) |
| `D:\harmonia` | `cargo test --workspace --offline --locked` | `0` | **31 tests passed, 0 failed, 0 ignored**: `harmonia` lib (`6 passed`), `harmonia` bin (`6 passed`), `integration_tests` (`13 passed`), `harmonia-desktop` (`3 passed`), `harmonia-shared` (`3 passed`) |
| `D:\harmonia\android` | `cargo fmt --check` | `0` | Formatting clean |
| `D:\harmonia\android` | `cargo check --all-targets --offline --locked` | `0` | Host build (`dev` target, without `android-app`) checked cleanly |
| `D:\harmonia\android` | `cargo test --offline --locked` | `0` | **9 tests passed, 0 failed, 0 ignored** (`android_core_tests`: `playback_state_*`, `pairing_qr_validation_*`, `russian_default_*`, `crypto_v2_*`, `websocket_bearer_*`, `pairing_controller_v2_1_*`, `http_range_stream_*`, `sealed_host_vault_*`, `local_cache_*`; 0 tests in lib/`android_preview`) |
| `D:\harmonia\android` | `cargo check --target aarch64-linux-android --lib --features android-app --offline --locked` | `101` | Failed in `aws-lc-sys` (`cc-rs`: `clang.exe` / `aarch64-linux-android-clang` not in plain `PATH` without `cargo-ndk` / `ANDROID_NDK_HOME`) |
| `D:\harmonia\android` | `$env:ANDROID_NDK_HOME="...\ndk\26.3.11579264"; cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked` | `101` | **Failed (74 errors):** `android-app` omits `slint/backend-android-activity-06` → `slint::android` missing (`lib.rs:2011-2012`) & `sp::load_image_from_embedded_data` missing |
| `D:\harmonia\android` | `$env:ANDROID_HOME=...; $env:ANDROID_NDK_HOME=...; cargo ndk -t arm64-v8a check --lib --features "android-app,slint/backend-android-activity-06" --offline --locked` | `101` | **Failed:** `i-slint-backend-android-activity v1.19.1` build script panicked (`No Android platforms found` without `ANDROID_JAR`) |
| `D:\harmonia\android` | Full env (`JAVA_HOME`, `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_NDK_HOME`, `ANDROID_JAR=...platforms\android-34\android.jar`) + `cargo ndk -t arm64-v8a check --lib --features "android-app,slint/backend-android-activity-06" --offline --locked` | `0` | **Passed** (`Finished dev profile in 29.98s`) |

**Existing Prebuilt Android Artifacts Inspected (not rebuilt during this audit):**
- `D:\harmonia\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so` (38,473,680 bytes) & `x86_64\libharmonia_android.so` (38,369,216 bytes): ELF headers confirm links against `libEGL.so`, `libGLESv2.so`, `libandroid.so`, `libc.so`, `libdl.so`, `liblog.so`, `libm.so`, and export `ANativeActivity_onCreate`, `android_main`, `_ZNSt6__ndk113__hash_memoryEPKvm`, and all 3 `HarmoniaBridge` JNI symbols.
- `D:\harmonia\android\app\build\outputs\apk\debug\app-debug.apk` (86,770,839 bytes). No emulator/device runtime test was executed during this audit.

---

## G. Prioritized Remediation Plan

### P0 — Prevents System from Working
1. **[`Gemini`] Expose `PairingApproval.delivery_capability` on Desktop:** Update `desktop/src/main.rs` (`on_approve_pairing`) to store `delivery_capability` and `delivery_expires_at` instead of ignoring them (`let _ =`), and display a copyable hex capability (or secondary QR) in `desktop/ui/views/devices_view.slint` + `desktop/src/i18n.rs`.
2. **[`Gemini`] Fix `android/Cargo.toml` `android-app` Feature & Build Contract:** Include `slint/backend-android-activity-06` in the Android build configuration (`android-app` or target-conditional Slint dependency) and document/wire `JAVA_HOME`, `ANDROID_JAR`, and `ANDROID_NDK_HOME` consistently so standard `cargo ndk` builds do not fail out of the box.

### P1 — Critical Functionality & Security
3. **[`Gemini`] Implement WebSocket Sync on Desktop:** Connect `desktop/src/main.rs` to `/api/v1/ws` with `Authorization: Bearer` header, process `"hello"` and `Event` updates, and refresh library/device models automatically with reconnect backoff.
4. **[`Both`] Add Privilege Separation Between Operator Tokens and Paired Device Tokens:** Restrict pairing session creation, request approval/rejection, device renaming/revocation, library scan, uploads, and CRUD deletes in `server/src/api/mod.rs` (`auth_check`) to operator credentials (or explicit role claims), while verifying Android Devices tab compatibility.
5. **[`Gemini`] Fix Android `https://` & `wss://` TLS Support:** Add `rustls-platform-verifier` Android Gradle/JNI initialization (`android/app/build.gradle.kts`, `android/src/bridge.rs`) and enable `tokio-tungstenite` TLS (`rustls-tls-*`) in `android/Cargo.toml` — or reject `https://` explicitly until TLS verification is wired.
6. **[`Gemini`] Harden Android Background Playback & `HarmoniaAudioService`:** Decouple queue transitions (`completed`/`next`/`prev`) from a potentially destroyed `NativeActivity` (`ndk_context` / Slint UI loop), move `MediaPlayer.setDataSource` off the main thread, and fetch/display `EXTRA_ARTWORK_URL` (with `Bearer` auth) in notification & `MediaSession` metadata.
7. **[`Both`] Fix Cyrillic/Unicode Search & Offline Desktop Search:** Replace SQLite ASCII-only `LIKE` in `server/src/database/mod.rs` (`search_tracks`) with Unicode case-folded matching (and cover albums or clarify scope), and add local track search fallback to `desktop/src/main.rs` (`on_search`).
8. **[`Both`] Propagate Multi-Artist Credits (`track_artists`) End-to-End:** Include `artist_ids` in `TrackRow` (`server/src/database/mod.rs`) and `shared/src/models.rs::Track` (or fetch `/api/v1/tracks/{id}`), and update both Desktop and Android artist resolution & artist detail track filtering to use `track_artists` instead of only `album.album_artist_id`.
9. **[`Both`] Unify Streaming & Codec Coverage:** Remove the redundant parallel `symphonia` Range probe on Android (`android/src/lib.rs:1084-1098`) or unify playback onto one decoder pipeline so Android does not fire two stream requests or emit false decode errors on `.opus`; move Desktop `download_track` to HTTP Range / bounded streaming + shared `reqwest::Client`.

### P2 — Reliability & UX
10. **[`Both`] Fix Localhost QR Address Hazard:** Prevent `desktop/src/main.rs:953` from embedding `127.0.0.1` / `localhost` into Pairing QR codes by allowing an advertised server URL override or querying server LAN/Tailscale addresses (`server/src/netdiag.rs`) via an API endpoint.
11. **[`Gemini`] Wire Android App Lifecycle, Dynamic Insets & Reconnect:** Update Slint `inset_*` properties live from `nativeOnSafeInsets`; invoke `set_foreground` on Android pause/resume; cancel WS loop on `disconnect` (`sync_active = false`); and call `start_ws_sync()` after `test_connection`.
12. **[`Both`] Persistence, Cache Eviction & Cleanups:** Persist `server_url` in Desktop `preferences.json`; add bounded LRU eviction to Desktop `art_cache_dir` and `audio_cache`; remove or deprecate `?token=` query builders in `shared/src/client.rs:168-188`; fix `scanner.rs:189` `albums_added` counter; allow UTF-8 characters in `uploads::safe_file_name`.

### P3 — Optional Improvements
13. **[`Both`] Deduplicate Server DTOs & Clean Up Cargo Dependencies:** Migrate `server` API DTOs to `harmonia-shared` (removing dead `server/src/models/{artist,album,track}.rs` structs), bump server `[dev-dependencies]` `reqwest` from `0.12` to `0.13`, and add `"gif", "bmp"` features to `image` in `android/Cargo.toml:42`.

---

## H. Final Deployment Readiness

- **Ready Today:**
  - **Server (`server/`):** Builds cleanly and passes all 25 unit + integration tests (`6` lib + `6` bin + `13` HTTP/SQLite/pairing/Range integration tests). Ready for Windows deployment over Tailscale (`100.78.60.25:8083`) over `http://` + `ws://` **only when `[auth].tokens` is non-empty in `config.toml` and Windows Firewall restricts port `8083` to LAN/Tailnet interfaces**.
  - **Core Pairing v2.1 Crypto & Shared Contract (`shared/`, `server/src/crypto.rs`, `android/src/crypto_v2.rs`, `android/src/pairing.rs`):** Verified compatible in protocol design and isolated mock tests.

- **NOT Ready for End-to-End Production Use:**
  - **End-to-End Desktop + Server + Android Onboarding:** Blocked by Desktop discarding `delivery_capability` (P0) and missing capability handoff UI, plus QR `127.0.0.1` hazard when Desktop runs locally on the server machine.
  - **Desktop Client:** Lacks WebSocket live library sync, offline search fallback, `server_url` persistence, multi-artist credits, Range streaming, and bounded temp cache cleanup.
  - **Android Client:** Cannot compile with `--features android-app` without manual feature/env flags; untrusted/uninitialized TLS breaks `https://`/`wss://`; `MediaPlayer` + `NativeActivity` background playback lifecycle and on-device launch/streaming against a live server remain unverified in a real Android runtime; multi-artist credits and Cyrillic server search gaps affect daily library usability.
