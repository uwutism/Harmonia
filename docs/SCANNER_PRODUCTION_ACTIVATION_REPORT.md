# Harmonia — Scanner Production Activation Report

**Date:** 2026-11-27  
**Project Root:** `D:\harmonia`  
**Server Working Directory:** `D:\harmonia\server`  
**Status:** **`PASS` (New Recursive HDD-Optimized Scanner Active in Production)**

---

## 1. Executable Build & Artifact Verification

- **Deployment Artifact:** `D:\harmonia\target\debug\harmonia.exe`
- **Build Command:** `cargo build -p harmonia --bin harmonia --offline --locked`
- **Build Output:** Compiled cleanly (`Finished dev profile [unoptimized + debuginfo] target(s) in 35.93s`) with zero dependency downloads and no changes to `Cargo.lock`, Tailscale, firewall rules, `[auth]` tokens, or `[server]` network bindings.
- **Artifact Details:**
  - Prior binary observed on disk earlier (`2026-11-27 01:40:20`): `201,229,563` bytes (`PID 20804` stopped prior to catalog reset; previous temporary process ended cleanly prior to activation).
  - Newly built active binary (`2026-11-27 05:54:17`): **`186,164,467` bytes**
  - SHA-256: `1F910FF6F87AFCB44F87069CDEADE8D90186DF7C886EB1D93D67993CFC6212A9`

---

## 2. Formatting, Compilation & Test Verification

All checks ran strictly offline against the locked dependency graph after final edits:

