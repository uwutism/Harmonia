# Remote access to Harmonia via Tailscale

Access the server from other devices over your tailnet. The server is **not** exposed to the
public internet: traffic only reaches it from devices on the same Tailscale network, and
(optional, recommended) every request must carry an API token.

## Current state (as of this writing)

- Configured host is `127.0.0.1` → local-only. Remote access is **not active yet**.
- The running binary does **not** include the new startup diagnostics or token auth;
  a restart is required to activate them (see step 5).
- Tailscale is installed on the server but the daemon is not connected yet
  (state `NoState`). Connect it first (step 1).
- No Windows Firewall changes were applied. Current state: all three profiles enabled,
  default-deny inbound, and no existing rule touches port 8083. The proposed rule is
  documented below (step 6) but was not executed.

## Step 1 — Connect Tailscale

On the server (this machine):

1. Start the Tailscale app (system tray) and sign in with your account.
2. Verify it is connected:

   ```powershell
   tailscale status
   tailscale ip -4
   ```

   The second command prints your Tailscale IPv4 address (`100.x.y.z`). **Do not assume a
   fixed address** — it is assigned per tailnet; re-check after reconnects.

On each client device (desktop, phone, tablet):

1. Install the Tailscale app and sign in with the same tailnet.
2. Verify you can see the server node in the device list.

## Step 2 — Generate API tokens

Edit `D:\harmonia\server\config.toml`:

```toml
[auth]
tokens = [
    "replace-with-long-random-string-for-device-1",
    "replace-with-long-random-string-for-device-2",
    # ...one entry per device you plan to use
]
```

- Empty `tokens = []` means **auth is disabled** — only safe while `host = "127.0.0.1"`.
- A token is any long random string (32+ chars). Generate them per device so you can
  revoke one device by removing/rotating its token.
- Example generator (PowerShell):

  ```powershell
  -join (1..32 | ForEach-Object { (48..57 + 97..122 | Get-Random) -join [char]0 })
  ```

## Step 3 — Choose the bind address

In `config.toml` under `[server]`:

| `host` | Effect |
|---|---|
| `"127.0.0.1"` (current default) | This machine only. Remote access off. |
| `"0.0.0.0"` | Every IPv4 interface — LAN **and** Tailscale. Safe only with the firewall rule from step 6 (or tokens alone, which still do not stop the local LAN from reaching it). |
| `"100.x.y.z"` | One explicit interface IP, e.g. this machine's Tailscale address from `tailscale ip -4`. No firewall rule needed for the Tailscale side. |

Port stays `8083`. Nothing else in `config.toml` changes for remote access.

## Step 4 — Access from a client

With the server connected and `host` set as above, let `<ip>` be the server's Tailscale
address (`tailscale ip -4`).

- REST base: `http://<ip>:8083/api/v1`
- WebSocket: `ws://<ip>:8083/api/v1/ws?token=<token>`
- Audio stream (supports `Range`): `http://<ip>:8083/api/v1/stream/<track-uuid>?token=<token>`
- Artwork: `http://<ip>:8083/api/v1/artwork/<id>?token=<token>`

Token formats — either works:

```
Authorization: Bearer <token>
?token=<token>
```

`/api/v1/health` is always open (useful for connectivity checks).

### Examples

```powershell
# health (no token needed)
curl.exe http://<ip>:8083/api/v1/health

# list tracks
curl.exe -H "Authorization: Bearer <token>" http://<ip>:8083/api/v1/tracks

# search
curl.exe -H "Authorization: Bearer <token>" "http://<ip>:8083/api/v1/search?q=artist"

# first 100 bytes of a track (Range request)
curl.exe -H "Authorization: Bearer <token>" -H "Range: bytes=0-99" `
    http://<ip>:8083/api/v1/stream/<track-uuid> -o part.bin

# upload a file (multipart, field name: files)
curl.exe -H "Authorization: Bearer <token>" `
    -F "files=@C:\path\to\song.wav" http://<ip>:8083/api/v1/upload
```

