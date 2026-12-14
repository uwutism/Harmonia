# FINAL INTEGRATION AUDIT — Harmonia

**Date:** 2026-11-26
**Mode:** STRICT READ-ONLY cross-component integration audit (server / shared / desktop / android)
**Scope gate:** Only this file was created. No source, config, database, migration, manifest, lockfile, or other doc was modified. No production stop/restart/reconfigure/connect. No deploy, no migration 0005, no config/token/port/firewall/Tailscale change, no APK install, no device or emulator use. No secrets, tokens, capabilities, or private keys printed or logged. All Cargo runs were sequential (no concurrent builds sharing a target directory). No fixes implemented — findings only.

---

## 1. Final status

```
BLOCKED
```

Server and desktop are each fully green (fmt / check / test, 48/48 tests). The integrated verdict is **BLOCKED** because:

1. **Confirmed `artist_ids` mismatch (KI-1):** the Android test target does not compile — `error[E0063]: missing field artist_ids in initializer of Track` at `android\tests\android_core_tests.rs:710:22`. This is a red mandatory validation gate, not a cosmetic issue.
2. **APK/native build path unproven (KI-5):** no functional NDK/JDK environment on this machine (NDK env vars unset; `javac` broken; `aarch64-linux-android-ar` unresolvable). No installs permitted, so this cannot be completed here.
3. **Runtime gates unconfirmed:** Android hardware runtime, full Desktop → Server → Android E2E, and full multi-device WebSocket sync all require staged runtime/device testing that this audit mode forbids.

Unblock path is in §10.

---

## 2. Mandated validation commands — exact results

All commands run serially. No concurrent target-dir sharing.

### 2.1 Root workspace — cwd `D:\harmonia`

| # | Command | Exit | Result |
|---|---------|------|--------|
| 1 | `cargo fmt --all -- --check` | `0` | Clean. |
| 2 | `cargo check --workspace --all-targets --offline --locked` | `0` | 24 warning lines; all `dead_code` / deprecation. Zero errors. No new failures vs. pre-audit baseline. |
| 3 | `cargo test --workspace --offline --locked` | `0` | **48 passed, 0 failed.** |

Test breakdown (run 3):

| Target | Passed | Failed |
|--------|--------|--------|
| server (lib) | 6 | 0 |
| server (bin) | 6 | 0 |
| integration | 19 | 0 |
| desktop | 14 | 0 |
| shared | 3 | 0 |
| doc-tests | 0 | 0 |
| **Total** | **48** | **0** |

### 2.2 Android crate — cwd `D:\harmonia\android`

| # | Command | Exit | Result |
|---|---------|------|--------|
| 4 | `cargo fmt --check` | `0` | Clean. |
| 5 | `cargo check --all-targets --offline --locked` | `101` | `error[E0063]: missing field artist_ids in initializer of Track` at `tests\android_core_tests.rs:710:22`. Failure is in the **test target only**; lib and binary targets compile (lib is a prerequisite of the test target and produced no errors). |
| 6 | `cargo test --offline --locked` | `101` | Same root cause as run 5 — the test target fails to compile before any test executes. |

The failing fixture is a `Track` literal inside a library-snapshot round-trip test (`cache.save_library_snapshot` / `load_library_snapshot`). It lists all other `Track` fields but omits `artist_ids`, which the shared contract added in Phase 3. See KI-1.

### 2.3 Optional NDK cross-check — cwd `D:\harmonia\android`

Environment probe (read-only):

- `ANDROID_NDK_ROOT`, `ANDROID_NDK_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_HOME`, `NDK_HOME`: **all empty** (no NDK environment configured on this machine).
- NDK directory present: `C:\Users\alex-\AppData\Local\Android\Sdk\ndk\26.3.11579264`.
- rustup targets present: `aarch64-linux-android`, `x86_64-linux-android`.
- No installs performed (per audit scope).

Two check attempts:

