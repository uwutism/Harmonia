# Harmonia — Complete Music Library Wipe Report

**Date:** 2026-11-27  
**Project Root:** `D:\harmonia`  
**Status:** **`PASS` (Production Catalog Cleared, Music Directory & Catalog Cache Emptied, Integrity & Live Server Verified)**

---

## 1. Active Production Database & Configuration

- **Configuration File:** [server/config.toml](file:///d:/harmonia/server/config.toml)
- **Active SQLite Database:** `D:\harmonia\data\harmonia.db` (`311,296` bytes prior to cleanup)
- **Configured Music Directory:** `D:\harmonia\music`
- **Configured Cache Directory:** `D:\harmonia\cache` (`artwork/`, `thumbnails/`, `staging/`)
- **Previous Server Process:** `harmonia.exe` (`PID 20804`), bound to `100.78.60.25:8083` — stopped gracefully prior to SQLite cleanup.
- **No backups or archives created**, per explicit user instruction.

---

## 2. Database Catalog Cleanup Results

All catalog tables and relationships were cleared inside a single controlled `BEGIN IMMEDIATE` transaction with `PRAGMA foreign_keys = ON`. No tables were dropped, no schema changes were performed by the wipe script, and no non-catalog tables were modified.

### 2.1 Catalog Tables (Cleared to `0`)

| Table | Count Before | Deleted | Count After |
|---|---:|---:|---:|
| `track_artists` | `182` | `182` | `0` |
| `track_genres` | `99` | `99` | `0` |
| `tracks` | `182` | `182` | `0` |
| `albums` | `37` | `37` | `0` |
| `artists` | `7` | `7` | `0` |
| `genres` | `9` | `9` | `0` |
| **Total Catalog Rows** | **`516`** | **`516`** | **`0`** |

### 2.2 Synchronization State (`library_revision`)

- Before: `revision = 54`, `last_scan = 2026-11-26T22:39:30.505224600+00:00`, `last_update = 2026-11-26T22:39:30.505398600+00:00`
- After wipe + restart: `revision = 55`, `last_scan = 2026-11-26T22:47:05.086986600+00:00`, `last_update = 2026-11-26T22:46:00.720274+00:00`

### 2.3 Protected Non-Catalog Tables (Preserved Untouched)

| Table | Count Before | Count After | Disposition |
|---|---:|---:|---|
| `devices` | `4` | `4` | Preserved untouched |
| `pairing_sessions` | `57` | `57` | Preserved untouched |
| `pairing_requests` | `7` | `7` | Preserved untouched |
| `server_metadata` | `1` (`server_id = 9ca58214-fe67-4323-9dd4-0a2e659e10bd`) | `1` | Preserved untouched |
| `_sqlx_migrations` | `6` | `7` | Migrations `1..=6` preserved; migration `7` (`scanner perf and indexes`) applied cleanly on server restart |

---

## 3. Music Directory (`D:\harmonia\music`) Cleanup

- **Pre-wipe inspection:** Recursive non-symlink traversal confirmed `0` audio files and `0` non-audio files present under `D:\harmonia\music` (the `9` previously audited zero-header `.flac` fragments had already been removed externally prior to `05:39:28`), alongside `3` empty subdirectories and `0` symlinks/junctions.
- **Audio files deleted:** `0` files (`0` bytes).
- **Empty subdirectories removed (`3`):**
  - `D:\harmonia\music\Artists`
  - `D:\harmonia\music\Test`
  - `D:\harmonia\music\Uploads`
- **Non-audio files preserved:** `0` (none present).
- **Post-cleanup verification:** Root directory `D:\harmonia\music` exists (`music_root_exists: true`) and contains `0` entries (`remaining_music_entries: []`). No files outside `D:\harmonia\music` were modified.

---

## 4. Artwork & Thumbnail Cache Cleanup

- **`D:\harmonia\cache\artwork`:**
  - Verified all `23` `.jpg` files (`3,451,239` bytes total) matched deleted `albums.id` / `albums.cover_path` records (`100%` unambiguous catalog ownership).
  - Deleted all **`23` artwork `.jpg` files** (`0` files remaining; `artwork` directory preserved intact).
- **`D:\harmonia\cache\thumbnails`:**
  - `0` files present before cleanup; directory preserved intact (`0` files remaining).

---

## 5. SQLite Integrity & Live Server Verification

### 5.1 Database Integrity (Verified Both Immediately After Wipe & After Server Restart)
- `PRAGMA integrity_check`: **`ok`**
- `PRAGMA foreign_key_check`: **`[]`** (`0` foreign-key violations)
- SQLite journal mode after restart: **`wal`**

### 5.2 Live Server & REST Endpoints Verification (`PID 27508`)
Restarted `D:\harmonia\target\debug\harmonia.exe` in working directory `D:\harmonia\server` (existing production configuration on `100.78.60.25:8083`, auth enabled, no library scan executed):

| Check / Endpoint | Result |
|---|---|
| Running Process | `harmonia.exe` (`PID 27508`), listening on `100.78.60.25:8083` (`Established` & `Listen` verified) |
| `GET /api/v1/health` | `200 OK` (`status: "ok"`, `pairing_v3: true`, `server_id: "9ca58214-fe67-4323-9dd4-0a2e659e10bd"`, `server_name: "Harmonia (UWUPC)"`) |
| Auth Enforcement (`GET /api/v1/tracks` without token) | `401 Unauthorized` |
| `GET /api/v1/library` (authenticated) | `200 OK` (`revision: 55`, `counts: { tracks: 0, albums: 0, artists: 0 }`) |
| `GET /api/v1/library/status` (authenticated) | `200 OK` (`revision: 55`) |
| `GET /api/v1/artists` (authenticated) | `200 OK` (`0` items) |
| `GET /api/v1/albums` (authenticated) | `200 OK` (`0` items) |
| `GET /api/v1/tracks` (authenticated) | `200 OK` (`0` items) |
| `GET /api/v1/devices` (authenticated) | `200 OK` (`4` preserved devices) |
| `GET /api/v1/pairing/requests/pending` (authenticated) | `200 OK` (`0` pending requests) |
| Post-startup catalog count (`tracks`/`albums`/`artists`/`genres`) | Remained `0` across all tables |

---

## 6. Observed Notes & Deviations

1. **Pre-existing external deletion of music files:** Prior to execution of this wipe task (`05:39:28`), the `9` remaining partial `.flac` files in `D:\harmonia\music\Uploads\Ado\...` had already been removed externally, so `0` audio files remained on disk to delete during this run (only the `3` remaining empty subdirectories `Artists`, `Test`, `Uploads` needed removal).
2. **Compiled binary startup migration (`_sqlx_migrations` `6` -> `7`):** Because `D:\harmonia\target\debug\harmonia.exe` on disk (`2026-11-27 01:40:20`) already included migration `0007_scanner_perf_and_indexes.sql` from the earlier scanner verification build, restarting `harmonia.exe` (`PID 27508`) applied additive migration `7` (`idx_tracks_file_path`, `tracks.file_mtime`, WAL mode) cleanly without affecting any non-catalog data or leaving any catalog rows.
