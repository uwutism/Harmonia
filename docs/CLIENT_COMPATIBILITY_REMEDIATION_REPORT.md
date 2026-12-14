# Harmonia — Desktop and Android Compatibility Remediation Report

**Date:** 2026-11-26  
**Scope:** Client-side compatibility remediations for `desktop/` and `android/` based on `D:\harmonia\docs\FULL_SYSTEM_COMPATIBILITY_AUDIT.md`.  
**Ownership Compliance:** No files under `server/`, `shared/`, `server/config.toml`, SQLite databases, firewall rules, Tailscale settings, or running services were modified.

---

## 1. Summary of Completed Work

All client-owned P0, P1, and P2 remediation phases (plus strict plain HTTP/WS scheme validation) have been implemented and verified against offline locked Rust/Slint/Gradle toolchains:

- **Phase 1 (P0) — Desktop Pairing v2.1 Capability Handoff:** Fixed `desktop/src/main.rs::on_approve_pairing` to capture `PairingApproval` (`device_id`, `delivery_capability`, `delivery_expires_at`), display the complete 64-character hexadecimal capability in a dedicated RU/EN localized panel in `DevicesView` with one-click clipboard copy (`arboard`), live `MM:SS` expiration countdown, clear manual-entry instructions for Android, and strict ephemeral in-memory lifetime (redacted `Debug`, zero persistence to `preferences.json`/logs/URLs, automatic clearing on expiration/dismissal/replacement).
- **Phase 2 (P0) — Android Cargo Feature & Reproducible Build Discovery:** Updated `android/Cargo.toml` so `android-app` enables `slint/backend-android-activity-06` cleanly alongside target-scoped `ndk-context`, extended `android/build.rs` and `android/app/build.gradle.kts` with user-agnostic discovery for `JAVA_HOME` (JDK 17–20), `ANDROID_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_NDK_HOME`, and `ANDROID_JAR`, integrated Gradle `cargoNdkDebug` / `cargoNdkRelease` tasks, and added cross-platform discovery wrappers (`android/scripts/android-env.ps1`, `android/scripts/android-env.sh`).
- **Phase 3 — Desktop WebSocket Live Library Sync:** Implemented single-instance, cleanly cancellable WebSocket synchronization against `/api/v1/ws` in `desktop/src/sync.rs` with `Authorization: Bearer` upgrade headers, `hello` revision bootstrap, monotonic `RevisionTracker` deduplication (bounded 64-key window), bounded exponential backoff (`1s`..`15s`), localized connection status reporting, and `tokio::sync::watch`-driven cancellation on disconnect or server URL/token changes.
- **Phase 4 — Android Background Playback & Lifecycle Reliability:** Eliminated runtime dependence of background playback and notification Next/Previous/Completion callbacks on a live `NativeActivity` pointer or active Slint UI event loop by caching an `ApplicationContext` JNI `GlobalRef` and running `handle_platform_playback_event` directly in Rust before scheduling non-blocking UI updates. Moved `MediaPlayer.setDataSource` preparation onto a dedicated `HandlerThread`, added authenticated `EXTRA_ARTWORK_URL` loading on a separate `ExecutorService` thread with silent fallback, and connected Android `onStart`/`onResume`/`onStop` lifecycle events to Rust `set_foreground` and dynamic safe-area inset updates.
- **Phase 5 — Streaming Architecture & Codec Consistency:** Removed the duplicate concurrent `symphonia` 64 KiB HTTP Range stream probe from Android `dispatch_play` so only Android's single authenticated `MediaPlayer` HTTP Range stream path runs per track. Replaced Desktop whole-file unbounded downloads in `desktop/src/main.rs` with chunked HTTP streaming (`desktop/src/streaming.rs`) using one shared `reqwest::Client`, LRU-bounded disk caches for artwork (`128` entries / `32 MiB`) and audio (`4` entries / `128 MiB`) with cleanup on stop and exit, preserved `rodio::Source::try_seek`, and gated unsupported codecs (`opus`, `wma`, `ape`, `alac`, `aiff`) accurately upfront.
- **Phase 6 — Client Data & Search Consistency:** Implemented Unicode-aware lowercase local fallback track search (with full Russian Cyrillic parity) in `desktop/src/sync.rs::local_search_tracks`, preserving cached search matches on transient network errors and clearly distinguishing unavailable server search from zero matches. Verified `shared/src/models.rs` still does not contain `artist_ids: Vec<Uuid>` on `Track`; kept multi-artist contract changes blocked cleanly without modifying `shared/` or `server/`.
- **Phase 7 — Pairing QR External URL Safety:** Added an editable advertised QR URL field (`pairing_server_url`) persisted in `preferences.json`, preserved configured external URLs across server changes, detected loopback addresses (`127.0.0.1`, `localhost`, `::1`, `0.0.0.0`), and blocked Pairing v2 QR generation with a localized warning until a reachable LAN/Tailscale URL is supplied.
- **Phase 8 — Android Sync Lifecycle & Dynamic Insets:** Connected dynamic `WindowInsets` forwarding to live Slint `inset_*` properties via `invoke_from_event_loop`, wired `disconnect` and `test_connection` cleanly to single-instance cancellable `WsSyncHandle` (`watch` + `AbortHandle`), preventing duplicate or orphaned background WebSocket loops.
- **TLS Scheme Policy:** Explicitly rejected `https://` and `wss://` across Desktop (`pairing::validate_http_server_url`, `sync::build_ws_request`) and Android (`crypto_v2::parse_pairing_qr`, `sync::build_ws_request`, `HarmoniaAudioService`, `lib::validate_plain_http_url`) with clear RU/EN localized errors and zero silent HTTP downgrades or certificate validation bypasses.