| # | Setup | Command | Exit | Result |
|---|-------|---------|------|--------|
| 7 | `ANDROID_NDK_HOME`/`ANDROID_NDK_ROOT` set to the NDK dir; no compiler overrides | `cargo check --target aarch64-linux-android --features android-app --offline --locked` | `101` | Build script `aws-lc-sys v0.47.0` failed: cc-rs `failed to find tool "aarch64-linux-android-clang"` (plain-name lookup; only API-suffixed `.cmd` wrappers exist). |
| 8 | Same + `CC_aarch64_linux_android` / `CXX_aarch64_linux_android` → `aarch64-linux-android21-clang(.cmd)` / `aarch64-linux-android21-clang++.cmd` | same command | `101` | 493 output lines, 15 warning lines. **Two** build-script failures: (a) `i-slint-backend-android-activity v1.19.1` — `build.rs:45` panic: `Failed to execute javac -version: Os { code: 3, kind: NotFound }`; (b) `aws-lc-sys v0.47.0` — cc-rs `failed to find tool "aarch64-linux-android-ar": program not found`. |

Environment facts pinned down for attempt 8:

- `JAVA_HOME` empty; `javac` resolves only to the orphaned stub `C:\Program Files\Common Files\Oracle\Java\javapath\javac.exe`, which fails with `ERROR_PATH_NOT_FOUND` — i.e. **no functional JDK** on this machine.
- NDK `bin` contains per-API `*-clang`/`*-clang++` wrappers and `llvm-ar.exe` only; there is **no `aarch64-linux-android-ar`** for cc-rs's default lookup (resolvable only via an explicit `AR_aarch64_linux_android`).
- Positive signal: with the `.cmd` CC override, aws-lc-sys's C probe objects (`c11.c`, `stdalign_check.c`, `builtin_swap_check.c`, `neon_sha3_check.c`, `linux_random_h.c`) compiled — the NDK C cross-compiler itself works.

**Classification:** environment prerequisite gap, not a source-code failure. The APK build path cannot be proven in this environment without installs (out of scope). See KI-5.

### 2.4 Isolated loopback smoke test — decision

**Skipped, deliberately.** Rationale: the workspace integration suite (19 tests, all passing) plus the prior isolated-instance Pairing v2.1 live verification (34/34 checks, including real 120-second delivery expiry) already cover the server runtime behavior relevant to this audit. Re-running a live loopback instance would add no new evidence class. This audit therefore claims **no new runtime evidence** beyond prior work — see §7.

### 2.5 Git status

`git -C D:\harmonia status --short` → `fatal: not a git repository`, exit `128`. No Git metadata exists; all remediation changes remain uncommitted by nature, and nothing was staged or committed by this audit.

---

## 3. Compatibility matrix

### 3.1 Authentication (server `src/api/mod.rs` `auth_check`, global middleware)

| Caller credential | Allowed | Denied |
|---|---|---|
| Operator token (`[auth].tokens`) | Full access to all `/api/v1` routes (all methods) | — |
| Paired device token | `GET`/`HEAD` on `/api/v1` routes, **plus** explicitly required `GET /api/v1/devices` | All non-GET/HEAD methods; any other route shape |
| No / invalid credential | Public allowlist only: `GET /api/v1/health`, `POST /api/v1/pairing/requests`, `GET /api/v1/pairing/requests/{id}`, `POST /api/v1/pairing/requests/{id}/ack` | Everything else (401) |
| Empty `[auth].tokens` config | — | **Fails closed**: all authenticated routes rejected |

- `?token=` query-string auth: **removed from server** (ignored) and **absent from all clients** — `shared/src/client.rs` is Bearer-only; no `token=` query string in `desktop/src` or `android/src`.
- `server/src/netdiag.rs` logs only the token **count**, never values.

### 3.2 Transport / TLS

