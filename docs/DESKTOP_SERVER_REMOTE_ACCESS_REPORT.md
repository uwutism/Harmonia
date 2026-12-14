# Harmonia Desktop Server — Remote Android Access Report

**Date:** 2026-12-08  
**Workspace:** `F:\Harmonia`  
**Backup Directory:** `F:\Harmonia\backuped_01.12\desktop_server_remote_access_20261208_024245`  
**Desktop Server Executable:** `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe`  

---

## 1. Investigation Findings

1. **Embedded Server Bind Address & Port:**
   - `desktop/src/embedded_server.rs` (`DEFAULT_PORT = 8085`) generated `server.toml` with `host = "127.0.0.1"` and `port = 8085`.
   - `harmonia::start_embedded` (`server/src/lib.rs`) bound only a single `TcpListener` on `127.0.0.1:8085`, so no Tailscale listener existed on `100.78.60.25:8085` (and port `8083` belongs to the separate standalone server).
2. **Tailscale Network & Firewall State:**
   - Active Tailscale IPv4 on this host: `100.78.60.25` (`InterfaceAlias = "Tailscale"`, `InterfaceIndex = 7`).
   - Existing rule `Harmonia (Tailscale 8083)` allows inbound TCP on port `8083` over `InterfaceAlias = "Tailscale"` (left untouched).
   - Adding a new firewall rule for port `8085` via `New-NetFirewallRule` returned `Access is denied.` in this non-elevated session (requires administrator elevation; exact command documented in Section 5).

---

## 2. Implemented Solution (Dual-Listener Loopback + Tailscale Bind)

To preserve `http://127.0.0.1:8085` for Desktop while enabling remote Android access over Tailscale **without** binding `0.0.0.0` or exposing public network interfaces:

1. **`F:\Harmonia\server\src\netdiag.rs`:**
   - Exported `pub fn tailscale_ipv4() -> Option<String>` using `tailscale ip -4`.
2. **`F:\Harmonia\server\src\lib.rs`:**
   - Added `remote_urls: Vec<String>` to `EmbeddedServerHandle` and added `pub async fn start_embedded_with_remote(config, remote_hosts)` (preserving `start_embedded(config)`).
   - Binds the primary listener on `127.0.0.1:<port>` (`local_url()`) and binds a secondary listener on each configured non-wildcard remote IP (`<tailscale_ip>:<port>`, e.g., `100.78.60.25:8085`), serving the exact same `axum::Router` with `api::auth_check`, advertising the Tailscale URL in UDP discovery, and gracefully shutting down all listeners on exit.
   - If a remote interface is unavailable at launch, logs a warning and keeps `127.0.0.1:<port>` operational.
3. **`F:\Harmonia\desktop\src\embedded_server.rs`:**
   - Resolves `remote_hosts` from `HARMONIA_EMBEDDED_REMOTE_HOST` (or `"none"` to disable) defaulting to `harmonia::netdiag::tailscale_ipv4()`.
   - Exposes `EmbeddedServer::remote_url(&self) -> Option<&str>`.
4. **`F:\Harmonia\desktop\src\main.rs`:**
   - Keeps Desktop connected to `http://127.0.0.1:<port>` (`local_url`), while initializing `initial_pairing_url` to `srv.remote_url()` (`http://100.78.60.25:8085`) so Devices -> Start Pairing QR codes point Android to the reachable Tailscale endpoint.

---

## 3. Verification Results

