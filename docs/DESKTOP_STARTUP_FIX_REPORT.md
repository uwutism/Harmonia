# Desktop Startup Performance Fix Report

Date: 2026-12-01
Scope: `F:\Harmonia` only (`D:\harmonia` untouched). Implementation order: **P1 → P2 → P3** per `docs/STARTUP_PERFORMANCE_DIAGNOSIS.md`.

---

## 1. Files modified

Only two source files were changed:

- `desktop/src/main.rs`
- `desktop/src/streaming.rs`

No other source, project, or build-setting file was modified (no `Cargo.toml`, workspace, or build config changes).

## 2. Backups (created before any edit)

Originals preserved and hash-verified in `F:\Harmonia\backuped_30.11.2026\desktop\src`:

| File | Original SHA256 |
|------|----------------|
| `main.rs` | `49EF16592BD048CE442509EE939F9CCA4A351981F312CFE63AE9C6E87B4E17DB` |
| `streaming.rs` | `9293A9584B91E6B68317814BAE4A81B3190EDD9912C36DD4AD4D336798430496` |

## 3. P1 — Suppress duplicate startup library refresh

**Problem:** on WS connect, the app fetched the library once and then the WS sync path triggered a second, redundant `refresh_library_async` because the revision tracker started at 0.

**Fix (`desktop/src/main.rs`):** in the connect handler, the revision is now captured *before* `.ok().map(...)` consumes the library result:

```rust
let initial_revision = lib_res.as_ref().ok().map(|info| info.revision);
```

and, inside the existing state-lock block, before WS sync begins:

```rust
if let Some(rev) = initial_revision {
    s.revision_tracker.set_revision(rev);
}
```

`RevisionTracker::set_revision` (in `desktop/src/sync.rs`) advances only when the new revision is strictly higher, so the WS-connected handler's `revision > prev` check sees no jump at startup and the duplicate refresh is suppressed. Legitimate later refreshes (server revision actually increases) still fire.

**Confirmed:** duplicate startup `refresh_library_async` removed; no change to refresh logic on genuine revision changes.

## 4. P2 — Index artwork files that already exist on disk

**Problem:** on restart, the desktop re-fetched artwork for albums whose files already existed in the art cache directory, because the cache index only learned about files fetched in the *current* run.

**Fix (`desktop/src/streaming.rs`):** new private helper `BoundedFileCache::index_existing` indexes existing `{album_id}.png` / `{album_id}.jpg` files under the artwork directory at startup, keyed by file stem, ordered oldest→newest by mtime, deduped (newest mtime wins per key), and capped by the LRU entry and total-byte limits — by dropping *index entries only*. **Files on disk are never deleted.** The resulting `VecDeque<CacheEntry>` is stored by `BoundedFileCache::new`. A new `pub fn tracked_files() -> Vec<(String, PathBuf)>` exposes the index.

**Fix (`desktop/src/main.rs`):** state init now builds `art_file_cache` *first* and seeds the state's `artwork_paths` map from it, so `fetch_missing_artworks`'s skip filter

```rust
!(s.artwork_paths.contains_key(id_str) && s.art_file_cache.get(id_str).is_some())
```

recognizes pre-existing disk files and skips re-downloading them.

**Confirmed:** prior-run artwork is indexed at startup and not re-fetched; byte/entry caps apply to the in-memory index only; no disk deletion, no cache clearing.

## 5. P3 — Move bulk artwork decode off the UI thread

**Problem:** `load_art_images` decoded every artwork synchronously on the UI thread during model sync, stalling startup. `slint::Image` is not `Send`, so decoded images cannot cross threads directly.

**Fix (`desktop/src/main.rs`):**

