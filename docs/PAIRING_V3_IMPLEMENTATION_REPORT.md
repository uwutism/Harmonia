# Harmonia — Authorization and Device Pairing v3 Final Verification & Stabilization Report

**Date:** 2026-11-26  
**Scope:** Formatting completion, stabilization fixes, workspace test blocker investigation, migration compatibility review, security & direct-vs-QR parity audit, error-handling audit, environment integrity verification, and post-format package/artifact rebuilds across `shared/`, `server/`, `desktop/`, and `android/`.

---

## 1. Overall Verification Matrix

| Check / Area | Status | Observed Evidence |
| --- | --- | --- |
| Formatting (`cargo fmt --all` & `android/Cargo.toml`) | **PASS** | `cargo fmt --all -- --check` exited `0`; `cargo fmt --manifest-path D:\harmonia\android\Cargo.toml -- --check` exited `0` |
| `harmonia-shared` unit tests | **PASS** | `cargo test -p harmonia-shared --offline --locked`: `11 passed; 0 failed; 0 ignored` (exit `0`) |
| `harmonia` Server lib & integration tests | **PASS** | `cargo test -p harmonia --lib --test integration_tests --offline --locked`: `lib` `6 passed; 0 failed`; `integration_tests` `21 passed; 0 failed; 0 ignored` (exit `0`) |
| `harmonia` Server binary compilation check | **PASS** | `cargo check -p harmonia --bin harmonia --offline --locked` exited `0` (`Finished dev profile`) |
| `harmonia-desktop` unit/keyring tests & EXE build | **PASS** | `cargo test -p harmonia-desktop --bin harmonia-desktop --offline --locked`: `20 passed; 0 failed; 0 ignored` (incl. isolated Windows Credential Manager test); `cargo build -p harmonia-desktop --offline --locked` exited `0` |
| `harmonia-android` core tests, ARM64 NDK, & signed APK | **PASS** | `cargo test --manifest-path D:\harmonia\android\Cargo.toml --offline --locked`: `lib` `7 passed; 0 failed`, `android_preview` `0`, `android_core_tests` `13 passed; 0 failed`; NDK `.so` + Gradle `:app:assembleDebug` + `apksigner verify` exited `0` |
| Workspace test run (`cargo test --workspace --offline --locked`) | **BLOCKED** | Running production server `PID 12680` (`D:\harmonia\target\debug\harmonia.exe`) locks `harmonia.exe` output linking (`ld.exe: ... Permission denied`, exit `1`) |
| `0006_pairing_v3.sql` compatibility review | **PASS** | Code & schema audit confirms strictly additive changes, null-safe legacy handling, and zero edits to `devices` rows/hashes (not applied to production DB) |
| Pairing v3 security, QR/direct parity, & error handling audit | **PASS** | Reviewed across server, shared, Desktop, and Android; 4 stabilization fixes applied before final format/test/build runs (minor Desktop keyring UI log note documented in §5.3) |
| Production server/config/firewall/Tailscale integrity check | **PASS** | `PID 12680` untouched (running since `26.11.2026 17:43:16`); `server/config.toml` untouched (`24.11.2026 17:34:07`); Tailscale & `Harmonia (Tailscale 8083)` firewall rule unchanged |
| Live production server upgrade & physical Android/Tailscale E2E | **NOT RUN** | `PID 12680` preserved untouched; `adb.exe devices -l` showed `List of devices attached` (no phone connected) |

---

## 2. Exact Files Changed During This Stabilization Pass

