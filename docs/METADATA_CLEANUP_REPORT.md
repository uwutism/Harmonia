# Harmonia — Catalog & Metadata Audit Report

**Date:** 2026-11-27  
**Project Root:** `D:\harmonia`  
**Target Database:** `D:\harmonia\data\harmonia.db`

---

## 1. Environment & Backup Verification

- **Running Production Server:** `harmonia.exe` (`PID 20804`, started `2026-11-26 22:44:37`) bound to `100.78.60.25:8083` (`GET /api/v1/health` -> `ok`, `pairing_v3: true`). Per safety rules, the running executable was left untouched and was not restarted or replaced.
- **Verified Online SQLite Backup:** Created via `sqlite3.Connection.backup()` prior to any audit checks at [harmonia_pre_phase5_20261127_013756.sqlite](file:///d:/harmonia/backups/harmonia_pre_phase5_20261127_013756.sqlite) (`311,296` bytes).
- **Integrity Checks (Live & Backup):** `PRAGMA integrity_check` = `ok`; `PRAGMA foreign_key_check` = `[]` (`0` violations).

---

## 2. Production Catalog Inventory & Consistency Findings

| Entity | Count | Observations |
|---|---:|---|
| `artists` | `7` | `Ado` (14 albums, 23 track links), `MEGADETH` (5 albums, 55 links), `MD.45` (2 albums, 28 links), `Metallica` (12 albums, 2 links), `jon-YAKITORY` (2 albums, 2 links), `Metallica & San Francisco Symphony` (1 empty album, 0 track links), `Unknown Artist` (`dde8c746-...`, 1 album, 72 links) |
| `albums` | `37` | `23` albums with valid tracks; **`14` empty albums (`0` tracks)** |
| `tracks` | `182` | `110` tracks with full metadata & valid durations (`duration_ms > 0`); **`72` partial/failed tracks (`duration_ms = 0`, `bitrate = NULL`)** in `Unknown Album` (`ea2e5bbb-...`) |
| `track_artists` | `182` | `0` unlinked tracks |
| `genres` / `track_genres` | `9` / `99` | Canonical genre strings clean |
| `devices` | `4` | Preserved untouched |

### Verified Clean Checks (Zero Defects Found)
- **Unicode NFC & Whitespace Normalization:** `0` dirty strings across `artists.name`, `albums.title`, `tracks.title`, and `genres.name`.
- **Album Artwork References:** `0` broken `cover_path` references; all `23` cached `.jpg` files in `D:\harmonia\cache\artwork\` exist cleanly on disk.
- **Album Release Dates vs. Years:** `0` mismatches.
- **Duplicate Track Paths or Duplicate `(title, album_artist_id)` Albums:** `0` duplicates.

---

## 3. On-Disk vs. Database Discrepancy Audit (`D:\harmonia\music\`)

Comparison of `harmonia.db` paths (`182` rows) against `D:\harmonia\music\` (`2026-11-27 01:15..01:37` local):

1. **`173` DB Track Paths Missing From Disk:**
   - `110` healthy metadata tracks (`MEGADETH`, `Ado`, `MD.45`, `Metallica`, `jon-YAKITORY`) and `63` `Unknown Album` tracks reference paths under `D:\harmonia\music\Uploads\` that are not currently present on disk (moved/removed externally prior to this audit).
2. **`9` Corrupt / Incomplete `.flac` Files Remaining On Disk:**
   - All `9` remaining `.flac` files under `D:\harmonia\music\Uploads\Ado\...` begin with zero-filled byte blocks (`first_nz` ranging from `723,202` to `23,189,331` bytes — aborted/incomplete block writes missing their leading `fLaC` headers and Vorbis metadata).
3. **`72` `Unknown Album` / `Unknown Artist` Tracks (`duration_ms = 0`):**
   - Created between `2026-11-26T17:58..18:10Z` when the legacy watcher scanned partially copied/zero-header FLAC files and fell back to `Unknown Album` (`ea2e5bbb-3706-4b75-99d0-b5ffe68ac0ea`) / `Unknown Artist` (`dde8c746-dfbd-46fb-a398-803d39c48a44`).
4. **`14` Empty Albums (`0` tracks):**
   - `10` Metallica albums (`Master of Puppets`, `Load`, `St. Anger`, `Hardwired... to Self-Destruct`, `Through the Never`, `Load [remix]`, `ReLoad [remix]`, `St. Anger [remix]`, `Hardwired... to Self-Destruct [remix]`, `72 Seasons [remix]`), `1` Metallica collaboration album (`S&M2` under `Metallica & San Francisco Symphony`), and `3` Ado live albums (`Ado 2nd Live Campanella`, `Ado Special Live 2024 Shinzou`, `Ado JAPAN TOUR 2024 Profile of Mona Lisa`).

---

## 4. Cleanup Disposition & Safety Decisions

- **Preserved Safely (Zero Destructive Production Deletions Executed):**  
  Because the user's audio directory (`D:\harmonia\music\Uploads\`) appears to have had files moved/removed externally right before this session—and removing missing-path track UUIDs, empty albums, or partial files while `PID 20804` is active would irreversibly drop track IDs if those folders are restored—no tracks, albums, artists, cached artwork files, or disk files were deleted from the live database.
- **Recommended Follow-Up After Authorized Binary Restart:**
  1. Authorize stopping `PID 20804`, rebuilding `cargo build -p harmonia --bin harmonia --offline --locked`, and starting the updated server (which applies [0007_scanner_perf_and_indexes.sql](file:///d:/harmonia/server/migrations/0007_scanner_perf_and_indexes.sql) and WAL mode automatically).
  2. Replace or remove the `9` incomplete zero-header `.flac` fragments under `D:\harmonia\music\Uploads\Ado\...` before re-copying the complete library; the new scanner's metadata fallback, incomplete-copy retry protection, and path matching will heal or group files automatically without creating `Unknown Album` / duplicate entries.
  3. Optionally authorize explicit pruning of any unwanted `Unknown Album` (`ea2e5bbb-...`), empty `0`-track albums, or permanently removed paths once your `D:\harmonia\music\` collection is back in its final state.
