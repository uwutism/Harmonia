# Harmonia — Recursive Music Import & Metadata Resolution Architecture

**Project Root:** `D:\harmonia`  
**Scope:** Server-side recursive discovery, metadata normalization, watcher resilience, and non-blocking library scanning (`server/`).

---

## 1. Recursive Directory Discovery (`storage/filesystem.rs`)

Library discovery is implemented iteratively in [`walk_audio_files_under`](file:///d:/harmonia/server/src/storage/filesystem.rs) and [`stat_audio_paths`](file:///d:/harmonia/server/src/storage/filesystem.rs), executed on Tokio's blocking thread pool (`tokio::task::spawn_blocking`) so directory traversal never blocks async HTTP or WebSocket workers.

### Safety & Filtering Rules
- **Arbitrary depth (up to `MAX_DEPTH = 64`):** Supports flat roots, `Artist/Album/track`, `Collection/Genre/Artist/Album/track`, `Artist/1. Albums/[YYYY.MM.DD] Album/Disc N/track`, and deeper hierarchies cleanly without stack recursion overflow.
- **Symlink & junction loop prevention:** Inspects `DirEntry::file_type()` (`symlink_metadata`) and skips all directory symlinks / Windows NTFS junctions (`ft.is_symlink()`), additionally validating canonical directory paths against `canon_root` and a `visited_dirs` cycle set.
- **Internal & non-audio exclusion:** Skips `data_dir`, `cache_dir`, `logs_dir`, hidden dot-directories (`.*`), OS system directories (`$RECYCLE.BIN`, `System Volume Information`), `backups`, `temp`/`tmp`, and non-audio files (`.jpg`, `.png`, `.cue`, `.log`, `.txt`, `.tmp`, `.part`, etc.).
- **Graceful error handling:** Unreadable directories/entries log warnings and allow scanning sibling directories to continue uninterrupted.
- **Zero-open stat capture:** Collects `(file_size, modified_ns)` in nanoseconds directly during directory traversal.

---

## 2. Metadata Priority & Normalization (`metadata/normalizer.rs`)

Both [`scanner.rs`](file:///d:/harmonia/server/src/storage/scanner.rs) and [`uploads.rs`](file:///d:/harmonia/server/src/uploads.rs) share [`resolve_track_metadata`](file:///d:/harmonia/server/src/metadata/normalizer.rs) for consistent metadata behavior.

### Resolution Precedence
1. **Explicit upload overrides** (for HTTP multipart upload fields `artist`, `album` when non-empty).
2. **Embedded audio tags** (ID3v2, Vorbis Comments, MP4 atoms via Lofty: `title`, `artist`, `album_artist`, `album`, `track_number`, `disc_number`, `release_date`, `genre`).
3. **Relative directory hierarchy fallback** ([`infer_metadata_from_path`](file:///d:/harmonia/server/src/metadata/normalizer.rs)):
   - Extracts disc numbers from trailing `Disc N` / `Disk N` / `CD N` directories.
   - Strips leading library root containers (`Uploads`, `Music`, `Library`, `Collection`, `Downloads`, `Archives`, etc.) and category sub-folders (`Albums`, `1. Albums`, `2. Singles`, `3. Collaborations`, `4. Compilations`, `6. Live`, `Lossless`, `FLAC`, etc.).
   - Parses album folder dates such as `[2022.01.26] Kyougen` or `1985 - Album` into clean album title + `release_date` + `year`.
   - Resolves `album` from the innermost album directory and `artist` from its parent artist directory (`<Artist>/<Album>` or `<Artist> - <Album>`), avoiding turning container names into artist/album entities.
4. **Cleaned filename fallback** ([`parse_filename_metadata`](file:///d:/harmonia/server/src/metadata/normalizer.rs)):
   - Strips track/disc prefixes (`01 - Title`, `01. Title`, `3.Title`, `1 - 18. Ibara`, `08 Title`) into `track_number`, `disc_number`, and `title` only when embedded tags lack them, while preserving numeric titles (`1984`, `21 Guns`) and multi-part track titles (`16. 0`).
5. **Safe fallback:** `"Unknown Artist"` / `"Unknown Album"` only when no tag or valid folder hierarchy exists.

### Normalization Rules
- **Unicode & whitespace:** [`normalize_display_text`](file:///d:/harmonia/server/src/metadata/normalizer.rs) composes NFD sequences (Latin combining marks, Cyrillic `Й/й/Ё/ё`, Japanese Hiragana/Katakana dakuten/handakuten, Hangul Jamo) into NFC, strips control/zero-width characters, and collapses repeated whitespace without mangling intentional casing (e.g., `MEGADETH` stays `MEGADETH`).
- **Multi-artist & AlbumArtist grouping:** Supports `feat.`, `ft.`, `featuring`, `&`, `/`, `;`, `, ` via [`split_artists`](file:///d:/harmonia/server/src/metadata/normalizer.rs); uses `album_artist` (`TPE2` / `ALBUMARTIST`) for album grouping while linking all credited performers in `track_artists`.

---

## 3. Extraction & Storage Pipeline (`metadata/extractor.rs`, `storage/scanner.rs`, `database/mod.rs`)

- **Metadata-only fast path:** [`extract_with_options`](file:///d:/harmonia/server/src/metadata/extractor.rs) configures `lofty::config::ParseOptions::read_cover_art(opts.read_artwork)` so tracks belonging to directories/albums with verified cached artwork skip decoding cover picture buffers.
- **Streaming MP3 frame probing:** [`mp3_header_and_probe`](file:///d:/harmonia/server/src/metadata/extractor.rs) checks the first 16 KB for `Xing`/`Info`/`VBRI` frames; if present alongside valid Lofty duration, it avoids scanning the remainder of the file. When absent or when `duration_ms <= 0` (partial or headerless VBR MP3s), it streams in bounded 64 KB chunks instead of loading entire files into RAM via `read_to_end`.
- **SQLite concurrency & batching:** [`connect_pool`](file:///d:/harmonia/server/src/database/mod.rs) configures WAL journal mode, `synchronous = NORMAL`, `busy_timeout = 10s`, `foreign_keys = ON`, `temp_store = MEMORY`, and a 16 MB page cache. [`apply_scan_batch`](file:///d:/harmonia/server/src/database/mod.rs) commits up to `scan_batch_size` (default `100`) tracks—plus deduplicated new artists, albums, genres, and link rows—inside one single SQLite transaction after all disk I/O finishes outside DB write locks.
- **Schema index & mtime column:** Migration [0007_scanner_perf_and_indexes.sql](file:///d:/harmonia/server/migrations/0007_scanner_perf_and_indexes.sql) adds `idx_tracks_file_path` on `tracks(file_path)` and `file_mtime` (`INTEGER NOT NULL DEFAULT 0`) to preserve track IDs while skipping unchanged `(file_size, file_mtime)` files on subsequent scans in a single bulk query.

---

## 4. Filesystem Watcher & Configuration (`storage/watcher.rs`, `config.rs`)

- **Event filtering & coalescing:** Ignores `EventKind::Access(_)` read events and excluded paths; coalesces bursts of audio file creates/modifies over a configurable sliding quiet window (`watcher_debounce_ms`, default `2000 ms`).
- **Incomplete/locked copy protection:** [`filter_stable_candidates`](file:///d:/harmonia/server/src/storage/scanner.rs) detects 0-byte files, growing recently modified files (`120 ms` batch re-check), and Windows `ERROR_SHARING_VIOLATION` locks, returning them in `ScanOutcome.unstable_paths`. [`watcher.rs`](file:///d:/harmonia/server/src/storage/watcher.rs) schedules automatic delayed retries (`watcher_retry_delay_ms`, default `3000 ms`) while file sizes continue advancing.
- **No duplicate sync spam:** `library.updated` WebSocket events and revision bumps occur only when `ScanResult::has_changes()` is true. Unchanged background or manual rescans update `last_scan` quietly.
- **Optional `[scanner]` configuration:** All tuning parameters in [`Config`](file:///d:/harmonia/server/src/config.rs) (`concurrency = 3`, `batch_size = 100`, `debounce_ms = 2000`, `retry_delay_ms = 3000`, `recovery_interval_secs = 1800`) default safely when `[scanner]` is omitted from `config.toml`.