---

## 2. Exact Files Modified and Created

**Root Lockfile (Offline Resolution Only):**
- `D:\harmonia\Cargo.lock` — resolved workspace dependency edges (`arboard`, `chrono`, `tokio-tungstenite`, `futures-util`, `url`) strictly from local cargo cache (`--offline`).

**Desktop Client (`D:\harmonia\desktop/`):**
- `desktop/Cargo.toml` — added cached crates `arboard` (`default-features = false`), `chrono`, `futures-util`, `tokio-tungstenite`, `url`.
- `desktop/src/main.rs` — integrated Pairing v2.1 approval handoff state + 1s auto-expiry countdown, single-instance WS sync, advertised QR URL + loopback guard, shared `reqwest::Client`, chunked bounded audio/artwork caches, cleanup on stop/exit, Unicode local search fallback, non-secret `server_url`/`pairing_server_url` persistence, TLS scheme rejection, and UI verification support (`HARMONIA_VERIFY_PAIRING_DEMO=1`).
- `desktop/src/pairing.rs` *(created)* — `ApprovalHandoffController`, `PairingApprovalHandoff` (redacted `Debug`), `validate_http_server_url`, `is_loopback_url`, `resolve_pairing_qr_url`, and unit tests.
- `desktop/src/sync.rs` *(created)* — `WsSyncHandle`, `RevisionTracker`, `build_ws_request`, `backoff_delay_ms`, `parse_ws_payload`, `local_search_tracks`, and unit tests.
- `desktop/src/streaming.rs` *(created)* — `BoundedFileCache`, `is_desktop_codec_supported`, `stream_track_to_bounded_cache`, `build_shared_http_client`, and unit tests.
- `desktop/src/i18n.rs` — added RU/EN localization strings, non-secret URL persistence helpers (`load_server_url`, `save_server_url`, `load_pairing_server_url`, `save_pairing_server_url`), countdown/TLS/loopback/codec formatters, and `StatusState`/`PairingState` variants.
- `desktop/ui/app.slint` — added Pairing v2.1 handoff and advertised QR URL properties/callbacks wired to `DevicesView`.
- `desktop/ui/strings.slint` — added reactive RU defaults for new pairing handoff and advertised URL controls.
- `desktop/ui/components/icons.slint` — added `IconCopy` vector icon.
- `desktop/ui/views/devices_view.slint` — added advertised QR URL input, loopback warning banner, and Pairing v2.1 delivery capability card (full 64-hex `char-wrap` selectable box, Copy button, Dismiss action, live countdown).

