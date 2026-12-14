# HARMONIA — STORAGE AUDIT BEFORE CLEANUP

- **Audit Timestamp:** 2026-12-11 00:09:15 +07:00
- **Workspace Root:** `F:\Harmonia`
- **Phase:** Phase 1 — Read-Only Audit (Zero deletions performed)
- **Scan Method:** Single-pass .NET `DirectoryInfo.EnumerateDirectories` / `EnumerateFiles` with `FileAttributes.ReparsePoint` strictly skipped (0 access errors, elapsed 19.39 s).

---

## 1. Executive Summary & Workspace Total Size

| Metric | Measured Value |
|---|---|
| **Total `F:\Harmonia` Size (excluding reparse points)** | **168.151 GB** (`180,550,557,015` bytes) |
| **Total Files (excluding reparse points)** | **144,337** files |
| **Volume `F:` Used / Free / Total** | `229.907 GB` used / **`7.787 GB` free** / `237.694 GB` total |
| **Reparse Points / Junctions Found (entire tree)** | 1: `F:\Harmonia\music` → `Junction` → `D:\harmonia\music` |
| **Active Harmonia Processes** | **None** (`harmonia.exe`, `harmonia-desktop.exe`, `cargo`, `rustc`, `gradle`, `ffmpeg` not running) |
| **Git Repository in `F:\Harmonia`** | No `.git` directory present in `F:\Harmonia` |
| **Estimated Safe Reclaimable Space (`SAFE` tier)** | **141.322 GB** (`151,743,800,565` bytes, **84.0%** of workspace) |
| **Projected Post-Cleanup Workspace Size** | **~26.829 GB** (`~28,806,756,450` bytes) |
| **Projected Post-Cleanup Volume `F:` Free Space** | **~149.109 GB** free |

### Safety Findings

1. **`F:\Harmonia\music` is an NTFS Directory Junction pointing to `D:\harmonia\music`.** No other junctions or symbolic links exist anywhere inside `F:\Harmonia`. All scanning and cleanup logic explicitly avoids reparse points and never touches `F:\Harmonia\music` or `D:\harmonia\music`.
2. **Production Server Configuration (`F:\Harmonia\server\config.toml`)** points to:
   - `music_dir = "F:/Harmonia/music"`
   - `data_dir = "F:/Harmonia/data"`
   - `cache_dir = "F:/Harmonia/cache"`
   - `logs_dir = "F:/Harmonia/logs"`
   - `database.path = "F:/Harmonia/data/harmonia.db"`
   All five directories are classified **PROTECTED** and excluded from deletion.
3. **Why the workspace grew to 168.151 GB:**
   - **60.809 GB** in standard Cargo workspace build output `F:\Harmonia\target` (debug builds, incremental `dep-graph.bin`/`query-cache.bin`, multiple historical `.pdb` / `.exe` / `.rlib` artifacts).
   - **48.003 GB** in Android Rust crate Cargo output `F:\Harmonia\android\target` (host test executables ~850–871 MB each, `aarch64-linux-android` & `x86_64-linux-android` `.rlib` up to 943 MB, `.so` up to 618 MB, and incremental caches).
   - **20.825 GB** in stale Dec 4 Cargo target caches left inside `F:\Harmonia\builded_by_qwen\SkiaPOC` and `F:\Harmonia\builded_by_qwen\Desktop_Skia` (both carry `CACHEDIR.TAG` because `CARGO_TARGET_DIR` was directed there during early Skia POC builds).
   - **16.929 GB** in `F:\Harmonia\target-staged` (**PROTECTED** — contains production server executable `target-staged\debug\harmonia.exe`).
   - **6.100 GB** in Android Gradle module build intermediates `F:\Harmonia\android\app\build` (duplicated merged native/JNI `.so` copies + intermediate APK copies).
   - **5.584 GB** in stale Dec 1 Cargo NDK staging directory `F:\Harmonia\target-staged-android-ndk` (`CACHEDIR.TAG`, unreferenced by any script or config).

---

## 2. Directory-Size Table

### 2.1 Top-Level Entries in `F:\Harmonia`

