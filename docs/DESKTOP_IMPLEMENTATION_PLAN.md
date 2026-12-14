# Harmonia Desktop вЂ” Implementation Plan (Phase 1 Audit)

Date: 2026-11-24. Audited against the live repository at `D:\harmonia`.

## Repository audit

```
D:\harmonia
в”њв”Ђв”Ђ music\            (library, not modified)
в”њв”Ђв”Ђ data\harmonia.db  (SQLite, not modified)
в”њв”Ђв”Ђ cache\            (artwork cache, staging)
в”њв”Ђв”Ђ logs\
в”њв”Ђв”Ђ docs\REMOTE_ACCESS.md
в”њв”Ђв”Ђ desktop\          (EMPTY вЂ” target of this work)
в””в”Ђв”Ђ server\           (existing Rust server, do not break)
    в”њв”Ђв”Ђ Cargo.toml    (package "harmonia", v0.1.0, edition 2021)
    в”њв”Ђв”Ђ config.toml   (host 100.78.60.25, port 8083, one static token)
    в”њв”Ђв”Ђ migrations\   (0001_init.sql, 0002_genres.sql)
    в”њв”Ђв”Ђ src\
    в”‚   в”њв”Ђв”Ђ main.rs, lib.rs, config.rs, state.rs, netdiag.rs
    в”‚   в”њв”Ђв”Ђ models\   (artist, album, track, events)
    в”‚   в”њв”Ђв”Ђ database\ (mod.rs вЂ” all queries)
    в”‚   в”њв”Ђв”Ђ metadata\ (extractor.rs вЂ” lofty)
    в”‚   в”њв”Ђв”Ђ storage\  (filesystem, scanner, watcher)
    в”‚   в”њв”Ђв”Ђ audio\    (streaming.rs вЂ” Range support)
    в”‚   в”њв”Ђв”Ђ sync\     (events.rs вЂ” broadcast hub)
    в”‚   в”њв”Ђв”Ђ api\      (mod.rs вЂ” router + auth_check middleware)
    в”‚   в””в”Ђв”Ђ uploads.rs
    в””в”Ђв”Ђ tests\integration_tests.rs (5 tests, all passing)
```

No workspace root `Cargo.toml` exists. No Android/mobile project exists. No desktop code exists.

## Existing architecture

- **Stack**: axum 0.8 (ws + multipart), tokio, sqlx 0.9 (sqlite, migrate, uuid), serde/serde_json, tracing, notify 9, lofty 0.25, uuid, sha2, chrono, tower, futures, toml.
- **Binary**: `harmonia` (bin + lib). `main.rs` loads `config.toml`, runs migrations, restores revision counter, spawns initial scan, starts filesystem watcher, binds and serves.
- **Auth**: `auth_check` middleware in `api/mod.rs`. Accepts `Authorization: Bearer <token>` or `?token=` query param. leeress `[auth] tokens` = auth disabled. `/api/v1/health` always open. **Static tokens only вЂ” no per-device credentials, no pairing.**
- **Database**: SQLite. Tables: `artists`, `albums`, `tracks`, `track_artists`, `genres`, `track_genres`, `library_revision` (id=1 singleton). IDs stored as hyphenated TEXT. Migrations are additive (`CREATE TABLE IF NOT EXISTS`).
- **Revision/sync**: `library_revision` row bumped on every mutation; `SyncHub` (tokio broadcast, capacity 64) publishes `Event { type, revision, timestamp, data }` over `/api/v1/ws`. WS handshake sends `{ "type": "hello", "revision": N }`.
- **Streaming**: `GET /api/v1/stream/{track_id}` вЂ” supports `Range: bytes=...` (single range only), returns 206 with `Content-Range`, `Accept-Ranges: bytes`, correct content types (flac/mp3/wav/aac/m4a/ogg/opus).
- **Artwork**: `GET /api/v1/artwork/{album_id}` вЂ” serves cached cover file.
- **Library endpoints**: list/get/create/update/delete for artists, albums, tracks; `/api/v1/artists/{id}/albums`, `/api/v1/albums/{id}/tracks`, `/api/v1/search?q=`, `/api/v1/library`, `/api/v1/library/revision`, `/api/v1/library/status`, `POST /api/v1/library/scan`, `POST /api/v1/upload` (multipart, field `files`, optional `artist`/`album`).
- **Scanner**: walks music dir, idempotent (skips by file_path), creates artist/album/track, links artists/genres, caches embedded artwork.
- **Watcher**: notify debounced 2s в†’ re-scan в†’ bump revision в†’ publish `library.updated`.

## Baseline