| Component | Policy |
|---|---|
| server | Binds plain TCP via `axum::serve` — **no server-side TLS**. Documented transport: `http://` / `ws://` over Tailscale/WireGuard. |
| desktop | `validate_http_server_url` rejects `https://`/`wss://`; `is_loopback_url` blocks `localhost`, `127.0.0.1`, `::1`, `0.0.0.0`; `resolve_pairing_qr_url` preserves explicit external URL, blocks loopback, enforces `http://`. |
| android | `validate_plain_http_url` rejects `https://`/`wss://`, requires `http` scheme + host. |
| WS sync (both clients) | Build `ws://<host>/api/v1/ws`, send `Authorization: Bearer <token>` header, reject `wss://`. Verified in `desktop/src/sync.rs::build_ws_request` + `desktop/src/main.rs::start_desktop_ws_sync` and `android/src/sync.rs::build_ws_request` + `android/src/lib.rs::start_ws_sync`. |

**Verdict:** all three components agree — plain HTTP/WS over Tailscale, Bearer auth, no TLS anywhere. No client can reach the server over `https`/`wss`, and the server cannot serve TLS. Consistent.

### 3.3 Protocol / data contract

| Contract point | shared | server | desktop | android |
|---|---|---|---|---|
| `Track.artist_ids: Vec<Uuid>` with `#[serde(default)]` (optional on wire, ordered by artist name) | `shared/src/models.rs` | Populated in all 5 track endpoints (see §4) | Not consumed directly | Not consumed directly |
| `TrackWithArtists` via `#[serde(flatten)]` | yes | — | — | — |
| Pairing v2.1 crypto (X25519 → HKDF-SHA256 → XChaCha20-Poly1305, AAD v2 binding request/session/device/expiry) | — | `server/src/crypto.rs` | `desktop/src/pairing.rs` | `android/src/crypto_v2.rs` — byte-level parity confirmed (AAD fields, separators, HKDF info) |
| Capability handling | — | Hash-only storage (SHA-256), Bearer-only poll/ACK, constant-time validation, Debug redaction | `PairingApprovalHandoff`: 64-hex validation, RFC3339 expiry, clipboard-only handoff, Debug redaction, never serialized to prefs/URLs/QR | Capability only in `SecureStore`, zeroized after use, 64-hex validation, Debug redaction |
| Delivery window | — | 120 s, atomic expiry/ACK transitions, idempotent ACK, retryable identical ciphertext while pending, `plaintext_token = NULL` on approve | Polls with capability Bearer | Polls with capability Bearer; decrypts before ACK; persists token before ACK; handles `pending`/`approved_delivery_pending`/`delivery_acknowledged`/`expired`/`rejected`/410/401/409 |
| Stream playback | — | 200/206, suffix ranges, range clamping, `Accept-Ranges`, `Content-Range`, MIME by extension, 256 KiB chunks | Authenticated playback via shared client | `HttpRangeMediaSource`: `.bearer_auth(token)`, `Range: bytes=...`, parses `Content-Range`, handles 401/404/416, 256 KiB windows |
| Migrations | — | `sqlx::migrate!("./migrations").run(&pool)` at startup. `0004` adds encrypted delivery columns + nulls plaintext tokens; `0005` adds `acknowledged_at`, `delivery_capability_hash`, maps legacy `delivered → delivery_acknowledged`, `approved → expired`, drops ciphertext for terminal rows | — | — |

---

## 4. `artist_ids` resolution (explicit, not inferred)

### 4.1 Contract

`shared/src/models.rs` (lines 1–86): `Track` carries `artist_ids: Vec<Uuid>` with `#[serde(default)]` — optional on the wire, ordered by artist name. `TrackWithArtists` embeds artists via `#[serde(flatten)]`.

### 4.2 Server wiring — all five points verified in code

| # | Handler (`server/src/api/mod.rs`) | `artist_ids` populated? |
|---|---|---|
| 1 | `list_tracks` | **Yes** |
| 2 | `album_tracks` | **Yes** |
| 3 | `get_track` | **Yes** |
| 4 | `update_track` | **Yes** |
| 5 | `search` | **Yes** |

Non-affected: `server/src/uploads.rs` responses carry only `name`/`id` — no `TrackRow`, no `artist_ids` obligation.

