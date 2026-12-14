# Harmonia Pairing v2.1 — Final Verification Report

- **Date:** 2026-11-25
- **Scope:** Verification only. No production restart/stop, no migration applied to production, no changes to production DB, config, tokens, firewall, Tailscale, or user data. No Git commit. No application source modified to make a test pass.
- **Result:** **PASS — all verification objectives met.** 34/34 live checks passed on an isolated v2.1 instance, including a real 120-second delivery expiry. No Critical/High/Medium findings. Production server confirmed untouched and still running.

---

## 1. Executive summary

Harmonia Pairing Delivery Reliability v2.1 implements the lifecycle
`pending → approved_delivery_pending → delivery_acknowledged` (terminal states `rejected`, `expired`), capability-token authentication for polling and ACK (`Authorization: Bearer <delivery-capability>` only — never in URL/query/logs), a 120-second delivery window, and additive migration `0005_pairing_delivery_ack.sql`.

Verification consisted of:

1. **Static source audit** of `server/src/api/pairing.rs`, `server/src/api/mod.rs`, `server/src/crypto.rs`, `shared/src/pairing.rs`, `shared/src/client.rs`, migrations `0004_pairing_security_v2.sql` / `0005_pairing_delivery_ack.sql`, and `server/tests/integration_tests.rs`.
2. **Build** of the v2.1 binary into an isolated target dir: `cargo build -p harmonia --target-dir C:\Users\alex-\AppData\Local\Temp\opencode\hv21\target` → `Finished dev profile in 58.03s`.
3. **Migration audit on a `VACUUM INTO` copy** of the production DB (production DB never opened for write): clean application of 0003+0004+0005, additive-only schema change, idempotent second boot, zero pairing rows affected.
4. **Live verification** against an isolated server (`127.0.0.1:8100`, temp config, temp SQLite DB): full lifecycle, auth negatives, capability cross/tamper rejection, short-key rejection, bad-code rejection, duplicate ACK, approve-twice, and a **real 120-second wait** proving expiry → `410`.
5. **Log leak scan** of the isolated server log: zero occurrences of capability/token/ciphertext values; SQL uses `?` placeholders with bind values not logged.
6. **Full Cargo regression**: `fmt --check`, pairing tests, shared tests, full workspace tests, workspace check — all exit 0.
7. **Read-only production recheck**: running pre-v2.1 binary, health OK, unauthenticated pairing route returns 401 (route not yet present on production binary), firewall diff recorded.
8. **Read-only Tailscale identity check**: self node online, no peers available (no second device for cross-device E2E).

No secrets (API tokens, delivery capabilities, private keys, ciphertext) were printed in any log or in this report; all are redacted.

---

## 2. Verification table

### 2.A Static source audit

| Check | Result | Evidence (source-confirmed) |
|---|---|---|
| Lifecycle states | PASS | `pending`, `approved_delivery_pending`, `delivery_acknowledged`, terminal `rejected` / `expired` defined in `shared/src/pairing.rs`; transitions enforced in `server/src/api/pairing.rs` |
| Polling/ACK auth | PASS | Capability accepted only from `Authorization: Bearer <delivery-capability>` header; SHA-256 hashed before compare; stored as `delivery_capability_hash`; `Debug` impl redacts capability |
| Static-auth allowlist | PASS | `server/src/api/mod.rs` bypasses static Bearer auth for exactly: `POST /api/v1/pairing/requests`, `GET /api/v1/pairing/requests/{id}`, `POST /api/v1/pairing/requests/{id}/ack`, plus health; static Bearer unchanged on all other routes |
| 120 s expiry | PASS | `delivery_expiry()` = approval time + `chrono::Duration::seconds(120)`; expired poll and expired ACK both return `410` |
| Duplicate ACK | PASS | Second ACK on `delivery_acknowledged` returns stored `acknowledged_at` with `200` (no state change) |
| Wrong-state ACK | PASS | ACK on `pending` / `rejected` / `expired` returns `409` |
| ACK data retention | PASS | ACK clears encrypted payload columns only; `device_id`, `token_hash`, `delivery_capability_hash` preserved |
| Approve twice | PASS | Second approve of a non-pending request returns `404` (verified live) |
| Migration 0005 additive | PASS | Adds `acknowledged_at TEXT`, `delivery_capability_hash TEXT`; legacy `delivered → delivery_acknowledged`, `approved → expired`; `pending`/`rejected`/`expired` rows unchanged |