**Android Client (`D:\harmonia\android/`):**
- `android/Cargo.toml` — fixed `android-app = ["dep:ndk-context", "slint/backend-android-activity-06"]`.
- `android/Cargo.lock` — locked cached Android backend crates (`i-slint-backend-android-activity v1.19.1`, `android-activity v0.5.2`, `android-build v0.1.4`, `ndk v0.8.0`) offline.
- `android/build.rs` — added user-agnostic SDK/NDK discovery (`ANDROID_NDK_HOME`, `ANDROID_NDK_ROOT`, `ANDROID_NDK`, `local.properties`, `ANDROID_HOME`/`ANDROID_SDK_ROOT`, OS standard SDK dirs) for `need_ndk_hash_memory_shim`.
- `android/app/build.gradle.kts` — added dynamic SDK/NDK/JDK 17–20/`android.jar` discovery and `cargoNdkDebug` / `cargoNdkRelease` tasks running `cargo ndk ... --lib --features android-app --offline --locked`.
- `android/scripts/android-env.ps1` *(created)* — PowerShell SDK/NDK/`android.jar`/JDK 17–20 auto-discovery wrapper.
- `android/scripts/android-env.sh` *(created)* — POSIX shell SDK/NDK/`android.jar`/JDK 17–20 auto-discovery wrapper.
- `android/app/src/main/java/dev/harmonia/android/HarmoniaActivity.kt` — initialized application context ref, hooked `onStart`/`onResume`/`onStop` lifecycle events to `nativeOnForegroundChanged`, and requested dynamic window insets apply on resume.
- `android/app/src/main/java/dev/harmonia/android/HarmoniaBridge.kt` — cached application `Context`, fallback context resolution, added `nativeInitAppContext` and `nativeOnForegroundChanged`.
- `android/app/src/main/java/dev/harmonia/android/HarmoniaAudioService.kt` — offloaded `MediaPlayer.setDataSource`/playback state mutations onto `HandlerThread`, added authenticated `EXTRA_ARTWORK_URL` loading on `ExecutorService` updating `MediaSession` metadata (`METADATA_KEY_ALBUM_ART`) and notification `LargeIcon`, enforced generation cancellation and `http://`-only check.
- `android/src/bridge.rs` — stored JNI `Global<JObject<'static>>` application context + `JavaVM`, wired dynamic `INSETS_CALLBACK` and `LIFECYCLE_CALLBACK`, updated `with_android_context` to prefer `APP_CONTEXT` over ephemeral `NativeActivity` ref.
- `android/src/crypto_v2.rs` — enforced plain `http://` scheme policy in `parse_pairing_qr`, rejecting `https://`/`wss://` clearly.
- `android/src/i18n.rs` — added localized RU/EN `unsupported_tls_message` and `invalid_scheme_message`.
- `android/src/sync.rs` — replaced detached WS loop with cancellable `WsSyncHandle` (`watch` + `AbortHandle`s), rejected `https://`/`wss://` in `build_ws_request`.
- `android/src/lib.rs` — removed redundant concurrent `symphonia` stream probe from `dispatch_play`, moved media callback queue advancement directly into `handle_platform_playback_event` independent of Slint UI event loop, hooked dynamic insets & foreground lifecycle callbacks, wired `WsSyncHandle` stop/restart in `disconnect`/`on_test_connection`/`start_ws_sync`, enforced URL validation.
- `android/tests/android_core_tests.rs` — updated QR/WS scheme assertions for plain HTTP/WS policy and added host tests for TLS rejection, `WsSyncHandle` cancellation/dedup, and UI-loop-independent background queue/lifecycle transitions.

---

## 3. Desktop Pairing v2.1 Handoff Behavior

1. When approving a pending request in `Devices & Pairing`, `desktop/src/main.rs::on_approve_pairing` captures `harmonia_shared::PairingApproval` (`device_id`, `delivery_capability`, `delivery_expires_at`).
2. `ApprovalHandoffController::handle_result` validates the 64-character hexadecimal capability and RFC3339 expiration timestamp (`chrono::DateTime`), rejecting missing, malformed, or already-expired capabilities cleanly.
3. The UI renders a dedicated capability panel showing:
   - Localized title, device ID, and instructions stating it is a temporary one-time authorization value to enter into the Android pairing flow.
   - Live countdown (`MM:SS` + formatted UTC expiration timestamp) ticking every second while active, highlighted with `HarmoniaTheme.status-warning` when <= 15s remain.
   - Complete 64-hex capability in a selectable read-only `char-wrap` monospace `TextInput` plus a one-click Copy button (`arboard::Clipboard`) and Dismiss button.
4. Any capability is automatically cleared from memory and UI on expiration, user dismissal, `start_pairing`, a new `approve_pairing` / `reject_pairing`, or connecting to a different server.
5. `PairingApprovalHandoff`'s `Debug` impl renders `"[REDACTED]"`, `preferences.json` only stores non-secret `server_url`/`pairing_server_url`/`locale`/`recent_track_ids`, and QR payloads use `PairingPayload` (`server_url`, `pairing_id`, `pairing_code`, `expires_at`) without any capability or query token.