Database layer (`server/src/database/mod.rs`): `TrackRow.artist_ids: Vec<Hyphenated>`, initialized empty in `FromRow`; `fill_track_artist_ids` batches 1000 at a time, ordered by `a.name, ta.track_id`; `list_track_artists` uses `ORDER BY name`; `search_tracks` folds Cyrillic via `sql_fold` + Unicode `to_lowercase`.

### 4.3 Client consumption — Desktop and Android

- **Desktop:** grep of `desktop/src` finds **no direct use of `artist_ids`**. Displayed/credited artist resolves via `album.album_artist_id`.
- **Android:** grep of `android/src` finds **no direct use of `artist_ids`**. Same `album.album_artist_id` path in `lib.rs`.
- Wire compatibility: with `#[serde(default)]`, server→client payloads containing `artist_ids` parse cleanly on current clients, and clients sending `Track` without the field (e.g. update requests) parse on the server.

### 4.4 Verdict

**No server/client runtime mismatch.** Contract exists in shared, all five server endpoints populate it, and neither client consumes it directly (both display the credited artist from `album.album_artist_id`). The single confirmed `artist_ids` mismatch in the tree is **compile-time, test-fixture only**: the Android test literal at `android\tests\android_core_tests.rs:710` was not updated when the field was added (KI-1). It has no runtime data impact — the field is optional on the wire and no runtime path reads it — but it breaks the mandatory Android validation gates.

---

## 5. Known-issue classification