| Path | Type | Size | Bytes | Files | Origin | Regenerable? | Production Impact | Dev Impact | Classification |
|---|---|---:|---:|---:|---|---|---|---|---|
| `F:\Harmonia\target` | DIR | 60.809 GB | 65,293,232,998 | 62,673 | Generated (Cargo) | Yes (`cargo build`) | None | Next build recompiles | **SAFE** |
| `F:\Harmonia\android` | DIR | 56.738 GB | 60,921,758,887 | 24,860 | Mixed (Src + Build) | Partial (subdirs) | None | Subdir-dependent | **MIXED** (see 2.2) |
| `F:\Harmonia\builded_by_qwen` | DIR | 21.387 GB | 22,964,574,251 | 36,850 | Mixed (Old builds + Cargo caches) | Cargo caches: Yes | None | None | **MIXED** (see 2.2) |
| `F:\Harmonia\target-staged` | DIR | 16.929 GB | 18,177,652,767 | 12,775 | Generated (Staged prod) | Yes, but **PROTECTED** | **HIGH** (`harmonia.exe`) | None | **PROTECTED** |
| `F:\Harmonia\target-staged-android-ndk` | DIR | 5.584 GB | 5,995,745,275 | 6,017 | Generated (Cargo NDK) | Yes (`cargo ndk`) | None | None (unused since Dec 1) | **SAFE** |
| `F:\Harmonia\backuped_01.12` | DIR | 3.748 GB | 4,024,863,203 | 714 | User/Stage Backups | **No** | Rollback safety | Rollback safety | **PROTECTED** |
| `F:\Harmonia\builded_by_gemi_08.12` | DIR | 1.539 GB | 1,652,369,569 | 31 | Final 5 editions + Stage 5 builds | Rebuildable, **PROTECTED** | **HIGH** (final builds) | **HIGH** | **PROTECTED** |
| `F:\Harmonia\desktop` | DIR | 1.135 GB | 1,218,667,709 | 176 | Source + UI Screenshots | Source: No; Screenshots: Partial | None | **HIGH** (source) | **PROTECTED / CONDITIONAL** |
| `F:\Harmonia\builded_by_gem` | DIR | 203.82 MB | 213,719,544 | 2 | Historical Dec 1 build | No exact copy verified | None | Historical reference | **CONDITIONAL (PRESERVE)** |
| `F:\Harmonia\docs` | DIR | 59.20 MB | 62,071,251 | 75 | Technical docs & screenshots | **No** | None | **HIGH** | **PROTECTED** |
| `F:\Harmonia\logs` | DIR | 12.97 MB | 13,602,626 | 18 | Server `logs_dir` & diagnostics | No (historical logs) | Referenced in `config.toml` | Diagnostic history | **PROTECTED** |
| `F:\Harmonia\cache` | DIR | 8.67 MB | 9,096,301 | 57 | Production artwork cache | Regenerated by server | Referenced in `config.toml` | None | **PROTECTED** |
| `F:\Harmonia\data` | DIR | 1.06 MB | 1,114,168 | 3 | Production SQLite DB (`harmonia.db`) | **No** | **CRITICAL** | **CRITICAL** | **PROTECTED** |
| `F:\Harmonia\server` | DIR | 652.25 KB | 667,902 | 49 | Server source + `config.toml` | **No** | **CRITICAL** | **CRITICAL** | **PROTECTED** |
| `F:\Harmonia\backups` | DIR | 595.00 KB | 609,284 | 6 | SQLite backups + test WAVs | **No** | Rollback safety | Rollback safety | **PROTECTED** |
| `F:\Harmonia\backuped_30.11.2026` | DIR | 405.91 KB | 415,649 | 5 | Historical backup | **No** | Rollback safety | Rollback safety | **PROTECTED** |
| `F:\Harmonia\Cargo.lock` | FILE | 197.93 KB | 202,680 | 1 | Workspace lockfile | **No** | None | **CRITICAL** | **PROTECTED** |
| `F:\Harmonia\shared` | DIR | 158.27 KB | 162,065 | 12 | Shared Rust crate source | **No** | None | **CRITICAL** | **PROTECTED** |
| `F:\Harmonia\.agents` | DIR | 30.09 KB | 30,816 | 12 | Workspace agent rules/skills | **No** | None | High | **PROTECTED** |
| `F:\Harmonia\Cargo.toml` | FILE | 70 B | 70 | 1 | Workspace manifest | **No** | None | **CRITICAL** | **PROTECTED** |
| `F:\Harmonia\music` | JUNCTION | 0 B (skipped) | 0 | 0 | Junction → `D:\harmonia\music` | **No (User music library)** | **CRITICAL** | **CRITICAL** | **PROTECTED (DO NOT TRAVERSE)** |

### 2.2 Major Subdirectories (> 500 MB or Key Candidate Regions)

