# Harmonia API `"missing API token"` Diagnostic Report

## Executive Summary

The exact response `401 Unauthorized` with body **`"missing API token"`** is emitted from a single branch in the server's Axum middleware ([auth_check](file:///D:/harmonia/server/src/api/mod.rs#L98-L142)) whenever a request fails the public allowlist and carries **no `Authorization: Bearer <token>` header** (as distinct from a wrong token, which returns `"missing or invalid API token"` at line 140).

The two observed failure symptoms have two distinct, confirmed causes—neither is caused by Tailscale routing or an invalid token:

1. **Requests to `/health` returning `"missing API token"` (Wrong path + pre-routing global middleware):**
   - The server registers its health endpoint at **`/api/v1/health`** ([api/mod.rs:29](file:///D:/harmonia/server/src/api/mod.rs#L29))—**not** `/health`.
   - `api::auth_check` is applied **globally** via `app.layer(axum::middleware::from_fn_with_state(state, api::auth_check))` ([server/src/main.rs:64](file:///D:/harmonia/server/src/main.rs#L64)), which executes **before routing** on every path, including unregistered paths.
   - `auth_check` only exempts `path == "/api/v1/health"` ([api/mod.rs:108](file:///D:/harmonia/server/src/api/mod.rs#L108)). An unauthenticated request to `/health` fails that check, has no `Authorization: Bearer` header, and is rejected with `401 "missing API token"` instead of `200 OK` or `404 Not Found`.

2. **Android API operations returning `"missing API token"` (Missing stored token + unauthenticated API calls with empty token):**
   - Android has no manual token entry field and obtains its device token solely via Pairing v2.1 -> `KeystoreSecureStorage` ([settings_view.slint](file:///D:/harmonia/android/ui/views/settings_view.slint), [pairing.rs:295-300](file:///D:/harmonia/android/src/pairing.rs#L295-L300)).
   - On startup (`build_android_app`, [android/src/lib.rs:206-216](file:///D:/harmonia/android/src/lib.rs#L206-L216)), `store.load_credentials().ok().flatten()` ignores Keystore read failures (`KeystoreSecureStorage` JNI resolution failure on the previously installed APK, before rebuilding/installing the `bridge.rs` fix) and leaves `RuntimeState.bearer_token` as **`""`**.
   - When the user triggers Test Connection (`ui.on_test_connection`, [android/src/lib.rs:1724-1748](file:///D:/harmonia/android/src/lib.rs#L1724-L1748)), Refresh Devices (`on_refresh_devices`, line 1763), or selects the Devices tab (`on_tab_selected`, line 1328), Android calls `RuntimeState::api_client()` ([lib.rs:129-136](file:///D:/harmonia/android/src/lib.rs#L129-L136)) and `refresh_all_async()` ([lib.rs:718-735](file:///D:/harmonia/android/src/lib.rs#L718-L735)) **without checking whether `bearer_token` is non-empty**.
   - `shared::ApiClient::auth()` ([shared/src/client.rs:30-39](file:///D:/harmonia/shared/src/client.rs#L30-L39)) omits the `Authorization` header whenever `self.token.is_empty()`. Those requests reach protected routes (`/api/v1/artists`, `/albums`, `/tracks`, `/devices`, `/library/revision`) with **no `Authorization` header**, triggering `401 "missing API token"`. *(Meanwhile, `POST /api/v1/pairing/requests` is explicitly exempted in `auth_check:109` and does not fail with `"missing API token"`.)*

---

## 1. Root-Cause Classification

| Hypothesis | Verdict | Conclusive Evidence |
|---|---|---|
| Wrong URL / path | **Confirmed for `/health`** (Ruled out for Android `ApiClient` routes) | Server routes `/api/v1/health` only ([api/mod.rs:29](file:///D:/harmonia/server/src/api/mod.rs#L29)); `/health` is unregistered and not allowlisted in `auth_check`. `shared::ApiClient::api()` prepends `/api/v1` for all client endpoints. |
| Auth middleware applied unexpectedly | **Confirmed (global pre-routing `.layer`) for unmatched paths like `/health`** | `server/src/main.rs:64` wraps the entire `Router` in `.layer(from_fn_with_state(..., api::auth_check))`, intercepting unregistered paths like `/health` with `401 "missing API token"` before routing. Protected `/api/v1/*` business routes are intentionally protected, and public pairing routes ARE allowlisted. |
| Token not loaded from Android storage | **Confirmed for Android** | `build_android_app` (`android/src/lib.rs:206-216`) converts Keystore errors into `None` via `.ok().flatten()`, and the installed APK lacks the `bridge.rs` ClassLoader fix, so `bearer_token` stays `""`. |
| Missing `Authorization` header | **Confirmed on wire** | `ApiClient::auth()` (`shared/src/client.rs:32`) skips `AUTHORIZATION` header insertion when `self.token.is_empty()`, and `on_test_connection` / `refresh_all_async` invoke protected endpoints anyway. |
| Invalid token | **Ruled out** | `server/src/api/mod.rs:123` returns `"missing API token"` **only** when the header is missing or lacks `"Bearer "`. A present-but-wrong token reaches line 140 and returns `"missing or invalid API token"`. |

---

## 2. Server Middleware & Route Authentication Matrix

### 2.1 Middleware Registration & Exact Error Path
- [server/src/main.rs:63-64](file:///D:/harmonia/server/src/main.rs#L63-L64):
  ```rust
  let app = api::router().with_state(state.clone());
  let app = app.layer(axum::middleware::from_fn_with_state(state, api::auth_check));
  ```
- [server/src/api/mod.rs:103-141](file:///D:/harmonia/server/src/api/mod.rs#L103-L141):
  1. Checks public allowlist (`lines 108-114`):
     - `path == "/api/v1/health"`
     - `path == "/api/v1/pairing/requests" && method == POST`
     - `path.starts_with("/api/v1/pairing/requests/") && !path.ends_with("/pending") && (method == GET || (path.ends_with("/ack") && method == POST))`
  2. Otherwise extracts header `"authorization"` -> `.strip_prefix("Bearer ")` (`lines 117-121`).
  3. If `None`, returns **`(StatusCode::UNAUTHORIZED, "missing API token")`** (`lines 122-124`).
  4. Matches `state.config.api_tokens` (operator tokens from `config.toml`: full method access, `lines 125-127`).
  5. Otherwise calls `pairing::validate_device_token(&state, &token)` (`lines 128-137`, checking active non-revoked SHA-256 `devices.token_hash`): permits `GET` / `HEAD` only, returning `403 "device token may only use read-only routes"` for mutating methods.
  6. Otherwise returns **`(StatusCode::UNAUTHORIZED, "missing or invalid API token")`** (`lines 138-141`).

### 2.2 Complete Route Authentication Matrix

| Route Pattern | Handler | `auth_check` Allowlisted? | Credential Required | Behavior Without `Authorization` Header |
|---|---|---|---|---|
| `GET /api/v1/health` | `api::health` ([mod.rs:29](file:///D:/harmonia/server/src/api/mod.rs#L29)) | **Yes** (`path == "/api/v1/health"`) | None | `200 OK {"status":"ok"}` |
| `/health` *(unregistered)* | *None* | **No** | `auth_check` runs pre-routing | **`401 Unauthorized "missing API token"`** |
| `POST /api/v1/pairing/requests` | `pairing::submit_request` ([mod.rs:58](file:///D:/harmonia/server/src/api/mod.rs#L58), [pairing.rs:180](file:///D:/harmonia/server/src/api/pairing.rs#L180)) | **Yes** (`path == "/api/v1/pairing/requests" && POST`) | Valid QR `pairing_id` + `pairing_code` in JSON body | Evaluated by handler (`401 "invalid pairing session"` if code invalid; not `"missing API token"`) |
| `GET /api/v1/pairing/requests/{id}` *(except `/pending`)* | `pairing::get_request_status` ([mod.rs:65](file:///D:/harmonia/server/src/api/mod.rs#L65), [pairing.rs:295](file:///D:/harmonia/server/src/api/pairing.rs#L295)) | **Yes** | `Authorization: Bearer <delivery_capability>` (checked in handler) | Handler returns `401 "pairing capability required"` |
| `POST /api/v1/pairing/requests/{id}/ack` | `pairing::ack_request` ([mod.rs:77](file:///D:/harmonia/server/src/api/mod.rs#L77), [pairing.rs:379](file:///D:/harmonia/server/src/api/pairing.rs#L379)) | **Yes** | `Authorization: Bearer <delivery_capability>` (checked in handler) | Handler returns `401 "pairing capability required"` |
| `POST /api/v1/pairing/sessions`, `GET /api/v1/pairing/sessions/{id}`, `GET /api/v1/pairing/requests/pending`, `POST .../approve`, `POST .../reject` | `pairing::*` ([mod.rs:56-73](file:///D:/harmonia/server/src/api/mod.rs#L56-L73)) | **No** | Operator token (`POST` routes) or operator/device token (`GET` routes; `GET` only for device tokens) | **`401 Unauthorized "missing API token"`** |
| `GET/PATCH/DELETE /api/v1/devices*` | `pairing::list_devices`, `rename_device`, `revoke_device` ([mod.rs:79-83](file:///D:/harmonia/server/src/api/mod.rs#L79-L83)) | **No** | `GET`: operator or device token; `PATCH`/`DELETE`: operator token (`403` for device token) | **`401 Unauthorized "missing API token"`** |
| `GET /api/v1/library*`, `GET /api/v1/artists*`, `GET /api/v1/albums*`, `GET /api/v1/tracks*`, `GET /api/v1/search`, `GET /api/v1/stream/{track_id}`, `GET /api/v1/artwork/{id}`, `GET /api/v1/ws` | `api::*` ([mod.rs:30-55](file:///D:/harmonia/server/src/api/mod.rs#L30-L55)) | **No** | Operator token or unrevoked device token | **`401 Unauthorized "missing API token"`** |
| `POST /api/v1/library/scan`, `POST/PATCH/DELETE` artists/albums/tracks, `POST /api/v1/upload` | `api::*`, `uploads::upload_tracks` ([mod.rs:33-54](file:///D:/harmonia/server/src/api/mod.rs#L33-L54)) | **No** | Operator token (`403` for device token) | **`401 Unauthorized "missing API token"`** |

---

## 3. Client Request & Authorization Flow

### 3.1 Shared HTTP Client ([shared/src/client.rs](file:///D:/harmonia/shared/src/client.rs))
- `ApiClient::api(&self, path)` (`lines 26-28`): constructs `"{base_url}/api/v1{path}"`.
- `ApiClient::auth(&self)` (`lines 30-39`): adds `Authorization: Bearer <token>` **only if `!self.token.is_empty()`**.
- `ApiClient::health(&self)` (`lines 104-108`): sends `GET {base_url}/api/v1/health` with **no** `auth()` headers.
- `ApiClient::pairing_status(&self, id, capability)` and `ack_pairing_request(&self, id, capability)` (`lines 185-234`): attach `bearer(capability)` (`Authorization: Bearer <capability>`), independent of `self.token`.
- All other `get_json`, `post_json`, `delete`, and `rename_device` methods call `.headers(self.auth())`. Notice `401` is mapped to `SharedError::Unauthorized` without preserving the response text (`"missing API token"`).

### 3.2 Android Flow ([android/src/lib.rs](file:///D:/harmonia/android/src/lib.rs), [android/src/pairing.rs](file:///D:/harmonia/android/src/pairing.rs), [android/src/sync.rs](file:///D:/harmonia/android/src/sync.rs))
- **Token acquisition & storage failure:**
  - Startup `build_android_app` (`android/src/lib.rs:206-216`) executes `store.load_credentials().ok().flatten()`. Because the installed APK encounters the `KeystoreSecureStorage` JNI error (not yet rebuilt/reinstalled) and no credentials exist in Keystore, `stored_creds` is `None` and `bearer_token` defaults to `""`. Storage errors are masked by `.ok()`.
  - Pairing `PairingController::submit_qr` (`android/src/pairing.rs:147-172`) creates `ApiClient::new(&payload.server_url, "")` and posts to `/api/v1/pairing/requests` (exempt in `auth_check`, so no API token is needed there), then attempts `self.save_pending(&rec)` which fails in Keystore on the old APK before pairing can complete and persist a `bearer_token`.
- **Why Android API requests hit `"missing API token"`:**
  - `RuntimeState::api_client()` (`android/src/lib.rs:129-136`) returns `Some(ApiClient::new(url, self.bearer_token.trim()))` whenever `server_url` is non-empty, **even when `bearer_token` is empty (`""`)**.
  - `ui.on_test_connection` (`android/src/lib.rs:1742-1748`) sets `server_url` (e.g. `http://100.78.60.25:8083`) and unconditionally calls `ctrl.refresh_all_async()` even when `bearer_token.trim().is_empty()` (only `start_ws_sync()` checks `if has_tok`).
  - `refresh_all_async()` (`lib.rs:730-734`), `refresh_library_blocking()` (`lib.rs:858-863`), `on_refresh_devices` (`lib.rs:1763`), and `on_tab_selected(3)` (`lib.rs:1328-1338`) call `client.artists()`, `albums()`, `tracks()`, `devices()`, and `revision()` with `self.token == ""`, sending **no `Authorization` header** -> server responds `401 "missing API token"`.
  - Android never calls `client.health()` (`/api/v1/health`).
  - `android/src/sync.rs:93-96` (`build_ws_request`) and `android/src/playback.rs:113, 184` attach `Bearer <token>` when non-empty.

### 3.3 Desktop Flow ([desktop/src/main.rs](file:///D:/harmonia/desktop/src/main.rs), [desktop/src/streaming.rs](file:///D:/harmonia/desktop/src/streaming.rs), [desktop/src/sync.rs](file:///D:/harmonia/desktop/src/sync.rs))
- Startup (`desktop/src/main.rs:167-170`) resolves `initial_token` from `HARMONIA_TOKEN` or `load_token()` ([main.rs:3049-3054](file:///D:/harmonia/desktop/src/main.rs#L3049-L3054)), which reads Windows Credential Manager (`keyring::Entry::new("harmonia", "api_token")?.get_password()`).
- On Connect (`app.on_connect`, [main.rs:347-389](file:///D:/harmonia/desktop/src/main.rs#L347-L389)):
  - Uses entered `token_input` (saving to keyring via `save_token`, `main.rs:352`), or falls back to `load_token()` if left blank.
  - Builds `ApiClient::new(&effective_url, &effective_token)`.
  - Calls `client.health().await` (`GET /api/v1/health`, succeeds open), followed by `library()`, `albums()`, `artists()`, `tracks()`, `devices()`, and `pending_pairing_requests()` — all attaching `Authorization: Bearer <token>` via `ApiClient::auth()`.
  - Artwork fetch (`main.rs:1918-1921`), audio cache download (`desktop/src/streaming.rs:171-173`), and WebSocket sync (`desktop/src/sync.rs:106-110`) all attach `Authorization: Bearer <token>` when non-empty.
- When Desktop has the operator token stored in Credential Manager, all requests include `Authorization: Bearer <token>` and pass `auth_check`.

---

## 4. Server Process & Configuration Provenance (Read-Only)

- **Process & port state at inspection time (`2026-11-26 15:43` UTC+7):**
  - `Get-CimInstance Win32_Process -Filter "Name LIKE 'harmonia%'"` and `Get-Process` showed only `harmonia-desktop.exe` (`PID 11224`, started `2026-11-26 15:36:03`), and `netstat -ano` showed no listener on port `8083`, because the background server daemon `task-3639` was canceled by the harness at `2026-11-26T08:42:42Z` (`15:42:42` UTC+7) just before this diagnostic task began. Per read-only constraints, the server was not restarted.
- **Recorded executable & config provenance:**
  - Server binary used by `task-3639`: `D:\harmonia\target\debug\harmonia.exe` (`204,596,462` bytes, built `2026-11-26 09:40:17`, post-dating `server/src/api/mod.rs` timestamp `2026-11-26 09:36:38`). Working directory: `D:\harmonia\server`. *(An older binary `D:\harmonia\server\target\debug\harmonia.exe` from `2026-11-24 15:26:49` also exists on disk.)*
  - [server/config.toml](file:///D:/harmonia/server/config.toml): `host = "100.78.60.25"`, `port = 8083`, `database.path = "D:/harmonia/data/harmonia.db"`, `[auth]` configured with 1 token (secret lines redacted).
  - Daemon startup log (`task-3639.log`): `Harmonia listening on 100.78.60.25:8083`, `API auth enabled: 1 token(s) configured; /api/v1/health stays open.`, and startup `netdiag` note that Tailscale tunnel state was not connected at `07:15:38Z` (`14:15:38` UTC+7) — unrelated to HTTP `missing API token` responses, which only occur after requests reach `auth_check`.

---

## 5. Smallest Recommended Fix (Awaiting Authorization)

1. **Android side (primary cause of Android `"missing API token"`):**
   - Rebuild and install the Android APK containing the already-implemented `APP_CLASS_LOADER` fix in [android/src/bridge.rs](file:///D:/harmonia/android/src/bridge.rs) so Pairing v2.1 can persist and load the device `bearer_token` via `KeystoreSecureStorage`.
   - In [android/src/lib.rs](file:///D:/harmonia/android/src/lib.rs) (`on_test_connection` / `refresh_all_async`), check `client.health().await` (`/api/v1/health`) before calling protected `/api/v1/*` endpoints or skip `refresh_all_async()` when `bearer_token.trim().is_empty()` and prompt pairing instead of issuing unauthenticated requests to `/api/v1/artists|albums|tracks|devices|revision`.
2. **Server side (for `/health` ergonomics / proper 404 semantics):**
   - Keep `/api/v1/health` for API clients, and either:
     - **Option A (clean HTTP semantics):** Apply `api::auth_check` with `.route_layer(...)` on protected routes (or only exempt/handle unmatched routes cleanly) so unregistered paths like `/health` return `404 Not Found` instead of `401 "missing API token"`; **or**
     - **Option B (if `/health` should work unauthenticated too):** Add `.route("/health", get(health))` in `api::router()` and allow `path == "/health"` alongside `path == "/api/v1/health"` in `api::auth_check`.