| ID | Finding | Severity / class | Data impact | Status |
|----|---------|------------------|-------------|--------|
| **KI-1** | `android\tests\android_core_tests.rs:710`: `Track` literal missing `artist_ids` → `E0063`; breaks `cargo check --all-targets` and `cargo test` for the android crate (runs 5–6, exit 101). `artist_ids` fixture/contract mismatch introduced by the Phase 3 field addition. | **Confirmed `artist_ids` mismatch — red validation gate.** Compile-time only; no runtime impact (field optional on wire, no runtime consumer). | None | **Blocking** for a green tree. Fix is one line in the fixture (`artist_ids: vec![]` or the fixture's expected value). Not applied — read-only audit. |
| **KI-2** | `server/src/storage/scanner.rs`: `find_or_create_artist` returns no "created" flag, so `artists_added` increments per new track, not per artist actually created. | Cosmetic telemetry inaccuracy. | None | Classified; no fix in scope. |
| **KI-3** | Album-title search is **outside the `/api/v1/search` contract**: `search_tracks` folds Cyrillic via `sql_fold` + Unicode `to_lowercase` over the contracted fields; album titles are not part of the documented search surface. | Out-of-contract behavior (documented gap, not a defect against the contract as written). | None | Recorded; no client depends on it. |
| **KI-4** | `server/src/config.rs` comment claims empty `[auth].tokens` "disables authentication"; actual `auth_check` **fails closed**. | Stale source comment; runtime behavior is the safe one. | None | Recorded; comment not corrected (read-only). |
| **KI-5** | NDK/JDK prerequisites absent: `JAVA_HOME` empty + orphaned javapath stub (`javac -version` → `ERROR_PATH_NOT_FOUND`); no `aarch64-linux-android-ar` in NDK `bin` (only `llvm-ar.exe`); all `ANDROID_*` env vars unset. APK/native build unproven in this environment. | **Environment prerequisite gap — not a source failure.** NDK C cross-compiler itself verified working (probe objects compiled under run 8). | None | Cannot be closed here (no installs permitted). |
| **U-1** | Android hardware runtime not verified. | Runtime gate — unconfirmed (no device/emulator; installs forbidden). | — | Requires device testing. |
| **U-2** | Full Desktop → Server → Android E2E not confirmed. | Runtime gate — unconfirmed. | — | Requires staged runtime testing. |
| **U-3** | Full multi-device WebSocket sync not confirmed. | Runtime gate — unconfirmed. | — | Requires staged runtime testing. |

U-1…U-3 are **unconfirmed gates, not defects** — no evidence of breakage exists; they simply cannot be confirmed from this audit mode.

---

## 6. Pairing v2.1 — static and runtime status

**Static: PASS.**

- Server `src/crypto.rs` ↔ Android `src/crypto_v2.rs`: byte-level parity on X25519, HKDF-SHA256 (same info), XChaCha20-Poly1305, and AAD v2 field order/separators (request/session/device/expiry binding).
- Capability: Bearer-only for poll and ACK; stored as SHA-256 hash only; constant-time validation; `PairingApproval` Debug redacts it (server); desktop handoff is clipboard-only with redacted Debug; Android keeps it only in `SecureStore`, zeroizes after use, redacts in Debug.
- Lifecycle: atomic expiry/ACK transitions, idempotent ACK, retryable identical ciphertext while pending, 120-second delivery window, `plaintext_token = NULL` on approve; migration `0005` maps legacy states (`delivered → delivery_acknowledged`, `approved → expired`) and drops ciphertext for terminal rows.
- Client status handling: Android covers `pending`, `approved_delivery_pending`, `delivery_acknowledged`, `expired`, `rejected`, 410, 401, 409.

**Runtime:** prior isolated-instance verification was **PASS 34/34**, including real 120-second delivery expiry. This audit did **not** run a new live loopback smoke test (deliberate — §2.4). Runtime status therefore stands on the prior isolated verification; no new live evidence is claimed by this audit.

---

## 7. Runtime boundaries — what this audit did and did not do

**Did (allowed):** source inspection across all four components; `cargo fmt`/`check`/`test` on root and android (host targets); two optional NDK cross-check attempts; read-only environment probes (env vars, NDK bin contents, `javac`/`java` resolution, rustup targets).

**Did not (forbidden or impossible in this mode):**

- No contact with production: production remains PID `11744`, `D:\harmonia\server\target\debug\harmonia.exe`, pre-v2.1, migration `0005` **not deployed**. Its health endpoint was not contacted by this audit.
- No stop/restart/reconfigure of any running process; no deploy; no migration run; no config, token, port, firewall, or Tailscale change.
- No APK build for install, no APK install, no device or emulator, no multi-device or full-E2E runtime run.
- No concurrent Cargo builds sharing a target directory (all runs serial).
- No Git operations (not a repository; §2.5).
- No secrets, tokens, capabilities, or keys printed or logged anywhere in this audit.

---

## 8. Production-safety confirmation

**Production was not touched.** All builds and tests ran in local `target` directories. No network call reached the production instance. No config, credential, migration, or networking state was modified on any machine. The only state created by this audit was two scratch log files in `%TEMP%` (audit-owned; deleted after extraction) plus normal Cargo build artifacts.

---

## 9. Audit-owned temp state — cleanup

- `%TEMP%\audit_check_ndk.txt` (run 7 log) — deleted.
- `%TEMP%\audit_check_ndk2.txt` (run 8 log) — deleted.

No other audit-created state exists.

---

## 10. Unblock path (for the team — not performed by this audit)

1. **Fix KI-1:** add `artist_ids` to the `Track` literal at `android\tests\android_core_tests.rs:710` (one line), re-run runs 4–6 → green.
2. **Provision a working build environment for the APK** (no action in this audit): functional JDK with `JAVA_HOME` set (`javac -version` must succeed), `ANDROID_NDK_ROOT`/`ANDROID_NDK_HOME` set, and `AR_aarch64_linux_android` pointing at the NDK `llvm-ar` (or equivalent).
3. **Re-run the optional NDK check** (run 8 command) to prove the `aarch64-linux-android` build path end-to-end.
4. **Staged runtime validation:** build/install APK, then Android device testing (U-1), Desktop → Server → Android E2E (U-2), multi-device WebSocket sync (U-3).
5. **Re-audit** with this same gate; re-issue the final status.

Note: server and desktop are individually and fully green today; a scoped server+desktop staged deployment could be considered by the operator before the Android fix, but the **integrated** audit verdict below does not change.

---

## 11. Final status

Build/test totals: root 48 passed / 0 failed (fmt 0, check 0 with 24 benign warnings, test 0); android host fmt 0, check 101, test 101 (KI-1); optional NDK check 101 (KI-5, environment).

```
BLOCKED
```