| Subdirectory Path | Size | Bytes | Files | Purpose | Classification |
|---|---:|---:|---:|---|---|
| `F:\Harmonia\target\debug` | 54.374 GB | 58,383,700,158 | 46,198 | Cargo debug build (`build/` 34.061 GB + `incremental/` 18.887 GB) | **SAFE** |
| `F:\Harmonia\target\release` | 6.435 GB | 6,909,531,272 | 16,473 | Cargo release build (`build/` 6.319 GB) | **SAFE** |
| `F:\Harmonia\android\target` | 48.003 GB | 51,542,629,538 | 22,885 | Android Rust Cargo target (`debug/` 30.893 GB, `aarch64` 9.702 GB, `x86_64` 7.407 GB) | **SAFE** |
| `F:\Harmonia\builded_by_qwen\SkiaPOC\debug` | 8.714 GB | 9,356,801,643 | 15,097 | Dec 4 SkiaPOC Cargo debug cache (`build/`, `incremental/`, `examples/`) | **SAFE** |
| `F:\Harmonia\builded_by_qwen\Desktop_Skia\debug` | 7.800 GB | 8,375,159,226 | 9,963 | Dec 4 Desktop_Skia Cargo debug cache (`build/`, `incremental/`, `examples/`) | **SAFE** |
| `F:\Harmonia\android\app\build` | 6.100 GB | 6,550,028,920 | 1,877 | Gradle module build (`intermediates/` 5.663 GB + `outputs/apk/` 442.59 MB) | **SAFE** |
| `F:\Harmonia\target-staged-android-ndk` | 5.584 GB | 5,995,745,275 | 6,017 | Stale Dec 1 Cargo NDK cache (`aarch64` 3.271 GB + host `debug/` 2.313 GB) | **SAFE** |
| `F:\Harmonia\builded_by_qwen\Desktop_Skia\release\build` | 2.156 GB | 2,315,236,401 | 5,885 | Dec 4 Desktop_Skia Cargo release intermediates (preserves `release\harmonia-desktop.exe`) | **SAFE** |
| `F:\Harmonia\builded_by_qwen\SkiaPOC\release\build` | 2.154 GB | 2,312,964,095 | 5,885 | Dec 4 SkiaPOC Cargo release intermediates (preserves `release\harmonia-desktop.exe`) | **SAFE** |
| `F:\Harmonia\android\.gradle` | 1.91 MB | 2,002,570 | 14 | Project-local Gradle build cache metadata | **SAFE** |
| `F:\Harmonia\target-staged\debug` | 16.929 GB | 18,177,651,382 | 12,774 | Staged target containing production `harmonia.exe` | **PROTECTED** |
| `F:\Harmonia\backuped_01.12\stage3_completion_20261202_143309` | 2.048 GB | 2,199,271,386 | 292 | Stage 3 historical backup | **PROTECTED** |
| `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616` | 1.014 GB | 1,088,861,737 | 57 | Android UI redesign historical backup | **PROTECTED** |
| `F:\Harmonia\desktop\docs\screenshots` | 1.134 GB | 1,217,368,708 | 127 | Nov 25 UI audit PNG screenshots (phases 1–4, ~9–18 MB each) | **CONDITIONAL (PRESERVE)** |
| `F:\Harmonia\android\app\src\lite\jniLibs` | 1.022 GB | 1,097,412,728 | 2 | Pre-built Android Lite `.so` libraries (`arm64-v8a` + `x86_64`) | **CONDITIONAL (PRESERVE)** |
| `F:\Harmonia\android\app\src\main\jniLibs` | 1.006 GB | 1,079,913,616 | 2 | Legacy pre-flavor `.so` libs excluded by `build.gradle.kts` (`emptyList`) | **CONDITIONAL (PRESERVE)** |
| `F:\Harmonia\android\app\src\full\jniLibs` | 617.87 MB | 647,887,368 | 1 | Pre-built Android Full `.so` library (`arm64-v8a`) | **CONDITIONAL (PRESERVE)** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android` | 804.49 MB | 843,573,131 | 16 | Final Android Full APK + Stage 5A–5D & CellularStreamingOfflineFix APKs | **PROTECTED** |
| `F:\Harmonia\builded_by_gemi_08.12\Server` | 264.43 MB | 277,270,778 | 7 | Server builds (baseline + Stage 5A/5B/5C + CellularStreamingOfflineFix) | **PROTECTED** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android` | 149.24 MB | 156,485,221 | 3 | Final Android Lite APK + metadata + manifest | **PROTECTED** |
| `F:\Harmonia\builded_by_gemi_08.12\Android` | 147.29 MB | 154,446,263 | 1 | SHA-256 duplicate of `Harmonia Android Full\Android\harmonia-android-debug.apk` | **CONDITIONAL (PRESERVE)** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop` | 59.96 MB | 62,874,624 | 1 | Final Desktop Server executable | **PROTECTED** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop` | 50.58 MB | 53,039,104 | 1 | Final Desktop Lite executable | **PROTECTED** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Client\Desktop` | 49.92 MB | 52,340,224 | 1 | Final Desktop Client executable | **PROTECTED** |
| `F:\Harmonia\builded_by_gemi_08.12\Desktop` | 49.92 MB | 52,340,224 | 1 | SHA-256 duplicate of `Harmonia Desktop Client\Desktop\harmonia-desktop.exe` | **CONDITIONAL (PRESERVE)** |

---

## 3. Largest 100 Files in `F:\Harmonia` (Excluding Reparse Points)

| # | Size | Bytes | Modified | Path | Classification |
|---:|---:|---:|---|---|---|
| 1 | 942.76 MB | 988,558,348 | 2026-12-10 06:53 | `F:\Harmonia\android\target\aarch64-linux-android\debug\build\harmonia-android\24c7cb94ccc2731c\out\libharmonia_android.rlib` | SAFE |
| 2 | 942.76 MB | 988,558,348 | 2026-12-10 06:53 | `F:\Harmonia\android\target\aarch64-linux-android\debug\libharmonia_android.rlib` | SAFE |
| 3 | 871.48 MB | 913,808,428 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\b1272b01208ab597\out\android_core_tests-b1272b01208ab597.exe` | SAFE |
| 4 | 861.65 MB | 903,508,137 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\158ed31196f579ce\out\harmonia_android_preview.exe` | SAFE |
| 5 | 860.18 MB | 901,960,039 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\1470c4cf933508ab\out\android_ui_listview_tests-1470c4cf933508ab.exe` | SAFE |
| 6 | 860.09 MB | 901,868,965 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\50aa50f90aa8c608\out\part_b_download_manager_tests-50aa50f90aa8c608.exe` | SAFE |
| 7 | 858.23 MB | 899,917,684 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\d71d60cc0b632987\out\stage5d_storage_tests-d71d60cc0b632987.exe` | SAFE |
| 8 | 857.16 MB | 898,798,110 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\d12f7ded32cfdb26\out\stage5a_download_tests-d12f7ded32cfdb26.exe` | SAFE |
| 9 | 856.56 MB | 898,168,733 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\b32da04c5c0d6992\out\stage5b_stream_cache_tests-b32da04c5c0d6992.exe` | SAFE |
| 10 | 855.99 MB | 897,569,121 | 2026-12-10 06:47 | `F:\Harmonia\android\target\debug\build\harmonia-android\e1224e6b7ea86fb3\out\stage5c_stream_quality_tests-e1224e6b7ea86fb3.exe` | SAFE |
| 11 | 850.15 MB | 891,446,908 | 2026-12-10 06:46 | `F:\Harmonia\android\target\debug\build\harmonia-android\6181c4f04d7a2a11\out\harmonia_android.dll` | SAFE |
| 12 | 842.09 MB | 882,997,419 | 2026-12-10 06:50 | `F:\Harmonia\android\target\debug\harmonia-android-preview.exe` | SAFE |
| 13 | 842.09 MB | 882,997,419 | 2026-12-10 06:50 | `F:\Harmonia\android\target\debug\build\harmonia-android\9ef33a9ed682d95e\out\harmonia_android_preview.exe` | SAFE |
| 14 | 840.85 MB | 881,699,139 | 2026-12-10 06:50 | `F:\Harmonia\android\target\debug\build\harmonia-android\2facbc60d2e65dd0\out\android_ui_listview_tests-2facbc60d2e65dd0.exe` | SAFE |
| 15 | 838.29 MB | 879,012,899 | 2026-12-10 06:50 | `F:\Harmonia\android\target\debug\build\harmonia-android\16f3a3bdc39c130c\out\lite_integration_tests-16f3a3bdc39c130c.exe` | SAFE |
| 16 | 831.17 MB | 871,550,066 | 2026-12-10 06:49 | `F:\Harmonia\android\target\debug\build\harmonia-android\0ce4d4dcea6eee76\out\harmonia_android.dll` | SAFE |
| 17 | 734.11 MB | 769,775,038 | 2026-12-08 10:44 | `F:\Harmonia\android\target\debug\build\harmonia-android\7ae0b1493a61a68c\out\android_core_tests-7ae0b1493a61a68c.exe` | SAFE |
| 18 | 733.30 MB | 768,917,432 | 2026-12-10 06:46 | `F:\Harmonia\android\target\debug\build\harmonia-android\6181c4f04d7a2a11\out\libharmonia_android.rlib` | SAFE |
| 19 | 706.46 MB | 740,778,960 | 2026-12-10 06:49 | `F:\Harmonia\android\target\debug\build\harmonia-android\0ce4d4dcea6eee76\out\libharmonia_android.rlib` | SAFE |
| 20 | 705.29 MB | 739,552,557 | 2026-12-10 06:46 | `F:\Harmonia\android\target\debug\build\harmonia-android\b6b35accdfd947e8\out\harmonia_android-b6b35accdfd947e8.exe` | SAFE |
| 21 | 701.06 MB | 735,112,334 | 2026-12-08 10:47 | `F:\Harmonia\android\target\aarch64-linux-android\debug\build\harmonia-android\5d5e96a057f17815\out\libharmonia_android.rlib` | SAFE |
| 22 | 699.39 MB | 733,368,320 | 2026-12-08 02:46 | `F:\Harmonia\target\debug\build\harmonia-desktop\2af3d637be153fbf\out\harmonia_desktop.pdb` | SAFE |
| 23 | 699.19 MB | 733,151,048 | 2026-12-10 06:49 | `F:\Harmonia\android\target\debug\build\harmonia-android\79aed1a1965e9267\out\harmonia_android-79aed1a1965e9267.exe` | SAFE |
| 24 | 691.35 MB | 724,935,508 | 2026-12-02 14:35 | `F:\Harmonia\target\debug\build\harmonia-desktop\86d9df43b36df0cd\out\harmonia_desktop-86d9df43b36df0cd.exe` | SAFE |
| 25 | 691.27 MB | 724,854,346 | 2026-12-08 10:48 | `F:\Harmonia\android\target\x86_64-linux-android\debug\build\harmonia-android\27d53e8087457440\out\libharmonia_android.rlib` | SAFE |
| 26 | 691.27 MB | 724,854,346 | 2026-12-08 10:48 | `F:\Harmonia\android\target\x86_64-linux-android\debug\libharmonia_android.rlib` | SAFE |
| 27 | 680.68 MB | 713,739,936 | 2026-12-02 13:40 | `F:\Harmonia\target\debug\build\harmonia-desktop\fa56dd65983cfe0e\out\harmonia_desktop-fa56dd65983cfe0e.exe` | SAFE |
| 28 | 668.96 MB | 701,458,092 | 2026-12-08 01:38 | `F:\Harmonia\android\target\x86_64-linux-android\debug\build\harmonia-android\e14acadeb3d237e1\out\libharmonia_android.rlib` | SAFE |
| 29 | 617.87 MB | 647,887,368 | 2026-12-10 06:53 | `F:\Harmonia\android\target\aarch64-linux-android\debug\libharmonia_android.so` | SAFE |
| 30 | 617.87 MB | 647,887,368 | 2026-12-10 06:53 | `F:\Harmonia\android\app\build\intermediates\merged_native_libs\fullDebug\mergeFullDebugNativeLibs\out\lib\arm64-v8a\libharmonia_android.so` | SAFE |
| 31 | 617.87 MB | 647,887,368 | 2026-12-10 06:53 | `F:\Harmonia\android\target\aarch64-linux-android\debug\build\harmonia-android\24c7cb94ccc2731c\out\libharmonia_android.so` | SAFE |
| 32 | 617.87 MB | 647,887,368 | 2026-12-10 06:53 | `F:\Harmonia\android\app\src\full\jniLibs\arm64-v8a\libharmonia_android.so` | CONDITIONAL (PRESERVE) |
| 33 | 617.87 MB | 647,887,368 | 2026-12-10 06:53 | `F:\Harmonia\android\app\build\intermediates\merged_jni_libs\fullDebug\mergeFullDebugJniLibFolders\out\arm64-v8a\libharmonia_android.so` | SAFE |
| 34 | 616.00 MB | 645,926,853 | 2026-12-02 15:05 | `F:\Harmonia\android\target\debug\build\harmonia-android\e007dc9b62c7c8cf\out\zz_probe_gestures-e007dc9b62c7c8cf.exe` | SAFE |
| 35 | 606.89 MB | 636,366,848 | 2026-12-08 10:23 | `F:\Harmonia\target\debug\build\harmonia-desktop\0067546e1725fcc3\out\harmonia_desktop.pdb` | SAFE |
| 36 | 603.98 MB | 633,320,009 | 2026-11-27 08:16 | `F:\Harmonia\target-staged\debug\build\harmonia-desktop\c27824fc00684ade\out\harmonia_desktop.exe` | PROTECTED |
| 37 | 603.84 MB | 633,171,968 | 2026-12-10 06:29 | `F:\Harmonia\target\debug\harmonia_desktop.pdb` | SAFE |
| 38 | 603.84 MB | 633,171,968 | 2026-12-10 06:29 | `F:\Harmonia\target\debug\build\harmonia-desktop\4d3d6d6411cb6bbf\out\harmonia_desktop.pdb` | SAFE |
| 39 | 598.62 MB | 627,694,112 | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\harmonia-desktop.exe` | PROTECTED |
| 40 | 598.62 MB | 627,694,112 | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\build\harmonia-desktop\f58240136fbbaf8d\out\harmonia_desktop.exe` | PROTECTED |
| 41 | 597.99 MB | 627,042,566 | 2026-11-30 21:03 | `F:\Harmonia\target\debug\build\harmonia-desktop\f58240136fbbaf8d\out\harmonia_desktop.exe` | SAFE |
| 42 | 578.62 MB | 606,727,618 | 2026-12-10 06:53 | `F:\Harmonia\android\target\aarch64-linux-android\debug\incremental\harmonia_android-3b1vkiul4le1u\s-hoxm8stswq-018873i-2mppks131n0b1buwsquq241ms\dep-graph.bin` | SAFE |
| 43 | 578.54 MB | 606,646,221 | 2026-12-10 06:46 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-3k0ohgi1xzt6h\s-hoxm27i9hq-09fwf7i-dv7vynifgncmmiz5x65tq7cmi\dep-graph.bin` | SAFE |
| 44 | 564.76 MB | 592,197,713 | 2026-12-10 06:49 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-2gwgucakk5k9b\s-hoxm4p68ar-1fuww6f-9xtdzqjoycjaqysmfjwhqrz8g\dep-graph.bin` | SAFE |
| 45 | 548.43 MB | 575,068,096 | 2026-11-30 22:22 | `F:\Harmonia\target-staged\debug\build\harmonia-desktop\fa56dd65983cfe0e\out\harmonia_desktop-fa56dd65983cfe0e.exe` | PROTECTED |
| 46 | 548.25 MB | 574,884,574 | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\b1272b01208ab597\out\android_core_tests-b1272b01208ab597.exe` | PROTECTED |
| 47 | 535.34 MB | 561,345,216 | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\158ed31196f579ce\out\harmonia_android_preview.exe` | PROTECTED |
| 48 | 535.34 MB | 561,345,216 | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\harmonia-android-preview.exe` | PROTECTED |
| 49 | 531.18 MB | 556,987,629 | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\6181c4f04d7a2a11\out\harmonia_android.dll` | PROTECTED |
| 50 | 525.46 MB | 550,989,312 | 2026-12-08 10:48 | `F:\Harmonia\android\target\x86_64-linux-android\debug\build\harmonia-android\27d53e8087457440\out\libharmonia_android.so` | SAFE |
| 51 | 525.46 MB | 550,989,312 | 2026-12-08 10:48 | `F:\Harmonia\android\app\build\intermediates\merged_jni_libs\liteDebug\mergeLiteDebugJniLibFolders\out\x86_64\libharmonia_android.so` | SAFE |
| 52 | 525.46 MB | 550,989,312 | 2026-12-08 10:48 | `F:\Harmonia\android\target\x86_64-linux-android\debug\libharmonia_android.so` | SAFE |
| 53 | 525.46 MB | 550,989,312 | 2026-12-08 10:48 | `F:\Harmonia\android\app\src\lite\jniLibs\x86_64\libharmonia_android.so` | CONDITIONAL (PRESERVE) |
| 54 | 525.46 MB | 550,989,312 | 2026-12-08 10:48 | `F:\Harmonia\android\app\build\intermediates\merged_native_libs\liteDebug\mergeLiteDebugNativeLibs\out\lib\x86_64\libharmonia_android.so` | SAFE |
| 55 | 521.11 MB | 546,423,416 | 2026-12-08 10:47 | `F:\Harmonia\android\target\aarch64-linux-android\debug\build\harmonia-android\5d5e96a057f17815\out\libharmonia_android.so` | SAFE |
| 56 | 521.11 MB | 546,423,416 | 2026-12-08 10:47 | `F:\Harmonia\android\app\build\intermediates\merged_jni_libs\liteDebug\mergeLiteDebugJniLibFolders\out\arm64-v8a\libharmonia_android.so` | SAFE |
| 57 | 521.11 MB | 546,423,416 | 2026-12-08 10:47 | `F:\Harmonia\android\app\src\lite\jniLibs\arm64-v8a\libharmonia_android.so` | CONDITIONAL (PRESERVE) |
| 58 | 521.11 MB | 546,423,416 | 2026-12-08 10:48 | `F:\Harmonia\android\app\build\intermediates\merged_native_libs\liteDebug\mergeLiteDebugNativeLibs\out\lib\arm64-v8a\libharmonia_android.so` | SAFE |
| 59 | 518.14 MB | 543,305,367 | 2026-12-10 06:46 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-1xsuws12uitoe\s-hoxm27i7cu-1c61sw2-62ejaac4gjtgd8cv3dxipmpq1\dep-graph.bin` | SAFE |
| 60 | 517.40 MB | 542,531,192 | 2026-12-08 01:38 | `F:\Harmonia\android\app\build\intermediates\merged_jni_libs\debug\mergeDebugJniLibFolders\out\x86_64\libharmonia_android.so` | SAFE |
| 61 | 517.40 MB | 542,531,192 | 2026-12-08 01:38 | `F:\Harmonia\android\target\x86_64-linux-android\debug\build\harmonia-android\e14acadeb3d237e1\out\libharmonia_android.so` | SAFE |
| 62 | 517.40 MB | 542,531,192 | 2026-12-08 01:38 | `F:\Harmonia\android\app\src\main\jniLibs\x86_64\libharmonia_android.so` | CONDITIONAL (PRESERVE) |
| 63 | 517.40 MB | 542,531,192 | 2026-12-08 01:38 | `F:\Harmonia\android\app\build\intermediates\merged_native_libs\debug\mergeDebugNativeLibs\out\lib\x86_64\libharmonia_android.so` | SAFE |
| 64 | 512.49 MB | 537,382,424 | 2026-12-08 01:36 | `F:\Harmonia\android\app\build\intermediates\merged_jni_libs\debug\mergeDebugJniLibFolders\out\arm64-v8a\libharmonia_android.so` | SAFE |
| 65 | 512.49 MB | 537,382,424 | 2026-12-08 01:38 | `F:\Harmonia\android\app\build\intermediates\merged_native_libs\debug\mergeDebugNativeLibs\out\lib\arm64-v8a\libharmonia_android.so` | SAFE |
| 66 | 512.49 MB | 537,382,424 | 2026-12-08 01:36 | `F:\Harmonia\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so` | CONDITIONAL (PRESERVE) |
| 67 | 511.52 MB | 536,371,517 | 2026-12-10 06:49 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-24747ekvpnr53\s-hoxm4p68it-0s0i89l-at8owrm16y4neadm2tirnqwdm\dep-graph.bin` | SAFE |
| 68 | 461.10 MB | 483,496,515 | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\b6b35accdfd947e8\out\harmonia_android-b6b35accdfd947e8.exe` | PROTECTED |
| 69 | 450.42 MB | 472,299,240 | 2026-12-02 15:34 | `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\android\app\src\main\jniLibs\x86_64\libharmonia_android.so` | PROTECTED |
| 70 | 445.53 MB | 467,169,992 | 2026-12-02 15:33 | `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so` | PROTECTED |
| 71 | 437.25 MB | 458,494,534 | 2026-12-08 10:23 | `F:\Harmonia\target\debug\incremental\harmonia_desktop-0cmzpzwxh6bb9\s-hovknalojg-10c6p93-dwvud2x1tgd06igazvwj1dx78\dep-graph.bin` | SAFE |
| 72 | 437.03 MB | 458,264,393 | 2026-12-10 06:29 | `F:\Harmonia\target\debug\incremental\harmonia_desktop-112h53d0ltc8o\s-hoxllr3ulw-01re6m8-4l1stsnhvc0i4p74l15b34svb\dep-graph.bin` | SAFE |
| 73 | 432.38 MB | 453,380,628 | 2026-12-08 02:45 | `F:\Harmonia\target\debug\incremental\harmonia_desktop-1pe6zxlrnis56\s-hov81sfecc-0v6ro48-6gvg6tiwvrqyzxssu6ba5eoxb\dep-graph.bin` | SAFE |
| 74 | 417.26 MB | 437,531,310 | 2026-12-08 10:47 | `F:\Harmonia\android\target\aarch64-linux-android\debug\incremental\harmonia_android-0xwgbdjm2pmcq\s-hovlatjikz-1cjs5ui-3qzypxagz04u18d6dzd2cxvrj\dep-graph.bin` | SAFE |
| 75 | 417.13 MB | 437,395,056 | 2026-12-08 10:48 | `F:\Harmonia\android\target\x86_64-linux-android\debug\incremental\harmonia_android-0j6jccnzwqkz8\s-hovlcamziv-010z8vk-8dxx3grbhfjxvycqbtpacgqok\dep-graph.bin` | SAFE |
| 76 | 414.54 MB | 434,681,111 | 2026-12-10 06:29 | `F:\Harmonia\target\debug\incremental\harmonia_desktop-0g053tqo8qiv4\s-hoxllr3umb-1ja3a4a-0f0ytye98nifd1bqgwkgiv63l\dep-graph.bin` | SAFE |
| 77 | 405.95 MB | 425,667,160 | 2026-12-08 00:28 | `F:\Harmonia\target\debug\incremental\harmonia_desktop-3jmr7i578cnr3\s-hov48nq45e-04ihj3h-dx3dsmza6arujk96ywt2ibboq\dep-graph.bin` | SAFE |
| 78 | 405.39 MB | 425,085,775 | 2026-12-08 01:37 | `F:\Harmonia\android\target\x86_64-linux-android\debug\incremental\harmonia_android-3cl421gjrb4va\s-hov65wjrf5-07j80zq-77dho9nlc26np0dcgi6rrcole\dep-graph.bin` | SAFE |
| 79 | 400.24 MB | 419,680,542 | 2026-12-04 14:35 | `F:\Harmonia\builded_by_qwen\Desktop_Skia\debug\incremental\harmonia_desktop-0g053tqo8qiv4\s-horculxbko-04ab6xa-3xjxmw5y1ni9fssw0jv3e9ooc\dep-graph.bin` | SAFE |
| 80 | 398.44 MB | 417,799,312 | 2026-12-01 22:22 | `F:\Harmonia\backuped_01.12\stage3_completion_20261202_143309\android\app\src\main\jniLibs\x86_64\libharmonia_android.so` | PROTECTED |
| 81 | 398.41 MB | 417,763,328 | 2026-12-04 14:35 | `F:\Harmonia\builded_by_qwen\Desktop_Skia\debug\build\harmonia-desktop\ba5ebeb8b5f7a24c\out\harmonia_desktop-ba5ebeb8b5f7a24c.pdb` | SAFE |
| 82 | 393.33 MB | 412,439,848 | 2026-12-01 22:21 | `F:\Harmonia\backuped_01.12\stage3_completion_20261202_143309\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so` | PROTECTED |
| 83 | 393.21 MB | 412,313,803 | 2026-12-04 09:48 | `F:\Harmonia\builded_by_qwen\SkiaPOC\debug\incremental\harmonia_desktop-0g053tqo8qiv4\s-hor4x03yn6-0bkgtak-0kb7519ahkqsu48532r9kyzzd\dep-graph.bin` | SAFE |
| 84 | 389.15 MB | 408,055,808 | 2026-12-10 06:29 | `F:\Harmonia\target\debug\build\harmonia-desktop\ba5ebeb8b5f7a24c\out\harmonia_desktop-ba5ebeb8b5f7a24c.pdb` | SAFE |
| 85 | 381.41 MB | 399,941,001 | 2026-12-02 14:35 | `F:\Harmonia\target\debug\incremental\harmonia_desktop-2m397wsgwf77e\s-hop5fopnsg-0naokqn-722i8ob1zw13ks2e4w3luofqw\dep-graph.bin` | SAFE |
| 86 | 381.39 MB | 399,916,575 | 2026-12-02 13:39 | `F:\Harmonia\target\debug\incremental\harmonia_desktop-335f6abc2qrng\s-hop3x4pec9-1qubrc7-4ivate9oyqdrku2d3i96k0ile\dep-graph.bin` | SAFE |
| 87 | 381.01 MB | 399,514,216 | 2026-12-01 00:10 | `F:\Harmonia\target-staged-android-ndk\aarch64-linux-android\debug\libharmonia_android.so` | SAFE |
| 88 | 381.01 MB | 399,514,216 | 2026-12-01 00:10 | `F:\Harmonia\target-staged-android-ndk\aarch64-linux-android\debug\build\harmonia-android\24c7cb94ccc2731c\out\libharmonia_android.so` | SAFE |
| 89 | 357.63 MB | 375,005,247 | 2026-12-10 06:53 | `F:\Harmonia\android\target\aarch64-linux-android\debug\incremental\harmonia_android-3b1vkiul4le1u\s-hoxm8stswq-018873i-2mppks131n0b1buwsquq241ms\query-cache.bin` | SAFE |
| 90 | 353.93 MB | 371,122,222 | 2026-12-10 06:38 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-37ock5tsv6f3k\s-hoxlu4lb12-0txjvrb-5t7cyo6hdrybsd8xqg74pcukr\dep-graph.bin` | SAFE |
| 91 | 351.31 MB | 368,378,980 | 2026-12-10 06:46 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-3k0ohgi1xzt6h\s-hoxm27i9hq-09fwf7i-dv7vynifgncmmiz5x65tq7cmi\query-cache.bin` | SAFE |
| 92 | 351.23 MB | 368,288,582 | 2026-12-10 06:39 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-2e43gld9sxl4c\s-hoxluzc0zo-0grmoy0-ccmzwlg8s8tb6grrpz87c25wm\dep-graph.bin` | SAFE |
| 93 | 350.19 MB | 367,202,240 | 2026-12-10 06:49 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-2gwgucakk5k9b\s-hoxm4p68ar-1fuww6f-9xtdzqjoycjaqysmfjwhqrz8g\query-cache.bin` | SAFE |
| 94 | 344.24 MB | 360,958,324 | 2026-12-01 00:10 | `F:\Harmonia\target-staged-android-ndk\aarch64-linux-android\debug\build\harmonia-android\24c7cb94ccc2731c\out\libharmonia_android.rlib` | SAFE |
| 95 | 344.24 MB | 360,958,324 | 2026-12-01 00:10 | `F:\Harmonia\target-staged-android-ndk\aarch64-linux-android\debug\libharmonia_android.rlib` | SAFE |
| 96 | 337.75 MB | 354,152,448 | 2026-12-08 00:28 | `F:\Harmonia\target\debug\build\harmonia-desktop\03bad5f77bea3cee\out\harmonia_desktop-03bad5f77bea3cee.pdb` | SAFE |
| 97 | 331.52 MB | 347,623,424 | 2026-12-04 09:48 | `F:\Harmonia\builded_by_qwen\SkiaPOC\debug\build\harmonia-desktop\ba5ebeb8b5f7a24c\out\harmonia_desktop-ba5ebeb8b5f7a24c.pdb` | SAFE |
| 98 | 330.70 MB | 346,768,146 | 2026-12-10 06:38 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-0tsmsmwb06ieo\s-hoxlu4larx-0nnijah-075w1s99zmuigomp2e95m8ps7\dep-graph.bin` | SAFE |
| 99 | 328.36 MB | 344,305,894 | 2026-12-10 06:39 | `F:\Harmonia\android\target\debug\incremental\harmonia_android-2qwo041tfydkl\s-hoxluzc3nz-07aenwb-3e5aajsdt5o9r645m1kcmmc80\dep-graph.bin` | SAFE |
| 100 | 309.44 MB | 324,469,226 | 2026-12-08 02:45 | `F:\Harmonia\target\debug\build\harmonia\b994bbab101d2ccf\out\libharmonia-b994bbab101d2ccf.rlib` | SAFE |

