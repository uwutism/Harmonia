# Harmonia — Pairing QR HTTP 404 Diagnostic Report

**Date:** 2026-11-26  
**Project Root:** `D:\harmonia`  
**Objective:** Read-only root-cause diagnosis of HTTP `404` when clicking **"Создать QR-код"** (`Start Pairing`) in Harmonia Desktop.  
**Status:** **`ROOT CAUSE CONFIRMED — STALE PRE-PAIRING PRODUCTION SERVER BINARY (PID 11744)`**

> All checks were strictly read-only and non-destructive: zero source modifications, zero server restarts/replacements, zero migrations applied (`0003`–`0005` untouched), zero DB/config/token/firewall/Tailscale edits, and zero secrets exposed.

---

## 1. Executive Summary

Clicking **"Создать QR-код"** in Harmonia Desktop (`PID 31844`) failed with **HTTP `404 Not Found`** because the live Harmonia server (`PID 11744`, listening on `http://100.78.60.25:8083`) is still running a **stale binary built on `2026-11-24 15:26:49`** (`D:\harmonia\server\target\debug\harmonia.exe`, started `2026-11-24 17:59:13`) that predates all Pairing, Device Management, and Pairing v2.1 code and migrations.

Meanwhile, the workspace-compiled binary at `D:\harmonia\target\debug\harmonia.exe` (`LastWriteTime = 2026-11-26 09:40:17`) **does** contain all Pairing v2.1 routes, public-allowlist auth middleware, X25519/HKDF/XChaCha20-Poly1305 delivery code, and migrations `0003`–`0005`. Two different `target\debug\harmonia.exe` output paths exist because `server/` previously had its own standalone build output (`server\target\debug\harmonia.exe`) before Cargo workspace builds placed outputs at root `target\debug\harmonia.exe`.

Desktop connected normally prior to clicking **"Создать QR-код"** only because `on_connect` treats `/api/v1/albums` as the connection gate while swallowing `404` errors on `GET /api/v1/devices` and `GET /api/v1/pairing/requests/pending` via `.unwrap_or_default()`.

---

## 2. Failing Request Capture & Desktop Code Path