Ran `cargo +stable-x86_64-pc-windows-msvc test --manifest-path F:\Harmonia\Cargo.toml --offline -p harmonia-desktop --features embedded-server --test embedded_server_integration`:
- `embedded_server_isolated_startup_api_and_range_streaming` — **ok**
- `embedded_server_port_in_use_fails_cleanly_and_releases_lock` — **ok**
- `embedded_server_duplicate_instance_guard_and_graceful_shutdown_release` — **ok**
- `embedded_server_tailscale_remote_access_pairing_and_isolation` — **ok**
  - Verified `http://127.0.0.1:<port>/api/v1/health` -> `200 OK`
  - Verified `http://100.78.60.25:<port>/api/v1/health` -> `200 OK`
  - Verified unauthenticated `GET http://100.78.60.25:<port>/api/v1/library` -> `401 Unauthorized`
  - Verified remote pairing session creation, pairing request submission over `100.78.60.25:<port>`, operator approval, library track fetch, and `206 Partial Content` HTTP Range streaming over Tailscale
  - Verified both `127.0.0.1:<port>` and `100.78.60.25:<port>` are cleanly released after `srv.shutdown(&rt)`
- **Total:** `4 passed; 0 failed` (`0.83s`).

---

## 4. Backup & SHA-256 Hashes

**Backup Directory:** `F:\Harmonia\backuped_01.12\desktop_server_remote_access_20261208_024245` (`SHA256_MISMATCH=0`)

| File | Before SHA-256 | After SHA-256 |
| :--- | :--- | :--- |
| `server\src\netdiag.rs` | `FCE34ECEDC11EE0F7CC7465232BEFA5EA5ECDC70A5F07897608F07EE2C38684E` | `B81436420370AB3FEEB14144E70C5242A506973979AD7CC2E8E23B409E161077` |
| `server\src\lib.rs` | `AEDBCEF8903C0969DEBCB366C132323CED00B324FFDCBEBCF5ABC5CBA6D784D5` | `E289041C82F1CE17BF9E38001A2E7287AA8543DAFE3192A9AEA71D58727C75A3` |
| `desktop\src\embedded_server.rs` | `0B0ABA35CC6A7F4584631B4F87B1FCD1C0D1AB913EC3F71B75F1DEEC987D0242` | `F2EFCFFB5428993D84A6682442E365775E561C5CA9D87BF5D15A0A5C0F898272` |
| `desktop\src\main.rs` | `85B2EE2DBCE5A067D4871FDC110C07C52E17D368B659686CC182E1163ABF8CF4` | `BEB6D6CF544E6CEE2025A7DC30F175A91A03190716A62283BEAE33B6C544A3DF` |
| `desktop\tests\embedded_server_integration.rs` | `D72D18501B7C75F9A58316C2B355AA8589B43D5FEF78EC1FCA203F076A2E95F2` | `8557C43910724E6290C9E8E4AB271DAE91AE3F7A29FEA2BCEB33F5B47A60C9E2` |
| `builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe` | `E0F19D5E0132E64C8A8EE23C17F5DA11900A3CE205114BB64E101A1D9ABD1937` | `3410A6F6BF9A5626012459E4A2F402623265B3F97DECDB3074CBE393B0BEF67D` (`62,874,624` bytes) |

### Production Resources Verified Untouched
- `F:\Harmonia\target-staged\debug\harmonia.exe`: `E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C`
- `F:\Harmonia\server\config.toml`: `5F5B6BB5A31527546946BFD6ECECB96B4178F9BDCFC22DA25F72CD07385EC037`
- `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Client\Desktop\harmonia-desktop.exe`: `E73CABE82C1C2D252DC0DC70271C555A7BC91E8A195780526DDD9B20AA16A8F5`

---

## 5. Required Administrator Firewall Step & Android Connection Endpoint

1. **Android Endpoint:** `http://100.78.60.25:8085` (not `8083`, which is the standalone server port).
2. **Windows Firewall (requires elevated PowerShell):** Because this session runs without Administrator privileges, creating the rule failed with `Access is denied`. Run once in an elevated PowerShell prompt to allow inbound TCP `8085` on the `Tailscale` interface only:
   ```powershell
   New-NetFirewallRule `
     -DisplayName "Harmonia Desktop Server (Tailscale 8085)" `
     -Direction Inbound `
     -Action Allow `
     -Protocol TCP `
     -LocalPort 8085 `
     -InterfaceAlias "Tailscale"
   ```