---

## 4. Cache & Disposable Artifact Classification

| Cache / Artifact Category | Location | Size | Status / Decision |
|---|---|---:|---|
| Workspace Cargo Target (`CACHEDIR.TAG`) | `F:\Harmonia\target` | 60.809 GB | **SAFE — DELETE** |
| Android Crate Cargo Target (`CACHEDIR.TAG`) | `F:\Harmonia\android\target` | 48.003 GB | **SAFE — DELETE** |
| Historical SkiaPOC Cargo Cache (`CACHEDIR.TAG`) | `F:\Harmonia\builded_by_qwen\SkiaPOC\{debug,release\build}` | 10.869 GB | **SAFE — DELETE** (keeps `release\harmonia-desktop.exe`) |
| Historical Desktop_Skia Cargo Cache (`CACHEDIR.TAG`) | `F:\Harmonia\builded_by_qwen\Desktop_Skia\{debug,release\build}` | 9.956 GB | **SAFE — DELETE** (keeps `release\harmonia-desktop.exe`) |
| Android Gradle Module Build Output | `F:\Harmonia\android\app\build` | 6.100 GB | **SAFE — DELETE** |
| Stale Cargo NDK Staging Target (`CACHEDIR.TAG`) | `F:\Harmonia\target-staged-android-ndk` | 5.584 GB | **SAFE — DELETE** |
| Project-Local Gradle Cache | `F:\Harmonia\android\.gradle` | 1.91 MB | **SAFE — DELETE** |
| Staged Production Cargo Target | `F:\Harmonia\target-staged` | 16.929 GB | **PROTECTED — PRESERVE** |
| Production Artwork Cache | `F:\Harmonia\cache` | 8.67 MB | **PROTECTED — PRESERVE** (referenced in `server\config.toml`) |
| Server Logs & Diagnostic Captures | `F:\Harmonia\logs` | 12.97 MB | **PROTECTED — PRESERVE** (referenced in `server\config.toml`) |
| Temp / Fragment / Crash Files (`.tmp`/`.temp`/`.part`/`.dmp`/`.hprof`/`.bak`) | Entire workspace | 0 B (0 files) | None found outside `.log` in `F:\Harmonia\logs` |