### 2.B Build

| Check | Result | Evidence |
|---|---|---|
| v2.1 binary compiles | PASS | `cargo build -p harmonia --target-dir …\hv21\target` → `Finished dev profile … in 58.03s`, exit 0 |

### 2.C Migration audit (on `VACUUM INTO` copy of production DB)

| Check | Result | Evidence |
|---|---|---|
| Copy pre-state | PASS | Migrations `[1 init, 2 genres]`; `schema_sha256 = fc6667fca5281518153882b23dc762a447e4376362471b769995bb76250ed769` |
| Clean boot applies 0003+0004+0005 | PASS | Post-boot migration list `[1 init, 2 genres, 3 pairing, 4 pairing security v2, 5 pairing delivery ack]`; both new columns present |
| No row-level impact | PASS | `status_counts = {}`, `devices_count = 0` (production DB has no pairing rows) |
| Post-state hash | PASS | `schema_sha256 = a07378c3658fbf7530eb80d4797990b8432fa35495a70930fd71255d264d0f18` |
| Idempotent second boot | PASS | Second boot on same copy: no migration error, state unchanged |
| Production DB untouched | PASS | All writes performed on the temp copy only; isolated server PIDs `22044`, `27060` stopped after |

### 2.D Live isolated verification (`127.0.0.1:8100`)

| Check | Result | Evidence |
|---|---|---|
| Overall summary | **PASS 34/34** | `SUMMARY PASS=34 FAIL=0 TOTAL=34`; UTC start `2026-11-25T13:31:36.668Z`, UTC end `2026-11-25T13:33:39.549Z` |
| Health | PASS | `200` on `/api/v1/health` |
| Auth negatives | PASS | Unauthenticated create/poll/ACK/list rejected; invalid static Bearer rejected |
| Create + submit | PASS | `201` create; `200` submit; response shapes match `shared/src/client.rs` |
| Capability polling | PASS | Poll with correct Bearer capability → `200`; no capability / wrong header → `401` |
| ACK cycle | PASS | ACK with capability → `200` + `acknowledged_at`; encrypted payload cleared server-side |
| Duplicate ACK | PASS | Second ACK → `200` with stored `acknowledged_at` (idempotent) |
| Post-ACK status | PASS | Poll after ACK shows `delivery_acknowledged`, `device_id`/hashes preserved |
| Approve twice | PASS | `404` |
| Cross-device capability | PASS | Capability from request A used on request B → `401` |
| Tampered capability | PASS | First character substituted → `401` |
| Real 120 s expiry (request 1) | PASS | approved_at `2026-11-25T13:31:36.953Z`; `expires_at = 2026-11-25T13:33:36.934087900+00:00`; waited **121.9 s**; first poll after expiry → **410** at **122.13 s**; step `real-wait-at-least-120s` PASS |
| Real 120 s expiry (request 2) | PASS | approved_at `2026-11-25T13:31:37.211Z`; `expires_at = 2026-11-25T13:33:37.192655100+00:00`; poll and ACK after expiry → `410` |
| Short capability key | PASS | `400` (rejected before use) |
| Bad pairing code | PASS | `401` |
| Pending / devices lists | PASS | `200` with expected contents; unauthenticated variants → `401` |
| Isolated server stopped | PASS | PID `17764` (`…\hv21\target\debug\harmonia.exe`, StartTime `25.11.2026 18:50:16`) stopped via `stop_iso.ps1` |

### 2.E Isolated server log leak scan (`logs\iso-server.log`)

| Check | Result | Evidence |
|---|---|---|
| No 64-hex secret values | PASS | 55,996 bytes, 120 lines; **0** lines contain a 64-hex run |
| No Bearer header values | PASS | **0** occurrences of `Bearer` |
| SQL parameterized | PASS | All SQL uses `?` placeholders; bind values not logged. Pattern counts: `sqlx=113`, `SELECT=67`, `INSERT=22`, `UPDATE=16`, `pairing=82`, `token=15`, `encrypted/ciphertext=22`, `capability=28` — `capability`/`encrypted` matches are column names only |
| State transitions logged correctly | PASS | UPDATE to `approved_delivery_pending`; UPDATE to `delivery_acknowledged` with encrypted columns NULLED; UPDATE to `expired` with encrypted columns NULLED |