- `load_art_images(s: &SharedState)` is now **hits-only**: it returns only already-decoded, valid `DESKTOP_ART_CACHE` entries (thread-local `HashMap<String, (PathBuf, u64, slint::Image)>`) and performs no decoding.
- New `prefetch_missing_art_images(app: &App, state: Arc<Mutex<SharedState>>, s: &SharedState)` collects the misses, spawns a worker thread that for each miss: `std::fs::read`s the file bytes, decodes with `slint::Image::load_from_data(&bytes, None)` (auto-detects PNG/JPEG; with `None` slint uses `ImageCacheKey::Invalid`, i.e. no thread-local image cache, so it is safe off the UI thread), converts to `slint::SharedPixelBuffer<slint::Rgba8Pixel>` via `to_rgba8()` (the only `Send` representation that crosses the thread boundary), then posts it back with `weak.upgrade_in_event_loop`. The posted closure re-validates the artwork path/version under the state lock, inserts `slint::Image::from_rgba8(...)` into `DESKTOP_ART_CACHE` (UI thread only), and re-runs `sync_all_models` if anything was inserted.
- `sync_all_models` now takes `state: Arc<Mutex<SharedState>>`; all call sites updated accordingly.
- The single-image on-demand path `load_or_get_cached_art_image` is unchanged.

**Known first-pass behavior (expected, not a defect):** on the very first sync after startup, misses show placeholder art (`has_artwork = false`) until the worker results post back and `sync_all_models` re-runs; cached entries then render immediately.

**Confirmed:** no image decoding on the UI thread during bulk sync; only `Send`-safe pixel buffers cross threads; cache population stays on the UI thread.

## 6. slint API verification (source-only, no new dependencies)

Verified against the cached `slint 1.19.1` / `i-slint-core 1.19.1` sources in `C:\Users\alex-\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\`:

- `graphics/image.rs` — `Image::load_from_data(&[u8], Option<&str>)` (format auto-detected when `None`; `ImageCacheKey::Invalid`, i.e. no thread-local cache); `Image::to_rgba8() -> Option<SharedPixelBuffer<Rgba8Pixel>>`; `Image::from_rgba8(SharedPixelBuffer<Rgba8Pixel>)`; `SharedPixelBuffer<Rgba8Pixel>: Send`.
- `api.rs` — `Weak::upgrade_in_event_loop` requires `FnOnce(T) + Send + 'static`.
- `App` is a generated type implementing `ComponentHandle`, providing `as_weak()`.
- `slint` facade re-exports `SharedPixelBuffer` and `Rgba8Pixel`.

No dependency was added to any `Cargo.toml`.

## 7. Tests updated

- `playback_cache_artwork_reuse_and_multi_track_mixer_transitions` — now proves decode-once/cache-reuse via the on-demand `load_or_get_cached_art_image` path (bulk sync no longer decodes).
- Ignored benchmark — updated to expect **0** hits from the hits-only bulk `load_art_images` in a cold state (decode now happens on demand / via the prefetch worker).

Tests were **not run** as part of this task (build-only scope).

## 8. Build

- Command (from `F:\Harmonia`): `cargo build --release --offline -p harmonia-desktop`
- Toolchain: `cargo 1.100.0 (3acc79c0c 2026-11-05)`, `rustc 1.100.0 (0ef1bc386 2026-11-09)`
- Only `harmonia-desktop` was built (`-p` restricts the workspace); no server, no Android, no other package.
- No project settings or source changes were made to force the build to pass.
- No installs or downloads (offline mode; all dependencies already cached).

**Result: build succeeded.**

- `Finished release profile [optimized] target(s) in 42.35s`
- 1 warning: `method remove_key is never used` (`streaming.rs`) — this method exists in the original pre-edit source (backup line 114) and is pre-existing dead code, not introduced by these changes.

First build attempt failed with `E0308` in `index_existing` (returned `VecDeque<(u128, CacheEntry)>` where `VecDeque<CacheEntry>` was expected); fixed with a one-line map to strip the mtime after the sort/cap logic. Rebuild succeeded.

**Output executable:**

- Built: `F:\Harmonia\target\release\harmonia-desktop.exe` (61,368,792 bytes)
- Copied to: **`F:\Harmonia\builded_by_qwen\harmonia-desktop.exe`** (no pre-existing exe was present; nothing overwritten)

## 9. Scope / no-change confirmations

- Worked only in `F:\Harmonia`; `D:\harmonia` untouched.
- Modified only `desktop/src/main.rs` and `desktop/src/streaming.rs`.
- No changes to Android, server, production config, database, music library, auth, Tailscale, firewall, or playback/queue/UI design.
- No dependencies added, nothing installed or downloaded, no caches deleted or cleared.
- No tests run, no app launched, no server restarted or replaced, no deployment, no server build.
- P1 → P2 → P3 implemented in that priority order.
