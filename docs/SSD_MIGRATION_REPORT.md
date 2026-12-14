# Harmonia — Production SSD Migration Report (`D:\harmonia` → `F:\Harmonia`)

**Date:** 2026-11-27  
**Status:** **`COMPLETE` (Cutover Active & Verified on `F:\Harmonia`)**  
**Rollback Installation:** `D:\harmonia` (preserved intact, stopped cleanly)

---

## 1. Pre-Migration vs Post-Migration Paths & Processes

| Component | Pre-Migration (`D:`) | Post-Migration (`F:` Production) | Notes |
|---|---|---|---|
| **Project Root** | [`D:\harmonia`](file:///d:/harmonia) | [`F:\Harmonia`](file:///f:/Harmonia) | Copied cleanly (`380` files, `1.6002 GB` excl. `music/`, `data/`, `target/`) |
| **Server Executable** | `D:\harmonia\target\debug\harmonia.exe` (was `PID 20484`, stopped cleanly) | [`F:\Harmonia\target\debug\harmonia.exe`](file:///f:/Harmonia/target/debug/harmonia.exe) (**`PID 28644`**, running via `WmiPrvSE` `ParentPID 6724`) | Built natively offline (`--locked`) on `F:\Harmonia` |
| **Desktop Executable** | `D:\harmonia\target\debug\harmonia-desktop.exe` (was `PID 8540`, stopped cleanly) | [`F:\Harmonia\target\debug\harmonia-desktop.exe`](file:///f:/Harmonia/target/debug/harmonia-desktop.exe) (**`PID 33420`**, `Responding=True`) | Built natively offline (`--locked`) on `F:\Harmonia` |
| **Server Working Dir** | `D:\harmonia\server` | [`F:\Harmonia\server`](file:///f:/Harmonia/server) | Verified relative `config.toml` resolution |
| **Server Config** | [`D:\harmonia\server\config.toml`](file:///d:/harmonia/server/config.toml) | [`F:\Harmonia\server\config.toml`](file:///f:/Harmonia/server/config.toml) | Tailscale `100.78.60.25:8083`, auth token, `[sync]` preserved verbatim |
| **Production DB** | [`D:\harmonia\data\harmonia.db`](file:///d:/harmonia/data/harmonia.db) | [`F:\Harmonia\data\harmonia.db`](file:///f:/Harmonia/data/harmonia.db) | Migrated via SQLite Backup API; paths normalized inside `F:` copy only |
| **Cache Directory** | [`D:\harmonia\cache`](file:///d:/harmonia/cache) | [`F:\Harmonia\cache`](file:///f:/Harmonia/cache) | `40` files (`5,566,050` B); artwork served directly from `F:` |
| **Logs Directory** | [`D:\harmonia\logs`](file:///d:/harmonia/logs) | [`F:\Harmonia\logs`](file:///f:/Harmonia/logs) | `2` files (`1,220` B) |
| **Music Library** | [`D:\harmonia\music`](file:///d:/harmonia/music) | [`F:\Harmonia\music`](file:///f:/Harmonia/music) (**Junction** → `D:\harmonia\music`) | `515` files (`12,647,613,274` B / `11.7790 GB`), physically stays on HDD |

---

## 2. Copied, Excluded, and Measured Sizes

### Transfer (`robocopy D:\harmonia F:\Harmonia /E /COPY:DAT /DCOPY:DAT /XJ`)
- **Copied directories/files:** `380` files (`1,718,166,692` B / `1.6002 GB`), exact `0` failures (`ROBOCOPY_EXIT=1`), matching source file counts and bytes 1:1 — including Rust sources (`server/`, `shared/`, `desktop/`, `android/`), manifests & lockfiles (`Cargo.toml`, `Cargo.lock`, `android/Cargo.lock`), SQL migrations (`server/migrations/0001..0007`), cache (`cache/`), JNI libraries (`android/app/src/main/jniLibs/`), docs, scripts, tests, backups, `.agents/`.
- **Excluded during copy:** `music\` (junction created separately), `data\` (migrated safely via SQLite Backup API after stopping live writers), `target\`, `server\target\`, `android\target\`, `android\app\build\`, `android\.gradle\`, `android\.kotlin\`, `_bench_tmp`.

### Final Disk Footprint Comparison (Post-Build & Post-Cutover)

| Root | Source + Assets Excl. `target/` & `music/` | Newly Built `target/` | Total Excl. `music/` | `music/` (HDD Collection) | Drive Free Space (`Get-PSDrive`) |
|---|---:|---:|---:|---:|---|
| [`D:\harmonia`](file:///d:/harmonia) (rollback, preserved) | `1.6008 GB` (`1,718,789,340` B) | `6.0050 GB` (`6,447,825,313` B) | **`7.6058 GB`** (`8,166,614,653` B) | `11.7790 GB` (`515` files, `12,647,613,274` B) | `D:` **`558.67 GB` free** (`255.65 GB` used) |
| [`F:\Harmonia`](file:///f:/Harmonia) (active SSD) | `1.6008 GB` (`1,718,800,060` B) | `9.0986 GB` (`9,769,549,547` B) | **`10.6994 GB`** (`11,488,349,607` B) | Windows Junction → `D:\harmonia\music` | `F:` **`157.88 GB` free** (`79.82 GB` used) |

---

## 3. Database Migration & Integrity Verification

1. **Graceful Shutdown & Zero-Writer Verification:**
   - Stopped `harmonia-desktop.exe` (`PID 8540`) and `harmonia.exe` (`PID 20484`), confirming `0` active `harmonia*` processes before reading/migrating `D:\harmonia\data\harmonia.db` (`585,728` B; `-wal`: `4,152` B; `-shm`: `32,768` B).
2. **Consistent SQLite Migration (`Backup API`):**
   - Copied `D:\harmonia\data\harmonia.db` via SQLite's online Backup API (`src_conn.backup(dst_conn)`) from read-only source URI into [`F:\Harmonia\data\harmonia.db`](file:///f:/Harmonia/data/harmonia.db), followed by `PRAGMA wal_checkpoint(TRUNCATE)`.
3. **Stored Path Normalization on `F:\Harmonia\data\harmonia.db` Only:**
   - Pre-migration audit showed `420 / 420` rows in `tracks.file_path` stored absolute `D:/harmonia/music/...` paths and `40 / 40` non-null rows in `albums.cover_path` stored absolute `D:/harmonia/cache\artwork\...` paths (read verbatim by `scanner.rs::load_existing_tracks_summary` and `api/mod.rs::{stream_track, artwork}`).
   - Inside **`F:\Harmonia\data\harmonia.db` only**, updated `tracks.file_path` prefix `'D:/harmonia/music/'` → `'F:/Harmonia/music/'` (`420` rows) and `albums.cover_path` prefix `'D:/harmonia/cache'` → `'F:/Harmonia/cache'` (`40` rows) so `F:\Harmonia\server` neither silently falls back to `D:\harmonia\cache` nor duplicates all `420` tracks on startup background scan.
4. **Integrity & Parity Results (Pre-Start & Post-Cutover):**
   - `F:\Harmonia\data\harmonia.db`: `PRAGMA integrity_check = ok`, `PRAGMA foreign_key_check = []`, `tracks = 420` (`420` starting with `F:/Harmonia/music/`, `0` containing `D:`), `albums = 40`, `artists = 3`, `genres = 11`, `track_artists = 420`, `track_genres = 420`, `devices = 4` (`OnePlus 13`, `nothing phone 3a` active; `2` historical `Harmonia Android` revoked), `pairing_sessions = 57`, `pairing_requests = 7`, `library_revision = 76`, `server_metadata = [('server_id', '9ca58214-fe67-4323-9dd4-0a2e659e10bd')]`, `_sqlx_migrations = 7`.
   - `D:\harmonia\data\harmonia.db` rollback copy: verified intact (`integrity_check = ok`, `revision = 76`, all `420` original `D:/harmonia/music/...` track paths preserved untouched since `2026-11-27 06:54:35`).

---

## 4. Music Junction Verification

- Created via `mklink /J "F:\Harmonia\music" "D:\harmonia\music"` on empty target path.
- `fsutil reparsepoint query "F:\Harmonia\music"`: Reparse Tag `0xa0000003` (`Mount Point`), Substitute Name `\??\D:\harmonia\music`, Print Name `D:\harmonia\music`.
- Python verification: `os.path.isjunction(r"F:\Harmonia\music") == True`, `os.path.realpath == "D:\harmonia\music"`.
- Recursive walk through `F:\Harmonia\music`: **`515` files**, **`12,647,613,274` bytes (`11.7790 GB`)** — exact 1:1 match with `D:\harmonia\music`, zero copied or moved audio files, and `missing_tracks = 0` / `missing_covers = 0` across all `420` DB track paths and `40` album covers.

---

## 5. Configuration Changes (`F:\Harmonia\server\config.toml`)

Updated only filesystem paths in [`F:\Harmonia\server\config.toml`](file:///f:/Harmonia/server/config.toml):
- `paths.music_dir`: `"D:/harmonia/music"` → `"F:/Harmonia/music"`
- `paths.data_dir`: `"D:/harmonia/data"` → `"F:/Harmonia/data"`
- `paths.cache_dir`: `"D:/harmonia/cache"` → `"F:/Harmonia/cache"`
- `paths.logs_dir`: `"D:/harmonia/logs"` → `"F:/Harmonia/logs"`
- `database.path`: `"D:/harmonia/data/harmonia.db"` → `"F:/Harmonia/data/harmonia.db"`

Preserved verbatim: `server.host = "100.78.60.25"`, `server.port = 8083`, `[auth].tokens` (redacted), `[sync].revision_table = "library_revision"`. `D:\harmonia\server\config.toml` remains completely untouched.

---

## 6. Offline Builds & Tests on `F:\Harmonia`

All commands ran natively from `F:\Harmonia` using offline cached crates (`--offline --locked`, no SDK/dependency installs or downloads), generating a fresh [`F:\Harmonia\target`](file:///f:/Harmonia/target) directory on the SSD:

| Command | Result | Exit Code | Details |
|---|---|---:|---|
| `cargo fmt --all -- --check` | **PASS** | `0` | Clean |
| `cargo check --workspace --offline --locked` | **PASS** | `0` | `2m 04s` |
| `cargo test -p harmonia --lib --tests --offline --locked` | **PASS** | `0` | `1m 03s` compile; `50` passed, `0` failed (`lib`: 7, `bin`: 7, `integration_tests`: 27, `recursive_import_tests`: 9; `scanner_benchmark`: `1 ignored` benchmark) |
| `cargo build -p harmonia --bin harmonia --offline --locked` | **PASS** | `0` | `47.70s` → [`F:\Harmonia\target\debug\harmonia.exe`](file:///f:/Harmonia/target/debug/harmonia.exe) (`186,164,467` B) |
| `cargo build -p harmonia-desktop --bin harmonia-desktop --offline --locked` | **PASS** | `0` | `2m 45s` → [`F:\Harmonia\target\debug\harmonia-desktop.exe`](file:///f:/Harmonia/target/debug/harmonia-desktop.exe) (`619,552,208` B) |
| `cargo check --manifest-path F:\Harmonia\android\Cargo.toml --all-targets --offline --locked --target-dir %TEMP%\harmonia_f_android_verify` | **PASS** | `0` | `1m 52s`; temp cleaned afterward |
| `cargo test --manifest-path F:\Harmonia\android\Cargo.toml --offline --locked --target-dir %TEMP%\harmonia_f_android_verify` | **PASS** | `0` | `2m 55s` compile; `22` passed, `0` failed (`lib`: 8, `android_preview`: 0, `android_core_tests`: 14, `doc-tests`: 0); temp cleaned afterward |

---

## 7. Production Verification (Post-Cutover Live Checks)

1. **Process & Data Handle Check:**
   - Exactly one server running: `PID 28644` (`F:\Harmonia\target\debug\harmonia.exe`, CWD `F:\Harmonia\server`, `100.78.60.25:8083` `Listen`), actively locking `F:\Harmonia\data\harmonia.db-shm` (`11/27/2026 07:24:45`), while `D:\harmonia\data\harmonia.db*` timestamps remain frozen from pre-migration.
   - Startup scan confirmed non-destructive: `last_scan` updated to `2026-11-27T00:24:45.217877700+00:00`, while `revision` remained **`76`** (`tracks=420, albums=40, artists=3`, `last_update` unchanged at `2026-11-26T23:27:06.348537200+00:00`).
2. **HTTP & WebSocket Endpoint Verification (`http://100.78.60.25:8083`):**
   - `GET /api/v1/health` → **HTTP `200`** (`{"pairing_v3":true,"server_id":"9ca58214-fe67-4323-9dd4-0a2e659e10bd","server_name":"Harmonia (UWUPC)","status":"ok","version":"0.1.0"}`).
   - Unauthenticated rejection: `GET /api/v1/library`, `/artists`, `/albums`, `/tracks`, `/devices`, `/pairing/requests/pending`, `/ws` → **all HTTP `401`**.
   - Authenticated reads (in-memory token from `F:\Harmonia\server\config.toml`, never logged):
     - `GET /api/v1/library` → HTTP `200` (`tracks: 420, albums: 40, artists: 3, revision: 76`)
     - `GET /api/v1/library/status` → HTTP `200` (`revision: 76`)
     - `GET /api/v1/artists` → HTTP `200` (`3` artists: `Ado`, `MD.45`, `Megadeth`)
     - `GET /api/v1/albums` → HTTP `200` (`40` albums)
     - `GET /api/v1/tracks` → HTTP `200` (`420` tracks)
     - `GET /api/v1/search?q=megadeth` → HTTP `200` (`337` matches)
     - `GET /api/v1/artwork/ec5b8328-c405-4145-9092-9d820f052fd0` → HTTP `200` (`338,755` B, byte-identical to `F:\Harmonia\cache\artwork\ec5b8328-c405-4145-9092-9d820f052fd0.jpg`)
     - `GET /api/v1/stream/efaaeeec-add9-45e7-9a75-f023d06bf1b6` (`Range: bytes=0-1023`) → HTTP `206` (`1,024` B, byte-identical to file accessed via `F:\Harmonia\music` junction)
     - `GET /api/v1/devices` → HTTP `200` (`4` records; active: `OnePlus 13`, `nothing phone 3a`)
     - `GET /api/v1/pairing/requests/pending` → HTTP `200` (`[]`), `GET /api/v1/pairing/sessions/8c3d52c6-4999-467d-b678-85206991c4f2` → HTTP `200`
     - `ws://100.78.60.25:8083/api/v1/ws` → **`HTTP/1.1 101 Switching Protocols`**
3. **Desktop & Tailscale Phone Connectivity:**
   - **Desktop (`PID 33420`):** Live `harmonia-desktop.exe` (`F:\Harmonia\target\debug\harmonia-desktop.exe`, `Responding=True`) holds `3` active `Established` TCP connections to `100.78.60.25:8083` (`Get-NetTCPConnection` local ports `50842`, `50844`, `50846`), matching `C:\Users\alex-\AppData\Roaming\Harmonia\preferences.json` (`server_url = "http://100.78.60.25:8083"`, `server_id = "9ca58214-fe67-4323-9dd4-0a2e659e10bd"`).
   - **Tailscale & Phone Reachability:** `tailscale ping -c 1` succeeded from `100.78.60.25` to both paired Android devices (`oneplus-13` `100.117.208.112` in `338ms`, `nothing-phone-3a` `100.112.97.105` in `606ms`), server is bound on `100.78.60.25:8083`, inbound port `8083` firewall rule `"Harmonia (Tailscale 8083)"` (`Program=Any, Action=Allow`) is enabled, and both paired device tokens/credentials remain intact in `F:\Harmonia\data\harmonia.db`.

---

## 8. Remaining References to `D:\harmonia` & Limitations

1. **Intentional Music Junction:** [`F:\Harmonia\music`](file:///f:/Harmonia/music) points to `D:\harmonia\music` as designed.
2. **Ignored Benchmark Test:** [`F:\Harmonia\server\tests\scanner_benchmark.rs`](file:///f:/Harmonia/server/tests/scanner_benchmark.rs#L504) (`benchmark_hdd_scanner_profile`, marked `#[ignore]`) hardcodes `D:\harmonia\_bench_tmp` for HDD benchmarking; left unchanged to preserve source parity.
3. **Firewall Rules (`Preserve existing firewall rules`):** Port-based rule `"Harmonia (Tailscale 8083)"` (`Program=Any, Port=8083`) permits the new server seamlessly. Two legacy application-specific firewall rules named `"harmonia"` still reference `D:\harmonia\target\debug\harmonia.exe` and were intentionally left untouched.
4. **Documentation / Rules Files:** Historical reports under `F:\Harmonia\docs\` / `desktop/docs/` and `.agents/` skill/rule markdown files mention `D:\harmonia` historically without runtime impact.
5. **Startup `netdiag` Warning Observation & Phone UI Scope:** In [`server/src/netdiag.rs`](file:///f:/Harmonia/server/src/netdiag.rs#L116), `tailscale status --json` checks `BackendState == "OnLine"` while Tailscale Windows returns `"Running"`, emitting a harmless `tunnel not connected` log warning at startup even though Tailscale peer pings succeed (`oneplus-13`, `nothing-phone-3a`). Direct interactive playback inside an Android phone app was not executed (`adb devices` returned no tethered device); phone reachability over Tailscale, listener binding, firewall rule, and preserved device tokens were verified from the host side.
6. **Persistent Background Launch Behavior:** Both production processes (`PID 28644` and `PID 33420`) were launched detached via WMI `Win32_Process.Create` (`ParentPID 6724`, matching the original pre-migration launch mechanism) rather than stdout-redirected `Start-Process`, so terminal logs (`logs\server_stdout.log`) do not capture stdout while running unless started with explicit redirection (`F:\Harmonia\logs\server_stdout.log` preserves output from the earlier `00:23` startup trace).