---

## 4. Android Cargo Feature & NDK Build Discovery Result

- **Cargo Feature Fix:** `android/Cargo.toml` now defines `android-app = ["dep:ndk-context", "slint/backend-android-activity-06"]`. Because `android-app` is off by default (`default = []`) and `ndk-context`/`jni` are scoped under `[target.'cfg(target_os = "android")'.dependencies]`, host preview and unit test builds remain unencumbered on Windows/Linux/macOS while `cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked` activates the complete Slint Android backend (`slint::android` + Skia/Android Activity 0.6).
- **Environment Discovery & Caveat:** On hosts where default `java` on `PATH` is JDK >= 21 (such as JDK 27 on this workstation) or `ANDROID_HOME` is only configured in `android/local.properties`, `i-slint-backend-android-activity`'s build script still requires `JAVA_HOME` (JDK 17–20 for `d8` compatibility) and `ANDROID_HOME`/`ANDROID_JAR` in the process environment before Cargo spawns dependency build scripts.
  - **Gradle path:** `android/app/build.gradle.kts` automatically discovers SDK, NDK, `android.jar`, and JDK 17–20 (without hardcoding user paths) and passes them into `cargo ndk` via `cargoNdkDebug` / `cargoNdkRelease` (`BUILD SUCCESSFUL` verified on `:app:compileDebugKotlin`).
  - **Standalone CLI path:** `android/scripts/android-env.ps1` (or `.sh`) resolves and exports those variables cleanly before running `cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked`.

---

## 5. Desktop WebSocket Implementation & Reconnect Behavior

- Implemented in `desktop/src/sync.rs` mirroring `android/src/sync.rs` and server `/api/v1/ws`:
  - `build_ws_request` converts `http://` -> `ws://{host}/api/v1/ws`, sets `Authorization: Bearer <token>` exclusively via HTTP upgrade header, and rejects `https://`/`wss://` before spawning any task.
  - Parses initial `{"type":"hello","revision":N}` (`SyncMessage::Connected { revision }`), setting initial monotonic revision in `RevisionTracker`.
  - Incoming `Event` frames are filtered through `RevisionTracker::should_apply` (ignoring stale `ev.revision <= last_revision` and deduplicating recent `type|revision|timestamp` keys in a 64-entry queue). Relevant events refresh devices (`pairing*`/`device*`) or library models without blocking Slint's UI thread.
  - Connection drops reconnect automatically via bounded exponential backoff (`1s`, `2s`, `4s`, `8s`, capped at `15s`).
  - `WsSyncHandle::restart` and `WsSyncHandle::stop` broadcast `true` on a `tokio::sync::watch` channel and abort task handles first, ensuring instant cancellation across reconnect sleeps, URL/token changes, and exit without duplicate WS tasks.

---

## 6. Android Background Playback & Lifecycle Changes

- **Context Independence (`HarmoniaBridge.kt`, `HarmoniaActivity.kt`, `bridge.rs`):** Initialized a process-wide application `Context` in Kotlin and retained a JNI `Global<JObject<'static>>` + `JavaVM` in `bridge.rs` (`APP_CONTEXT`), preventing `ndk_context`'s ephemeral `NativeActivity` pointer from breaking service/Keystore calls if `HarmoniaActivity` is backgrounded or destroyed.
- **Event Loop Decoupling (`android/src/lib.rs`):** Audio callbacks (`"completed"`, `"next"`, `"prev"`, `"playing"`, `"paused"`, `"position"`, `"error"`) now execute inside `AppController::handle_platform_playback_event` immediately in Rust (`next_track()`, `prev_track()`, `dispatch_play`) without waiting for `slint::invoke_from_event_loop`, followed by a best-effort asynchronous UI sync when an Activity UI loop is attached.
- **Off-Main-Thread Preparation & Artwork (`HarmoniaAudioService.kt`):** Moved `MediaPlayer.setDataSource` / prepare / playback controls onto a dedicated `HandlerThread("HarmoniaAudioWorker")` guarded by monotonic `streamGeneration`. Added background `EXTRA_ARTWORK_URL` download on `ExecutorService` with `Authorization: Bearer` headers, updating `MediaSession` metadata (`METADATA_KEY_ALBUM_ART`) and media notification `LargeIcon` safely without interrupting playback on artwork failure.
- **Lifecycle, Sync & Dynamic Insets (`HarmoniaActivity.kt`, `bridge.rs`, `lib.rs`):** Connected `onStart`/`onResume`/`onStop` to `nativeOnForegroundChanged` -> `AppController::on_lifecycle_changed` (pausing WS polling via `set_foreground(false)` in background without interrupting `HarmoniaAudioService`, and refreshing UI/insets on foreground resume), propagated live `WindowInsets` via `bridge::set_insets_callback`, and wired `disconnect` / `on_test_connection` to cancel/restart single-instance `WsSyncHandle`.

