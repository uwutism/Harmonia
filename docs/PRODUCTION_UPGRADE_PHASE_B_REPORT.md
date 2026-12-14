# Harmonia — Production Upgrade Phase B: Controlled Server Upgrade Report

**Date:** 2026-11-26  
**Project Root:** `D:\harmonia`  
**Phase B Status:** **`PASS` (Server Upgraded, Migrations 0003–0005 Applied, DB Integrity Verified, Desktop Reconnected)**

> Old server `PID 11744` was cleanly stopped and replaced by the updated workspace binary `D:\harmonia\target\debug\harmonia.exe` (`PID 24712`, working directory `D:\harmonia\server`). `config.toml`, authentication tokens, firewall rules, Tailscale settings, and media library contents were left completely untouched. No pairing sessions were initiated.

---

## 1. Check Matrix (`PASS` / `FAIL` / `BLOCKED`)

| # | Check | Status | Verified Result |
|---|---|---|---|
| 1 | **Final Pre-Stop Verification** | **PASS** | Confirmed `PID 11744` (`D:\harmonia\server\target\debug\harmonia.exe`), `D:\harmonia\target\debug\harmonia.exe` (`204,596,462` bytes), and backup SHA-256 `11cefffb...4e3c`. |
| 2 | **Stop Old Server (`PID 11744`)** | **PASS** | `Stop-Process -Id 11744` succeeded; process exited cleanly and `Listen` socket on `100.78.60.25:8083` closed (`0` remaining `harmonia` processes). |
| 3 | **Start Updated Server (`PID 24712`)** | **PASS** | Started `D:\harmonia\target\debug\harmonia.exe` with CWD `D:\harmonia\server` (`task-3639`); listening on `100.78.60.25:8083`. |
| 4 | **Migrations `0003`, `0004`, `0005` Applied** | **PASS** | `_sqlx_migrations` shows versions `1`–`5` all `success=1`; `devices`, `pairing_sessions`, `pairing_requests` (19 columns), and all 3 new indexes exist (`18` schema objects total). |
| 5 | **Production DB Integrity & Row Preservation** | **PASS** | `PRAGMA integrity_check = ok`, `PRAGMA foreign_key_check = []`; `artists=9`, `albums=1`, `tracks=3`, `track_artists=2` preserved intact (`library_revision=18` after initial startup scan with `+0` changes). |
| 6 | **Endpoint & Pairing v2.1 Verification** | **PASS** | `/health` -> `200`; protected `/devices`, `/pairing/requests/pending`, `/pairing/sessions` -> `401 missing API token`; capability route `GET /pairing/requests/{uuid}` -> `401 pairing capability required` from both PC and Phone. |
| 7 | **Tailscale Connectivity & Phone Reachability** | **PASS** | `100.78.60.25` (`uwupc`) and `100.117.208.112` (`oneplus-13` `active; direct`) live; Android `adb shell curl` confirmed `200` on `/health` and `401 pairing capability required`. |
| 8 | **Desktop Reconnect** | **PASS** | Harmonia Desktop (`PID 31844`) automatically re-established its authenticated connection to `100.78.60.25:8083` (`port 56751 -> 8083 Established`). |
| 9 | **Pairing v2.1 / Android E2E Execution** | **BLOCKED (Awaiting User Review)** | Stopped after verification as instructed; no pairing sessions or device credentials created yet. |

---

## 2. Process & Binary Transition Summary

| Field | Old Process (Stopped) | New Process (Running) |
|---|---|---|
| **Process ID (PID)** | `11744` | `24712` *(managed daemon `task-3639`)* |
| **Executable Path** | `D:\harmonia\server\target\debug\harmonia.exe` | `D:\harmonia\target\debug\harmonia.exe` |
| **Binary Size / Build Time** | Built `2026-11-24 15:26:49` | `204,596,462` bytes, built `2026-11-26 09:40:17` |
| **Start Timestamp** | `2026-11-24 17:59:13` | `2026-11-26 14:15:36` (`07:15:36 UTC`) |
| **Working Directory** | `D:\harmonia\server` | `D:\harmonia\server` |
| **Listening Socket** | Released cleanly | `100.78.60.25:8083 [Listen]` |