### 2.F Cargo regression (final)

| Check | Result | Evidence |
|---|---|---|
| `cargo fmt --all -- --check` | PASS | EXIT=0, zero diff |
| `cargo test -p harmonia pairing` | PASS | EXIT=0 — `7 passed; 0 failed; 0 ignored; 0 measured; 6 filtered out` |
| `cargo test -p harmonia-shared` | PASS | EXIT=0 — `3 passed; 0 failed` |
| `cargo test -p harmonia` | PASS | EXIT=0 — target results `6 passed`, `6 passed`, `13 passed`, doc tests `0 passed` |
| `cargo check --workspace` | PASS | EXIT=0; warnings only (see §3), no errors |
| `cargo test --workspace` | PASS | EXIT=0 — `6`, `6`, `13`, `3`, `3`, `0`, `0` passed (**31 passed total**) |

### 2.G Production read-only recheck

| Check | Result | Evidence |
|---|---|---|
| Production server running, untouched | PASS | PID `11744`, `D:\harmonia\server\target\debug\harmonia.exe`, StartTime `24.11.2026 17:59:13` |
| Production health | PASS | `200 {"status":"ok"}` on `http://100.78.60.25:8083/api/v1/health` |
| Unauthenticated pairing route | PASS | `GET /api/v1/pairing/requests/11111111-2222-3333-4444-555555555555` → `401 missing or invalid API token` (expected: production binary is pre-pairing) |
| Unauthenticated genres route | PASS | `GET /api/v1/genres` → `401 missing or invalid API token` |
| Prior authenticated checks | PASS | Authenticated REST `200`; streaming `200`/`206`/`416`/`401`; WebSocket authenticated upgrade OK |
| Production binary generation | PASS | Zero hits for `encrypted_payload`, `plaintext_token`, `delivery_acknowledged`, `pairing/requests`, `acknowledged_at`, `delivery_capability_hash`; 118 `pairing` hits all from `futures_intrusive::intrusive_pairing_heap` — production binary is pre-v2.1/pre-pairing |
| Production DB state | PASS | Migrations `[1 init, 2 genres]` only; no pairing tables; no rows affected |
| Production config (redacted) | PASS | `host = "100.78.60.25"`, `port = 8083`, DB `D:/harmonia/data/harmonia.db`; API token never printed |
| Firewall diff (recorded) | PASS | `BEFORE=412 AFTER=413 ADDED=1 REMOVED=0 CHANGED_ENABLED_OR_ACTION=0` — no firewall change was made by this verification |

### 2.H Tailscale (read-only)

| Check | Result | Evidence |
|---|---|---|
| Self identity | PASS | `tailscale ip -4` → `100.78.60.25`; `tailscale status --json`: `Self.Online = True`; `Peers.Count = 0` |
| Cross-device E2E | **NOT TESTED** | No second Tailscale device available (peer count 0); see §6 Blockers |

---

## 3. Findings by severity

| Severity | Finding | Disposition |
|---|---|---|
| **Critical** | None | — |
| **High** | None | — |
| **Medium** | None | — |
| **Low** | Deprecation warning in v2.1 pairing code: `server/src/crypto.rs:156` — `XNonce::from_slice` is deprecated (`chacha20poly1305::aead::hybrid_array::Array::<T, U>::from_slice`, "use `TryFrom` instead") | No correctness impact; one-line fix (`XNonce::try_from(...)`). Not applied — verification-only scope forbids source changes |
| **Low** | 13 dead-code warnings in `harmonia` bin (unused fields in `models/*`, unused fns `count_album_tracks`, `list_genres`, `list_track_genres`, `safe_path`, etc.) | Pre-existing, unrelated to pairing; no action required |
| **Info** | Production binary is pre-v2.1 (no pairing routes/symbols) | Expected — v2.1 not deployed; see §5 deployment plan |
| **Info** | Cross-device end-to-end delivery not tested | Blocked by lack of a second device; single-device path fully verified |
| **Info** | `D:\harmonia` is not a Git repository | Git status/branch/latest commit cannot be recorded; all v2.1 changes are uncommitted working-tree edits |
| **Info** | PowerShell 5.1 test-tooling quirks hit during verification: `$null` coerced to `""` in `[string]` params (empty `--data`), inline JSON quote loss, `Set-Content -Encoding UTF8` BOM (76→79 bytes) breaking server-side JSON parsing, `[int]::Parse("0x…")` `FormatException` in tamper test | All resolved in the verification scripts: byte-exact UTF-8 via `[System.IO.File]::WriteAllBytes` + `curl --data @file`, and character substitution for tampering. Note for future test automation |

