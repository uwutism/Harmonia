# Harmonia — Comprehensive Project Cleanup & Pre-Migration Report

**Date:** 2026-11-27  
**Workspace Root:** `D:\harmonia`  
**Target SSD Destination (not yet migrated):** `F:\Harmonia`

---

## 1. Executive Summary

- **Pre-cleanup project footprint (excl. `D:\harmonia\music\`):** **`48.5938 GB`** (`52,177,162,356` bytes)
- **Immediate post-cleanup footprint (excl. `music/`, before re-running Cargo validation):** **`2.5407 GB`** (`2,728,032,354` bytes — **`46.0531 GB` recovered**)
- **Final post-validation footprint on disk (excl. `music/`):** **`7.6057 GB`** (`8,166,598,922` bytes — **net `-40.9880 GB` / `-84.35%`**)
- **Non-`target/` source + asset footprint (`total excl. music - target/`):** **`1.6007 GB`** (`1,718,773,609` bytes)
- **`D:\harmonia\music\` (preserved & excluded):** **`11.7790 GB`** (`12,647,613,274` bytes across `515` files, untouched)
- **Drive Capacity (`Get-PSDrive`):**
  - `D:` increased from `520.53 GB` free (`293.80 GB` used) to **`558.67 GB` free** (`255.65 GB` used)
  - `F:` measured **`167.85 GB` free** (`69.84 GB` used) post-cleanup (vs `54.43 GB` free at baseline)
  - Migrating all non-music files (`7.6057 GB`, or `1.6007 GB` if excluding `target/`) leaves **`160.24 GB`** free at current `F:` capacity (and would leave **`46.82 GB`** free even at the `54.43 GB` baseline — exceeding the `>= 15 GB` free requirement).
- **Production Continuity:** Both live Harmonia processes (`PID 20484` [`harmonia.exe`](file:///d:/harmonia/target/debug/harmonia.exe) and `PID 8540` [`harmonia-desktop.exe`](file:///d:/harmonia/target/debug/harmonia-desktop.exe)) stayed continuously running throughout cleanup and validation, and `GET /api/v1/health` returned `{"pairing_v3":true,"server_id":"9ca58214-fe67-4323-9dd4-0a2e659e10bd","server_name":"Harmonia (UWUPC)","status":"ok","version":"0.1.0"}`.

---

## 2. Full Project Inventory & Before/After Metrics

| Path | Pre-Cleanup Size | Pre-Cleanup Files | Post-Validation Size | Post-Validation Files | Classification & Status |
|---|---:|---:|---:|---:|---|
| [`target/`](file:///d:/harmonia/target) | `25.8372 GB` (`27,742,491,360` B) | `28,865` | `6.0050 GB` (`6,447,825,313` B) | `10,673` | **Cleaned unlocked caches, rebuilt minimal check/test artifacts during validation** (live `.exe`s untouched) |
| [`android/`](file:///d:/harmonia/android) | `18.4474 GB` (`19,807,737,036` B) | `26,433` | `0.4020 GB` (`431,655,218` B) | `55` | **`android/target/` & `android/app/build/` removed cleanly**; source, Gradle scripts & prebuilt `jniLibs/` kept |
| [`server/`](file:///d:/harmonia/server) | `3.1089 GB` (`3,338,127,035` B) | `6,461` | `0.0004 GB` (`397,427` B) | `39` | **Orphan `server/target/` & `server/Cargo.lock` removed**; source, config & 7 migrations kept |
| [`desktop/`](file:///d:/harmonia/desktop) | `1.1344 GB` (`1,218,016,000` B) | `165` | `1.1344 GB` (`1,218,016,000` B) | `165` | **Preserved** (`desktop/docs/screenshots/` = `1.1338 GB` flagged for optional user review) |
| [`docs/`](file:///d:/harmonia/docs) | `0.0574 GB` (`61,609,674` B) | `51` | `0.0574 GB` (`61,609,674` B)* | `51`* | **Preserved** (`docs/android/screenshots/` = `58.29 MB`; plus this report) |
| [`cache/`](file:///d:/harmonia/cache) | `0.0052 GB` (`5,566,050` B) | `40` | `0.0052 GB` (`5,566,050` B) | `40` | **Protected runtime asset cache** — untouched |
| [`data/`](file:///d:/harmonia/data) | `0.0025 GB` (pre-checkpoint) | `3` | `0.0006 GB` (`622,648` B) | `3` | **Protected live SQLite DB** (`harmonia.db` + `-wal` + `-shm`) — untouched (live WAL checkpointed by running server) |
| [`backups/`](file:///d:/harmonia/backups) | `0.0006 GB` (`609,284` B) | `6` | `0.0006 GB` (`609,284` B) | `6` | **Preserved conservatively** (3 pre-upgrade `.sqlite` backups + 3 `.wav` archives) |
| [`shared/`](file:///d:/harmonia/shared) | `0.0001 GB` (`61,059` B) | `7` | `0.0001 GB` (`61,059` B) | `7` | **Active shared crate** (`futures-util` removed from `Cargo.toml`) |
| [`.agents/`](file:///d:/harmonia/.agents) | `<0.0001 GB` (`30,816` B) | `12` | `<0.0001 GB` (`30,816` B) | `12` | **Workspace rules & skills** — untouched |
| [`Cargo.lock`](file:///d:/harmonia/Cargo.lock) | `<0.0002 GB` (`202,540` B) | `1` | `<0.0002 GB` (`202,523` B) | `1` | **Updated cleanly offline** (`harmonia-shared -> futures-util` edge removed) |
| [`logs/`](file:///d:/harmonia/logs) | `<0.0001 GB` (`2,840` B) | `2` | `<0.0001 GB` (`2,840` B) | `2` | **Active server logs** — untouched |
| [`Cargo.toml`](file:///d:/harmonia/Cargo.toml) | `70` B | `1` | `70` B | `1` | **Workspace manifest** — untouched |
| **Subtotal (Excl. `music/`)** | **`48.5938 GB`** (`52,177,162,356` B) | — | **`7.6057 GB`** (`8,166,598,922` B) | — | **`-40.9880 GB` net (`-84.35%`)** |
| [`music/`](file:///d:/harmonia/music) | `11.7790 GB` (`12,647,613,274` B) | `515` | `11.7790 GB` (`12,647,613,274` B) | `515` | **Protected media library** — untouched & excluded from migration |
| **Total (Incl. `music/`)** | **`60.3728 GB`** (`64,824,775,630` B) | — | **`19.3847 GB`** (`20,814,212,196` B) | — | — |

*\*Directory measurements were captured immediately before writing `docs/PROJECT_CLEANUP_REPORT.md`.*

---

## 3. Removed Artifacts & Rationale

1. **`D:\harmonia\server\target\` — Removed (`3,337,655,752` B / `3.1084 GB`, `6,421` files)**
   - **Evidence:** Last modified `2026-11-24 13:20:22`, predating workspace unification at root [Cargo.toml](file:///d:/harmonia/Cargo.toml). All workspace builds read/write [D:\harmonia\target](file:///d:/harmonia/target), making `server/target/` an obsolete orphan ignored by Cargo.
2. **`D:\harmonia\server\Cargo.lock` — Removed (`73,784` B)**
   - **Evidence:** Last modified `2026-11-24 11:10:41`. Ignored by Cargo because `server` is a member of root `[workspace]`, whose active lockfile is [Cargo.lock](file:///d:/harmonia/Cargo.lock) (`2026-11-26`).
3. **`D:\harmonia\android\target\` — Removed (`18,278,648,315` B / `17.0233 GB` baseline; `25,947` files / `17.4 GiB` removed via `cargo clean`)**
   - **Evidence:** Standalone Rust target directory containing reproducible `debug`, `aarch64-linux-android`, `x86_64-linux-android`, and `release` build caches. Cleaned via `cargo clean --manifest-path D:\harmonia\android\Cargo.toml`.
4. **`D:\harmonia\android\app\build\`, `android\.gradle\`, `android\.kotlin\` — Removed (`1,097,433,486` B / `1.0221 GB` total)**
   - **Evidence:** Reproducible Gradle build intermediates (`app/build/intermediates` `912.26 MiB`, `app/build/outputs/apk/debug/app-debug.apk` `133.09 MiB`, Kotlin/Gradle caches). Default system JDK (`27`) failed `gradle clean`, while offline Gradle configuration was subsequently verified using [android-env.ps1](file:///d:/harmonia/android/scripts/android-env.ps1) + JDK 17 (`C:\Users\alex-\tools\jdk-17.0.20.1+1`).
5. **`D:\harmonia\target\` Reproducible Caches — Cleaned (`27,742,491,360` B pre-clean -> `~960 MB` immediately post-clean -> `6,447,825,313` B post-validation)**
   - **Removed:** `target/debug/incremental`, `target/debug/examples`, `target/debug/deps`, `target/doc`, `target/tmp`, `target/debug/libharmonia.rlib`, `.d` files, and unlocked files in `target/debug/build`.
   - **Preserved intentionally (live process locks):**
     - `D:\harmonia\target\debug\harmonia.exe` (`201,229,563` B, locked by `PID 20484`)
     - `D:\harmonia\target\debug\harmonia-desktop.exe` (`619,682,256` B, locked by `PID 8540`)
     - `D:\harmonia\target\debug\build\harmonia\bf6d80d9bb18a8f6\out\harmonia.exe` (`186,164,467` B, `Access denied` lock held on disk — skipped cleanly)
   - **Post-validation state:** Re-running `cargo check --workspace` and `cargo test -p harmonia --lib --tests --offline --locked` populated `target/debug/build` (`4,633,392,028` B) and `target/debug/incremental` (`993,519,687` B) as clean, active test/check caches.

---

## 4. Dependency & Lockfile Audit

### Workspace & Standalone Manifests Verified
1. [`shared/Cargo.toml`](file:///d:/harmonia/shared/Cargo.toml)
   - **Removed unused dependency:** `futures-util = "0.3.34"` — static scan across all 6 source files in `shared/src/` confirmed `0` references to `futures_util`, `futures`, `Stream`, or `Sink`, and [shared/src/lib.rs](file:///d:/harmonia/shared/src/lib.rs) does not re-export it.
2. [`server/Cargo.toml`](file:///d:/harmonia/server/Cargo.toml)
   - **Removed redundant `[dev-dependencies]`:** `chacha20poly1305 = "0.11.0"`, `hkdf = "0.13.0"`, `sha2 = "0.11"`, `hex = "0.4.3"` — each is already declared identically in `[dependencies]`, which Cargo exposes directly to unit and integration tests.
   - **Retained `[dev-dependencies]`:** `reqwest = { version = "0.12", features = ["json"] }` (used in [`server/tests/integration_tests.rs`](file:///d:/harmonia/server/tests/integration_tests.rs#L2172)) and `x25519-dalek` (enables the test-only `reusable_secrets` feature).
3. [`desktop/Cargo.toml`](file:///d:/harmonia/desktop/Cargo.toml) & [`android/Cargo.toml`](file:///d:/harmonia/android/Cargo.toml)
   - Every declared dependency (`arboard`, `keyring`, `qrcode`, `rodio`, `futures-util`, `tokio-tungstenite`, `symphonia`, `image`, `zeroize`, `ndk-context`, `jni`, etc.) was confirmed actively referenced (`>= 1` source hit or `android-app` feature gate in [`android/src/bridge.rs`](file:///d:/harmonia/android/src/bridge.rs#L114)) — zero dependencies removed.
4. **Lockfile Alignment (`--offline` -> `--locked`):**
   - Refreshed [`Cargo.lock`](file:///d:/harmonia/Cargo.lock) and [`android/Cargo.lock`](file:///d:/harmonia/android/Cargo.lock) offline (`cargo check --offline`).
   - Exact diff verified: ONLY the single `"futures-util"` dependency edge inside package `harmonia-shared` was removed in both lockfiles. Zero crate versions were added, removed, or upgraded, and subsequent `--offline --locked` runs passed across all targets.

---

## 5. Offline Validation Matrix (Post-Cleanup)

| Check | Command Scope | Outcome | Exit Code | Notes |
|---|---|---|---:|---|
| Workspace Formatting | `cargo fmt --all -- --check` | **PASS** | `0` | Clean |
| Android Formatting | `cargo fmt --manifest-path D:\harmonia\android\Cargo.toml --all -- --check` | **PASS** | `0` | Clean |
| Workspace Check | `cargo check --workspace --offline --locked` | **PASS** | `0` | `2m 19s` |
| Shared Crate Check | `cargo check -p harmonia-shared --offline --locked` | **PASS** | `0` | `15.18s` |
| Desktop Crate Check | `cargo check -p harmonia-desktop --offline --locked` | **PASS** | `0` | `1m 02s` |
| Server Test Suite | `cargo test -p harmonia --lib --tests --offline --locked` | **PASS** | `0` | `50` passed, `0` failed (`lib`: 7, `bin`: 7, `integration_tests`: 27, `recursive_import_tests`: 9; `scanner_benchmark`: `1 ignored` benchmark) |
| Server Binary Build | `cargo build -p harmonia --bin harmonia --offline --locked --target-dir %TEMP%\harmonia_verify_bin` | **PASS** | `0` | `1m 10s`; built into `%TEMP%` to avoid overwriting running `PID 20484`; temp cleaned afterward |
| Desktop Binary Build | `cargo build -p harmonia-desktop --bin harmonia-desktop --offline --locked --target-dir %TEMP%\harmonia_verify_bin` | **PASS** | `0` | `3m 00s`; built into `%TEMP%` to avoid overwriting running `PID 8540`; temp cleaned afterward |
| Android Rust Check | `cargo check --manifest-path D:\harmonia\android\Cargo.toml --all-targets --offline --locked --target-dir %TEMP%\harmonia_verify_android` | **PASS** | `0` | `1m 52s`; temp cleaned afterward |
| Android Rust Test Suite | `cargo test --manifest-path D:\harmonia\android\Cargo.toml --offline --locked --target-dir %TEMP%\harmonia_verify_android` | **PASS** | `0` | `22` passed, `0` failed (`lib`: 8, `android_preview`: 0, `android_core_tests`: 14, `doc-tests`: 0); temp cleaned afterward |
| Android Gradle Offline Eval | `.\scripts\android-env.ps1 cmd /c "C:\Users\alex-\tools\gradle-8.9\bin\gradle.bat --offline --no-daemon help"` | **PASS** | `0` | `24s` (`BUILD SUCCESSFUL`); temporary `android/.gradle` removed afterward |

---

## 6. Production Integrity Verification

Confirmed preserved without stop, restart, corruption, or unauthorized modification:
- **Live Server (`PID 20484`):** Running from [`target/debug/harmonia.exe`](file:///d:/harmonia/target/debug/harmonia.exe) (start time `2026-11-27 05:54:33`); health endpoint verified (`status=ok`, `pairing_v3=true`).
- **Live Desktop (`PID 8540`):** Running from [`target/debug/harmonia-desktop.exe`](file:///d:/harmonia/target/debug/harmonia-desktop.exe) (start time `2026-11-27 05:59:37`).
- **Configuration & Schema:** [`server/config.toml`](file:///d:/harmonia/server/config.toml) (`976` B, unmodified since `2026-11-24`) and all 7 SQL migrations (`0001_init.sql`..`0007_scanner_perf_and_indexes.sql`) preserved verbatim.
- **Database, Artwork Cache & Music Library:**
  - [`data/`](file:///d:/harmonia/data): `harmonia.db` (`585,728` B), `harmonia.db-shm` (`32,768` B), `harmonia.db-wal` (`32` B).
  - [`cache/`](file:///d:/harmonia/cache): `40` files (`5,566,050` B), untouched.
  - [`music/`](file:///d:/harmonia/music): `515` files (`12,647,613,274` B), untouched.

---

## 7. Conservatively Preserved Items for Optional User Review

These items were **intentionally preserved** rather than removed on assumption:

1. **`D:\harmonia\desktop\docs\screenshots\` (`1,217,368,708` B / `1.1338 GB`, `127` uncompressed RGBA PNG files)**
   - Root files (`01..06`, `v2_01..v2_10`: `160.77 MiB`) and `phase1/` (`108.15 MiB`) are referenced by documentation/[`liquid_glass_proof.rs`](file:///d:/harmonia/desktop/examples/liquid_glass_proof.rs).
   - Subdirectories `phase2_en/` (`135.17 MiB`), `phase2_ru/` (`144.17 MiB`), `phase3_en/` (`144.17 MiB`), `phase3_ru/` (`153.18 MiB`), and `phase4_dark_blue/` (`315.36 MiB`, `99` files total across all 5 dirs) have **zero markdown or source references**, and include 2 byte-identical SHA-256 duplicate captures (`phase3_ru\v3_17_live_switch_en_1366x768.png` and `phase4_dark_blue\ru\v4_18_live_switch_en_1366x768.png`, `9,443,732` B each). Compressing or pruning superseded phase captures could recover an extra **`~0.85–1.0 GB`** if desired.
2. **`D:\harmonia\android\app\src\main\jniLibs\` (`430,903,088` B / `410.94 MiB`, `2` `.so` files)**
   - Contains unstripped `arm64-v8a/libharmonia_android.so` (`392,533,872` B) and `x86_64/libharmonia_android.so` (`38,369,216` B). Preserved so `-Pharmonia.skipCargoNdk=true` continues to package APKs without recompiling Android NDK targets.
3. **`D:\harmonia\backups\` (`609,284` B / `0.58 MiB`, `6` files)**
   - Historical pre-upgrade SQLite backups (`harmonia_pre_pairing_v2_1_20261126_141308.sqlite`, `harmonia_pre_cleanup_20261127_000927.sqlite`, `harmonia_pre_phase5_20261127_013756.sqlite`) and small archived `.wav` fixtures.
4. **`D:\harmonia\target\` (`6,447,825,313` B / `6.0050 GB` post-validation)**
   - Currently holds fresh check/test build artifacts plus the 2 active running binaries. When copying to `F:\Harmonia`, `target/` can be excluded alongside `music/` (`robocopy D:\harmonia F:\Harmonia /E /XD target music`) if you prefer a minimal `1.60 GB` source+asset transfer and clean rebuild on `F:`.
5. **Pre-existing Compiler Warnings Preserved Untouched (`server/`):**
   - `server/src/models/{album,artist,track}.rs` (`Album`, `AlbumResponse`, `Artist`, `ArtistResponse`, `Track`, `TrackResponse` unused in current endpoints), 5 unused `server/src/database/mod.rs` helpers (`count_album_tracks`, `get_track_by_path`, `refresh_track_metadata`, `replace_track_artists`, `list_track_genres`), `server/src/storage/filesystem.rs::safe_path`, unused deserialized fields on `ArtistInput`/`AlbumInput`, and `chacha20poly1305::XNonce::from_slice` deprecation warnings in `crypto.rs` & `integration_tests.rs`.