Native WebSocket clients that cannot set headers should use `ws://<ip>:8083/api/v1/ws?token=<token>`.

## Step 5 — Restart the server (required)

The new binary (startup diagnostics + token auth) is not yet running. Stop the current
`harmonia` process, then from `D:\harmonia\server`:

```powershell
cargo run
```

On startup the server logs:

- your LAN IPv4 addresses,
- the Tailscale IP from `tailscale ip -4` (best effort — the CLI may not be on PATH in
  every environment; the log says when it is unavailable),
- the Tailscale daemon state from `tailscale status --json`,
- a warning if `host = "0.0.0.0"`,
- a warning if the bind is non-local but no tokens are configured.

## Step 6 — Windows Firewall (proposed rule — not applied)

If you bind to `0.0.0.0`, add an inbound allow rule limited to the Tailscale interface so
local-LAN devices cannot reach port 8083. The server's Tailscale adapter is named
**`Tailscale`** (verified 2026-11-24). Run this manually as an administrator:

```powershell
New-NetFirewallRule -DisplayName "Harmonia (Tailscale 8083)" `
  -Description "Harmonia music server - Tailscale peers only" `
  -Direction Inbound -Action Allow -Protocol TCP -LocalPort 8083 `
  -InterfaceAlias "Tailscale"
```

Verify:

```powershell
Get-NetFirewallRule -DisplayName "Harmonia (Tailscale 8083)" | Get-NetFirewallPortFilter
```

If you bind to the explicit Tailscale IP instead, this rule is not needed for Tailscale
traffic (the address lives only on that interface); keep it anyway if you prefer a single
layered control.

## Multi-device test plan (4 clients)

Run once the server is restarted and Tailscale is connected:

1. **Client A (this machine, local):** `http://127.0.0.1:8083` — health, list, search, upload, WS.
2. **Client B (second device, Tailscale):** full REST + one Range stream + WS subscribe; confirm `library_revision` events appear after an upload from A.
3. **Client C (third device, Tailscale):** read-only REST + stream a track to completion; confirm bytes received match `Content-Length`.
4. **Client D (fourth device, Tailscale, or a phone app):** WS subscribe + one stream; confirm auth rejection with a wrong/missing token (`401`).

Pass bar: every REST call returns expected data, streams honor `Range`, WS delivers
`hello` + at least one `*.created`/`revision` event, and an invalid token gets `401`.
Per-file upload size limit under real load and multi-file atomicity are **not** part of
this plan and remain untested.

## Security notes / limitations

- No CORS is configured: browser-based third-party pages cannot read responses
  cross-origin. This is the safe default; do not add CORS without review.
- Tokens are a simple shared-secret list: they protect against casual access, not a
  determined attacker. They are sent in query strings for WS/audio, so they appear in
  URLs/logs — treat each device's token as its own credential.
- Uploads are confined to the configured `music_dir` (path traversal protection kept).
  Absolute filesystem paths are not returned in API errors.
- `0.0.0.0` without the firewall rule exposes port 8083 to everything on the local
  network. The startup diagnostics warn about this combination.
- ZIP upload is not supported (the `zip` crate is unavailable in the offline registry).
  Upload size limit is 500 MB per request (`DefaultBodyLimit::max(500 * 1024 * 1024)`).

## Troubleshooting

| Symptom | Check |
|---|---|
| `tailscale ip -4` fails / daemon `NoState` | Tailscale not connected on the server. Start it and sign in; wait for `tailscale status` to show a stable state. |
| Client gets connection refused | Client and server on different tailnets, or `host` still `127.0.0.1`, or you bound to an IP that is not the server's current Tailscale IP. |
| `401` with a valid token | Server was not restarted after adding tokens, or the token string differs (trailing whitespace). `/api/v1/health` still works — that is expected. |
| LAN machine can reach 8083 unexpectedly | You bound `0.0.0.0` without the firewall rule from step 6. |
| Stream cuts off mid-file | Retry; Range requests are supported and clients should resume from the received byte count. |