### Verified Pre-Upgrade Backup (Before Stop)
- **File:** [harmonia_pre_pairing_v2_1_20261126_141308.sqlite](file:///d:/harmonia/backups/harmonia_pre_pairing_v2_1_20261126_141308.sqlite)
- **Verified SHA-256:** `11cefffb159082ae79431f67770a174ab9061e93b4b5d61bed0d49bec33f4e3c` (exact match)

---

## 3. Startup Logs (Redacted / Clean)

Captured from `PID 24712` (`RUST_LOG=harmonia=info,sqlx=warn`, zero secrets or SQL bind values exposed):
```text
2026-11-26T07:15:37.745790Z  INFO harmonia: restored library revision 17
2026-11-26T07:15:37.758631Z  INFO harmonia: Harmonia listening on 100.78.60.25:8083
2026-11-26T07:15:37.758665Z  INFO harmonia::netdiag: API auth enabled: 1 token(s) configured; /api/v1/health stays open.
2026-11-26T07:15:37.758680Z  INFO harmonia::netdiag: bound to 100.78.60.25:8083
2026-11-26T07:15:37.758950Z  INFO harmonia::storage::watcher: scan complete: +0 tracks, +0 albums, +0 artists
2026-11-26T07:15:38.305469Z  INFO harmonia::netdiag: LAN IPv4 addresses: 172.27.240.1, 172.29.144.1, 192.168.1.173, 100.78.60.25, 127.0.0.1
2026-11-26T07:15:38.384724Z  WARN harmonia::netdiag: Tailscale: installed (state=Running), assigned IP 100.78.60.25 — tunnel not connected, remote devices cannot reach the server until Tailscale is connected.
```

---

## 4. Migration & Database Integrity Verification

Verified read-only against `file:D:/harmonia/data/harmonia.db?mode=ro`:

### Applied Migrations (`_sqlx_migrations`)
| Version | Description | Installed On (`UTC`) | Success |
|---|---|---|---|
| `1` | `init` | `2026-11-24 06:42:50` | `1` |
| `2` | `genres` | `2026-11-24 06:42:50` | `1` |
| `3` | `pairing` | `2026-11-26 07:15:36` | `1` |
| `4` | `pairing security v2` | `2026-11-26 07:15:37` | `1` |
| `5` | `pairing delivery ack` | `2026-11-26 07:15:37` | `1` |

### Schema & Integrity Results
- **`PRAGMA integrity_check`:** `ok`
- **`PRAGMA foreign_key_check`:** `[]` (`0` violations)
- **Schema Objects (`18` total: `11` tables, `7` indexes):**
  - New tables: `devices` (`7` columns), `pairing_sessions` (`5` columns), `pairing_requests` (`19` columns including `public_key`, `encrypted_payload`, `payload_nonce`, `payload_salt`, `ephemeral_public_key`, `delivery_expires_at`, `delivered_at`, `acknowledged_at`, `delivery_capability_hash`)
  - New indexes: `idx_devices_token_hash`, `idx_pairing_requests_pairing_id`, `idx_pairing_requests_status`
- **Row Counts:**
  - `artists`: **`9`**
  - `albums`: **`1`**
  - `tracks`: **`3`**
  - `track_artists`: **`2`**
  - `genres`: `0`, `track_genres`: `0`, `devices`: `0`, `pairing_sessions`: `0`, `pairing_requests`: `0`, `_sqlx_migrations`: `5`
  - `library_revision`: `id=1`, `revision=18` *(see §6 Warning 1)*, `last_scan='2026-11-26T07:15:37.758984600+00:00'`

---

## 5. Endpoint, Tailscale & Desktop Verification

### Read-Only HTTP Probes (Zero Mutations, Zero Pairing Sessions Created)
| Source | Request | Status | Response Body | Verdict |
|---|---|---|---|---|
| Windows PC | `GET http://100.78.60.25:8083/api/v1/health` | `200` | `{"status":"ok"}` | **PASS** |
| Windows PC | `GET http://100.78.60.25:8083/api/v1/devices` (no token) | `401` | `missing API token` | **PASS** |
| Windows PC | `GET http://100.78.60.25:8083/api/v1/pairing/requests/pending` (no token) | `401` | `missing API token` | **PASS** |
| Windows PC | `POST http://100.78.60.25:8083/api/v1/pairing/sessions` (no token) | `401` | `missing API token` | **PASS** |
| Windows PC | `GET http://100.78.60.25:8083/api/v1/pairing/requests/00000000-0000-0000-0000-000000000000` | `401` | `pairing capability required` | **PASS** *(Not `404`!)* |
| Android Phone (`3B15AV01LE500000`) | `GET http://100.78.60.25:8083/api/v1/health` | `200` | `{"status":"ok"}` | **PASS** |
| Android Phone (`3B15AV01LE500000`) | `GET http://100.78.60.25:8083/api/v1/pairing/requests/00000000-0000-0000-0000-000000000000` | `401` | `pairing capability required` | **PASS** |

### Desktop & Tailscale Status
- **Tailscale:** `100.78.60.25` (`uwupc`, windows) and `100.117.208.112` (`oneplus-13`, android, `active; direct 192.168.1.144:58933`).
- **Harmonia Desktop (`PID 31844`):** Active `Established` TCP/WS socket `100.78.60.25:56751 -> 100.78.60.25:8083` connected directly to server `PID 24712`.

---

## 6. Warnings & Observations

1. **Expected Startup Revision Increment (`17 -> 18`):** During server boot, `storage::watcher::run_scan_once` ([server/src/storage/watcher.rs](file:///d:/harmonia/server/src/storage/watcher.rs#L12-L35)) completed cleanly (`+0 tracks, +0 albums, +0 artists`) and invoked `bump_and_publish`, updating `library_revision` from `17` to `18` and refreshing `last_scan` / `last_update` timestamps. All 9 artists, 1 album, 3 tracks, and 2 track_artists are preserved unchanged.
2. **Harmless `netdiag.rs` Tailscale Warning:** Startup logs printed `WARN harmonia::netdiag: Tailscale: installed (state=Running) ... tunnel not connected` because [server/src/netdiag.rs](file:///d:/harmonia/server/src/netdiag.rs#L92) compares `BackendState` against `"OnLine"` while Tailscale reports `"Running"`. Live connectivity between PC and Android phone (`100.78.60.25:8083`) is confirmed working.
3. **Desktop Process Lifecycle Note:** `PID 24712` runs cleanly via the conversation's background daemon task (`task-3639`) for immediate E2E testing. When the user later deploys permanently outside this agent session, launch `D:\harmonia\target\debug\harmonia.exe` (or a release build) from working directory `D:\harmonia\server` (and consider retiring the old `D:\harmonia\server\target\debug\harmonia.exe`).

---

## 7. Next Step *(Awaiting User Review & Authorization)*

The production server is upgraded, verified healthy, and ready for **Harmonia Phase 2 E2E Testing**. Please review this report and confirm when you are ready to click **"Создать QR-код"** in Harmonia Desktop and resume the Pairing v2.1 flow with the OnePlus `PJZ110`.
