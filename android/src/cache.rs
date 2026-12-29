use harmonia_shared::{Album, Artist, Playlist, Track};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_MAX_ARTWORK_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB bounded LRU cap
pub const MAX_THUMBNAIL_DIM: u32 = 320;
const THUMB_MAGIC: &[u8; 4] = b"HTMB";
const THUMB_HEADER_LEN: usize = 12;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CachedLibrarySnapshot {
    pub revision: i64,
    pub saved_at_epoch: u64,
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

/// Bounded app-private cache for library metadata and pre-scaled artwork thumbnails.
/// Never stores bearer tokens and enforces an LRU size limit on artwork files.
pub struct LocalCache {
    root_dir: PathBuf,
    artwork_dir: PathBuf,
    max_artwork_bytes: u64,
    cached_bytes: AtomicU64,
    cached_count: AtomicUsize,
    stats_initialized: AtomicBool,
    io_lock: Mutex<()>,
}

impl LocalCache {
    pub fn open(app_cache_dir: &Path) -> Self {
        Self::with_limit(app_cache_dir, DEFAULT_MAX_ARTWORK_BYTES)
    }

    /// Creates a handle without performing directory syscalls on the calling (UI) thread.
    pub fn open_deferred(app_cache_dir: &Path) -> Self {
        Self {
            root_dir: app_cache_dir.to_path_buf(),
            artwork_dir: app_cache_dir.join("artwork"),
            max_artwork_bytes: DEFAULT_MAX_ARTWORK_BYTES,
            cached_bytes: AtomicU64::new(0),
            cached_count: AtomicUsize::new(0),
            stats_initialized: AtomicBool::new(false),
            io_lock: Mutex::new(()),
        }
    }

    pub fn with_limit(app_cache_dir: &Path, max_artwork_bytes: u64) -> Self {
        let cache = Self {
            root_dir: app_cache_dir.to_path_buf(),
            artwork_dir: app_cache_dir.join("artwork"),
            max_artwork_bytes,
            cached_bytes: AtomicU64::new(0),
            cached_count: AtomicUsize::new(0),
            stats_initialized: AtomicBool::new(false),
            io_lock: Mutex::new(()),
        };
        cache.ensure_dirs();
        cache
    }

    pub fn ensure_dirs(&self) {
        let _ = fs::create_dir_all(&self.root_dir);
        let _ = fs::create_dir_all(&self.artwork_dir);
    }

    pub fn cached_artwork_bytes(&self) -> u64 {
        self.cached_bytes.load(Ordering::Relaxed)
    }

    pub fn save_library_snapshot(&self, snap: &CachedLibrarySnapshot) -> Result<(), String> {
        self.ensure_dirs();
        let path = self.root_dir.join("library_snapshot.json");
        let tmp = self.root_dir.join("library_snapshot.json.tmp");
        let bytes = serde_json::to_vec(snap).map_err(|e| e.to_string())?;
        fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        fs::rename(tmp, path).map_err(|e| e.to_string())
    }

    pub fn load_library_snapshot(&self) -> Option<CachedLibrarySnapshot> {
        let path = self.root_dir.join("library_snapshot.json");
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save_playlists_snapshot(&self, playlists: &[Playlist]) -> Result<(), String> {
        self.ensure_dirs();
        let path = self.root_dir.join("playlists_snapshot.json");
        let tmp = self.root_dir.join("playlists_snapshot.json.tmp");
        let bytes = serde_json::to_vec(playlists).map_err(|e| e.to_string())?;
        fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        fs::rename(tmp, path).map_err(|e| e.to_string())
    }

    pub fn load_playlists_snapshot(&self) -> Vec<Playlist> {
        let path = self.root_dir.join("playlists_snapshot.json");
        let Ok(bytes) = fs::read(path) else {
            return Vec::new();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn remove_artwork(&self, id: &str) {
        let _guard = self.io_lock.lock().unwrap();
        let raw = self.artwork_path(id);
        let thumb = self.thumbnail_path(id);
        for path in [raw, thumb] {
            if let Ok(meta) = fs::metadata(&path) {
                let len = meta.len();
                if fs::remove_file(&path).is_ok() && self.stats_initialized.load(Ordering::Acquire)
                {
                    let prev = self.cached_bytes.load(Ordering::Relaxed);
                    self.cached_bytes
                        .store(prev.saturating_sub(len), Ordering::Relaxed);
                    let prev_c = self.cached_count.load(Ordering::Relaxed);
                    self.cached_count
                        .store(prev_c.saturating_sub(1), Ordering::Relaxed);
                }
            }
        }
    }

    fn sanitize_id(album_id: &str) -> String {
        album_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect()
    }

    pub fn artwork_path(&self, album_id: &str) -> PathBuf {
        self.artwork_dir
            .join(format!("{}.img", Self::sanitize_id(album_id)))
    }

    pub fn thumbnail_path(&self, album_id: &str) -> PathBuf {
        self.artwork_dir
            .join(format!("{}.thumb", Self::sanitize_id(album_id)))
    }

    pub fn read_artwork(&self, album_id: &str) -> Option<Vec<u8>> {
        let p = self.artwork_path(album_id);
        let bytes = fs::read(&p).ok()?;
        let _ = touch_mtime(&p);
        Some(bytes)
    }

    pub fn write_artwork(&self, album_id: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        if bytes.is_empty() || (bytes.len() as u64) > self.max_artwork_bytes {
            return Err("artwork exceeds cache cap or is empty".into());
        }
        let _guard = self.io_lock.lock().unwrap();
        self.ensure_dirs();
        let p = self.artwork_path(album_id);
        let prev_meta = fs::metadata(&p).ok().filter(|m| m.is_file());
        let prev_len = prev_meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let existed = prev_meta.is_some();
        fs::write(&p, bytes).map_err(|e| e.to_string())?;
        let _ = touch_mtime(&p);
        if self.stats_initialized.load(Ordering::Acquire) {
            let cur = self.cached_bytes.load(Ordering::Relaxed);
            let next = cur
                .saturating_sub(prev_len)
                .saturating_add(bytes.len() as u64);
            self.cached_bytes.store(next, Ordering::Relaxed);
            if !existed {
                self.cached_count.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.evict_if_over_budget_locked(false)?;
        Ok(p)
    }

    /// Reads a persistent pre-scaled `<= 320px` RGBA thumbnail without invoking image codecs.
    pub fn read_thumbnail(&self, album_id: &str) -> Option<(u32, u32, Vec<u8>)> {
        let p = self.thumbnail_path(album_id);
        let mut bytes = fs::read(&p).ok()?;
        let Some((w, h)) = parse_thumbnail_header(&bytes) else {
            let _ = fs::remove_file(&p);
            return None;
        };
        if self.cached_bytes.load(Ordering::Relaxed) > self.max_artwork_bytes / 2 {
            let _ = touch_mtime(&p);
        }
        bytes.drain(..THUMB_HEADER_LEN);
        Some((w, h, bytes))
    }

    /// Persists a pre-scaled `<= 320px` RGBA thumbnail atomically and removes any legacy `.img`.
    pub fn write_thumbnail(
        &self,
        album_id: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<PathBuf, String> {
        if width == 0 || height == 0 || width > MAX_THUMBNAIL_DIM || height > MAX_THUMBNAIL_DIM {
            return Err("thumbnail dimensions out of range".into());
        }
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "thumbnail byte size overflow".to_string())?;
        if rgba.len() != expected_len {
            return Err("thumbnail RGBA length mismatch".into());
        }
        let total_len = THUMB_HEADER_LEN + rgba.len();
        if (total_len as u64) > self.max_artwork_bytes {
            return Err("thumbnail exceeds cache cap".into());
        }

        let mut buf = Vec::with_capacity(total_len);
        buf.extend_from_slice(THUMB_MAGIC);
        buf.extend_from_slice(&width.to_le_bytes());
        buf.extend_from_slice(&height.to_le_bytes());
        buf.extend_from_slice(rgba);

        let _guard = self.io_lock.lock().unwrap();
        self.ensure_dirs();
        let dest = self.thumbnail_path(album_id);
        let prev_dest_meta = fs::metadata(&dest).ok().filter(|m| m.is_file());
        let prev_dest_len = prev_dest_meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let dest_existed = prev_dest_meta.is_some();
        let tmp = self
            .artwork_dir
            .join(format!("{}.thumb.tmp", Self::sanitize_id(album_id)));
        fs::write(&tmp, &buf).map_err(|e| e.to_string())?;
        if let Err(err) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&dest);
            if let Err(err2) = fs::rename(&tmp, &dest) {
                let _ = fs::remove_file(&tmp);
                return Err(format!("failed to commit thumbnail ({}; {})", err, err2));
            }
        }
        let mut removed_legacy_len = 0u64;
        let mut removed_legacy = false;
        let raw_legacy = self.artwork_path(album_id);
        if let Ok(meta) = fs::metadata(&raw_legacy) {
            if meta.is_file() {
                let len = meta.len();
                if fs::remove_file(&raw_legacy).is_ok() {
                    removed_legacy_len = len;
                    removed_legacy = true;
                }
            }
        }
        if self.stats_initialized.load(Ordering::Acquire) {
            let cur = self.cached_bytes.load(Ordering::Relaxed);
            let next = cur
                .saturating_sub(prev_dest_len)
                .saturating_sub(removed_legacy_len)
                .saturating_add(buf.len() as u64);
            self.cached_bytes.store(next, Ordering::Relaxed);
            let mut count = self.cached_count.load(Ordering::Relaxed);
            if !dest_existed {
                count = count.saturating_add(1);
            }
            if removed_legacy {
                count = count.saturating_sub(1);
            }
            self.cached_count.store(count, Ordering::Relaxed);
        }
        self.evict_if_over_budget_locked(false)?;
        Ok(dest)
    }

    /// Fast O(1) cached artwork stats for hot UI paths (initializes once from disk if needed).
    pub fn artwork_stats_cached(&self) -> (u64, usize) {
        if self.stats_initialized.load(Ordering::Acquire) {
            return (
                self.cached_bytes.load(Ordering::Relaxed),
                self.cached_count.load(Ordering::Relaxed),
            );
        }
        self.artwork_stats()
    }

    /// Returns `(total_bytes, item_count)` for cached artwork files in `artwork/`.
    pub fn artwork_stats(&self) -> (u64, usize) {
        let Ok(entries) = fs::read_dir(&self.artwork_dir) else {
            self.cached_bytes.store(0, Ordering::Relaxed);
            self.cached_count.store(0, Ordering::Relaxed);
            self.stats_initialized.store(true, Ordering::Release);
            return (0, 0);
        };
        let mut total = 0u64;
        let mut count = 0usize;
        for entry in entries.flatten() {
            if is_temp_cache_file(&entry.path()) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    total = total.saturating_add(meta.len());
                    count += 1;
                }
            }
        }
        self.cached_bytes.store(total, Ordering::Relaxed);
        self.cached_count.store(count, Ordering::Relaxed);
        self.stats_initialized.store(true, Ordering::Release);
        (total, count)
    }

    pub fn total_artwork_bytes(&self) -> u64 {
        self.artwork_stats().0
    }

    pub fn evict_if_over_budget(&self) -> Result<(), String> {
        let _guard = self.io_lock.lock().unwrap();
        self.evict_if_over_budget_locked(true)
    }

    fn evict_if_over_budget_locked(&self, force_scan: bool) -> Result<(), String> {
        if !force_scan
            && self.stats_initialized.load(Ordering::Acquire)
            && self.cached_bytes.load(Ordering::Relaxed) <= self.max_artwork_bytes
        {
            return Ok(());
        }
        let mut items: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total = 0u64;
        if let Ok(entries) = fs::read_dir(&self.artwork_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_temp_cache_file(&path) {
                    continue;
                }
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        let len = meta.len();
                        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
                        total = total.saturating_add(len);
                        items.push((path, len, mtime));
                    }
                }
            }
        }
        let mut remaining_count = items.len();
        if total > self.max_artwork_bytes {
            // Evict oldest modified files first until within bounded budget
            items.sort_by_key(|(_, _, t)| *t);
            for (path, len, _) in items {
                if total <= self.max_artwork_bytes {
                    break;
                }
                if fs::remove_file(&path).is_ok() {
                    total = total.saturating_sub(len);
                    remaining_count = remaining_count.saturating_sub(1);
                }
            }
        }
        self.cached_bytes.store(total, Ordering::Relaxed);
        self.cached_count.store(remaining_count, Ordering::Relaxed);
        self.stats_initialized.store(true, Ordering::Release);
        Ok(())
    }

    /// Clears ONLY `artwork/` files, preserving `library_snapshot.json` and `playlists_snapshot.json`.
    pub fn clear_artwork_cache(&self) -> Result<(), String> {
        let _guard = self.io_lock.lock().unwrap();
        self.clear_artwork_dir_locked();
        Ok(())
    }

    pub fn clear_all(&self) -> Result<(), String> {
        let _guard = self.io_lock.lock().unwrap();
        self.clear_artwork_dir_locked();
        let snap = self.root_dir.join("library_snapshot.json");
        if snap.exists() {
            let _ = fs::remove_file(snap);
        }
        let pl_snap = self.root_dir.join("playlists_snapshot.json");
        if pl_snap.exists() {
            let _ = fs::remove_file(pl_snap);
        }
        Ok(())
    }

    fn clear_artwork_dir_locked(&self) {
        if let Ok(entries) = fs::read_dir(&self.artwork_dir) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
        self.cached_bytes.store(0, Ordering::Relaxed);
        self.cached_count.store(0, Ordering::Relaxed);
        self.stats_initialized.store(true, Ordering::Release);
    }
}

fn is_temp_cache_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.ends_with(".tmp"))
        .unwrap_or(false)
}

fn parse_thumbnail_header(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < THUMB_HEADER_LEN || &bytes[..4] != THUMB_MAGIC {
        return None;
    }
    let width = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    let height = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    if width == 0 || height == 0 || width > MAX_THUMBNAIL_DIM || height > MAX_THUMBNAIL_DIM {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    (bytes.len() == THUMB_HEADER_LEN + expected).then_some((width, height))
}

fn touch_mtime(path: &Path) -> Result<(), String> {
    let now = fs::FileTimes::new().set_modified(SystemTime::now());
    let f = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.set_times(now).map_err(|e| e.to_string())
}
