# Harmonia — Multi-Edition Part 1 Report

**Date:** 2026-12-08  
**Workspace:** `F:\Harmonia`  
**Backup Directory:** `F:\Harmonia\backuped_01.12\multi_edition_part1_20261208_020233`  
**Build Output Root:** `F:\Harmonia\builded_by_gemi_08.12`  

---

## 1. Initial Architecture Findings

- **Desktop (`desktop-arch`, #17):** `harmonia-desktop` depends on `harmonia-shared`, `tokio` (`full`), `reqwest`, `tokio-tungstenite`, `keyring`, `slint` (`renderer-skia`), and `rodio`, with no prior dependency on `harmonia` (`server`). Startup (`desktop/src/main.rs:350-437`) resolves `prefs_path` (`HARMONIA_PREFS_PATH` or `%APPDATA%/Harmonia/preferences.json`), sets `initial_url` (`HARMONIA_SERVER_URL` -> prefs -> hardcoded fallback `http://100.78.60.25:8083`), triggers a 25ms `startup_connect_timer` to call `app.invoke_connect()`, and cleans up `ws_sync`, `active_stream_cancel`, `player`, and caches after `app.run()` exits.
- **Server (`server-arch`, #16):** `harmonia` (`server/src/lib.rs`) exports `api`, `config`, `database`, `discovery`, `state`, and `storage`, but `server/src/main.rs` previously held all startup wiring (`tracing_subscriber::init()`, hardcoded `"config.toml"`, `sqlx::migrate!("./migrations")`, uncancelled `watcher::start`, `discovery::start_discovery_responder`, and `axum::serve` without `.with_graceful_shutdown`). `auth_check` fails closed on empty `[auth].tokens`.
- **Git & Running Processes (`packager`, #15):** `F:\Harmonia` is not a Git repository (`fatal: not a git repository`). Running Harmonia processes observed: `harmonia` (PID `29596`, `F:\Harmonia\target-staged\debug\harmonia.exe`) and `harmonia-desktop` (PID `28312`, `F:\Harmonia\builded_by_gemi_08.12\Desktop\harmonia-desktop.exe`).

---

## 2. Swarm Agent Responsibilities

- **Coordinator:** Maintained the plan (`plan.json`), assigned non-overlapping crate/file ownership (`server` -> `server-impl`; `desktop` -> `desktop-impl`; packaging -> `packager`), and synthesized verified results.
- **`desktop-arch`:** Read-only audit of Desktop startup, configuration, connectivity, and lifecycle.
- **`server-arch`:** Read-only audit of Server startup/shutdown, config loading, SQLite migrations, auth, and scanner/watcher lifecycle.
- **`packager`:** Created `F:\Harmonia\backuped_01.12\multi_edition_part1_20261208_020233`, generated `SHA256_MANIFEST.txt`, created the 5 edition directories under `F:\Harmonia\builded_by_gemi_08.12\`, and copied/hash-verified Desktop Client and Android Full unchanged.
- **`integrator`:** Designed the `embedded-server` in-process architecture, duplicate-instance guard, local operator auto-connect, data isolation strategy, and 12-point verification plan.
- **`server-impl`:** Implemented `harmonia::start_embedded`, `EmbeddedServerHandle`, `database::run_migrations`, shutdown-aware watcher/discovery loops, `HARMONIA_CONFIG`, and `server/tests/embedded_server_tests.rs`.
- **`desktop-impl`:** Implemented `desktop/Cargo.toml` (`embedded-server` feature), `desktop/src/embedded_server.rs`, `desktop/src/main.rs` / `desktop/src/i18n.rs` integration, `desktop/tests/embedded_server_integration.rs`, and the Release MSVC build.
- **`part1-verifier`:** Verified edition directory layout, SHA-256 hashes, untouched production resources, and an isolated Skia + Direct3D 12 smoke test of the Desktop Server executable.

---

## 3. Files Inspected and Modified

### Modified / Created Source Files
- **Server (`F:\Harmonia\server`):**
  - `server/src/database/mod.rs` — added `pub async fn run_migrations(pool: &SqlitePool)`
  - `server/src/storage/watcher.rs` — added `start_with_shutdown`
  - `server/src/discovery.rs` — added `serve_discovery_socket_with_shutdown` and `start_discovery_responder_with_shutdown`
  - `server/src/lib.rs` — added `EmbeddedServerHandle` (`port`, `server_id`, `local_url()`, `shutdown(timeout)`) and `start_embedded(config)`
  - `server/src/main.rs` — added `HARMONIA_CONFIG` env var support (fallback `"config.toml"`) and `database::run_migrations`
  - `server/tests/embedded_server_tests.rs` *(new)* — isolated `embedded_server_lifecycle_and_endpoints` test
- **Desktop (`F:\Harmonia\desktop`):**
  - `desktop/Cargo.toml` — added optional `harmonia = { path = "../server", optional = true }` and `[features] embedded-server = ["dep:harmonia"]`
  - `desktop/src/embedded_server.rs` *(new)* — `#[cfg(feature = "embedded-server")]` isolated `data_dir` resolution, per-`data_dir` `.harmonia-server.lock` guard, `<data_dir>/server.toml` generation with persisted 32-byte hex operator token, `start_embedded`, `/api/v1/health` readiness check, and `shutdown`
  - `desktop/src/i18n.rs` — added `StatusState::EmbeddedServerError(String)`
  - `desktop/src/main.rs` — wired `embedded_server` startup before `startup_connect_timer`, local operator auto-connect (bypassing remote fallback), startup failure UI reporting, and ordered shutdown (`ws_sync` + active stream cancel -> `embedded.shutdown`)
  - `desktop/tests/embedded_server_integration.rs` *(new)* — isolated end-to-end Desktop Server integration tests

---

## 4. Backup Directory & SHA-256 Manifest

- **Backup Path:** `F:\Harmonia\backuped_01.12\multi_edition_part1_20261208_020233`
- **Backed-Up Files (7):** `desktop\Cargo.toml`, `desktop\src\main.rs`, `desktop\ui\app.slint`, `server\Cargo.toml`, `server\src\lib.rs`, `server\src\main.rs`, `server\config.toml` (read-only copy).
- **Pre-Edit `SHA256_MANIFEST.txt`:**
```text
E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C  F:\Harmonia\target-staged\debug\harmonia.exe
E73CABE82C1C2D252DC0DC70271C555A7BC91E8A195780526DDD9B20AA16A8F5  F:\Harmonia\builded_by_gemi_08.12\Desktop\harmonia-desktop.exe
E175252D939EA34933914F6E30AAA95DDBF41E663196628E5055ED334C566F37  F:\Harmonia\builded_by_gemi_08.12\Android\harmonia-android-debug.apk
E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C  F:\Harmonia\builded_by_gemi_08.12\Server\harmonia.exe
5F5B6BB5A31527546946BFD6ECECB96B4178F9BDCFC22DA25F72CD07385EC037  F:\Harmonia\server\config.toml
```

---

## 5. Desktop Server Architecture Decision & Justification

- **Chosen Architecture:** **In-process embedded server** gated behind Cargo feature `embedded-server` (`desktop/Cargo.toml`).
- **Justification:**
  - Eliminates child-process orphan risks on Windows (process exit or crash tears down Axum, Tokio tasks, `notify` watcher, and UDP discovery cleanly without needing Windows Job Objects).
  - Produces a single self-contained GUI executable (`Harmonia Desktop Server\Desktop\harmonia-desktop.exe`) with no console window.
  - Provides deterministic port binding and in-memory operator token handoff without exposing secrets on CLI arguments or polling unready ports.
  - Keeps `Harmonia Desktop Client` (and future `Harmonia Desktop Lite`) slim and untouched by omitting `--features embedded-server`.

---

## 6. Server Startup & Shutdown Lifecycle

1. **Duplicate-Instance Guard:** Acquires an exclusive lock on `<data_dir>/.harmonia-server.lock` before binding or opening SQLite.
2. **Startup & Readiness:** `harmonia::start_embedded(config)` opens/migrates `<data_dir>/data/harmonia.db`, resolves `server_id`, starts the initial scanner + `watcher::start_with_shutdown` + `discovery::start_discovery_responder_with_shutdown`, binds `TcpListener`, and serves Axum with `.with_graceful_shutdown(...)`. Desktop verifies readiness with `GET http://127.0.0.1:<port>/api/v1/health` (`200 OK`) before auto-connecting via `ApiClient` and WebSocket using the local operator token (no manual pairing required; remote pairing/auth for external clients remains intact).
3. **Failure Handling:** Port-in-use or duplicate-instance failures surface via `StatusState::EmbeddedServerError(String)` without silently falling back to any remote/production server.
4. **Shutdown:** After `app.run()` exits, Desktop stops `ws_sync` and cancels active streams first, then invokes `embedded.shutdown(&rt)` (`5s` graceful drain), stopping watcher/discovery tasks, closing SQLite (`pool.close().await`), and releasing `.harmonia-server.lock`.

---

## 7. Configuration & Data Isolation Strategy

- **Production Default (`Harmonia Desktop Server`):** Uses `HARMONIA_DATA_DIR` if set, otherwise `%LOCALAPPDATA%\Harmonia\DesktopServer` (`server.toml`, `data\harmonia.db`, `cache\`, `logs\`, `music\`). Users can configure or switch their music library folder directly from the existing Desktop Library/Settings UI (`server_metadata` persistence).
- **Development/Test Isolation:** Tests pass temporary `HARMONIA_DATA_DIR`, `HARMONIA_PREFS_PATH`, `HARMONIA_NO_KEYRING=1`, `HARMONIA_EMBEDDED_PORT=0`, and `HARMONIA_EMBEDDED_DISCOVERY_PORT=0`, ensuring zero contact with `F:\Harmonia\server\config.toml`, `F:\Harmonia\data\harmonia.db`, or `F:\Harmonia\music`.

---

## 8. Build Output Paths & Packaging Verification

| Edition | Path | Size (Bytes) | SHA-256 | Verification |
| :--- | :--- | :--- | :--- | :--- |
| **Harmonia Desktop Server** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe` | `62,705,664` | `E0F19D5E0132E64C8A8EE23C17F5DA11900A3CE205114BB64E101A1D9ABD1937` | Built (`--features embedded-server`, Windows MSVC Release, Skia + D3D12) |
| **Harmonia Desktop Client** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Client\Desktop\harmonia-desktop.exe` | `52,340,224` | `E73CABE82C1C2D252DC0DC70271C555A7BC91E8A195780526DDD9B20AA16A8F5` | Unchanged copy; matches `Desktop\harmonia-desktop.exe` |
| **Harmonia Android Full** | `F:\Harmonia\builded_by_gemi_08.12\Android\harmonia-android-debug.apk` -> `Harmonia Android Full\Android\harmonia-android-debug.apk` | `154,446,263` | `E175252D939EA34933914F6E30AAA95DDBF41E663196628E5055ED334C566F37` | Unchanged copy; matches `Android\harmonia-android-debug.apk` |
| **Harmonia Desktop Lite** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop\` | — | — | Created empty (reserved for later session) |
| **Harmonia Android Lite** | `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android\` | — | — | Created empty (reserved for later session) |

---

## 9. Tests Executed & Results

1. **Server Embedded Lifecycle (`cargo +stable-x86_64-pc-windows-msvc test --manifest-path F:\Harmonia\Cargo.toml --offline -p harmonia --test embedded_server_tests`):**
   - `embedded_server_lifecycle_and_endpoints` — **1 passed, 0 failed** (`2.10s`).
2. **Desktop Server Integration (`cargo +stable-x86_64-pc-windows-msvc test --manifest-path F:\Harmonia\Cargo.toml --offline -p harmonia-desktop --features embedded-server --test embedded_server_integration`):**
   - `embedded_server_isolated_startup_api_and_range_streaming` — **ok**
   - `embedded_server_port_in_use_fails_cleanly_and_releases_lock` — **ok**
   - `embedded_server_duplicate_instance_guard_and_graceful_shutdown_release` — **ok**
   - **3 passed, 0 failed**.
3. **Non-Embedded Client Check (`cargo +stable-x86_64-pc-windows-msvc check --manifest-path F:\Harmonia\Cargo.toml --offline -p harmonia-desktop`):**
   - **Passed (exit 0)**.
4. **Release Desktop Server Isolated Smoke Run (`Harmonia Desktop Server\Desktop\harmonia-desktop.exe --verify-screenshots` in temp dir):**
   - Verified `Slint Skia (Winit + WGPU Direct3D 12) | d3d12.dll=true dxgi.dll=true`, saved all 17 UI verification screenshots, and exited cleanly with zero extra `harmonia*.exe` processes left running.

---

## 10. Known Issues & Limitations

- `--verify-screenshots` in `desktop/src/main.rs:384` intentionally skips `EmbeddedServer::start` (`!is_verify_mode`) so screenshot verification remains offline/UI-focused; embedded startup/connect/streaming/shutdown is verified by `embedded_server_integration.rs`.
- Default embedded port is `8085` (and discovery `8086`) in `<data_dir>/server.toml`; if another service occupies `8085`, the user can edit `port` in `%LOCALAPPDATA%\Harmonia\DesktopServer\server.toml` or set `HARMONIA_EMBEDDED_PORT`.
- Desktop Lite and Android Lite were intentionally left empty per Part 1 scope.

---

## 11. Launch Instructions for Harmonia Desktop Server

1. Double-click `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe` (no CMD/PowerShell window or separate `harmonia.exe` needed).
2. On first launch, it initializes `%LOCALAPPDATA%\Harmonia\DesktopServer\` (`server.toml`, `data\harmonia.db`, `music\`, `cache\`, `logs\`), starts the embedded server on `127.0.0.1:8085`, and connects automatically.
3. To test with an isolated custom directory/port without affecting your main Desktop Server library:
   ```powershell
   $env:HARMONIA_DATA_DIR = "C:\Temp\HarmoniaServerTest"
   $env:HARMONIA_PREFS_PATH = "C:\Temp\HarmoniaServerTest\prefs.json"
   $env:HARMONIA_EMBEDDED_PORT = "18085"
   & "F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe"
   ```

---

## 12. Production Safety Confirmation

- `F:\Harmonia\target-staged\debug\harmonia.exe` (`E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C`) and `F:\Harmonia\server\config.toml` (`5F5B6BB5A31527546946BFD6ECECB96B4178F9BDCFC22DA25F72CD07385EC037`) match the pre-edit backup manifest 100%.
- Running production server (PID `29596`) and existing `Desktop` / `Android` / `Server` build directories were not stopped, replaced, or modified.
