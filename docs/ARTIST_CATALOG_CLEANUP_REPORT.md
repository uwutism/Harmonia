# Harmonia — Artist & Catalog Cleanup Report

**Date:** 2026-11-27  
**Project Root:** `D:\harmonia`  
**Status:** **`PASS` (Audit, Backup, Transactional Cleanup, Scan & Desktop Verification Complete)**

---

## 1. Executive Summary

A surgical production catalog cleanup was executed on `D:\harmonia\data\harmonia.db` to eliminate obsolete empty duplicate artist rows and isolated synthetic test records while preserving every legitimate artist, album, track, artwork cache asset, paired device, and music file on disk.

All cleanup actions ran inside a single `BEGIN IMMEDIATE` SQLite transaction with `PRAGMA foreign_keys = ON`. No schema migrations, authentication configuration (`[auth]`), Tailscale settings, UI/client code changes, or server restarts were performed or required.

---

## 2. Database Identification & Backup

- **Active Server Process:** `harmonia.exe` (`PID 20804`, `D:\harmonia\target\debug\harmonia.exe`, started `2026-11-26 22:44:37`) listening on `100.78.60.25:8083`.
- **Configuration Source:** [server/config.toml](file:///d:/harmonia/server/config.toml) (`database.path = "D:/harmonia/data/harmonia.db"`, `paths.music_dir = "D:/harmonia/music"`, `[auth]` omitted/preserved).
- **Backup Method:** Python `sqlite3.Connection.backup()` reading from `file:D:/harmonia/data/harmonia.db?mode=ro`.
- **Backup File Path:** [harmonia_pre_cleanup_20261127_000927.sqlite](file:///d:/harmonia/backups/harmonia_pre_cleanup_20261127_000927.sqlite)
- **Backup Size:** `163,840` bytes
- **Backup SHA-256:** `09d8dbbbd1d589f034a049ca6c012b28f7bd142fd6c21347901a2c7fdd5d9793`
- **Backup Verification:** `PRAGMA integrity_check` = `ok`; `PRAGMA foreign_key_check` = `[]` (`0` violations); counts matched pre-cleanup live database (`31` artists, `2` albums, `14` tracks, `13` `track_artists`, `4` devices).

---

## 3. Pre-Cleanup Relationship Audit Findings

Schema relationships checked across all tables (`artists`, `albums.album_artist_id`, `tracks.album_id`, `track_artists(track_id, artist_id)`, `genres`, `track_genres(track_id, genre_id)`):

| Category | Count | Track Links (`track_artists`) | Album Links (`albums.album_artist_id`) | Tracks via Album Artist | Disposition |
|---|---:|---:|---:|---:|---|
| Canonical `MEGADETH` (`d244bc16-...`) | `1` | `11` | `1` (`Megadeth - FULL STREAMING`) | `11` (all legitimate `.mp3`) | **Preserved** |
| Empty duplicate `MEGADETH` rows | `19` | `0` | `0` | `0` | **Deleted** |
| Empty `WS Test Artist*` rows | `4` | `0` | `0` | `0` | **Deleted** |
| Empty duplicate `Unknown Artist` rows | `6` | `0` | `0` | `0` | **Deleted** |
| Canonical `Unknown Artist` (`d3397049-...`) | `1` | `2` | `1` (`Unknown Album`) | `3` (all synthetic test `.wav`) | **Deleted after test tracks & `Unknown Album` removal** |

Evidence confirming isolated test status for `Unknown Album` (`263893f9-2b5b-44b6-8af0-5fd3c5ae9753`) and `Unknown Artist` (`d3397049-4ff4-48e6-b25d-c1babe0c458c`):
- Only three tracks existed under `Unknown Album` (`test_track`, `test_track.wav`, `watched_track`). None of the `11` Megadeth `.mp3` tracks referenced `Unknown Album` or any `Unknown Artist` record.
- Note on indirect relationship check: track `f144a311-c3ce-403e-8f1b-c93ad7468a69` (`test_track`) had `0` rows in `track_artists` and was linked to `Unknown Artist` (`d3397049-...`) exclusively via `tracks.album_id -> albums.album_artist_id`.
- On-disk inspection confirmed all three backing `.wav` files (`D:\harmonia\music\Test\test_track.wav`, `D:\harmonia\music\Test\watched_track.wav`, `D:\harmonia\music\Uploads\test_track.wav`) are byte-for-byte identical `16,044`-byte `1`-second, `8000 Hz`, mono PCM synthetic sine waves (identical SHA-256 `409ef222341272412b8792b8548c33735d8ccdf7ca95517d858175eb90506ece`, created during the `2026-11-24` smoke tests).

With explicit user authorization prior to modification, the three synthetic `.wav` files were **archived (moved, not deleted)** out of `D:\harmonia\music\` into `D:\harmonia\backups\test_audio_archive_20261127\` so catalog rescans do not re-import them while preserving the original files on disk.

---

## 4. Before / After Catalog Counts

| Entity / Table | Before Cleanup | After Cleanup | Delta |
|---|---:|---:|---:|
| `artists` | `31` | `1` | `-30` |
| `albums` | `2` | `1` | `-1` |
| `tracks` | `14` | `11` | `-3` |
| `track_artists` | `13` | `11` | `-2` |
| `genres` | `0` | `0` | `0` |
| `track_genres` | `0` | `0` | `0` |
| `devices` | `4` | `4` | `0` (untouched) |
| `pairing_sessions` / `pairing_requests` | `57` / `7` | `57` / `7` | `0` (untouched) |

---

## 5. Preserved Canonical Catalog Records

### Preserved Canonical Artist
- **`d244bc16-a3cf-4821-9c47-0222c8ca3586`** — `MEGADETH` (`created_at: 2026-11-26T14:09:51.825111+00:00`)

### Preserved Album & Artwork
- **`4fb584e9-9b89-4ce0-bf33-4889ea546135`** — `Megadeth - FULL STREAMING` (`album_artist_id: d244bc16-a3cf-4821-9c47-0222c8ca3586`, artwork verified on disk at `D:\harmonia\cache\artwork\4fb584e9-9b89-4ce0-bf33-4889ea546135.jpg`)

### Preserved Legitimate Tracks (`11` Tracks & Unchanged MP3 Files)
All `11` MP3 track IDs, recovered durations, file sizes, `track_artists` links, and disk files under `D:\harmonia\music\Uploads\` remain intact:

| Track ID | Title | Duration | File Size (Bytes) |
|---|---|---:|---:|
| `5bab568a-5daf-4912-8731-7ebc7b263f80` | `01 Tipping Point` | `268,878 ms` (`4:28`) | `10,797,784` |
| `36d5d57e-61ed-40d4-938e-ca2f16848275` | `02 I Don't Care` | `189,962 ms` (`3:09`) | `7,641,145` |
| `fd6877b5-5eb8-41c4-848e-8acc16aa8c4c` | `03 Hey God!` | `208,562 ms` (`3:28`) | `8,385,104` |
| `162a6460-5983-4e63-b91b-9d4556854857` | `04 Let There Be Shred` | `238,341 ms` (`3:58`) | `9,576,308` |
| `fa30646b-2e54-4df5-9ee1-9cd21f4bb93b` | `05 Puppet Parade` | `280,973 ms` (`4:40`) | `11,281,571` |
| `1923fdc9-4f2c-488f-bfe9-6f2bae2fa17d` | `06 Another Bad Day` | `217,464 ms` (`3:37`) | `8,741,213` |
| `21189748-9b42-4a07-9385-2d460727a267` | `07 Made To Kill` | `241,371 ms` (`4:01`) | `9,697,504` |
| `0e839026-2bfc-4a79-9882-ee6919487280` | `08 Obey The Call` | `260,232 ms` (`4:20`) | `10,451,922` |
| `ab468df2-71ba-47a6-9aaa-de5c271c9134` | `09 I Am War` | `226,403 ms` (`3:46`) | `9,098,770` |
| `b6a2dd87-e99f-4cc2-9dfd-4f947cea1a48` | `10 The Last Note` | `330,841 ms` (`5:30`) | `13,276,284` |
| `33cdd656-0667-4d8b-ba10-27e447d57a79` | `11 Ride The Lightning (Bonus Track)` | `371,278 ms` (`6:11`) | `14,893,824` |

---

## 6. Deleted Artists (`30` Records)

### 6.1 Empty Duplicate `MEGADETH` Records (`19` IDs)
Each confirmed to have `0` `track_artists` rows and `0` `albums.album_artist_id` rows:
- `3e1b4649-23b9-4ed2-aed5-120d8819047b`
- `e478601c-4245-4bb8-8cd3-4eed0ebef2d0`
- `e41a6ad4-44c1-416e-b651-7499e5b6dd16`
- `a6b77464-aeb5-4912-9fd5-334ae8cf38d2`
- `00b8b04a-7144-452e-9c45-158392638fe4`
- `052d777f-7e4b-4d5f-b062-695463ad141a`
- `63ddd7b1-c9ed-4650-b19f-44dac3fd22b3`
- `5d9c6171-dc24-4697-a69b-772c84bec5c7`
- `72d29880-558f-4c24-958b-fe9f54c3519e`
- `5bd44b6f-95f1-4177-a51e-e412fb16e03c`
- `c7d728dd-a487-41a0-97a1-5203f0b88b3c`
- `47153ae6-a3ea-48c2-8a56-9f440f4f50b1`
- `523ba144-a48b-4558-b7ec-72214553908e`
- `6b72e604-e62a-4b21-9ac9-3c82ee2074ca`
- `61bc1271-21a9-4ef7-af66-ddd95c21417b`
- `b1bf1622-545f-4f28-8c91-0b365bded29d`
- `ebecca60-2995-44e2-9677-0b8a5f2fe9a5`
- `b00bbeef-9e2c-4d75-8bcc-48afa0ed8262`
- `0af4b15e-6212-4012-bdb5-9923344a16d5`

**Reason:** Obsolete unreferenced duplicates produced during prior multi-file import/watcher race conditions before artist deduplication was fixed.

### 6.2 Confirmed Test-Only `WS Test Artist*` Records (`4` IDs)
Each created during `2026-11-24T07:07:00..07:19:47+00:00` WebSocket sync testing, with `0` track and `0` album links:
- `109332c7-a7de-43c5-a7af-31a0fb2a927f` (`WS Test Artist`)
- `f3b42500-0a35-4def-bc5e-4d0927762bec` (`WS Test Artist 2`)
- `66cc12b1-16ff-448a-bbb9-7c17d56b9511` (`WS Test Artist 3`)
- `ab7d1fd3-cd10-4575-9aa0-9bf67a020166` (`WS Test Artist 4`)

### 6.3 Empty Duplicate `Unknown Artist` Records (`6` IDs)
Each confirmed to have `0` `track_artists` rows and `0` `albums.album_artist_id` rows:
- `1615b849-cc19-4c4a-a1ac-5f6ef9ba7817`
- `0cf433d9-15ef-4f57-92bb-9a5bfc38cc84`
- `367fdfaa-cbd0-475e-84ab-882fd43d397d`
- `75924553-0581-40e7-9954-f618c7f33e68`
- `19c68c92-ca8d-4f1c-85f7-c907ec2cb829`
- `d1cab4e1-6464-47a6-99d4-1c9be024a00c`

### 6.4 Isolated Test-Only `Unknown Artist` Record (`1` ID)
- `d3397049-4ff4-48e6-b25d-c1babe0c458c` (`Unknown Artist`, `created_at: 2026-11-24T06:42:50.740666500+00:00`)

**Reason:** Audit verified zero legitimate music tracks referenced this record directly or via album; its sole references were the 3 confirmed synthetic test `.wav` tracks and `Unknown Album` (`263893f9-...`). Deleted cleanly after removing its child relationship rows, tracks, and `Unknown Album`.

---

## 7. Deleted Test Catalog & Relationship Records (Plus Archived WAVs)

Deletion executed in strict child-to-parent order (`track_genres` -> `track_artists` -> `tracks` -> `albums` -> `artists`):

1. **`track_artists` (`2` rows deleted):**
   - `(track_id = '81bf10be-587d-42d7-a14b-1447395b2533', artist_id = 'd3397049-4ff4-48e6-b25d-c1babe0c458c')`
   - `(track_id = 'bd474349-f3a1-43e7-bb98-f33fcf48daec', artist_id = 'd3397049-4ff4-48e6-b25d-c1babe0c458c')`
2. **`tracks` (`3` confirmed synthetic test tracks deleted):**
   - `f144a311-c3ce-403e-8f1b-c93ad7468a69` (`test_track`, `1000 ms`, `16,044 B`, `D:/harmonia/music\Test\test_track.wav`)
   - `bd474349-f3a1-43e7-bb98-f33fcf48daec` (`test_track.wav`, `1000 ms`, `16,044 B`, `D:/harmonia/music\Uploads\test_track.wav`)
   - `81bf10be-587d-42d7-a14b-1447395b2533` (`watched_track`, `1000 ms`, `16,044 B`, `D:/harmonia/music\Test\watched_track.wav`)
3. **`albums` (`1` confirmed test-only album deleted after verifying `0` remaining tracks):**
   - `263893f9-2b5b-44b6-8af0-5fd3c5ae9753` (`Unknown Album`, `album_artist_id: d3397049-4ff4-48e6-b25d-c1babe0c458c`)
4. **Test WAV Files Archived Outside `music_dir` (Not Deleted):**
   - `D:\harmonia\music\Test\test_track.wav` -> `D:\harmonia\backups\test_audio_archive_20261127\Test\test_track.wav`
   - `D:\harmonia\music\Test\watched_track.wav` -> `D:\harmonia\backups\test_audio_archive_20261127\Test\watched_track.wav`
   - `D:\harmonia\music\Uploads\test_track.wav` -> `D:\harmonia\backups\test_audio_archive_20261127\Uploads\test_track.wav`

---

## 8. Post-Cleanup Verification Results

### 8.1 SQLite Integrity & Referential Integrity
All checks ran against `file:D:/harmonia/data/harmonia.db?mode=ro`:
- `PRAGMA integrity_check`: `ok`
- `PRAGMA quick_check`: `ok`
- `PRAGMA foreign_key_check`: `[]` (`0` violations)
- Orphaned `track_artists` rows missing `track` or `artist`: `0`
- Orphaned `track_genres` rows missing `track` or `genre`: `0`
- Orphaned `tracks` missing `album`: `0`
- Orphaned `albums` referencing missing `album_artist_id`: `0`
- Tracks lacking any artist relationship (`track_artists` or `album_artist_id`): `0`
- Empty artists remaining (`0` track & `0` album links): `0`
- Remaining test IDs (`3` test tracks, `Unknown Album`, `d3397049-...`, `WS Test Artist*`) or `%Test%` / `Unknown Artist` rows: `0`

### 8.2 Live Server API & Catalog Scan Verification (No Restart Needed)
Because `harmonia.exe` (`PID 20804`) reads catalog rows directly from SQLite and updates `state.revision` plus WebSocket subscribers during `/api/v1/library/scan`, no server restart was necessary:
- Authenticated `POST /api/v1/library/scan` (#1): HTTP `200`, `{'tracks_added': 0, 'tracks_updated': 0, 'albums_added': 0, 'artists_added': 0}`
- Authenticated `POST /api/v1/library/scan` (#2): HTTP `200`, `{'tracks_added': 0, 'tracks_updated': 0, 'albums_added': 0, 'artists_added': 0}`
- `GET /api/v1/library`: HTTP `200`, `{'revision': 50, 'counts': {'albums': 1, 'artists': 1, 'tracks': 11}, 'last_scan': '2026-11-26T17:11:28.247370600+00:00'}`
- `GET /api/v1/artists`: HTTP `200`, single entry `[{'id': 'd244bc16-a3cf-4821-9c47-0222c8ca3586', 'name': 'MEGADETH'}]`
- `GET /api/v1/albums`: HTTP `200`, single entry `[{'id': '4fb584e9-9b89-4ce0-bf33-4889ea546135', 'title': 'Megadeth - FULL STREAMING', 'album_artist_id': 'd244bc16-a3cf-4821-9c47-0222c8ca3586'}]`
- `GET /api/v1/tracks`: HTTP `200`, `11` tracks.

### 8.3 Connected Desktop Client Verification
Verified against the live running server (`http://100.78.60.25:8083`) using `harmonia-desktop.exe` (`SLINT_BACKEND=winit-software`) via Windows UI Automation and `PrintWindow` screen captures across all views:
- **Home (`Главная`):** Displays `Подключено · live (rev 50)`, `1 альбом · 11 треков · 1 исполнитель`, sidebar counts `Альбомы 1`, `Исполнители 1`, `Треки 11`, and a single artist card `MEGADETH` (`1 альбом · 11 треков`).
- **Artists (`Исполнители`):** Displays `1 исполнитель в медиатеке` and a single `MEGADETH` card (`1 альбом · 11 треков`).
- **Artist Detail (`MEGADETH`):** Opens cleanly to show artist artwork, `1 альбом · 11 треков`, and all `11` tracks under `Megadeth - FULL STREAMING` with intact durations (`4:28`, `3:09`, `3:28`, `3:58`, `4:40`, `3:37`, etc.).
- **Albums (`Альбомы`):** Displays `1 альбом в медиатеке` (`Megadeth - FULL STREAMING`).
- **Tracks (`Треки`):** Displays `11 треков в медиатеке` with zero test tracks, zero `Unknown Album`, and zero duplicate artists.

---

## 9. Uncertain / Deliberately Retained Records & Non-Catalog State

- **Uncertain catalog records:** **None** (`0` uncertain artist, album, or track records remained). Every deleted record was verified to be either unreferenced (`29` empty rows) or referenced exclusively by identical synthetic 1-second 8kHz mono PCM test `.wav` files (`3` test tracks, `Unknown Album`, and `d3397049-...` `Unknown Artist`).
- **Non-catalog & system tables deliberately preserved untouched:** `devices` (`4` paired device records including active `nothing phone 3a` and `OnePlus 13`), `pairing_sessions` (`57` rows), `pairing_requests` (`7` rows), `server_metadata` (`1` row), `_sqlx_migrations` (`6` rows), and static `[auth]` tokens in [server/config.toml](file:///d:/harmonia/server/config.toml).
- **Empty filesystem folder note:** `D:\harmonia\music\Test` remains an empty directory after archiving `test_track.wav` and `watched_track.wav`; no filesystem folders or music files were deleted.