- `cargo check`: passes (13 warnings, no errors).
- `cargo test`: 5/5 integration tests pass.
- Server currently running (PID 11744, `100.78.60.25:8083`) вЂ” do not stop or restart it.

## Missing functionality (gap analysis)

1. Desktop application (entire `desktop/` tree).
2. Shared protocol crates (models, API client, pairing protocol).
3. QR pairing (backend session lifecycle + desktop UI + Android scanning).
4. Per-device credentials (currently static tokens).
5. Android client (entire mobile tree).
6. Offline downloads and local playback.
7. Desktop server lifecycle manager.
8. Device management (list/rename/revoke).

## Proposed architecture

```
D:\harmonia\
в”њв”Ђв”Ђ Cargo.toml               (NEW workspace root, members: server, shared, desktop)
в”њв”Ђв”Ђ shared\                  (NEW crate: harmonia-shared)
в”‚   в”њв”Ђв”Ђ src\lib.rs           (models, API types, pairing protocol, error types)
в”њв”Ђв”Ђ server\                  (EXISTING вЂ” extended additively)
в”‚   в””в”Ђв”Ђ src\api\pairing.rs   (NEW: pairing session lifecycle)
в”њв”Ђв”Ђ desktop\                 (NEW crate: harmonia-desktop)
в”‚   в””в”Ђв”Ђ src\...              (Slint UI + tokio backend)
в””в”Ђв”Ђ docs\
```

- **shared**: `Track`, `Album`, `Artist`, `Event`, `LibraryStatus`, pairing payload/request/response types, `ApiClient` (reqwest), error types. Used by server (for pairing types) and desktop. Android would reuse the protocol definitions via a Kotlin/Java port or uniffi later вЂ” documented as a limitation.
- **server**: additive pairing routes + `devices` table + `pairing_sessions` table (new migration `0003_pairing.sql`). Existing static tokens keep working unchanged.
- **desktop**: Slint UI + tokio backend. Backend modules: `api` (client), `audio` (playback), `server_manager`, `sync`, `storage` (local config/credentials), `pairing`.

## Dependency decisions

- Desktop UI: **Slint** (Rust-native, no web frontend). Backend: tokio + reqwest + serde.
- Audio playback: `rodio` (pure-Rust, cross-platform, supports MP3/FLAC/OGG/WAV via `symphonia`).
- QR generation: `qrcode` crate (pure Rust).
- Secure storage: `keyring` crate (Windows Credential Manager / Linux keyring).
- Local persistence: `rusqlite` or `sqlx` (reuse sqlx) for desktop settings/queue.
- WebSocket: `tokio-tungstenite`.
- Android: Kotlin + native MediaSession/foreground service; Rust shared logic via uniffi is **deferred** (documented).

## Compatibility risks

- Slint build requires network access to fetch crates; if the offline registry lacks Slint, fall back to a minimal native UI and document.
- `rodio`/`symphonia` may not be in the offline registry; fallback: playback via `cpal`/`rodio` if available, else document as limitation.
- Android client cannot be built here without the Android SDK; document build instructions, keep code compilable where possible.
- Server is running; do not restart it. All server changes must be additive and tested via `cargo test`.
- Existing static token auth must keep working; pairing must not replace it.

## Implementation phases

1. Audit + plan (this document). вњ…
2. Shared crate: models + API client + pairing protocol.
3. Desktop shell + navigation (Slint).
4. Library browsing + search.
5. Audio playback + queue.
6. Upload interface.
7. Server manager.
8. Backend pairing extension (migration + routes).
9. Desktop pairing UI + device management.
10. Android connection + QR scanning (documented, code-level).
11. Tailscale remote streaming + reconnection.
12. Android offline downloads + local playback (documented, code-level).
13. Background playback + system integration (documented).
14. Synchronization + conflict handling.
15. Testing, optimization, documentation.

## Remote access architecture

- Server stays bound to `100.78.60.25:8083` (Tailscale IP). No `0.0.0.0`, no port forwarding, no public exposure.
- Clients connect via `http://<tailscale-ip>:8083/api/v1` (REST), `ws://<tailscale-ip>:8083/api/v1/ws` (WS), `http://<tailscale-ip>:8083/api/v1/stream/<id>` (audio).
- Tailscale provides encrypted connectivity between authenticated tailnet devices. HTTP inside the tailnet is not TLS; the Tailscale tunnel provides the transport security. Do not rely on HTTP alone for public-internet exposure.
- QR pairing does not establish a VPN. The phone must already be on the same tailnet.

## QR pairing design