---

## 5. Proposed Deletion Plan

### 5.1 `SAFE` — Verified Regenerable Targets Scheduled for Deletion

| # | Exact Absolute Path | Type | Size | Bytes | Files | Reason | Regeneration Method | Risk |
|---:|---|---|---:|---:|---:|---|---|---|
| 1 | `F:\Harmonia\target` | Cargo target dir (`CACHEDIR.TAG`) | 60.809 GB | 65,293,232,998 | 62,673 | Standard workspace build/incremental cache; production uses `target-staged`, no process locks | `cargo build` / `cargo build --release` | Very Low |
| 2 | `F:\Harmonia\android\target` | Cargo target dir (`CACHEDIR.TAG`) | 48.003 GB | 51,542,629,538 | 22,885 | Android crate host tests, `.rlib`, `.so`, and incremental caches; final APKs already in `builded_by_gemi_08.12` | `cargo test` / `cargo ndk` | Very Low |
| 3 | `F:\Harmonia\builded_by_qwen\SkiaPOC\debug` | Cargo debug cache | 8.714 GB | 9,356,801,643 | 15,097 | Dec 4 SkiaPOC Cargo debug intermediates (`CARGO_TARGET_DIR` artifact); `release\harmonia-desktop.exe` preserved | `cargo build` | Very Low |
| 4 | `F:\Harmonia\builded_by_qwen\SkiaPOC\release\build` | Cargo release intermediates | 2.154 GB | 2,312,964,095 | 5,885 | Dec 4 SkiaPOC Cargo release `build/` intermediates; preserves `release\harmonia-desktop.exe` & `.pdb` | `cargo build --release` | Very Low |
| 5 | `F:\Harmonia\builded_by_qwen\Desktop_Skia\debug` | Cargo debug cache | 7.800 GB | 8,375,159,226 | 9,963 | Dec 4 Desktop_Skia Cargo debug intermediates (`CARGO_TARGET_DIR` artifact); `release\harmonia-desktop.exe` preserved | `cargo build` | Very Low |
| 6 | `F:\Harmonia\builded_by_qwen\Desktop_Skia\release\build` | Cargo release intermediates | 2.156 GB | 2,315,236,401 | 5,885 | Dec 4 Desktop_Skia Cargo release `build/` intermediates; preserves `release\harmonia-desktop.exe` & `.pdb` | `cargo build --release` | Very Low |
| 7 | `F:\Harmonia\android\app\build` | Gradle module build dir | 6.100 GB | 6,550,028,920 | 1,877 | Regenerable Gradle DEX, merged native/JNI `.so` duplicates, and intermediate APKs | `./gradlew assembleFullDebug assembleLiteDebug` | Very Low |
| 8 | `F:\Harmonia\target-staged-android-ndk` | Cargo NDK target (`CACHEDIR.TAG`) | 5.584 GB | 5,995,745,275 | 6,017 | Stale Dec 1 Android NDK Cargo target; unreferenced in scripts/configs; distinct from protected `target-staged` | `cargo ndk -t arm64-v8a build` | Very Low |
| 9 | `F:\Harmonia\android\.gradle` | Local Gradle cache | 1.91 MB | 2,002,570 | 14 | Project-local Gradle build cache metadata (global user `~/.gradle` untouched) | Automatic on next `./gradlew` run | Very Low |