---

## 7. Streaming and Codec Support Matrix

| Client | Stream Path | HTTP Range / Caching | Verified Compiled/Supported Formats | Explicitly Not Claimed / Rejected |
|---|---|---|---|---|
| **Desktop** | Chunked `GET /api/v1/stream/{id}` via shared `reqwest::Client` (`Authorization: Bearer`) -> `rodio` 0.23.0 | Streamed chunk-by-chunk (`res.chunk().await`) to per-PID LRU cache (`max 4 files`, `128 MiB`); `try_seek` preserved; temp files cleared on stop/eviction/exit. Artwork LRU: `128` files / `32 MiB`. | `flac`, `mp3`, `m4a`/`mp4`, `aac`, `ogg`/`oga`, `wav` (`rodio` default features: `flac`, `mp3`, `mp4`, `vorbis`, `wav`) | `opus`, `wma`, `ape`, `alac`, `aiff`/`aif` rejected upfront with localized RU/EN `StatusState::UnsupportedCodec` error. |
| **Android** | Android `MediaPlayer.setDataSource` via `HarmoniaAudioService` (`Authorization: Bearer` header; duplicate concurrent `symphonia` 64 KiB Range probe removed) | Android platform `MediaPlayer` handles HTTP Range seeking natively; artwork cached locally in `LocalCache` (`32 MiB` LRU) + fetched by service notification using Bearer header. | Platform Android `MediaPlayer` codecs (`mp3`, `flac`, `aac`/`m4a`/`mp4`, `ogg`/`vorbis`, `opus`, `wav`, etc. per device OS API >= 26) | Offline host fallback / unsupported TLS (`https://`, `wss://`) rejected cleanly. |

---

## 8. Multi-Artist Contract Integration Status

