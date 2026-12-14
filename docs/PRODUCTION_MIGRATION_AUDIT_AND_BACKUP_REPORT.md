# Harmonia — Production Upgrade Phase A: Migration Audit & Database Backup Report

**Date:** 2026-11-26  
**Project Root:** `D:\harmonia`  
**Phase A Status:** **`PASS` (Migration Audit Complete + Consistent Backup Verified)**

> Strictly non-destructive Phase A execution: running server (`PID 11744`, `D:\harmonia\server\target\debug\harmonia.exe`) was **not** stopped or restarted, migrations `0003`–`0005` were **not** applied, `D:\harmonia\data\harmonia.db` was untouched (`MTIME_UNCHANGED=True`, `86,016` bytes), and zero credentials from `config.toml` were printed or copied.

---

## 1. Check Matrix (`PASS` / `FAIL` / `BLOCKED`)

| Check | Status | Verified Result |
|---|---|---|
| **Production DB Path Verification** | **PASS** | Resolved from [server/config.toml](file:///d:/harmonia/server/config.toml) (`[database].path`) and [server/src/config.rs](file:///d:/harmonia/server/src/config.rs): `D:\harmonia\data\harmonia.db` (`86,016` bytes, `mtime=2026-11-24 18:24:36`, `journal_mode=delete`). |
| **Read-Only Original DB Inspection** | **PASS** | Opened via URI `?mode=ro`: `PRAGMA quick_check` = `ok`, `_sqlx_migrations` = `[1: init, 2: genres]`, zero pairing tables exist yet. |
| **Migration Audit (`0003`, `0004`, `0005`)** | **PASS** | Inspected all SQL files, [server/src/main.rs](file:///d:/harmonia/server/src/main.rs#L36), and binary literals embedded in `D:\harmonia\target\debug\harmonia.exe`. |
| **Consistent Online SQLite Backup** | **PASS** | Created via Python `sqlite3.Connection.backup` from `?mode=ro` source into `D:\harmonia\backups\harmonia_pre_pairing_v2_1_20261126_141308.sqlite` (`86,016` bytes). |
| **Backup Integrity & FK Verification** | **PASS** | Read-only verification of backup: `PRAGMA integrity_check` = `ok`, `PRAGMA foreign_key_check` = `[]` (`0` violations), SHA-256 recorded. |
| **Restore Procedure Documentation** | **PASS** | Complete pre-restore backup preservation, restore, verification, and rollback-start instructions documented. |
| **Production Upgrade / Restart (`Phase B`)** | **BLOCKED (Awaiting User Authorization)** | Explicitly excluded from Phase A; server remains on `PID 11744` until user authorizes upgrade. |

---

## 2. Exact Production Database & Runtime Configuration

- **Configuration File:** [D:\harmonia\server\config.toml](file:///d:/harmonia/server/config.toml) *(loaded relative to running server CWD `D:\harmonia\server` per [server/src/main.rs:30](file:///d:/harmonia/server/src/main.rs#L30))*
- **Non-Secret Settings Confirmed:**
  - `server.host = "100.78.60.25"`, `server.port = 8083`
  - `paths.music_dir = "D:/harmonia/music"`, `data_dir = "D:/harmonia/data"`, `cache_dir = "D:/harmonia/cache"`, `logs_dir = "D:/harmonia/logs"`
  - `database.path = "D:/harmonia/data/harmonia.db"`
  - `sync.revision_table = "library_revision"`
  - `[auth].tokens`: `<REDACTED>`
- **Actual File on Disk:** `D:\harmonia\data\harmonia.db` (`86,016` bytes, last modified `2026-11-24 18:24:36`; no `-wal`, `-shm`, or `-journal` files present; `PRAGMA journal_mode = delete`).
- **Source Connection / Migration Runner (`server/src/main.rs`):**
  - Lines `34–36`: connects via `sqlx::SqlitePool::connect("sqlite:D:/harmonia/data/harmonia.db?mode=rwc")` and runs `sqlx::migrate!("./migrations").run(&pool).await?;` unconditionally before listening on HTTP.
  - No explicit `PRAGMA journal_mode` override or custom backup helper exists in [server/src/database/mod.rs](file:///d:/harmonia/server/src/database/mod.rs).

---

## 3. Current Production Schema, Migration Version & Row Counts

Verified read-only on `D:\harmonia\backups\harmonia_pre_pairing_v2_1_20261126_141308.sqlite` (`?mode=ro`):

### Applied SQLx Migrations (`_sqlx_migrations`)
| Version | Description | Installed On | Success | Execution Time (ns) |
|---|---|---|---|---|
| `1` | `init` | `2026-11-24 06:42:50` | `1` (true) | `149,488,100` |
| `2` | `genres` | `2026-11-24 06:42:50` | `1` (true) | `118,158,000` |

### Existing Tables & Row Counts
| Table Name | Row Count | Notes / Key Objects |
|---|---|---|
| `_sqlx_migrations` | `2` | Tracks migrations `1` and `2` |
| `albums` | `1` | Index `idx_albums_artist`; FK `album_artist_id -> artists(id) ON DELETE SET NULL` |
| `artists` | `9` | Library artists |
| `genres` | `0` | Created by migration `0002_genres.sql` |
| `library_revision` | `1` | `id=1, revision=17, last_scan='2026-11-24T11:24:36.702258500+00:00'` |
| `track_artists` | `2` | Index `idx_track_artists_artist`; FK cascades on `tracks` & `artists` |
| `track_genres` | `0` | Index `idx_track_genres_genre`; FK cascades on `tracks` & `genres` |
| `tracks` | `3` | Index `idx_tracks_album`; FK `album_id -> albums(id) ON DELETE CASCADE` |

Total schema objects before upgrade: **8 tables, 4 indexes, 0 triggers**.

---

## 4. Migration-by-Migration Audit (`0003`–`0005`)

All three pending SQL migrations reside in `D:\harmonia\server\migrations\` and are embedded at compile time inside `D:\harmonia\target\debug\harmonia.exe` (`2026-11-26 09:40:17`) via `sqlx::migrate!("./migrations")`.

### Migration 0003: `0003_pairing.sql` ([0003_pairing.sql](file:///d:/harmonia/server/migrations/0003_pairing.sql))
1. **Tables, Indexes, Columns, Constraints, Triggers Created/Modified:**
   - Creates `devices` (`id TEXT PK`, `name`, `device_type` default `'unknown'`, `token_hash`, `created_at`, `last_seen_at`, `revoked_at`).
   - Creates `pairing_sessions` (`id TEXT PK`, `code_hash`, `expires_at`, `status` default `'pending'`, `created_at`).
   - Creates `pairing_requests` (`id TEXT PK`, `pairing_id`, `device_name`, `device_type` default `'unknown'`, `status` default `'pending'`, `device_id`, `token_hash`, `plaintext_token`, `created_at`, `updated_at`, `FOREIGN KEY (pairing_id) REFERENCES pairing_sessions(id) ON DELETE CASCADE`).
   - Creates indexes `idx_pairing_requests_pairing_id` and `idx_devices_token_hash`.
   - Zero triggers.
2. **Existing Data Impact:** None — creates brand-new tables only; modifies, copies, transforms, or deletes zero existing rows.
3. **Transactional:** **Yes** — SQLx runs each SQLite migration inside a single transaction by default (no `-- no-transaction` directive present), and SQLite `CREATE TABLE` / `CREATE INDEX` are transactional DDL.
4. **Idempotency:** **Idempotent** both via `_sqlx_migrations` tracking AND directly at SQL level (`CREATE TABLE IF NOT EXISTS`, `CREATE INDEX IF NOT EXISTS`).
5. **Rollback Possibility & Requirements:** **Clean manual rollback possible** prior to production pairing usage by running `DROP TABLE IF EXISTS pairing_requests; DROP TABLE IF EXISTS pairing_sessions; DROP TABLE IF EXISTS devices;` and removing version `3` from `_sqlx_migrations`, or simply restoring the pre-upgrade backup.
6. **Impact on Artists, Albums, Tracks, Devices, Auth:** Zero impact on music library tables or `[auth].tokens` in `config.toml`; introduces `devices` table cleanly (`0` rows initially).
7. **Auto-Applied by Updated Binary at Startup:** **Yes** (`server/src/main.rs:36`, embedded in `D:\harmonia\target\debug\harmonia.exe`).

### Migration 0004: `0004_pairing_security_v2.sql` ([0004_pairing_security_v2.sql](file:///d:/harmonia/server/migrations/0004_pairing_security_v2.sql))
1. **Tables, Indexes, Columns, Constraints, Triggers Created/Modified:**
   - Modifies `pairing_requests` by adding 7 columns: `public_key TEXT`, `encrypted_payload BLOB`, `payload_nonce BLOB`, `payload_salt BLOB`, `ephemeral_public_key TEXT`, `delivery_expires_at TEXT`, `delivered_at TEXT`.
   - Creates index `idx_pairing_requests_status` on `pairing_requests(status)`.
   - Zero triggers.
2. **Existing Data Impact:** Runs `UPDATE pairing_requests SET plaintext_token = NULL, status = 'expired', updated_at = datetime('now') WHERE plaintext_token IS NOT NULL;` — touches **0 rows** on our production DB because `pairing_requests` is newly created empty by `0003`.
3. **Transactional:** **Yes** — SQLx wraps the migration in a transaction; SQLite `ALTER TABLE ... ADD COLUMN` and `CREATE INDEX` execute cleanly transactionally.
4. **Idempotency:** **Idempotent under `sqlx::migrate!`** (executed once and recorded in `_sqlx_migrations`). Raw SQL itself is **not** re-runnable manually without `_sqlx_migrations` because SQLite `ALTER TABLE ... ADD COLUMN` fails with `duplicate column name` if already applied.
5. **Rollback Possibility & Requirements:** SQLite >= 3.35.0 (`3.50.4` present, SQLx bundles modern SQLite) supports `ALTER TABLE DROP COLUMN` if `idx_pairing_requests_status` is dropped first, though cleared `plaintext_token` values could not be recovered once dropped. Pre-upgrade backup restoration is preferred.
6. **Impact on Artists, Albums, Tracks, Devices, Auth:** Zero impact on library tables, `devices`, or static `[auth].tokens`.
7. **Auto-Applied by Updated Binary at Startup:** **Yes** (embedded in `D:\harmonia\target\debug\harmonia.exe`).

### Migration 0005: `0005_pairing_delivery_ack.sql` ([0005_pairing_delivery_ack.sql](file:///d:/harmonia/server/migrations/0005_pairing_delivery_ack.sql))
1. **Tables, Indexes, Columns, Constraints, Triggers Created/Modified:**
   - Modifies `pairing_requests` by adding 2 additive columns: `acknowledged_at TEXT` and `delivery_capability_hash TEXT`.
   - No table rebuild, no `devices` table schema changes, no indexes or triggers added.
2. **Existing Data Impact:** Updates legacy `pairing_requests` rows (`delivered` -> `delivery_acknowledged`; `approved` -> `expired`; nulls encrypted payload columns for terminal rows). Does **not** touch `devices.token_hash` or `pairing_requests.token_hash`. On our fresh upgrade, `pairing_requests` has **0 rows**, so 0 rows are transformed.
3. **Transactional:** **Yes** — additive DDL + `UPDATE`s execute atomically within SQLx's migration transaction.
4. **Idempotency:** **Idempotent under `sqlx::migrate!`** (version `5` recorded in `_sqlx_migrations`). Raw `ALTER TABLE ... ADD COLUMN` statements are **not** manually re-runnable on an already-migrated schema without `duplicate column name`.
5. **Rollback Possibility & Requirements:** Dropping `acknowledged_at` and `delivery_capability_hash` requires `ALTER TABLE pairing_requests DROP COLUMN ...` (and removing version `5` from `_sqlx_migrations`), while nulled legacy ciphertexts could not be restored without backup. Backup restore cleanly reverts all of `0003`–`0005` together.
6. **Impact on Artists, Albums, Tracks, Devices, Auth:** Zero impact on `artists`, `albums`, `tracks`, `genres`, `library_revision`, `devices`, or `[auth].tokens` in `config.toml`.
7. **Auto-Applied by Updated Binary at Startup:** **Yes** (embedded in `D:\harmonia\target\debug\harmonia.exe`).

---

## 5. Production Database Backup Verification

| Verification Metric | Measured Value |
|---|---|
| **Backup Method** | Python `sqlite3.Connection.backup()` online backup API reading `file:D:/harmonia/data/harmonia.db?mode=ro` |
| **Backup File Path** | [harmonia_pre_pairing_v2_1_20261126_141308.sqlite](file:///d:/harmonia/backups/harmonia_pre_pairing_v2_1_20261126_141308.sqlite) |
| **Backup File Size** | `86,016` bytes (`21` pages × `4096` bytes) |
| **Backup SHA-256** | `11cefffb159082ae79431f67770a174ab9061e93b4b5d61bed0d49bec33f4e3c` |
| **`PRAGMA integrity_check`** | `ok` *(run read-only via `?mode=ro`)* |
| **`PRAGMA foreign_key_check`** | `[]` *(0 FK violations; run read-only via `?mode=ro`)* |
| **Source DB Untouched Check** | `D:\harmonia\data\harmonia.db` size unchanged (`86,016` bytes), `mtime` unchanged (`2026-11-24 18:24:36`), `quick_check = ok` |

---

## 6. Safe Restore Procedure *(For Emergency Rollback Only — Not Executed)*

> [!WARNING]
> **Data Loss Warning:** Restoring `D:\harmonia\backups\harmonia_pre_pairing_v2_1_20261126_141308.sqlite` reverts the database to its exact state at `2026-11-26 14:13:08` and **permanently discards** any library scans, metadata edits, paired devices, pairing sessions, or revision increments written after the backup timestamp.

If a future authorized upgrade fails or produces an unusable schema:

1. **Stop the upgraded Harmonia server cleanly** so no active writes or open SQLite locks remain:
   ```powershell
   Stop-Process -Id <NEW_SERVER_PID>
   ```
   Wait until `Get-Process -Name harmonia` shows zero running instances and verify port `8083` is no longer listening.
2. **Preserve the failed post-upgrade database separately (for forensics)** before overwriting anything:
   ```powershell
   $failDir = "D:\harmonia\backups\failed_upgrade_$(Get-Date -Format 'yyyyMMdd_HHmmss')"
   New-Item -ItemType Directory -Path $failDir | Out-Null
   Move-Item "D:\harmonia\data\harmonia.db*" $failDir\
   ```
   *(Moving `harmonia.db*` also clears any post-upgrade `-wal`, `-shm`, or `-journal` files cleanly so they cannot replay onto the restored backup.)*
3. **Restore the verified pre-pairing backup:**
   ```powershell
   Copy-Item "D:\harmonia\backups\harmonia_pre_pairing_v2_1_20261126_141308.sqlite" "D:\harmonia\data\harmonia.db"
   ```
4. **Verify the restored database before starting the previous binary:**
   - Confirm SHA-256 matches `11cefffb159082ae79431f67770a174ab9061e93b4b5d61bed0d49bec33f4e3c`:
     ```powershell
     Get-FileHash "D:\harmonia\data\harmonia.db" -Algorithm SHA256
     ```
   - Verify `PRAGMA integrity_check` = `ok`, `PRAGMA foreign_key_check` = `[]`, and `_sqlx_migrations` shows only `[1: init, 2: genres]`.
5. **Restart the previous server binary (`D:\harmonia\server\target\debug\harmonia.exe`) from `D:\harmonia\server`:**
   ```powershell
   Start-Process -FilePath "D:\harmonia\server\target\debug\harmonia.exe" -WorkingDirectory "D:\harmonia\server"
   ```
   Confirm `http://100.78.60.25:8083/api/v1/health` returns `{"status":"ok"}`. *(Do not launch `D:\harmonia\target\debug\harmonia.exe` again after rollback until the migration issue is fixed, or it will re-attempt `0003`–`0005` on startup.)*

---

## 7. Recommended Next Step *(Awaiting Explicit User Authorization)*

Phase A is complete and verified (`PASS`). Production remains running untouched on `PID 11744`.

When authorized for **Phase B (Server Upgrade & Verification)**:
1. Cleanly stop `PID 11744` (`D:\harmonia\server\target\debug\harmonia.exe`).
2. Start the updated workspace server binary [D:\harmonia\target\debug\harmonia.exe](file:///d:/harmonia/target/debug/harmonia.exe) with working directory `D:\harmonia\server` (so `config.toml` resolves cleanly and `sqlx::migrate!("./migrations")` applies `0003`, `0004`, and `0005` automatically).
3. Verify `/api/v1/health`, unauthenticated `GET /api/v1/pairing/requests/00000000-0000-0000-0000-000000000000` (`401 pairing capability required`), `_sqlx_migrations` `[1..5]`, and integrity/FK checks, then resume Harmonia Desktop + Android Phase 2 E2E testing.