### 2.1 Stabilization Fixes
1. [discovery.rs](file:///D:/harmonia/shared/src/discovery.rs):
   - Tightened `resolve_server_endpoint` so that when `expected_server_id` is `Some(...)` and non-empty, an endpoint returning an empty/missing `server_id` is recorded as `EndpointResolutionError::ServerIdentityMismatch` (consistent with `identity_matches`) rather than returning `Ok(...)` and risking credential disclosure. Legacy pre-v3 servers continue to work when no `server_id` is bound (`expected_server_id` is `None`).
   - Added an explicit unit test assertion verifying empty `server_id` rejection when `expected_server_id` is set.
2. [pairing.rs](file:///D:/harmonia/android/src/pairing.rs):
   - Updated `submit_qr` to probe `verify_server_health` **before** posting `POST /api/v1/pairing/requests` (tolerating `404`/`405`/`501` only for minimal mock servers), giving QR pairing pre-submission health/identity parity with `submit_direct`.
   - Updated `poll_and_complete` failover condition to `rec.endpoint_urls.len() > 1 || rec.server_id.is_some()` and set `try_discovery = rec.server_id.is_some()` so QR and direct pairing share mid-pairing endpoint roaming while never probing arbitrary LAN servers when `server_id` is unset.
3. [lib.rs](file:///D:/harmonia/android/src/lib.rs):
   - Added `Err(PairingError::Storage(_)) => true` to stop `start_pairing_poll_loop` immediately on Keystore errors.
   - Guarded `on_select_discovered_server` so an already-paired instance (`bearer_token` present) does not mutate `RuntimeState.server_url` / `endpoint_urls` prior to `on_test_connection` verifying `server_id`.
4. [main.rs](file:///D:/harmonia/desktop/src/main.rs):
   - Guarded `on_select_discovered_server` (`has_bound_identity = !s.token.is_empty() && s.server_id.is_some()`) so already-bound `SharedState.endpoint_urls` are updated only after `on_connect` verifies `server_id`.

### 2.2 Formatting (`cargo fmt --all` & `cargo fmt --manifest-path D:\harmonia\android\Cargo.toml`)
Note: `D:\harmonia\Cargo.toml` lists `members = ["server", "shared", "desktop"]`, so `android/` was formatted explicitly alongside `cargo fmt --all`. Whitespace/line-wrapping updates only were applied to:
- [discovery.rs](file:///D:/harmonia/shared/src/discovery.rs)
- [main.rs](file:///D:/harmonia/server/src/main.rs)
- [pairing.rs](file:///D:/harmonia/server/src/api/pairing.rs)
- [integration_tests.rs](file:///D:/harmonia/server/tests/integration_tests.rs)
- [main.rs](file:///D:/harmonia/desktop/src/main.rs)
- [pairing.rs](file:///D:/harmonia/desktop/src/pairing.rs)
- [lib.rs](file:///D:/harmonia/android/src/lib.rs)
- [pairing.rs](file:///D:/harmonia/android/src/pairing.rs)
- [android_core_tests.rs](file:///D:/harmonia/android/tests/android_core_tests.rs)

---

## 3. Final Test Results, Workspace Blocker, & Built Artifacts

### 3.1 Package-Level Tests & Checks (All Run After Final Formatting)

- **Formatting checks:**
  - `cargo fmt --all -- --check` -> exit `0` (**PASS**)
  - `cargo fmt --manifest-path D:\harmonia\android\Cargo.toml -- --check` -> exit `0` (**PASS**)
- **`harmonia-shared` (`cargo test -p harmonia-shared --offline --locked`) — PASS:**
  - `11 passed; 0 failed; 0 ignored` (unit) + `0` doc-tests, incl. `discovery::tests::discover_and_resolve_endpoints_preserve_identity_and_block_mismatch`.
- **`harmonia` server (`cargo test -p harmonia --lib --test integration_tests --offline --locked`) — PASS:**
  - Unit tests (`src\lib.rs`): `6 passed; 0 failed` (`crypto::tests::*`).
  - Integration tests (`tests\integration_tests.rs`): `21 passed; 0 failed; 0 ignored`, incl. `pairing_v3_direct_discovery_idempotency_and_zero_manual_capability` and `pairing_v3_pending_expiry_and_identity_mismatch_protection`.
  - Server binary check (`cargo check -p harmonia --bin harmonia --offline --locked`): exit `0` (`Finished dev profile in 2.05s`).
- **`harmonia-desktop` (`cargo test -p harmonia-desktop --bin harmonia-desktop --offline --locked`) — PASS:**
  - `20 passed; 0 failed; 0 ignored`, incl. `qr_tests::windows_credential_manager_keyring_roundtrip_isolated_entry`, `pairing::tests::v3_empty_capability_approval_succeeds_as_approved_auto`, and `pairing::tests::desktop_prefs_persist_server_id_and_endpoints_without_secrets`.
- **`harmonia-android` (`cargo test --manifest-path D:\harmonia\android\Cargo.toml --offline --locked`) — PASS:**
  - Unit tests (`src\lib.rs`): `7 passed; 0 failed`.
  - `src\bin\android_preview.rs`: `0 passed; 0 failed`.
  - Integration suite (`tests\android_core_tests.rs`): `13 passed; 0 failed`, incl. `pairing_v3_direct_zero_manual_capability_and_endpoint_roaming`, `pairing_controller_v2_1_header_only_retry_and_save_before_ack`, `sealed_host_vault_roundtrip_tamper_detection_and_clear`, and `websocket_bearer_auth_and_revision_dedup`.

### 3.2 Workspace Test Blocker Investigation (`cargo test --workspace`)

- **Command:** `cargo test --workspace --offline --locked --no-run` (exited `1`) — **BLOCKED**.
- **Exact Blocker:**
  ```text
  ld.exe: cannot open output file D:\harmonia\target\debug\build\harmonia/2d98c71d04e1b9e8\out\harmonia.exe: Permission denied
  error: could not compile `harmonia` (bin "harmonia") due to 1 previous error
  ```
- **Cause Verified:** Live server process `PID 12680` (`"D:\harmonia\target\debug\harmonia.exe"`, `CreationDate: 26.11.2026 17:43:16`) holds an active Windows file/executable lock in the workspace default `target\debug` output path while `cargo test --workspace` compiles and links `harmonia (bin "harmonia")` test targets. Per authorization rules, `PID 12680` was left untouched; all server code, migrations tests, and API/WebSocket integration suites remain covered via `--lib --test integration_tests` plus `cargo check --bin harmonia`.

### 3.3 Built Client Artifacts Verified After Formatting

- **Desktop Executable (`cargo build -p harmonia-desktop --offline --locked`) — PASS:**
  - File: [harmonia-desktop.exe](file:///D:/harmonia/target/debug/harmonia-desktop.exe)
  - Size: `619553324` bytes (`LastWriteTime`: `26.11.2026 20:29:58`)
  - SHA-256: `BC3BA0C41CBCFCDEF21A9CFD1AB061F51D0CE0E597A4B9B077EC363D95989807`
- **Android ARM64 Native Library & Debug APK (`.\scripts\android-env.ps1`, `cargo ndk`, `:app:assembleDebug`, `apksigner`) — PASS:**
  - Native `.so`: [libharmonia_android.so](file:///D:/harmonia/android/app/src/main/jniLibs/arm64-v8a/libharmonia_android.so) — Size: `389590136` bytes (`26.11.2026 20:32:08`), SHA-256: `A9A7B4BC94C29B024B3AC276FE94A3272DD3590531B3FC209E316835B27E7242`
  - Signed APK: [app-debug.apk](file:///D:/harmonia/android/app/build/outputs/apk/debug/app-debug.apk) — Size: `139230071` bytes (`26.11.2026 20:33:09`), SHA-256: `A451BDF1A140CB7755AF0F1218A6F3F747BAA1B94D8339CF2B546C8E19A15C56`
  - `apksigner verify --verbose` (`build-tools\34.0.0\apksigner.bat`): `Verifies`, `Verified using v2 scheme (APK Signature Scheme v2): true`, `Number of signers: 1`.

---

## 4. Migration Compatibility Review (`0006_pairing_v3.sql`)

Reviewed [0006_pairing_v3.sql](file:///D:/harmonia/server/migrations/0006_pairing_v3.sql) alongside [0001_init.sql](file:///D:/harmonia/server/migrations/0001_init.sql), [0002_genres.sql](file:///D:/harmonia/server/migrations/0002_genres.sql), [0003_pairing.sql](file:///D:/harmonia/server/migrations/0003_pairing.sql), [0004_pairing_security_v2.sql](file:///D:/harmonia/server/migrations/0004_pairing_security_v2.sql), and [0005_pairing_delivery_ack.sql](file:///D:/harmonia/server/migrations/0005_pairing_delivery_ack.sql) (NOT applied to production DB):

1. **`server_metadata` table (`CREATE TABLE IF NOT EXISTS`):** Purely additive key/value table storing persistent `server_id`; zero collision with existing tables.
2. **`pairing_requests` columns (`idempotency_key TEXT`, `expires_at TEXT`, `client_owned_capability INTEGER NOT NULL DEFAULT 0`):** Strictly additive `ALTER TABLE ... ADD COLUMN` statements without table rebuilds or foreign key rewrites. Existing rows cleanly populate `NULL` for `idempotency_key`/`expires_at` and `0` for `client_owned_capability` (preserving v2.1 approval semantics if any legacy pending row exists). Queries in [api/pairing.rs](file:///D:/harmonia/server/src/api/pairing.rs) filter `expires_at IS NOT NULL` before expiring stale pending rows.
3. **Partial unique index `idx_pairing_requests_idempotency`:** Scoped `WHERE idempotency_key IS NOT NULL`, preventing collisions across existing `NULL` rows.
4. **Previously paired devices (`devices` table):** Untouched (`token_hash`, `revoked_at`, `created_at`, `last_seen_at` remain intact). Existing device Bearer tokens stay valid immediately after migration.
5. **`pairing_sessions.status`:** Has no `CHECK` constraint (`0003_pairing.sql`), so `'direct'` sessions created by direct pairing insert cleanly, and QR validation (`submit_request`) enforces `status == "pending"` so `'direct'` sessions cannot be replayed via QR flows.

---

## 5. Security, Direct-vs-QR Parity, & Error-Handling Review Findings

### 5.1 Security Properties Verified in Code
1. **Server identity verification before sending credentials:** `resolve_server_endpoint` ([discovery.rs](file:///D:/harmonia/shared/src/discovery.rs)) and Android `submit_direct` / `submit_qr` ([pairing.rs](file:///D:/harmonia/android/src/pairing.rs)) verify `/api/v1/health`. After this pass's fix, any bound client (`expected_server_id = Some(...)`) rejects both mismatched and empty `server_id` responses with `ServerIdentityMismatch` before issuing authenticated requests or overwriting stored credentials. Clients with `server_id = None` (e.g., Desktop prior to server v3 upgrade) continue to connect normally and record `server_id` once available.
2. **Credential persistence & automatic reconnect:** Desktop persists tokens in Windows Credential Manager via `keyring` (`save_token`/`load_token`/`delete_token`, storing only non-secret URLs/`server_id` in preferences) and auto-connects on startup (`has_auto_reconnect_creds`). Android persists `StoredCredentials` and `PendingPairingRecord` via `AndroidKeystoreStore` (`KeystoreSecureStorage.kt` + `APP_CLASS_LOADER` JNI fix in [bridge.rs](file:///D:/harmonia/android/src/bridge.rs)) with `Zeroize` on drop, automatically resumes background pairing polling on launch, and saves decrypted tokens strictly **before** calling `POST /api/v1/pairing/requests/{id}/ack`.
3. **Endpoint roaming without unnecessary re-pairing:** Both Desktop and Android persist merged `endpoint_urls` alongside `server_id` and resolve failover endpoints matching `server_id` across LAN/Tailscale on startup, settings reconnect, and Android mid-pairing polling.
4. **Immediate revocation & WebSocket shutdown:** `revoke_device` ([api/pairing.rs](file:///D:/harmonia/server/src/api/pairing.rs)) stamps `revoked_at` and publishes `"device.revoked"`; `validate_device_token` enforces `revoked_at IS NULL`; `handle_ws` ([api/mod.rs](file:///D:/harmonia/server/src/api/mod.rs)) immediately sends `Message::Close(None)` on matching `device.revoked` events (plus 15s DB liveness check); both Desktop ([sync.rs](file:///D:/harmonia/desktop/src/sync.rs)) and Android ([sync.rs](file:///D:/harmonia/android/src/sync.rs)) permanently halt WebSocket reconnect loops and emit `SyncMessage::Disconnected("unauthorized")` -> `AuthError("401 Unauthorized")` upon HTTP `401`/`403` (verified by `pairing_v3_direct_discovery_idempotency_and_zero_manual_capability`).
5. **Idempotent requests & approvals:** Server `submit_request` enforces `idempotency_key` deduplication (validating matching `public_key` -> `409` on mismatch, matching `client_capability` -> `401` on mismatch, rejecting `expired` -> `410` and `rejected` -> `409`), while `approve_request` returns the existing `device_id` cleanly on repeated calls without duplicating `devices` rows or re-emitting capabilities.
6. **Capabilities & plain-HTTP policy:** `client_capability` and `delivery_capability` travel exclusively in `Authorization: Bearer` headers, are stored server-side only as hashes (`delivery_capability_hash`), use X25519 + HKDF-SHA256 + XChaCha20-Poly1305 with `DeliveryAad` v2, redact secrets in `Debug` impls, and reject `https://`/`wss://` explicitly without silent downgrade.

### 5.2 Direct vs QR Pairing Security & Approval Parity
- Server enforces identical `device_name`, 32-byte `public_key`, 32-byte `client_capability`, `idempotency_key`, 300s pending TTL, mandatory owner `approve_request`/`reject_request`, E2EE delivery, and `/ack` cleanup for both direct (`pairing_id`/`pairing_code` omitted) and QR (`pairing_id` + `pairing_code` verified against `pairing_sessions` with `status == 'pending'`, 90s session TTL). Direct requests are additionally capped at `MAX_PENDING_PAIRING_REQUESTS = 25` (`429`).
- On Android, post-stabilization, both `submit_direct` and `submit_qr` verify `/api/v1/health` before sending pairing keys, generate a 256-bit `client_capability` + UUID `idempotency_key`, seal `PendingPairingRecord` in `SecureStore`, and support `server_id`-verified endpoint roaming during `poll_and_complete`.

### 5.3 Desktop & Android Error Handling Audit
- **Failed discovery:** Both display localized empty-result messages and clear spinner state cleanly without erroring out.
- **Expired requests:** Server returns `410 GONE`; Android stops background polling, clears sealed pending state, and shows `PairingUiStatus::Expired`; Desktop surfaces localized `ApprovalFailed`/`ApprovalExpired` and ticks handoffs to expiration.
- **Rejected approvals:** Desktop reports errors via `PairingState::PairingError` rather than ignoring failures; Android clears sealed pending state, stops polling, and shows `PairingUiStatus::Rejected`.
- **Unavailable secure storage:** Android propagates `StorageError::Unavailable`/`Io` cleanly via JNI before `/ack` and stops polling cleanly. Desktop `save_token` ([desktop/src/main.rs](file:///D:/harmonia/desktop/src/main.rs)) logs OS keyring write errors to `stderr` while keeping the token active in memory for the current session (rather than crashing), though keyring write errors are not currently surfaced as a dedicated UI alert banner.
- **Unreachable endpoints:** Both halt WS sync / display localized connection errors cleanly (`StatusState::ConnectionFailed`, `ConnectionState::ConnectionFailed`) separately from `ServerIdentityMismatch`; Android preserves access to cached offline library snapshots.

---

## 6. Environment Integrity & Remaining Live Verification (`NOT RUN`)

### 6.1 Environment Integrity Check (Observed State)
- Live server process `PID 12680` (`D:\harmonia\target\debug\harmonia.exe`) remained untouched throughout (`CreationDate: 26.11.2026 17:43:16`).
- Config & manifest timestamps unchanged: [Cargo.toml](file:///D:/harmonia/Cargo.toml) (`24.11.2026 22:24:38`), [server/Cargo.toml](file:///D:/harmonia/server/Cargo.toml) (`25.11.2026 12:30:09`), `D:\harmonia\server\config.toml` (`24.11.2026 17:34:07`).
- Tailscale remains `Running` on `100.78.60.25`; Windows Firewall rule `Harmonia (Tailscale 8083)` remains `Enabled = True`, `Direction = Inbound`, `Action = Allow`.

### 6.2 Remaining Live Verification Requirements (`NOT RUN`)
1. **Production server upgrade & migration execution (`NOT RUN`):** Requires authorized maintenance window to stop `PID 12680`, rebuild `cargo build -p harmonia --offline --locked`, and start the updated binary to apply `0006_pairing_v3.sql` and verify existing operator/device tokens against `/api/v1/health` (`pairing_v3: true`) and UDP discovery port `8084`.
2. **Physical Android device E2E (`NOT RUN` — `adb devices -l` empty):** Install rebuilt [app-debug.apk](file:///D:/harmonia/android/app/build/outputs/apk/debug/app-debug.apk) (`SHA-256: A451BDF1A140CB7755AF0F1218A6F3F747BAA1B94D8339CF2B546C8E19A15C56`) on phone; verify Android Keystore TEE roundtrip (`KeystoreSecureStorage`), LAN auto-discovery, direct pairing + optional QR camera scan without manual capability hex input, app-restart auto-reconnect, Wi-Fi <-> mobile Tailscale roaming, and instant WebSocket/HTTP revocation disconnect.
3. **Interactive Desktop GUI verification (`NOT RUN`):** Launch rebuilt [harmonia-desktop.exe](file:///D:/harmonia/target/debug/harmonia-desktop.exe) against upgraded server and test RU/EN live toggle, pending pairing approval badge, device rename/revoke, and startup Windows Credential Manager auto-reconnect.
