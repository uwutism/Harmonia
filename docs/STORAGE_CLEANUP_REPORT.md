# HARMONIA — STORAGE CLEANUP REPORT

- **Final Status:** **`CLEANUP COMPLETE WITH PRESERVED UNCERTAIN ITEMS`**
- **Audit Report Reference:** `F:\Harmonia\docs\STORAGE_AUDIT_BEFORE_CLEANUP.md`
- **Cleanup Executed:** 2026-12-11 00:13:28 +07:00 (28.5 s)
- **Verification Completed:** 2026-12-11 00:14:28 +07:00
- **Workspace Root:** `F:\Harmonia`
- **Source Code / Application Behavior Modified:** **None**

---

## 1. Before vs. After Summary

| Metric | Before Cleanup | After Cleanup | Delta / Change |
|---|---:|---:|---:|
| **Workspace Logical Size (no reparse)** | **168.151 GB** (`180,550,557,015` B) | **26.828 GB** (`28,806,794,957` B) | **-141.322 GB** (`-151,743,762,058` B net) |
| **Gross Deleted Size** | — | — | **141.322 GB** (`151,743,800,666` B) |
| **Workspace Percentage Reduction** | — | — | **84.04%** |
| **Total Files (no reparse)** | 144,337 | 14,042 | **-130,295** net (`130,296` deleted, `+1` audit report) |
| **Volume `F:` Used Space** | 229.907 GB (`246,860,656,640` B) | 95.335 GB (`102,364,983,296` B) | **-134.573 GB** (`-144,495,673,344` B) |
| **Volume `F:` Free Space** | **7.787 GB** (`8,361,689,088` B) | **142.360 GB** (`152,857,362,432` B) | **+134.573 GB** (`+144,495,673,344` B) |
| **Protected SHA-256 Mismatches** | 0 / 8 | **0 / 8** | **PASS (`SHA256_MISMATCH=0`)** |
| **Missing Required Source/Config Paths** | 0 / 26 | **0 / 26** | **PASS (`MISSING_REQUIRED_PATHS=0`)** |