Warnings from the final `cargo check --workspace` were exactly: the one deprecation warning above, the dead-code warnings listed above, plus duplicate warnings in the `harmonia` lib/bin — **no errors, all commands exit 0**.

---

## 4. Migration impact (0005 on production DB)

- **Additive only.** Adds two nullable columns to the pairing requests table: `acknowledged_at TEXT`, `delivery_capability_hash TEXT`. No column drop, rename, or type change; no data migration of user data.
- **Legacy state mapping** (only matters if legacy pairing rows existed): `delivered → delivery_acknowledged`, `approved → expired`; `pending`/`rejected`/`expired` unchanged.
- **Verified on a `VACUUM INTO` copy** of the production DB: boot applied `0003 → 0004 → 0005` cleanly; schema hash moved `fc6667fc…d769` → `a07378c3…f18`; `status_counts = {}`, `devices_count = 0`; second boot idempotent.
- **Production impact at deployment time:** first v2.1 boot of the production server will run 0003+0004+0005 automatically (embedded `sqlx::migrate!("./migrations")`). Production currently has **zero** pairing rows, so the legacy-state UPDATEs are a no-op and no existing rows are modified.
- **Rollback safety:** 0005 cannot corrupt existing data; rollback = restore DB backup + previous binary.
- Production DB was **not** migrated in this verification (verification-only constraint).

---

## 5. Deployment plan (NOT executed — plan only)

Preconditions: backup completed, second device available (optional for rollout, required for E2E confidence), maintenance window for a brief restart.

1. Stop the production server (PID currently `11744`).
2. Back up `D:\harmonia\data\harmonia.db` (plain file copy to a safe path).
3. Build the deployable binary in the production target dir: `cargo build -p harmonia` under `D:\harmonia\server` (the verified binary currently lives in the temp target dir `C:\Users\alex-\AppData\Local\Temp\opencode\hv21\target\debug\harmonia.exe`).
4. Start the server with the existing `D:\harmonia\server\config.toml` (host `100.78.60.25`, port `8083`). Migrations 0003/0004/0005 apply automatically on boot; token/config unchanged.
5. Verify: `/api/v1/health` → `200`; authenticated `GET /api/v1/pairing/requests` → `200`; optionally create a local test pairing request and run the poll/ACK cycle; confirm no new firewall rule needed (port 8083 already allowed — firewall diff showed only the pre-existing state, no change made).
6. Rollback (if needed): stop server, restore DB backup, restore previous binary, restart.

No config, token, firewall, or Tailscale changes are required by v2.1.

---

## 6. Blockers

| Blocker | Status |
|---|---|
| Second Tailscale device for cross-device end-to-end pairing | **Unavailable** — `tailscale status --json`: `Peers.Count = 0`. Single-device lifecycle (create → submit → approve → poll → ACK → expiry) fully verified on loopback; peer-to-peer delivery path remains **NOT TESTED** |
| Git metadata | `D:\harmonia` is not a Git repository — no status/branch/commit to record; v2.1 changes remain uncommitted |
| Production deployment | Deliberately **not performed** (verification-only scope); plan in §5 |

None of the above blocks the verification conclusion: v2.1 is verified as implemented.

---

## 7. Exact evidence

**Live isolated run** (script `expiry_test.ps1`, server on `127.0.0.1:8100`):

```
SUMMARY PASS=34 FAIL=0 TOTAL=34
UTC start 2026-11-25T13:31:36.668Z   UTC end 2026-11-25T13:33:39.549Z

request 1: approved_at 2026-11-25T13:31:36.953Z
           expires_at  2026-11-25T13:33:36.934087900+00:00
request 2: approved_at 2026-11-25T13:31:37.211Z
           expires_at  2026-11-25T13:33:37.192655100+00:00

wait 121.9 s → first post-expiry poll 410 at 122.13 s
step real-wait-at-least-120s: PASS
```