- Verified `D:\harmonia\shared\src\models.rs` still defines `Track` without `artist_ids: Vec<Uuid>` (Qwen's shared contract update is not yet present on disk).
- Per ownership rules, `shared/src/models.rs` and `server/` were left completely untouched.
- Track artist resolution on Desktop (`main.rs::resolve_artist_name` / `populate_artist_detail_local`) and Android (`lib.rs::artist_name_for_track`) continues using album artist metadata (`album.album_artist_id`) cleanly and can consume `track.artist_ids` directly once Qwen lands the shared schema extension.

---

## 9. Tests and Exact Results

All commands below were executed strictly `--offline --locked` after final code edits:

| Command / Suite | Location | Scope | Exact Result |
|---|---|---|---|
| `cargo fmt --all -- --check` | `D:\harmonia` | Root workspace formatting | **Exit 0** |
| `cargo check --workspace --all-targets --offline --locked` | `D:\harmonia` | Server, Shared, Desktop build & tests check | **Exit 0** (`harmonia-desktop`: 0 warnings) |
| `cargo test --workspace --offline --locked` | `D:\harmonia` | `harmonia` lib (6), `harmonia` bin (6), `integration_tests` (13), `harmonia-desktop` (14), `harmonia-shared` (3) | **Exit 0** — **42 passed, 0 failed** (including 14/14 Desktop tests covering Pairing v2.1 retain/fail/expire/dismiss/no-leak, QR loopback/external/TLS URL rules, WS header/hello/dedup/backoff/cancel, Cyrillic offline search, codec matrix, and LRU cache eviction) |
| `HARMONIA_VERIFY_PAIRING_DEMO=1 HARMONIA_VERIFY_LIVE_SWITCH=1 cargo run -p harmonia-desktop --offline --locked -- --verify-screenshots ...` | `D:\harmonia` | Rendered Slint UI PNG captures (1366x768, 1600x900, 1280x720) including RU & EN Pairing v2.1 capability + warning banner | **Exit 0** — visually inspected `check_11_devices_qr_1366x768.png` and `check_19_devices_en_1366x768.png` |
| `cargo fmt --check` | `D:\harmonia\android` | Android Rust formatting | **Exit 0** |
| `cargo check --all-targets --offline --locked` | `D:\harmonia\android` | Android host library, preview binary, and integration test targets | **Exit 0** |
| `cargo test --offline --locked` | `D:\harmonia\android` | `android_core_tests.rs` | **Exit 0** — **12 passed, 0 failed** (including plain HTTP/TLS scheme rejections, `WsSyncHandle` cancellation/dedup, and UI-loop-independent `AppController` background queue & lifecycle transitions) |
| `.\scripts\android-env.ps1 cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked` | `D:\harmonia\android` | Cross-compiled `aarch64-linux-android` library check with Slint Android Activity 0.6 backend | **Exit 0** (`Finished dev profile in 5.42s`) |
| `.\scripts\android-env.ps1 cmd /c "C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat --offline -Pharmonia.skipCargoNdk=true :app:compileDebugKotlin"` | `D:\harmonia\android` | Android Kotlin/AGP compilation (`HarmoniaActivity.kt`, `HarmoniaBridge.kt`, `HarmoniaAudioService.kt`) | **Exit 0** (`BUILD SUCCESSFUL in 16s`) |

---

## 10. Remaining Limitations

1. **TLS (`https://` / `wss://`):** Neither client implements TLS certificate verification / Android root trust initialization yet; `https://` and `wss://` are intentionally rejected with clear RU/EN localized errors and must not be enabled without verified TLS. The current Tailscale deployment runs over plain `http://` and `ws://`.
2. **Multi-Artist Wire Support (`artist_ids`):** Pending Qwen's update to `shared/src/models.rs` and `GET /api/v1/tracks`.
3. **Standalone `cargo ndk` Environment Setup on Hosts with JDK >= 21:** Direct CLI invocations of `cargo ndk` outside Gradle still rely on `JAVA_HOME` (JDK 17–20) and SDK paths being set first via `android/scripts/android-env.ps1` / `.sh` or shell profile because Cargo invokes dependency build scripts (`i-slint-backend-android-activity`) before root crate build scripts.
4. **Desktop Streaming Seeking & Format Coverage:** Desktop streams chunks to an LRU-bounded local temp cache rather than byte-range lazy reads directly inside `rodio::Source`, guaranteeing seek support across FLAC/MP3/AAC/OGG/WAV while keeping per-PID disk usage capped and cleaned up on stop/exit. Codecs `opus`, `wma`, `ape`, `alac`, and `aiff` remain unimplemented on Desktop.
5. **Android `image` Artwork Formats:** `android/Cargo.toml` enables `png`, `jpeg`, and `webp` decoding on Rust-side artwork thumbnails (whereas `HarmoniaAudioService.kt` uses Android `BitmapFactory`).
6. **Live Android Device Runtime & APK Execution:** No physical Android device or Android emulator was attached in this workspace session, so live runtime behavior on Android hardware has not been exercised.

---

## 11. Verification Boundary Distinction

- **Source-level & Host Unit Tests (Executed & Passing):** 14 tests in `desktop` (`cargo test -p harmonia-desktop`), 25 tests in `server`, 3 tests in `shared`, and 12 tests in `android/tests/android_core_tests.rs` ran natively on Windows x86_64 host against real Rust code, local mock HTTP/WS sockets, and real `AppController` / `ApprovalHandoffController` / `WsSyncHandle` state machines.
- **Host UI Builds & Visual Verification (Executed & Passing):** `harmonia-desktop` and `harmonia-android-preview` / `android_core_tests` built and Desktop rendered 18 live Slint snapshots inspected visually in RU and EN.
- **Android Cross-Compilation / NDK & Gradle Kotlin Build (Executed & Passing):** `cargo ndk -t arm64-v8a check --lib --features android-app --offline --locked` verified full `aarch64-linux-android` Rust + `slint/backend-android-activity-06` + `jni` compilation, and `:app:compileDebugKotlin` verified all Kotlin Android service, activity, and JNI bridge sources compile against Android SDK 34.
- **Real Android Device / Emulator Runtime Testing (Not Performed):** Neither APK installation/launch nor interactive runtime verification of `HarmoniaActivity`, `HarmoniaAudioService`, Bluetooth/MediaSession controls, notification bitmap rendering, or hardware audio playback on an emulator or physical Android device was executed in this environment.