- **Total `SAFE` Deletion Recovery:** **141.322 GB** (`151,743,800,565` bytes, `130,296` files)

### 5.2 `CONDITIONAL` — Deliberately Preserved Items (Uncertain / Low-Yield / User-Approval Candidates)

| # | Exact Absolute Path | Size | Files | Reason Preserved | Regeneration / Future Cleanup Option |
|---:|---|---:|---:|---|---|
| 1 | `F:\Harmonia\android\app\src\main\jniLibs` | 1.006 GB | 2 | Located inside `app/src/`; unused by Gradle (`jniLibs.setSrcDirs(emptyList())` in `build.gradle.kts:131`), superseded by `full` & `lite` flavors. Preserved to keep all `src/` trees untouched. | Can be safely removed on explicit user approval (~1.01 GB). |
| 2 | `F:\Harmonia\android\app\src\lite\jniLibs` | 1.022 GB | 2 | Pre-built Lite `.so` libraries required by `./gradlew -Pharmonia.skipCargoNdk=true`. Preserved for fast Gradle builds. | Regenerable via `cargo ndk` (`cargoNdkLiteDebug`). |
| 3 | `F:\Harmonia\android\app\src\full\jniLibs` | 617.87 MB | 1 | Pre-built Full `.so` library required by `./gradlew -Pharmonia.skipCargoNdk=true`. Preserved for fast Gradle builds. | Regenerable via `cargo ndk` (`cargoNdkFullDebug`). |
| 4 | `F:\Harmonia\desktop\docs\screenshots` | 1.134 GB | 127 | Nov 25 UI audit PNG screenshots (~9–18 MB each). Documentation artifact, not a compiler cache. | User could archive or recompress PNGs (~1.13 GB). |
| 5 | `F:\Harmonia\builded_by_qwen\{Android,Android_UI,Desktop,harmonia-desktop.exe}` + `SkiaPOC\release\harmonia-desktop.exe` + `Desktop_Skia\release\harmonia-desktop.exe` | 576.19 MB | 14 | Historical Dec 1–4 standalone builds & `.pdb`s; preserved because they are not duplicated in `builded_by_gemi_08.12`. | User may remove if historical Qwen builds are no longer needed. |
| 6 | `F:\Harmonia\builded_by_gem` | 203.82 MB | 2 | Historical Dec 1 Android APK & Desktop exe; no verified duplicate elsewhere. | User may remove if historical Dec 1 build is no longer needed. |
| 7 | `F:\Harmonia\builded_by_gemi_08.12\Android\harmonia-android-debug.apk` | 147.29 MB | 1 | Exact SHA-256 duplicate (`E175252D...`) of `Harmonia Android Full\Android\harmonia-android-debug.apk`. Preserved to avoid touching legacy distribution directory. | Safe to deduplicate if legacy `Android\` folder is retired. |
| 8 | `F:\Harmonia\builded_by_gemi_08.12\Desktop\harmonia-desktop.exe` | 49.92 MB | 1 | Exact SHA-256 duplicate (`E73CABE8...`) of `Harmonia Desktop Client\Desktop\harmonia-desktop.exe`. Preserved to avoid touching legacy distribution directory. | Safe to deduplicate if legacy `Desktop\` folder is retired. |
| 9 | `F:\Harmonia\builded_by_gemi_08.12\Server\harmonia.exe` | 10.67 MB | 1 | Exact SHA-256 duplicate (`E0CE1C06...`) of `target-staged\debug\harmonia.exe`. Preserved inside `Server\`. | Safe to deduplicate if baseline copy is no longer needed. |

### 5.3 `PROTECTED` — Strictly Preserved Directories & Baseline SHA-256 Hashes

All of the following are strictly protected and will not be modified, moved, renamed, compressed, or deleted:

- `F:\Harmonia\music` (Junction → `D:\harmonia\music`) and `D:\harmonia\music`
- `F:\Harmonia\data\` (production SQLite DB)
- `F:\Harmonia\server\config.toml` and `F:\Harmonia\server\`
- `F:\Harmonia\cache\` (production artwork cache) and `F:\Harmonia\logs\` (production `logs_dir`)
- `F:\Harmonia\target-staged\` (16.929 GB — contains production server executable `harmonia.exe`)
- `F:\Harmonia\backuped_01.12\` (3.748 GB), `F:\Harmonia\backups\`, `F:\Harmonia\backuped_30.11.2026\`
- `F:\Harmonia\builded_by_gemi_08.12\` (all 5 final editions + all Stage 5A–5D & CellularStreamingOfflineFix builds)
- Source code, manifests, lockfiles, Gradle wrapper/config, and documentation (`Cargo.toml`, `Cargo.lock`, `desktop/`, `server/`, `shared/`, `android/{src,ui,tests,scripts,gradle,*.kts,*.properties,Cargo.*}`, `docs/`, `.agents/`).

#### Pre-Cleanup SHA-256 Baseline Manifest

| Protected File | Size (Bytes) | Pre-Cleanup SHA-256 |
|---|---:|---|
| `F:\Harmonia\target-staged\debug\harmonia.exe` | 11,185,152 | `E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C` |
| `F:\Harmonia\data\harmonia.db` | 1,077,248 | `90209BD99747492878225321B8B7297002538AB05641E5849A35279D39072330` |
| `F:\Harmonia\server\config.toml` | 1,004 | `5F5B6BB5A31527546946BFD6ECECB96B4178F9BDCFC22DA25F72CD07385EC037` |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe` | 62,874,624 | `3410A6F6BF9A5626012459E4A2F402623265B3F97DECDB3074CBE393B0BEF67D` |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop\harmonia-desktop.exe` | 53,039,104 | `D86511A2549F28983226A1D3A4325712AF12134DFB05BF89D525AE908491BE2A` |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Client\Desktop\harmonia-desktop.exe` | 52,340,224 | `E73CABE82C1C2D252DC0DC70271C555A7BC91E8A195780526DDD9B20AA16A8F5` |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android\harmonia-android-lite-debug.apk` | 156,484,683 | `D203E2825F247709E62D881B25923B6676D3601A993528134F28C266ECE6C440` |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\harmonia-android-debug.apk` | 154,446,263 | `E175252D939EA34933914F6E30AAA95DDBF41E663196628E5055ED334C566F37` |