### Exact HTTP Request / Response Trace
- **Caller Handler:** `app.on_start_pairing` in [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L1109-L1206) -> `client.create_pairing_session().await` (line `1169`)
- **HTTP Client Implementation:** `ApiClient::create_pairing_session` -> `ApiClient::post_json` in [shared/src/client.rs](file:///d:/harmonia/shared/src/client.rs#L26-L83), lines `168-170`:
  - **Method:** `POST`
  - **Request URL / Path:** `http://100.78.60.25:8083/api/v1/pairing/sessions` (relative path `/api/v1/pairing/sessions`)
  - **Headers:** `Authorization: Bearer <REDACTED>`, `Content-Type: application/json`
  - **Request Body:** `{}`
  - **Server Response Status:** `404 Not Found`
  - **Redacted Response Body:** Empty body `""` *(default Axum router response for an unmatched route after passing `auth_check`)*
  - **Client Error Rendering:** `SharedError::Http { status: 404, message: "" }` ([shared/src/error.rs](file:///d:/harmonia/shared/src/error.rs#L7-L8)) formats as `"http 404: "` -> `PairingState::PairingError("http 404: ")` ([desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L1204)) -> `"Ошибка сопряжения: http 404: "` in Desktop UI.

### Why Desktop Appeared Connected Despite Missing Endpoints
In [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs#L383-L414), initial `on_connect` fetches `/library`, `/albums`, `/artists`, `/tracks`, `/devices`, and `/pairing/requests/pending`, but only checks `if let Err(err) = &albums_res` (line `391`). Both `devices_res` (`GET /api/v1/devices` -> `404`) and `pending_res` (`GET /api/v1/pairing/requests/pending` -> `404`) silently degrade to empty vectors via `.unwrap_or_default()` (lines `413-414`), leaving Desktop green/connected until clicking **"Создать QR-код"** executes `POST /api/v1/pairing/sessions`.

---

## 3. Running Process vs Current Source & Workspace Binary Comparison

### Process & Binary Forensics
| Artifact / Process | Exact Path / Details | Timestamp | Status |
|---|---|---|---|
| **Running Server (`PID 11744`)** | `D:\harmonia\server\target\debug\harmonia.exe` (`cmd: "target\debug\harmonia.exe"`) | Process started: `2026-11-24 17:59:13`<br>Binary built: `2026-11-24 15:26:49` | **STALE (Pre-pairing)** |
| **Workspace Server Binary** | `D:\harmonia\target\debug\harmonia.exe` (`204,596,462` bytes) | Built: `2026-11-26 09:40:17` | **CURRENT (Includes v2.1 + 0005)** |
| **Server API Source** | [server/src/api/mod.rs](file:///d:/harmonia/server/src/api/mod.rs), [server/src/api/pairing.rs](file:///d:/harmonia/server/src/api/pairing.rs) | `pairing.rs`: `2026-11-25 16:21:02`<br>`mod.rs`: `2026-11-26 09:36:38` | **CURRENT** |
| **Pairing Migrations** | [0003_pairing.sql](file:///d:/harmonia/server/migrations/0003_pairing.sql), [0004_pairing_security_v2.sql](file:///d:/harmonia/server/migrations/0004_pairing_security_v2.sql), [0005_pairing_delivery_ack.sql](file:///d:/harmonia/server/migrations/0005_pairing_delivery_ack.sql) | `0003`: `2026-11-24 22:05:33`<br>`0004`: `2026-11-25 12:02:04`<br>`0005`: `2026-11-25 14:33:16` | **Created AFTER PID 11744 started** |

### Binary String & Embedded Route Extraction
Extracted ASCII `/api/v1/` strings and auth/migration literals directly from both executables:

| Feature / Embedded Literal | Running Binary (`server\target\debug\harmonia.exe`, Nov 24) | Workspace Binary (`target\debug\harmonia.exe`, Nov 26) | Current Source (`server/src/api/`) |
|---|---|---|---|
| Base routes (`/health`, `/library*`, `/artists*`, `/albums*`, `/tracks*`, `/search`, `/stream/{track_id}`, `/artwork/{id}`, `/upload`, `/ws`) | Present (18 routes) | Present | Registered |
| `POST /api/v1/pairing/sessions` | **Absent** | **Present** | Registered ([mod.rs:56](file:///d:/harmonia/server/src/api/mod.rs#L56)) |
| `GET /api/v1/pairing/sessions/{id}` | **Absent** | **Present** | Registered ([mod.rs:57](file:///d:/harmonia/server/src/api/mod.rs#L57)) |
| `POST /api/v1/pairing/requests` | **Absent** | **Present** | Registered ([mod.rs:58](file:///d:/harmonia/server/src/api/mod.rs#L58)) |
| `GET /api/v1/pairing/requests/pending` | **Absent** | **Present** | Registered ([mod.rs:60](file:///d:/harmonia/server/src/api/mod.rs#L60)) |
| `GET /api/v1/pairing/requests/{id}` | **Absent** | **Present** | Registered ([mod.rs:64](file:///d:/harmonia/server/src/api/mod.rs#L64)) |
| `POST /api/v1/pairing/requests/{id}/approve` & `/reject` & `/ack` | **Absent** | **Present** | Registered ([mod.rs:68-77](file:///d:/harmonia/server/src/api/mod.rs#L68-L77)) |
| `GET /api/v1/devices` & `PATCH`/`DELETE /api/v1/devices/{id}` | **Absent** | **Present** | Registered ([mod.rs:79-82](file:///d:/harmonia/server/src/api/mod.rs#L79-L82)) |
| Auth literal `"missing API token"` & `"pairing capability required"` | **Absent** | **Present** | Present ([mod.rs:123](file:///d:/harmonia/server/src/api/mod.rs#L123), [pairing.rs:41](file:///d:/harmonia/server/src/api/pairing.rs#L41)) |
| SQL migration `0004` (`ADD COLUMN public_key`) & `0005` (`acknowledged_at`, `delivery_capability_hash`) | **Absent** *(compiled when only `0001`–`0002` existed)* | **Present** *(compiled with `0001`–`0005`)* | Present in `server/migrations/` |

---

## 4. Non-Mutating Live Endpoint Probe (PID 11744)

To test live server behavior without modifying state or using credentials:

1. `GET http://100.78.60.25:8083/api/v1/pairing/requests/00000000-0000-0000-0000-000000000000` (unauthenticated read-only `GET`)
   - **Expected on current v2.1 source:** `auth_check` bypasses static Bearer auth for `GET /api/v1/pairing/requests/{id}` ([mod.rs:110-115](file:///d:/harmonia/server/src/api/mod.rs#L110-L115)), then `pairing::capability_from_header` returns `401` with body `"pairing capability required"`.
   - **Actual live response from PID `11744`:** `401 Unauthorized` with **empty body `""`**.
2. `POST http://100.78.60.25:8083/api/v1/pairing/sessions` (unauthenticated `{}` probe)
   - **Actual live response from PID `11744`:** `401 Unauthorized` with **empty body `""`**, proving `auth_check` runs as an outer `.layer(...)` ([server/src/main.rs:64](file:///d:/harmonia/server/src/main.rs#L64)) before Axum path routing. Thus unauthenticated probes hit `401`, whereas Desktop's valid Bearer token passes `auth_check` and hits Axum's `404 Not Found` because the route is absent in PID `11744`.

**Conclusion on server capability:** The running production server supports **none** (`0/10`) of the Pairing v2.1 or `/api/v1/devices` endpoints.

---

## 5. Root Cause Analysis Across Hypotheses

| Hypothesis | Verdict | Evidence |
|---|---|---|
| Incorrect Desktop endpoint or API version | **Ruled Out** | Desktop (`POST /api/v1/pairing/sessions` in `shared/src/client.rs:169`) matches `server/src/api/mod.rs:56` and `PairingSession` JSON fields verbatim. |
| **Missing route in running server binary** | **CONFIRMED (Primary Cause)** | PID `11744` executes `D:\harmonia\server\target\debug\harmonia.exe` (compiled `2026-11-24 15:26:49`), before Pairing (`0003`) existed. All `/api/v1/pairing/*` and `/api/v1/devices*` routes are missing from that binary. |
| Missing or unapplied pairing migration | **Confirmed Secondary Dependency** | Running binary only embeds `0001_init` and `0002_genres`. Even after replacing/restarting with the workspace binary, migrations `0003`, `0004`, and `0005` must apply on boot ([server/src/main.rs:36](file:///d:/harmonia/server/src/main.rs#L36) runs `sqlx::migrate!("./migrations").run(&pool)` automatically when launched from `D:\harmonia\server`). |
| Incorrect advertised URL or routing | **Ruled Out** | Requests reach `100.78.60.25:8083` (`health` 200, `albums` 200, outer `auth_check` 401/pass), and advertised URL (`http://100.78.60.25:8083`) is embedded inside QR payload *after* `create_pairing_session()` succeeds. |

---

## 6. Compatibility Audit of Current Source (`Desktop` + `Shared` + `Server`)

Comparison of [shared/src/client.rs](file:///d:/harmonia/shared/src/client.rs), [shared/src/pairing.rs](file:///d:/harmonia/shared/src/pairing.rs), [desktop/src/main.rs](file:///d:/harmonia/desktop/src/main.rs), [server/src/api/mod.rs](file:///d:/harmonia/server/src/api/mod.rs), and [server/src/api/pairing.rs](file:///d:/harmonia/server/src/api/pairing.rs):
- All 10 Pairing v2.1 and Device REST paths/methods in `shared/src/client.rs` match `server/src/api/mod.rs` exactly.
- Current Desktop binary (`D:\harmonia\target\debug\harmonia-desktop.exe`, built `2026-11-26 07:38:41`) and current Android APK (`v0.1.0`, built `2026-11-26 13:43:14`) both target the v2.1 API contract implemented in `D:\harmonia\target\debug\harmonia.exe` (`2026-11-26 09:40:17`).
- No source code bug causes the `404` on `POST /api/v1/pairing/sessions` — only the running PID `11744` server binary is out of date.

---

## 7. Safest Proposed Remediation *(Awaiting Explicit User Authorization)*

1. **Back up the production SQLite database first** (non-destructive snapshot via SQLite `VACUUM INTO` / copy after clean shutdown) before running migrations `0003`–`0005` cleanly.
2. **Coordinate server owner / deployment step:** Stop the stale `2026-11-24` server process (`PID 11744`), ensure working directory is `D:\harmonia\server` (so `config.toml` and `./migrations` resolve properly), and start the up-to-date workspace server binary `D:\harmonia\target\debug\harmonia.exe` (or rebuild `cargo build --release -p harmonia` / `-p harmonia` in workspace root — and optionally clean/align `server\target\debug\harmonia.exe` so stale binaries aren't launched by mistake).
3. **Verify startup & applied migrations:** Confirm `http://100.78.60.25:8083/api/v1/health` -> `{"status":"ok"}` and unauthenticated `GET http://100.78.60.25:8083/api/v1/pairing/requests/00000000-0000-0000-0000-000000000000` returns `401 pairing capability required` (confirming v2.1 routes + allowlist active).
4. **Reconnect Desktop & resume Phase 2 E2E test:** Reconnect Harmonia Desktop and click **"Создать QR-код"** -> verify `200 OK` QR display, Android QR scan, Desktop approval & 64-hex capability handoff, ACK, and authenticated library/streaming playback.

**No source, server process, binary, or database changes were made during this diagnosis.** Awaiting user authorization before touching production or restarting any process.