> [!NOTE]
> The difference between logical deleted file size (`141.322 GB`) and physical Volume `F:` free-space gain (`+134.573 GB`) reflects NTFS hardlinks/deduplicated blocks/sparse allocation inside Cargo build directories (Cargo frequently hardlinks identical binaries between `target\debug\` and `target\debug\build\...\out\`).

---

## 2. Space Recovered by Category

| Category | Targets Deleted | Files Deleted | Space Reclaimed | Share of Reclaimed |
|---|---:|---:|---:|---:|
| **Rust Workspace Cargo Target (`F:\Harmonia\target`)** | 1 | 62,673 | **60.809 GB** (`65,293,232,998` B) | 43.03% |
| **Android Rust Crate Cargo Target (`F:\Harmonia\android\target`)** | 1 | 22,885 | **48.003 GB** (`51,542,629,538` B) | 33.97% |
| **Historical Skia POC Cargo Caches (`builded_by_qwen\{SkiaPOC,Desktop_Skia}`)** | 4 | 36,830 | **20.825 GB** (`22,360,161,365` B) | 14.74% |
| **Android Gradle Build Intermediates & Local Cache** | 2 | 1,891 | **6.102 GB** (`6,552,031,490` B) | 4.32% |
| **Stale Android NDK Cargo Staging Cache (`target-staged-android-ndk`)** | 1 | 6,017 | **5.584 GB** (`5,995,745,275` B) | 3.95% |
| **Total Reclaimed** | **9** | **130,296** | **141.322 GB** (`151,743,800,666` B) | **100.00%** |

---

## 3. Exact Deleted Paths Log

Every target below was verified prior to deletion against an explicit protected-path deny-list and recursively checked to contain **zero** NTFS reparse points / junctions:

| # | Exact Absolute Path Deleted | Size Reclaimed | Bytes | Files | Time | Status |
|---:|---|---:|---:|---:|---:|---|
| 1 | `F:\Harmonia\target` | 60.809 GB | 65,293,232,998 | 62,673 | 7.1 s | DELETED |
| 2 | `F:\Harmonia\android\target` | 48.003 GB | 51,542,629,538 | 22,885 | 3.0 s | DELETED |
| 3 | `F:\Harmonia\builded_by_qwen\SkiaPOC\debug` | 8.714 GB | 9,356,801,643 | 15,097 | 2.0 s | DELETED |
| 4 | `F:\Harmonia\builded_by_qwen\SkiaPOC\release\build` | 2.154 GB | 2,312,964,095 | 5,885 | 1.0 s | DELETED |
| 5 | `F:\Harmonia\builded_by_qwen\Desktop_Skia\debug` | 7.800 GB | 8,375,159,226 | 9,963 | 1.0 s | DELETED |
| 6 | `F:\Harmonia\builded_by_qwen\Desktop_Skia\release\build` | 2.156 GB | 2,315,236,401 | 5,885 | 1.0 s | DELETED |
| 7 | `F:\Harmonia\android\app\build` | 6.100 GB | 6,550,028,920 | 1,877 | 1.0 s | DELETED |
| 8 | `F:\Harmonia\target-staged-android-ndk` | 5.584 GB | 5,995,745,275 | 6,017 | 1.0 s | DELETED |
| 9 | `F:\Harmonia\android\.gradle` | 1.91 MB | 2,002,570 | 14 | 1.0 s | DELETED |

---

## 4. Protected Directories & Source Trees Verified Intact

| Protected Directory / Resource | Before (Bytes / Files) | After (Bytes / Files) | Integrity Status |
|---|---:|---:|---|
| `F:\Harmonia\music` → `D:\harmonia\music` | Junction (`50` top-level entries in target) | Junction (`50` top-level entries in target) | **INTACT (UNTOUCHED)** |
| `F:\Harmonia\target-staged` | 18,177,652,767 B / 12,775 files | 18,177,652,767 B / 12,775 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\backuped_01.12` | 4,024,863,203 B / 714 files | 4,024,863,203 B / 714 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\builded_by_gemi_08.12` | 1,652,369,569 B / 31 files | 1,652,369,569 B / 31 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\desktop` | 1,218,667,709 B / 176 files | 1,218,667,709 B / 176 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\logs` (`server\config.toml` `logs_dir`) | 13,602,626 B / 18 files | 13,602,626 B / 18 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\cache` (`server\config.toml` `cache_dir`) | 9,096,301 B / 57 files | 9,096,301 B / 57 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\data` (`harmonia.db` + `-shm`/`-wal`) | 1,114,168 B / 3 files | 1,114,168 B / 3 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\server` (`src/`, `tests/`, `migrations/`, `config.toml`) | 667,902 B / 49 files | 667,902 B / 49 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\backups` | 609,284 B / 6 files | 609,284 B / 6 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\backuped_30.11.2026` | 415,649 B / 5 files | 415,649 B / 5 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\shared` | 162,065 B / 12 files | 162,065 B / 12 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\Cargo.toml` & `F:\Harmonia\Cargo.lock` | 202,750 B / 2 files | 202,750 B / 2 files | **INTACT (EXACT MATCH)** |
| `F:\Harmonia\android` source, Gradle wrapper, `local.properties`, `Cargo.toml`/`Cargo.lock` | All 26 required paths verified | All 26 required paths verified | **INTACT (`MISSING=0`)** |

---

## 5. SHA-256 Verification of Final Editions & Production Files

All 8 baseline protected binaries and production data files were re-hashed after cleanup:

| Protected Artifact | Size (Bytes) | Post-Cleanup SHA-256 | Result |
|---|---:|---|---|
| `F:\Harmonia\target-staged\debug\harmonia.exe` | 11,185,152 | `E0CE1C0653801A13F77C86C8E47C4BAFD8BCEA3A35AF1D4BA487C14CE633FA2C` | **MATCH** |
| `F:\Harmonia\data\harmonia.db` | 1,077,248 | `90209BD99747492878225321B8B7297002538AB05641E5849A35279D39072330` | **MATCH** |
| `F:\Harmonia\server\config.toml` | 1,004 | `5F5B6BB5A31527546946BFD6ECECB96B4178F9BDCFC22DA25F72CD07385EC037` | **MATCH** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Server\Desktop\harmonia-desktop.exe` | 62,874,624 | `3410A6F6BF9A5626012459E4A2F402623265B3F97DECDB3074CBE393B0BEF67D` | **MATCH** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Lite\Desktop\harmonia-desktop.exe` | 53,039,104 | `D86511A2549F28983226A1D3A4325712AF12134DFB05BF89D525AE908491BE2A` | **MATCH** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Desktop Client\Desktop\harmonia-desktop.exe` | 52,340,224 | `E73CABE82C1C2D252DC0DC70271C555A7BC91E8A195780526DDD9B20AA16A8F5` | **MATCH** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Lite\Android\harmonia-android-lite-debug.apk` | 156,484,683 | `D203E2825F247709E62D881B25923B6676D3601A993528134F28C266ECE6C440` | **MATCH** |
| `F:\Harmonia\builded_by_gemi_08.12\Harmonia Android Full\Android\harmonia-android-debug.apk` | 154,446,263 | `E175252D939EA34933914F6E30AAA95DDBF41E663196628E5055ED334C566F37` | **MATCH** |

- **Total Mismatches:** `0` (`SHA256_MISMATCH=0`)

---

## 6. Remaining Top-Level Directory Sizes (26.828 GB Total)

| Directory / File | Size | Files | Role |
|---|---:|---:|---|
| `F:\Harmonia\target-staged` | 16.929 GB | 12,775 | Protected staged production target (`harmonia.exe`) |
| `F:\Harmonia\backuped_01.12` | 3.748 GB | 714 | Protected historical & Stage 5 backups |
| `F:\Harmonia\android` | 2.633 GB | 84 | Android source + Gradle scripts + prebuilt `jniLibs/*.so` (2.631 GB) |
| `F:\Harmonia\builded_by_gemi_08.12` | 1.539 GB | 31 | Protected 5 final editions + Stage 5A–5D & CellularStreamingOfflineFix builds |
| `F:\Harmonia\desktop` | 1.135 GB | 176 | Desktop source + Nov 25 UI audit screenshots (`desktop\docs\screenshots`, 1.134 GB) |
| `F:\Harmonia\builded_by_qwen` | 576.41 MB | 20 | Preserved historical Dec 1–4 standalone executables/APKs (Cargo caches removed) |
| `F:\Harmonia\builded_by_gem` | 203.82 MB | 2 | Preserved historical Dec 1 Android APK & Desktop executable |
| `F:\Harmonia\docs` | 59.23 MB | 76 | Architecture, Stage 1–5 & storage reports + Android screenshots |
| `F:\Harmonia\logs` | 12.97 MB | 18 | Server `logs_dir` & baseline test / ADB diagnostic logs |
| `F:\Harmonia\cache` | 8.67 MB | 57 | Production artwork cache |
| `F:\Harmonia\data` | 1.06 MB | 3 | Production SQLite database (`harmonia.db`) |
| Remaining source/config/backups (`server`, `backups`, `backuped_30.11.2026`, `shared`, `.agents`, `Cargo.*`) | 2.02 MB | 75 | Source code, lockfiles, small backups |

---

## 7. Remaining Largest 25 Files in `F:\Harmonia`

| # | Size | Modified | Path | Reason Retained |
|---:|---:|---|---|---|
| 1 | 617.87 MB | 2026-12-10 06:53 | `F:\Harmonia\android\app\src\full\jniLibs\arm64-v8a\libharmonia_android.so` | Prebuilt Android Full native lib (`CONDITIONAL`) |
| 2 | 603.98 MB | 2026-11-27 08:16 | `F:\Harmonia\target-staged\debug\build\harmonia-desktop\c27824fc00684ade\out\harmonia_desktop.exe` | Inside `PROTECTED` `target-staged` |
| 3 | 598.62 MB | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\build\harmonia-desktop\f58240136fbbaf8d\out\harmonia_desktop.exe` | Inside `PROTECTED` `target-staged` |
| 4 | 598.62 MB | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\harmonia-desktop.exe` | Inside `PROTECTED` `target-staged` |
| 5 | 548.43 MB | 2026-11-30 22:22 | `F:\Harmonia\target-staged\debug\build\harmonia-desktop\fa56dd65983cfe0e\out\harmonia_desktop-fa56dd65983cfe0e.exe` | Inside `PROTECTED` `target-staged` |
| 6 | 548.25 MB | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\b1272b01208ab597\out\android_core_tests-b1272b01208ab597.exe` | Inside `PROTECTED` `target-staged` |
| 7 | 535.34 MB | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\harmonia-android-preview.exe` | Inside `PROTECTED` `target-staged` |
| 8 | 535.34 MB | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\158ed31196f579ce\out\harmonia_android_preview.exe` | Inside `PROTECTED` `target-staged` |
| 9 | 531.18 MB | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\6181c4f04d7a2a11\out\harmonia_android.dll` | Inside `PROTECTED` `target-staged` |
| 10 | 525.46 MB | 2026-12-08 10:48 | `F:\Harmonia\android\app\src\lite\jniLibs\x86_64\libharmonia_android.so` | Prebuilt Android Lite native lib (`CONDITIONAL`) |
| 11 | 521.11 MB | 2026-12-08 10:47 | `F:\Harmonia\android\app\src\lite\jniLibs\arm64-v8a\libharmonia_android.so` | Prebuilt Android Lite native lib (`CONDITIONAL`) |
| 12 | 517.40 MB | 2026-12-08 01:38 | `F:\Harmonia\android\app\src\main\jniLibs\x86_64\libharmonia_android.so` | Unused legacy `.so` inside `src/` (`CONDITIONAL`) |
| 13 | 512.49 MB | 2026-12-08 01:36 | `F:\Harmonia\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so` | Unused legacy `.so` inside `src/` (`CONDITIONAL`) |
| 14 | 461.10 MB | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\b6b35accdfd947e8\out\harmonia_android-b6b35accdfd947e8.exe` | Inside `PROTECTED` `target-staged` |
| 15 | 450.42 MB | 2026-12-02 15:34 | `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\android\app\src\main\jniLibs\x86_64\libharmonia_android.so` | Inside `PROTECTED` `backuped_01.12` |
| 16 | 445.53 MB | 2026-12-02 15:33 | `F:\Harmonia\backuped_01.12\android_ui_redesign_20261204_165616\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so` | Inside `PROTECTED` `backuped_01.12` |
| 17 | 398.44 MB | 2026-12-01 22:22 | `F:\Harmonia\backuped_01.12\stage3_completion_20261202_143309\android\app\src\main\jniLibs\x86_64\libharmonia_android.so` | Inside `PROTECTED` `backuped_01.12` |
| 18 | 393.33 MB | 2026-12-01 22:21 | `F:\Harmonia\backuped_01.12\stage3_completion_20261202_143309\android\app\src\main\jniLibs\arm64-v8a\libharmonia_android.so` | Inside `PROTECTED` `backuped_01.12` |
| 19 | 271.56 MB | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\build\harmonia-desktop\a1d382b2365882f0\out\liquid_glass_proof.exe` | Inside `PROTECTED` `target-staged` |
| 20 | 271.56 MB | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\examples\liquid_glass_proof.exe` | Inside `PROTECTED` `target-staged` |
| 21 | 261.35 MB | 2026-12-01 00:08 | `F:\Harmonia\target-staged\debug\build\harmonia-android\6181c4f04d7a2a11\out\libharmonia_android.rlib` | Inside `PROTECTED` `target-staged` |
| 22 | 240.63 MB | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\incremental\harmonia_desktop-1rwxrjvry0luf\...\dep-graph.bin` | Inside `PROTECTED` `target-staged` |
| 23 | 238.47 MB | 2026-11-27 08:16 | `F:\Harmonia\target-staged\debug\incremental\harmonia_desktop-2jiscnj8f1va0\...\dep-graph.bin` | Inside `PROTECTED` `target-staged` |
| 24 | 226.13 MB | 2026-11-30 22:21 | `F:\Harmonia\target-staged\debug\incremental\harmonia_desktop-335f6abc2qrng\...\dep-graph.bin` | Inside `PROTECTED` `target-staged` |
| 25 | 204.61 MB | 2026-11-27 08:15 | `F:\Harmonia\backuped_01.12\server_update_20261208_011407\harmonia.exe` | Inside `PROTECTED` `backuped_01.12` |

---

## 8. Deliberately Preserved Uncertain Items & Future Cleanup Opportunities

The following items were **deliberately preserved** because they either reside inside protected directories, inside `src/` trees, or represent historical builds/documentation requiring explicit user approval:

1. **`F:\Harmonia\target-staged\debug\{build,incremental,examples}` (~15.8 GB inside protected `target-staged`):**
   - `F:\Harmonia\target-staged` is explicitly protected because `target-staged\debug\harmonia.exe` (`11.19 MB`) is the production server executable. Over `15.8 GB` of `target-staged` consists of Nov 27–Dec 1 Cargo intermediate `build/` and `incremental/` folders plus unused desktop/android debug binaries. If you later approve trimming only `target-staged\debug\{build,incremental,examples}` while leaving `target-staged\debug\harmonia.exe` untouched, another ~15.8 GB can be reclaimed.
2. **`F:\Harmonia\android\app\src\main\jniLibs` (`1.006 GB`, 2 `.so` files):**
   - Explicitly excluded from Gradle builds by `android\app\build.gradle.kts:131` (`jniLibs.setSrcDirs(emptyList<String>())`), superseded by `src/full/jniLibs` and `src/lite/jniLibs`. Preserved only to avoid deleting anything inside `app/src/`.
3. **`F:\Harmonia\android\app\src\full\jniLibs` (`617.87 MB`) & `src\lite\jniLibs` (`1.022 GB`):**
   - Regenerable via `cargo ndk`, preserved so `./gradlew -Pharmonia.skipCargoNdk=true` works immediately without recompiling Rust NDK binaries.
4. **`F:\Harmonia\desktop\docs\screenshots` (`1.134 GB`, 127 PNGs):**
   - Nov 25 UI audit screenshots (~9–18 MB uncompressed-style PNGs). Preserved as documentation artifacts; could be archived or losslessly compressed.
5. **Historical builds in `F:\Harmonia\builded_by_qwen` (`576.41 MB` remaining) & `F:\Harmonia\builded_by_gem` (`203.82 MB`):**
   - Preserved standalone historical APKs/EXEs from Dec 1–4 after stripping `20.825 GB` of Cargo build caches from `SkiaPOC` and `Desktop_Skia`.
6. **Exact SHA-256 duplicates inside `F:\Harmonia\builded_by_gemi_08.12` (`207.88 MB` across 3 files):**
   - `builded_by_gemi_08.12\Android\harmonia-android-debug.apk` (`147.29 MB`) = exact SHA-256 copy of `Harmonia Android Full\Android\harmonia-android-debug.apk`.
   - `builded_by_gemi_08.12\Desktop\harmonia-desktop.exe` (`49.92 MB`) = exact SHA-256 copy of `Harmonia Desktop Client\Desktop\harmonia-desktop.exe`.
   - `builded_by_gemi_08.12\Server\harmonia.exe` (`10.67 MB`) = exact SHA-256 copy of `target-staged\debug\harmonia.exe`.
   - Preserved untouched to maintain legacy folder layout compatibility.