- Desktop creates a pairing session via `POST /api/v1/pairing/sessions` (authenticated with static token).
- Server generates `pairing_id` (UUID) + `pairing_code` (32-byte random, hex) + `expires_at` (~90s). Returns the payload.
- Desktop renders QR containing JSON: `{ version: 1, server_url, pairing_id, pairing_code, expires_at }`.
- Android scans, POSTs `/api/v1/pairing/requests` with `{ pairing_id, pairing_code, device_name, device_type }`.
- Desktop polls `/api/v1/pairing/requests/pending` (or receives WS event), shows device name, user approves via `POST /api/v1/pairing/requests/{id}/approve`.
- Server issues a per-device credential (random token, stored as SHA-256 hash in `devices` table). Android receives it once, stores in Android Keystore.
- One-time use, expiration, rate limiting, revocation via `DELETE /api/v1/devices/{id}`.
- Existing static tokens keep working unchanged.

## Offline caching design

- Android downloads tracks to app-managed storage (`filesDir/downloads/`).
- Local index in SQLite (`downloads` table: track_id, file_path, file_size, downloaded_at, server_revision, stale flag).
- Download via HTTP Range with resume; temp file + rename on completion; verify size.
- Playback source resolver: local file if valid, else remote stream.
- Stale detection: compare server revision/track updated_at on reconnect; preserve downloads even if track removed from server (mark stale, let user decide).

## Known limitations

- Android client cannot be built/tested here (no Android SDK). Code will be written and documented; build instructions provided.
- Slint/rodio availability depends on the offline registry; will verify and fall back if needed.
- Gapless playback not claimed.
- No transcoding; direct streaming only.

## Phase 1 implementation status (2026-11-25)

**Pairing Security v2 (2026-11-25):**
- Migration 0004_pairing_security_v2.sql: additive columns (public_key, encrypted_payload, payload_nonce, payload_salt, ephemeral_public_key, delivery_expires_at, delivered_at); invalidates any row with plaintext_token IS NOT NULL (sets plaintext_token=NULL, status='expired'). Affected devices must re-pair.
- Server crypto module (server/src/crypto.rs): X25519 ephemeral key agreement, HKDF-SHA256 key derivation, XChaCha20-Poly1305 AEAD, canonical AAD byte format. 6 unit tests pass.
- Server pairing API rewritten (server/src/api/pairing.rs): request requires public_key (hex 32-byte X25519); approval generates token, encrypts for Android, stores only ciphertext (plaintext_token=NULL), returns {device_id, status} only; status poll atomically transitions approved->delivered and returns the encrypted payload exactly once (expired deliveries not handed out).
- Shared crate (shared/src/pairing.rs): PAIRING_VERSION=2, public_key field, token-free PairingApproval, Encrypted enum. shared/src/client.rs: pairing_status().
- Desktop QR payload: version 2 (no token, no private key). UI unchanged.
- Tests: 6 crypto unit + 11 integration (lifecycle, reject/approve-after-reject, one-time+concurrent delivery, no-plaintext-token-in-DB, expired delivery, static Bearer regression) all pass. Workspace compiles.
- Known limitation: Android client not implemented (no SDK). Protocol documented in docs/PAIRING_SECURITY_V2_DESIGN.md.
- Known limitation: Desktop app compiled but not run (no display).


**Done:**
- Workspace root D:\harmonia\Cargo.toml (server, shared, desktop).
- shared crate: models, async ApiClient (reqwest), pairing protocol types, SharedError.
- Server pairing extension: migration 0003_pairing.sql (devices, pairing_sessions, pairing_requests), src/api/pairing.rs (session create/get, request submit/status, pending list, approve/reject, device list/rename/revoke, device-token validation), routes wired in api/mod.rs, device-token auth in middleware. Existing static-token auth unchanged; 7/7 tests pass (5 existing + 2 new pairing lifecycle tests).
- Desktop crate D:\harmonia\desktop: Slint UI (connect, search, play/stop, pairing, device list), tokio backend, weak-handle callbacks, real audio playback via rodio (downloads track to temp file then plays), QR rendering via qrcode (SVG -> slint::Image), keyring-backed token storage.

**Known limitations:**
- Desktop compiles but has not been run (no display/server test here).
- Audio playback downloads the full track to a temp file before playing (no true streaming yet).
- ~~pairing_requests.plaintext_token~~ **FIXED (v2)**: pairing now uses encrypted one-time delivery. Server never stores or exposes plaintext tokens. See docs/PAIRING_SECURITY_V2_DESIGN.md and docs/PAIRING_SECURITY_V2_REPORT.md.
- No device-management UI actions (rename/revoke) - list only.
- No WebSocket sync wiring - REST polling only.
- No server manager (start/stop/restart).
- No Android client - no Android SDK here.
- No offline playback/download cache.
- No track selection UI - search sets first result as current track.