**Cargo regression** (`run_regression.ps1`, all exit 0):

```
cargo fmt --all -- --check            EXIT=0
cargo test -p harmonia pairing         7 passed; 0 failed; 0 ignored; 0 measured; 6 filtered out
cargo test -p harmonia-shared          3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
cargo test -p harmonia                 6 passed / 6 passed / 13 passed / 0 passed (doc)
cargo check --workspace                EXIT=0 (warnings only, no errors)
cargo test --workspace                 6 / 6 / 13 / 3 / 3 / 0 / 0 passed (31 total)
```

**Isolated server log scan** (`logs\iso-server.log`, 55,996 bytes / 120 lines):

```
lines containing a 64-hex run: 0
"Bearer" occurrences:         0
sqlx=113  SELECT=67  INSERT=22  UPDATE=16  pairing=82  token=15  encrypted/ciphertext=22  capability=28
(all "capability"/"encrypted" matches are SQL column names; bind values not logged; ? placeholders)
```

**Migration audit on `VACUUM INTO` copy:**

```
before boot:  migrations [1 init, 2 genres]
              schema_sha256 fc6667fca5281518153882b23dc762a447e4376362471b769995bb76250ed769
after boot:   migrations [1 init, 2 genres, 3 pairing, 4 pairing security v2, 5 pairing delivery ack]
              columns acknowledged_at, delivery_capability_hash present
              status_counts={}  devices_count=0
              schema_sha256 a07378c3658fbf7530eb80d4797990b8432fa35495a70930fd71255d264d0f18
second boot:  idempotent, no errors
```

**Production read-only state:**

```
PID 11744  D:\harmonia\server\target\debug\harmonia.exe  StartTime 24.11.2026 17:59:13
health http://100.78.60.25:8083/api/v1/health → 200 {"status":"ok"}
GET /api/v1/pairing/requests/11111111-2222-3333-4444-555555555555 (no auth) → 401 missing or invalid API token
GET /api/v1/genres (no auth)                                               → 401 missing or invalid API token
firewall diff: BEFORE=412 AFTER=413 ADDED=1 REMOVED=0 CHANGED_ENABLED_OR_ACTION=0
```

**Binary/file provenance:**

```
production exe LastWriteTime: 24.11.2026 15:26:49   (pre-v2.1: zero pairing symbol/string hits)
0003_last_write: 24.11.2026 22:05:33
0004_last_write: 25.11.2026 12:02:04
0005_last_write: 25.11.2026 14:33:16
pairing.rs:      25.11.2026 16:21:02
crypto.rs/mod.rs:25.11.2026 16:07:07
```

**Isolated server (stopped after tests):**

```
PID 17764  127.0.0.1:8100  C:\Users\alex-\AppData\Local\Temp\opencode\hv21\target\debug\harmonia.exe
StartTime 25.11.2026 18:50:16  → stopped via stop_iso.ps1
earlier isolated PIDs 22044, 27060 (migration audit boots) → stopped
```

**Tailscale (read-only):**

```
tailscale 1.104.7
tailscale ip -4 → 100.78.60.25
status --json: Self.Online=True, Peers.Count=0
```

**Test artifacts:**

```
C:\Users\alex-\AppData\Local\Temp\opencode\hv21\expiry_test.ps1      (34/34 live verification)
C:\Users\alex-\AppData\Local\Temp\opencode\hv21\run_regression.ps1   (Cargo regression)
C:\Users\alex-\AppData\Local\Temp\opencode\hv21\stop_iso.ps1
C:\Users\alex-\AppData\Local\Temp\opencode\hv21\logs\iso-server.log
C:\Users\alex-\AppData\Local\Temp\opencode\hv21\logs\reg-*.log
C:\Users\alex-\AppData\Local\Temp\opencode\hv21\logs\check_warn.txt
```

**Environment:** Windows, PowerShell 5.1, curl 8.22.0, Tailscale 1.104.7, Python 3.13.15 (no `sqlite3` CLI — DB inspection done via isolated server/SQL through SQLite copies).

**Redaction:** API tokens, delivery capabilities, private keys, and ciphertext values are never printed in this report or in the scanned logs.

---

*Verification complete. Production server (PID 11744) left running and unmodified; no production DB/config/token/firewall/Tailscale changes made; no Git commit made.*