| Command / Suite | Result | Details |
|---|---|---|
| `cargo fmt --all -- --check` | **`PASS`** | Zero formatting differences across workspace |
| `cargo check -p harmonia --bin harmonia --offline --locked` | **`PASS`** | Zero compilation errors |
| `cargo test -p harmonia --offline --locked` (`src\lib.rs`) | **`7 passed; 0 failed`** | Crypto, token hashing, pairing payload deserialization |
| `cargo test -p harmonia --offline --locked` (`src\main.rs`) | **`7 passed; 0 failed`** | Core binary unit tests |
| `cargo test -p harmonia --offline --locked` (`integration_tests.rs`) | **`27 passed; 0 failed`** | Auth, pairing v2/v3, streaming, CRUD, normalization, VBR duration healing, debounce |
| `cargo test -p harmonia --offline --locked` (`recursive_import_tests.rs`) | **`9 passed; 0 failed`** | Unicode NFC/NFD, filename/folder hierarchy fallback, multi-disc grouping, symlink/internal-dir exclusion, artwork skip/Xing probe, burst coalescing, live `watcher::start` auto-retry on incomplete copy completion, 250-track non-blocking streaming/REST + single WebSocket sync check |
| `cargo test -p harmonia --test scanner_benchmark --offline --locked -- --ignored --nocapture` | **`1 passed; 0 failed`** | Isolated `300`-track (`102.035 MiB`) HDD benchmark on `D:\` (`_bench_tmp`, removed after run) |

---

## 3. Database Migration & Integrity Verification (`D:\harmonia\data\harmonia.db`)

Verified via [server/config.toml](file:///d:/harmonia/server/config.toml) (`database.path = "D:/harmonia/data/harmonia.db"`, `music_dir = "D:/harmonia/music"`):

- **Applied Migrations (`_sqlx_migrations`):** `1` through `7` all `success = 1`, including [0007_scanner_perf_and_indexes.sql](file:///d:/harmonia/server/migrations/0007_scanner_perf_and_indexes.sql) (`idx_tracks_file_path` on `tracks(file_path)` and `tracks.file_mtime INTEGER NOT NULL DEFAULT 0`).
- **SQLite Journal Mode:** `wal` (`synchronous = NORMAL`, `busy_timeout = 10s`, `foreign_keys = ON`).
- **SQLite Integrity:** `PRAGMA integrity_check` = **`ok`**; `PRAGMA foreign_key_check` = **`[]`** (`0` violations).
- **Table Counts (Post-Activation):**
  - Catalog tables: `tracks = 0`, `albums = 0`, `artists = 0`, `genres = 0`, `track_artists = 0`, `track_genres = 0` (`library_revision = 55`).
  - Preserved non-catalog tables: `devices = 4`, `pairing_sessions = 57`, `pairing_requests = 7`, `server_metadata = 1` (`server_id = 9ca58214-fe67-4323-9dd4-0a2e659e10bd`), `_sqlx_migrations = 7`.

---

## 4. Production Server Runtime, Health, REST & WebSocket Verification

Started `"D:\harmonia\target\debug\harmonia.exe"` from `D:\harmonia\server` via `Win32_Process.Create` (`ReturnValue = 0`):

- **Active Process:** `harmonia.exe` (`PID 20484`, started `2026-11-27 05:54:33`).
- **Network Binding:** Listening on `100.78.60.25:8083` (`Listen` and `Established` sockets verified for `PID 20484`).
- **Endpoint Checks:**
  - `GET /api/v1/health` -> `200 OK` (`{"status":"ok","version":"0.1.0","pairing_v3":true,"server_id":"9ca58214-fe67-4323-9dd4-0a2e659e10bd","server_name":"Harmonia (UWUPC)"}`)
  - Auth enforcement (`GET /api/v1/tracks` and `GET /api/v1/ws` without Bearer token) -> **`401 Unauthorized`**
  - Authenticated `GET /api/v1/ws` -> **`HTTP/1.1 101 Switching Protocols`**, received initial `hello` text frame (`{"type":"hello","revision":55,"server_id":"9ca58214-fe67-4323-9dd4-0a2e659e10bd"}`)
  - Authenticated `GET /api/v1/library` -> `200 OK` (`revision = 55`, `counts: { tracks: 0, albums: 0, artists: 0 }`, `last_scan = 2026-11-26T22:54:33.422183100+00:00`)
  - Authenticated `GET /api/v1/library/revision` -> `200 OK` (`revision = 55`)
  - Authenticated `GET /api/v1/library/status` -> `200 OK` (`revision = 55`)
  - Authenticated `GET /api/v1/artists`, `/api/v1/albums`, `/api/v1/tracks` -> `200 OK` (`0` items each)
  - Authenticated `GET /api/v1/devices` -> `200 OK` (`4` preserved devices)
  - Authenticated `GET /api/v1/pairing/requests/pending` -> `200 OK` (`0` pending requests)

---

## 5. Isolated HDD Performance Measurements (`D:\` SATA HDD `TOSHIBA HDWD110`)

Measured against an isolated temporary `300`-track (`102.035 MiB`, `10` artists, `30` albums, `2–6` nested folder levels) fixture on `D:\` (never touching `D:\harmonia\music`):

| Metric | Measured Result |
|---|---:|
| Directory enumeration (`micro_enum_ms`) | `10.091 ms` |
| Stat metadata pass (`micro_stat_ms`) | `3.858 ms` |
| Metadata extraction pass (`micro_tag_extract_ms`) | `96.269 ms` |
| Cold import duration (`concurrency = 3`, `batch_size = 100`) | **`216.545 ms`** (`1,385.391 files/sec`) |
| Cold scan SQLite ops / transactions | `19` queries / `3` transactions |
| Warm unchanged rescan duration | **`11.537 ms`** (`26,003.519 files/sec`, `300` skipped, `1` query, `0` txs) |
| Peak working set RAM | `24.383 MB` |
| Concurrent API errors during cold scan | **`0 / 9` (`0.0%`)** |
| Concurrent API `P50` / `P95` / `Max` latency during scan | `0.487 ms` / `13.997 ms` / `13.997 ms` |
| HDD concurrency sweep (`1 / 2 / 3 / 4 / 8`) | `271.514 ms` / `236.606 ms` / `85.214 ms` (`3,520.5 files/s`) / `77.861 ms` / `74.433 ms` |

*(Baseline comparison prior to optimization on the identical 300-track HDD fixture recorded `157,919.178 ms` cold scan, `1.900 files/sec`, `13 / 36` HTTP `500 database is locked` errors, `3,516.253 ms` `P50` / `14,405.639 ms` `Max` API latency, and `31.012 MB` peak RAM.)*

---

## 6. Production Music Directory & Safety Confirmations

- **Production directory `D:\harmonia\music`:** Confirmed empty (`0` files/entries, untouched).
- **No manual or automatic production import initiated:** `POST /api/v1/library/scan` was never invoked; startup background check completed cleanly against the empty directory (`tracks = 0`, `revision = 55`).
- **Known Limitations:**
  - Headerless VBR MP3s (without `Xing`/`Info`/`VBRI` frames) still perform bounded 64 KB sequential MPEG frame streaming for duration accuracy, which trades slightly more I/O than Xing-tagged MP3s.
  - Watcher retry loops give up on persistently empty (`0`-byte) or write-locked files after `20` consecutive stagnant retry cycles (`watcher_retry_delay_ms = 3000`, resetting whenever file size advances).
  - Production `D:\harmonia\music` remains empty until you copy music and/or initiate the initial import.
