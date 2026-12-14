# Harmonia — Scanner & Import Performance Benchmark Report

**Date:** 2026-11-27  
**Project Root:** `D:\harmonia`  
**Benchmark Harness:** [server/tests/scanner_benchmark.rs](file:///d:/harmonia/server/tests/scanner_benchmark.rs)

---

## 1. Test Environment & Dataset

- **Storage Hardware:** `D:\` partition on physical SATA HDD **`TOSHIBA HDWD110`** (`MediaType=HDD`, `BusType=SATA`, `~532.9 GiB` free).
- **Synthetic Benchmark Dataset:**
  - `300` audio files (`102.035 MiB` total on `D:\harmonia\_bench_tmp`), cleaned up automatically after measurement.
  - Mix: `180` tagged MP3s (`~450 KB` each, mix of Xing VBR headers and headerless VBR + embedded `24 KB` JPEG cover art), `90` FLACs (`~280 KB` each, Vorbis comments + `PICTURE`), `30` tagless PCM WAVs, plus `90` non-audio files (`cover.jpg`, `notes.txt`, `album.cue`).
  - Layout: `10` artists, `30` albums, nested across `2` to `6` directory levels (`Artist/Album`, `Collection/Genre/Artist/Album`, `Library/Lossless/Artist/1. Albums/Album/Disc 1`, `Archives/Genre/Artist/Album`).
- **Methodology:** Before measurements ran unmodified against baseline server code using `SqlitePool::connect` (SQLite `DELETE` journal mode, unbatched autocommit writes, single-task async filesystem + extraction execution). After measurements ran identically on the optimized scanner + `database::connect_pool` (WAL mode, `NORMAL` sync, `10s` busy timeout, bounded `spawn_blocking` `concurrency=3`, `batch_size=100`, streaming MP3 probe, deduplicated cover writes, `(file_size, modified_ns)` skip).

---

## 2. Before vs. After Results (300 Nested Tracks on HDD `D:\`)

| Metric | Before (Baseline) | After (Optimized) | Improvement |
|---|---:|---:|---|
| **Cold Initial Scan Duration** | `157,919.178 ms` (`157.92 s`) | **`204.610 ms`** (`0.205 s`) | **`771.8x` faster** |
| **Cold Import Throughput** | `1.900 files/sec` | **`1,466.207 files/sec`** | **`+77,068%`** |
| **Warm Unchanged Rescan Duration** | `73.926 ms` | **`14.416 ms`** | **`5.1x` faster** |
| **Warm Rescan Throughput** | `4,058.118 files/sec` | **`20,809.633 files/sec`** | **`5.1x` faster** |
| **Cold Scan SQL Operations / Txs** | `31` slow (`>1s`) queries logged; unbatched per-track autocommit txs | **`19` SQL queries / `3` txs** | Batched `~100` tracks/tx |
| **Warm Rescan SQL Queries / Txs** | `300+` unindexed per-file `SELECT`s | **`1` query / `0` txs** | `O(1)` delta check |
| **Concurrent API Errors During Scan** | **`13 / 36` (`36.1%`) HTTP 500 `database is locked`** | **`0 / 8` (`0.0%`)** | **Lock errors eliminated** |
| **Concurrent API `P50` Latency** | `3,516.253 ms` | **`0.833 ms`** | **`4,221x` lower latency** |
| **Concurrent API `P95` Latency** | `8,488.190 ms` | **`13.898 ms`** | **`610.7x` lower latency** |
| **Concurrent API `Max` Latency** | `14,405.639 ms` | **`13.898 ms`** | **`1,036.5x` lower latency** |
| **Peak Working Set RAM** | `31.012 MB` | **`24.230 MB`** | **`-21.9%` peak RAM** |
| **Resolved Entity Accuracy** | `31` albums / `11` artists (30 WAVs dumped in `Unknown`) | **`30` albums / `10` artists** | **Zero `Unknown` misgrouping** |

### Micro-Phase Baseline Breakdown (`300` files, `102.035 MiB`)
- Directory enumeration (`walk`): `10.508 ms` (Before) vs `8.959 ms` (After)
- File `stat` metadata: `3.730 ms` (Before) vs `3.348 ms` (After)
- Tag/audio extraction (`extract`): `128.298 ms` (Before) vs `92.303 ms` (After; no redundant full-file MP3 `read_to_end` on Xing MP3s + skipped redundant cover parsing)
- Unbatched SQLite `DELETE`-mode per-track autocommit `fsync` overhead accounted for `>99%` (`~157.5 s`) of total baseline cold-scan duration and triggered `36.1%` concurrent API failures.

---

## 3. HDD Concurrency Sweep (`300` Tracks, Fresh Isolated DBs)

Measured sequentially across isolated SQLite databases over the same HDD dataset (`120 ms` batch stability wait omitted on already-aged files):

| Worker Concurrency | Cold Scan Time | Throughput |
|---:|---:|---:|
| `concurrency = 1` | `272.209 ms` | `1,102.094 files/sec` |
| `concurrency = 2` | `231.781 ms` | `1,294.323 files/sec` |
| `concurrency = 3` (Default) | `84.031 ms` | `3,570.098 files/sec` |
| `concurrency = 4` | `77.965 ms` | `3,847.885 files/sec` |
| `concurrency = 8` | `76.612 ms` | `3,915.825 files/sec` |

`concurrency = 3` captures the knee of the speedup curve (`3.24x` over single-threaded `concurrency = 1`) while avoiding excessive seek-queue contention on spinning SATA HDD platters when cold OS page caches miss on multi-gigabyte imports. Tunable via `[scanner].concurrency` in `config.toml`.
