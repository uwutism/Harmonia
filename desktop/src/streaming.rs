use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harmonia_shared::Track;
use tokio::io::AsyncWriteExt;
use tokio::sync::Notify;

pub const MAX_AUDIO_CACHE_ENTRIES: usize = 4;
pub const MAX_AUDIO_CACHE_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_ARTWORK_CACHE_ENTRIES: usize = 512;
pub const MAX_ARTWORK_CACHE_BYTES: u64 = 128 * 1024 * 1024;
pub const RANGE_WINDOW_BYTES: usize = 256 * 1024;
pub const DEFAULT_RANGE_CACHE_WINDOWS: usize = 24; // 24 * 256 KiB = 6 MiB bounded RAM cache

#[derive(Clone, Debug, Default)]
pub struct StreamCancellation {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl StreamCancellation {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// Decoders compiled into `rodio` 0.23 default features:
/// `flac`, `mp3`, `mp4`/`aac` (isomp4), `vorbis`/`ogg`, and `wav`.
///
/// Formats like `opus`, `wma`, `ape`, `alac`, and `aiff` are explicitly NOT
/// claimed unless their decoders are actually compiled and tested.
pub fn is_desktop_codec_supported(file_format: &str) -> bool {
    matches!(
        file_format
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str(),
        "flac" | "mp3" | "m4a" | "mp4" | "aac" | "ogg" | "oga" | "wav"
    )
}

pub fn build_shared_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
struct CacheEntry {
    key: String,
    path: PathBuf,
    bytes: u64,
}

/// Bounded LRU disk-cache tracker that evicts oldest files whenever either the
/// entry count cap or total byte cap would be exceeded.
#[derive(Debug)]
pub struct BoundedFileCache {
    dir: PathBuf,
    max_entries: usize,
    max_bytes: u64,
    total_bytes: u64,
    entries: VecDeque<CacheEntry>,
}

impl BoundedFileCache {
    pub fn new(dir: PathBuf, max_entries: usize, max_bytes: u64) -> Self {
        let max_entries = max_entries.max(1);
        let max_bytes = max_bytes.max(1);
        let entries = Self::index_existing(&dir, max_entries, max_bytes);
        let total_bytes = entries.iter().map(|e| e.bytes).sum();
        Self {
            dir,
            max_entries,
            max_bytes,
            total_bytes,
            entries,
        }
    }

    /// Indexes existing `{key}.png`/`{key}.jpg` cache files at startup (keyed by file
    /// stem, ordered oldest-to-newest by mtime) so prior-run downloads are recognized
    /// as cache hits instead of re-fetched. When existing files exceed the limits,
    /// the oldest entries are dropped from the index only — files on disk are kept.
    fn index_existing(dir: &Path, max_entries: usize, max_bytes: u64) -> VecDeque<CacheEntry> {
        let mut found: Vec<(u128, CacheEntry)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let path = entry.path();
                let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                    continue;
                };
                if !matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg") {
                    continue;
                }
                let Some(key) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|k| !k.is_empty())
                else {
                    continue;
                };
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let mtime = meta
                    .modified()
                    .map(|t| {
                        t.duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                found.push((
                    mtime,
                    CacheEntry {
                        key: key.to_string(),
                        path,
                        bytes: meta.len(),
                    },
                ));
            }
        }
        // Newest-first to dedupe keys (keep newest mtime), then oldest-first for caps.
        found.sort_by(|a, b| b.0.cmp(&a.0));
        let mut kept: Vec<(u128, CacheEntry)> = Vec::new();
        let mut seen = HashSet::new();
        for (mtime, entry) in found {
            if seen.insert(entry.key.clone()) {
                kept.push((mtime, entry));
            }
        }
        kept.sort_by(|a, b| a.0.cmp(&b.0));
        let mut total: u64 = kept.iter().map(|(_, e)| e.bytes).sum();
        let mut idx = 0usize;
        while (kept.len() - idx > max_entries || total > max_bytes) && idx < kept.len() {
            total = total.saturating_sub(kept[idx].1.bytes);
            idx += 1;
        }
        VecDeque::from(
            kept.split_off(idx)
                .into_iter()
                .map(|(_, e)| e)
                .collect::<Vec<_>>(),
        )
    }

    /// Keys and paths currently tracked by this cache, in LRU order (oldest first).
    pub fn tracked_files(&self) -> Vec<(String, PathBuf)> {
        self.entries
            .iter()
            .map(|e| (e.key.clone(), e.path.clone()))
            .collect()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn get(&mut self, key: &str) -> Option<PathBuf> {
        let pos = self.entries.iter().position(|e| e.key == key)?;
        let entry = self.entries.remove(pos)?;
        if entry.path.exists() {
            let path = entry.path.clone();
            self.entries.push_back(entry);
            Some(path)
        } else {
            self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            None
        }
    }

    pub fn record_file(&mut self, key: String, path: PathBuf, bytes: u64) -> Vec<String> {
        let mut evicted_keys = Vec::new();
        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            if let Some(old) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
                if old.path != path {
                    let _ = std::fs::remove_file(&old.path);
                }
            }
        }

        self.entries.push_back(CacheEntry { key, path, bytes });
        self.total_bytes = self.total_bytes.saturating_add(bytes);

        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            if self.entries.len() <= 1 && self.total_bytes <= self.max_bytes {
                break;
            }
            let Some(oldest) = self.entries.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(oldest.bytes);
            let _ = std::fs::remove_file(&oldest.path);
            evicted_keys.push(oldest.key);
            if self.entries.is_empty() {
                break;
            }
        }
        evicted_keys
    }

    #[allow(dead_code)]
    pub fn remove_key(&mut self, key: &str) {
        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            if let Some(old) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
                let _ = std::fs::remove_file(&old.path);
            }
        }
    }

    pub fn clear_all(&mut self) {
        while let Some(entry) = self.entries.pop_front() {
            let _ = std::fs::remove_file(&entry.path);
        }
        self.total_bytes = 0;
        let _ = std::fs::remove_dir_all(&self.dir);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheStreamError {
    UnsupportedCodec(String),
    ExceedsLimit(String),
    Cancelled,
    Other(String),
}

impl std::fmt::Display for CacheStreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedCodec(fmt) => write!(f, "UNSUPPORTED_CODEC:{fmt}"),
            Self::ExceedsLimit(msg) | Self::Other(msg) => write!(f, "{msg}"),
            Self::Cancelled => write!(f, "Stream cancelled"),
        }
    }
}

/// Streams a track into a bounded temporary cache file using a shared HTTP client,
/// reading response chunks incrementally rather than buffering full files in memory.
pub async fn stream_track_to_bounded_cache(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    track: &Track,
    cache_dir: &Path,
) -> Result<(PathBuf, u64), String> {
    let cancel = StreamCancellation::new();
    stream_track_to_bounded_cache_cancellable(client, base_url, token, track, cache_dir, &cancel)
        .await
        .map_err(|e| e.to_string())
}

pub async fn stream_track_to_bounded_cache_cancellable(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    track: &Track,
    cache_dir: &Path,
    cancel: &StreamCancellation,
) -> Result<(PathBuf, u64), CacheStreamError> {
    if cancel.is_cancelled() {
        return Err(CacheStreamError::Cancelled);
    }
    if !is_desktop_codec_supported(&track.file_format) {
        return Err(CacheStreamError::UnsupportedCodec(
            track.file_format.clone(),
        ));
    }

    let ext = track.file_format.trim_start_matches('.').to_string();
    let ext = if ext.is_empty() {
        "wav".to_string()
    } else {
        ext
    };
    tokio::fs::create_dir_all(cache_dir)
        .await
        .map_err(|e| CacheStreamError::Other(e.to_string()))?;

    let stream_url = format!(
        "{}/api/v1/stream/{}",
        base_url.trim_end_matches('/'),
        track.id
    );
    let mut req = client.get(&stream_url);
    if !token.is_empty() {
        req = req.header("Authorization", format!("Bearer {}", token));
    }
    let mut res = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(CacheStreamError::Cancelled),
        sent = req.send() => sent.map_err(|e| CacheStreamError::Other(e.to_string()))?,
    };
    if !res.status().is_success() {
        return Err(CacheStreamError::Other(format!("HTTP {}", res.status())));
    }
    if let Some(len) = res.content_length() {
        if len > MAX_AUDIO_CACHE_BYTES {
            return Err(CacheStreamError::ExceedsLimit(format!(
                "Track exceeds bounded cache size limit ({} > {} bytes)",
                len, MAX_AUDIO_CACHE_BYTES
            )));
        }
    }

    let final_path = cache_dir.join(format!("harmonia_{}.{}", track.id, ext));
    let part_path = cache_dir.join(format!("harmonia_{}.{}.part", track.id, ext));

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| CacheStreamError::Other(e.to_string()))?;
    let mut written: u64 = 0;

    loop {
        let chunk_opt = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(CacheStreamError::Cancelled);
            }
            next = res.chunk() => match next {
                Ok(c) => c,
                Err(e) => {
                    drop(file);
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err(CacheStreamError::Other(e.to_string()));
                }
            }
        };
        let Some(chunk) = chunk_opt else {
            break;
        };
        written = written.saturating_add(chunk.len() as u64);
        if written > MAX_AUDIO_CACHE_BYTES {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(CacheStreamError::ExceedsLimit(
                "Streamed audio exceeded bounded cache limit".to_string(),
            ));
        }
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(CacheStreamError::Other(e.to_string()));
        }
    }

    file.flush()
        .await
        .map_err(|e| CacheStreamError::Other(e.to_string()))?;
    drop(file);
    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            CacheStreamError::Other(e.to_string())
        })?;

    Ok((final_path, written))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedContentRange {
    pub start: u64,
    pub end: u64,
    pub total: u64,
}

/// Strictly parses HTTP `Content-Range: bytes <start>-<end>/<total>`.
/// Rejects unsatisfied `*`, non-byte units, inverted bounds, or malformed numbers.
pub fn parse_content_range(header_val: &str) -> Option<ParsedContentRange> {
    let trimmed = header_val.trim();
    let prefix = trimmed.get(..6)?;
    if !prefix.eq_ignore_ascii_case("bytes ") {
        return None;
    }
    let rest = trimmed[6..].trim();
    let (range_part, total_str) = rest.split_once('/')?;
    let total_trimmed = total_str.trim();
    if total_trimmed == "*" {
        return None;
    }
    let total: u64 = total_trimmed.parse().ok()?;
    if total == 0 {
        return None;
    }
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start: u64 = start_s.trim().parse().ok()?;
    let end: u64 = end_s.trim().parse().ok()?;
    if start > end || end >= total {
        return None;
    }
    Some(ParsedContentRange { start, end, total })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeStreamError {
    Unauthorized,
    NotFound,
    RangeNotSatisfiable,
    RangeNotSupported,
    MalformedRangeResponse(String),
    Cancelled,
    Http(u16),
    Network(String),
}

impl std::fmt::Display for RangeStreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized => write!(f, "HTTP 401 Unauthorized"),
            Self::NotFound => write!(f, "HTTP 404 Not Found"),
            Self::RangeNotSatisfiable => write!(f, "HTTP 416 Range Not Satisfiable"),
            Self::RangeNotSupported => {
                write!(f, "Server does not support HTTP Range requests (206)")
            }
            Self::MalformedRangeResponse(msg) => write!(f, "Malformed Content-Range: {msg}"),
            Self::Cancelled => write!(f, "Stream cancelled"),
            Self::Http(code) => write!(f, "HTTP {code}"),
            Self::Network(msg) => write!(f, "{msg}"),
        }
    }
}

impl RangeStreamError {
    fn into_io_error(self) -> io::Error {
        let kind = match &self {
            Self::Cancelled => io::ErrorKind::Interrupted,
            Self::RangeNotSatisfiable => io::ErrorKind::InvalidInput,
            Self::RangeNotSupported => io::ErrorKind::Unsupported,
            Self::MalformedRangeResponse(_) => io::ErrorKind::InvalidData,
            _ => io::ErrorKind::Other,
        };
        io::Error::new(kind, self.to_string())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RangeStreamStats {
    pub http_requests: u64,
    pub cache_hits: u64,
    pub cache_evictions: u64,
    pub bytes_fetched: u64,
    pub cached_windows: usize,
    pub cached_bytes: usize,
}

struct WindowEntry {
    data: Arc<Vec<u8>>,
    last_used: u64,
}

struct MultiWindowCacheInner {
    max_windows: usize,
    tick: u64,
    windows: HashMap<u64, WindowEntry>,
    in_flight: HashMap<u64, Arc<Notify>>,
    stats: RangeStreamStats,
}

impl MultiWindowCacheInner {
    fn new(max_windows: usize) -> Self {
        Self {
            max_windows: max_windows.max(1),
            tick: 0,
            windows: HashMap::new(),
            in_flight: HashMap::new(),
            stats: RangeStreamStats::default(),
        }
    }

    fn get_hit(&mut self, win_idx: u64) -> Option<Arc<Vec<u8>>> {
        if let Some(entry) = self.windows.get_mut(&win_idx) {
            self.tick = self.tick.saturating_add(1);
            entry.last_used = self.tick;
            self.stats.cache_hits = self.stats.cache_hits.saturating_add(1);
            return Some(entry.data.clone());
        }
        None
    }

    fn insert(&mut self, win_idx: u64, data: Arc<Vec<u8>>) {
        self.tick = self.tick.saturating_add(1);
        let used_tick = self.tick;
        if let Some(existing) = self.windows.remove(&win_idx) {
            self.stats.cached_bytes = self.stats.cached_bytes.saturating_sub(existing.data.len());
        }
        while self.windows.len() >= self.max_windows {
            let Some((&lru_key, _)) = self.windows.iter().min_by_key(|(_, v)| v.last_used) else {
                break;
            };
            if let Some(evicted) = self.windows.remove(&lru_key) {
                self.stats.cached_bytes =
                    self.stats.cached_bytes.saturating_sub(evicted.data.len());
                self.stats.cache_evictions = self.stats.cache_evictions.saturating_add(1);
            }
        }
        self.stats.cached_bytes = self.stats.cached_bytes.saturating_add(data.len());
        self.windows.insert(
            win_idx,
            WindowEntry {
                data,
                last_used: used_tick,
            },
        );
        self.stats.cached_windows = self.windows.len();
    }
}

struct ActiveRangeStreamLifecycle {
    cancel: StreamCancellation,
}

impl Drop for ActiveRangeStreamLifecycle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct InFlightGuard {
    cache: Arc<Mutex<MultiWindowCacheInner>>,
    win_idx: u64,
    notify: Arc<Notify>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut inner = self.cache.lock().unwrap();
        inner.in_flight.remove(&self.win_idx);
        drop(inner);
        self.notify.notify_waiters();
    }
}

struct SharedRangeCore {
    rt: tokio::runtime::Handle,
    client: reqwest::Client,
    url: String,
    token: String,
    total_len: u64,
    window_size: usize,
    prefetch_enabled: bool,
    cancel: StreamCancellation,
    cache: Arc<Mutex<MultiWindowCacheInner>>,
}

/// Seekable HTTP `Range` media source backed by a shared Tokio runtime, shared HTTP client,
/// bounded multi-window LRU memory cache, sequential prefetch, and cancellation support.
pub struct HttpRangeSource {
    core: Arc<SharedRangeCore>,
    _lifecycle: Arc<ActiveRangeStreamLifecycle>,
    pos: u64,
}

impl HttpRangeSource {
    pub async fn open(
        rt: tokio::runtime::Handle,
        client: reqwest::Client,
        base_url: &str,
        track_id: &str,
        token: &str,
        cancel: StreamCancellation,
    ) -> Result<Self, RangeStreamError> {
        Self::open_with_config(
            rt,
            client,
            base_url,
            track_id,
            token,
            cancel,
            RANGE_WINDOW_BYTES,
            DEFAULT_RANGE_CACHE_WINDOWS,
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn open_with_config(
        rt: tokio::runtime::Handle,
        client: reqwest::Client,
        base_url: &str,
        track_id: &str,
        token: &str,
        cancel: StreamCancellation,
        window_size: usize,
        max_windows: usize,
        prefetch_enabled: bool,
    ) -> Result<Self, RangeStreamError> {
        let window_size = window_size.max(1);
        let url = format!(
            "{}/api/v1/stream/{}",
            base_url.trim_end_matches('/'),
            track_id
        );
        let cache = Arc::new(Mutex::new(MultiWindowCacheInner::new(max_windows)));

        let probe_end = (window_size as u64).saturating_sub(1);
        let (first_window, total_len) = Self::fetch_single_range_checked(
            &client, &url, token, &cancel, &cache, 0, probe_end, None,
        )
        .await?;

        if first_window.is_empty() {
            return Err(RangeStreamError::MalformedRangeResponse(
                "initial probe returned 0 bytes".into(),
            ));
        }

        let filled_len = first_window.len();
        cache.lock().unwrap().insert(0, Arc::new(first_window));

        let core = Arc::new(SharedRangeCore {
            rt,
            client,
            url,
            token: token.to_string(),
            total_len,
            window_size,
            prefetch_enabled,
            cancel: cancel.clone(),
            cache,
        });

        let lifecycle = Arc::new(ActiveRangeStreamLifecycle { cancel });
        let source = Self {
            core,
            _lifecycle: lifecycle,
            pos: 0,
        };

        if source.core.prefetch_enabled && (filled_len as u64) < total_len {
            source.spawn_prefetch(1);
        }

        Ok(source)
    }

    pub fn clone_reset_cursor(&self) -> Self {
        Self {
            core: self.core.clone(),
            _lifecycle: self._lifecycle.clone(),
            pos: 0,
        }
    }

    pub fn total_len(&self) -> u64 {
        self.core.total_len
    }

    pub fn stats(&self) -> RangeStreamStats {
        self.core.cache.lock().unwrap().stats
    }

    async fn fetch_single_range_checked(
        client: &reqwest::Client,
        url: &str,
        token: &str,
        cancel: &StreamCancellation,
        cache: &Arc<Mutex<MultiWindowCacheInner>>,
        req_start: u64,
        req_end: u64,
        expected_total: Option<u64>,
    ) -> Result<(Vec<u8>, u64), RangeStreamError> {
        if cancel.is_cancelled() {
            return Err(RangeStreamError::Cancelled);
        }
        {
            let mut inner = cache.lock().unwrap();
            inner.stats.http_requests = inner.stats.http_requests.saturating_add(1);
        }

        let mut req = client.get(url).header(
            reqwest::header::RANGE,
            format!("bytes={}-{}", req_start, req_end),
        );
        if !token.is_empty() {
            req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token));
        }

        let resp = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(RangeStreamError::Cancelled),
            sent = req.send() => sent.map_err(|e| RangeStreamError::Network(e.to_string()))?,
        };

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(RangeStreamError::Unauthorized);
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(RangeStreamError::NotFound);
        }
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(RangeStreamError::RangeNotSatisfiable);
        }
        // Reject `200 OK` (and any non-206 success) immediately BEFORE reading the body so
        // a server ignoring `Range` never forces downloading a huge audio file into RAM.
        if status == reqwest::StatusCode::OK {
            return Err(RangeStreamError::RangeNotSupported);
        }
        if status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(RangeStreamError::Http(status.as_u16()));
        }

        let cr_header = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| {
                RangeStreamError::MalformedRangeResponse(
                    "missing Content-Range header on 206".into(),
                )
            })?;
        let cr = parse_content_range(cr_header).ok_or_else(|| {
            RangeStreamError::MalformedRangeResponse(format!("invalid header '{cr_header}'"))
        })?;
        if cr.start != req_start || cr.end > req_end {
            return Err(RangeStreamError::MalformedRangeResponse(format!(
                "expected bytes starting at {req_start}..={req_end}, got {}-{}",
                cr.start, cr.end
            )));
        }
        if let Some(exp) = expected_total {
            if cr.total != exp {
                return Err(RangeStreamError::MalformedRangeResponse(format!(
                    "total length changed from {exp} to {}",
                    cr.total
                )));
            }
        }
        let expected_chunk_len = (cr.end - cr.start + 1) as usize;
        if let Some(cl) = resp.content_length() {
            if cl != expected_chunk_len as u64 {
                return Err(RangeStreamError::MalformedRangeResponse(format!(
                    "Content-Length ({cl}) mismatches Content-Range span ({expected_chunk_len})"
                )));
            }
        }

        let body = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(RangeStreamError::Cancelled),
            bytes = resp.bytes() => bytes.map_err(|e| RangeStreamError::Network(e.to_string()))?,
        };
        if body.len() != expected_chunk_len {
            return Err(RangeStreamError::MalformedRangeResponse(format!(
                "body length ({}) mismatches Content-Range span ({expected_chunk_len})",
                body.len()
            )));
        }

        {
            let mut inner = cache.lock().unwrap();
            inner.stats.bytes_fetched = inner.stats.bytes_fetched.saturating_add(body.len() as u64);
        }
        Ok((body.to_vec(), cr.total))
    }

    async fn fetch_aligned_window(
        core: Arc<SharedRangeCore>,
        win_idx: u64,
    ) -> Result<Arc<Vec<u8>>, RangeStreamError> {
        let win_start = win_idx.saturating_mul(core.window_size as u64);
        if win_start >= core.total_len {
            return Ok(Arc::new(Vec::new()));
        }
        let target_end = (win_start + (core.window_size as u64) - 1).min(core.total_len - 1);
        let expected_full_len = (target_end - win_start + 1) as usize;

        loop {
            if core.cancel.is_cancelled() {
                return Err(RangeStreamError::Cancelled);
            }
            let wait_notify = {
                let mut inner = core.cache.lock().unwrap();
                if let Some(hit) = inner.get_hit(win_idx) {
                    return Ok(hit);
                }
                if let Some(existing_notify) = inner.in_flight.get(&win_idx) {
                    Some(existing_notify.clone())
                } else {
                    let n = Arc::new(Notify::new());
                    inner.in_flight.insert(win_idx, n.clone());
                    drop(inner);
                    None
                }
            };

            if let Some(notify) = wait_notify {
                tokio::select! {
                    biased;
                    _ = core.cancel.cancelled() => return Err(RangeStreamError::Cancelled),
                    _ = notify.notified() => continue,
                }
            }

            let notify_ref = {
                core.cache
                    .lock()
                    .unwrap()
                    .in_flight
                    .get(&win_idx)
                    .cloned()
                    .expect("in_flight inserted above")
            };
            let _guard = InFlightGuard {
                cache: core.cache.clone(),
                win_idx,
                notify: notify_ref,
            };

            // Accumulate partial sub-chunks in case a server caps individual 206 spans below `window_size`.
            let mut buf = Vec::with_capacity(expected_full_len);
            let mut cursor = win_start;
            while cursor <= target_end {
                let (chunk, _) = Self::fetch_single_range_checked(
                    &core.client,
                    &core.url,
                    &core.token,
                    &core.cancel,
                    &core.cache,
                    cursor,
                    target_end,
                    Some(core.total_len),
                )
                .await?;
                if chunk.is_empty() {
                    return Err(RangeStreamError::MalformedRangeResponse(
                        "server returned empty 206 sub-chunk".into(),
                    ));
                }
                cursor = cursor.saturating_add(chunk.len() as u64);
                buf.extend_from_slice(&chunk);
            }

            let arc = Arc::new(buf);
            core.cache.lock().unwrap().insert(win_idx, arc.clone());
            return Ok(arc);
        }
    }

    fn spawn_prefetch(&self, win_idx: u64) {
        if !self.core.prefetch_enabled || self.core.cancel.is_cancelled() {
            return;
        }
        let win_start = win_idx.saturating_mul(self.core.window_size as u64);
        if win_start >= self.core.total_len {
            return;
        }
        {
            let inner = self.core.cache.lock().unwrap();
            if inner.windows.contains_key(&win_idx) || inner.in_flight.contains_key(&win_idx) {
                return;
            }
        }
        let core = self.core.clone();
        self.core.rt.spawn(async move {
            let _ = Self::fetch_aligned_window(core, win_idx).await;
        });
    }
}

impl Read for HttpRangeSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.core.cancel.is_cancelled() {
            return Err(RangeStreamError::Cancelled.into_io_error());
        }
        if buf.is_empty() || self.pos >= self.core.total_len {
            return Ok(0);
        }

        let win_size_u64 = self.core.window_size as u64;
        let win_idx = self.pos / win_size_u64;
        let in_win = (self.pos % win_size_u64) as usize;

        let win_data = {
            let cached = self.core.cache.lock().unwrap().get_hit(win_idx);
            if let Some(hit) = cached {
                hit
            } else {
                let core = self.core.clone();
                self.core
                    .rt
                    .block_on(Self::fetch_aligned_window(core, win_idx))
                    .map_err(|e| e.into_io_error())?
            }
        };

        if in_win >= win_data.len() {
            return Ok(0);
        }
        let avail = win_data.len() - in_win;
        let to_copy = avail.min(buf.len());
        buf[..to_copy].copy_from_slice(&win_data[in_win..in_win + to_copy]);
        self.pos = self.pos.saturating_add(to_copy as u64);

        if self.core.prefetch_enabled {
            let new_in_win = in_win + to_copy;
            if new_in_win >= self.core.window_size / 2 {
                self.spawn_prefetch(win_idx + 1);
            }
        }
        Ok(to_copy)
    }
}

impl Seek for HttpRangeSource {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        if self.core.cancel.is_cancelled() {
            return Err(RangeStreamError::Cancelled.into_io_error());
        }
        let next: i128 = match style {
            SeekFrom::Start(s) => s as i128,
            SeekFrom::Current(d) => (self.pos as i128) + (d as i128),
            SeekFrom::End(d) => (self.core.total_len as i128) + (d as i128),
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot seek before start of stream",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Clone, Copy)]
    enum MockRangeBehavior {
        Normal206,
        IgnoreRangeReturn200,
        MalformedContentRange,
        DelayRequests(Duration),
    }

    async fn spawn_mock_range_server(
        rt: &tokio::runtime::Handle,
        payload: Arc<Vec<u8>>,
        behavior: MockRangeBehavior,
        request_count: Arc<AtomicUsize>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://127.0.0.1:{}", addr.port());

        rt.spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let payload = payload.clone();
                let request_count = request_count.clone();
                tokio::spawn(async move {
                    let mut req_buf = vec![0u8; 4096];
                    let Ok(n) = socket.read(&mut req_buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req_str = String::from_utf8_lossy(&req_buf[..n]);
                    request_count.fetch_add(1, Ordering::SeqCst);

                    if let MockRangeBehavior::DelayRequests(d) = behavior {
                        tokio::time::sleep(d).await;
                    }

                    let range_hdr = req_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.trim().eq_ignore_ascii_case("range").then(|| v.trim())
                        });

                    match behavior {
                        MockRangeBehavior::IgnoreRangeReturn200 => {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                payload.len()
                            );
                            let _ = socket.write_all(hdr.as_bytes()).await;
                            let _ = socket.write_all(&payload).await;
                            return;
                        }
                        MockRangeBehavior::MalformedContentRange => {
                            let hdr = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes invalid-range/*\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntest";
                            let _ = socket.write_all(hdr.as_bytes()).await;
                            return;
                        }
                        MockRangeBehavior::Normal206 | MockRangeBehavior::DelayRequests(_) => {
                            let total = payload.len() as u64;
                            let Some(raw) = range_hdr else {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                    total
                                );
                                let _ = socket.write_all(hdr.as_bytes()).await;
                                let _ = socket.write_all(&payload).await;
                                return;
                            };
                            let Some(spec) = raw.strip_prefix("bytes=") else {
                                let _ = socket
                                    .write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nConnection: close\r\n\r\n")
                                    .await;
                                return;
                            };
                            let (s_str, e_str) = spec.split_once('-').unwrap_or(("0", ""));
                            let start: u64 = s_str.parse().unwrap_or(0);
                            let end: u64 = if e_str.is_empty() {
                                total.saturating_sub(1)
                            } else {
                                e_str.parse::<u64>().unwrap_or(total).min(total.saturating_sub(1))
                            };
                            if start >= total || start > end {
                                let hdr = format!(
                                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nConnection: close\r\n\r\n",
                                    total
                                );
                                let _ = socket.write_all(hdr.as_bytes()).await;
                                return;
                            }
                            let slice = &payload[start as usize..=end as usize];
                            let hdr = format!(
                                "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                start,
                                end,
                                total,
                                slice.len()
                            );
                            let _ = socket.write_all(hdr.as_bytes()).await;
                            let _ = socket.write_all(slice).await;
                        }
                    }
                });
            }
        });
        base_url
    }

    fn deterministic_large_bytes(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| ((i.wrapping_mul(31) ^ (i >> 7)) & 0xff) as u8)
            .collect()
    }

    fn temp_cache_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "harmonia_stream_test_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn codec_matrix_matches_compiled_rodio_decoders() {
        for ok in [
            "flac", ".FLAC", "mp3", "m4a", "mp4", "aac", "ogg", "oga", "wav",
        ] {
            assert!(is_desktop_codec_supported(ok), "{} should be supported", ok);
        }
        for unsupported in ["opus", "wma", "ape", "alac", "aiff", "aif"] {
            assert!(
                !is_desktop_codec_supported(unsupported),
                "{} must not be falsely claimed as supported",
                unsupported
            );
        }
    }

    #[test]
    fn bounded_cache_evicts_by_count_and_bytes_and_cleans_files() {
        let dir = temp_cache_dir("eviction");
        let mut cache = BoundedFileCache::new(dir.clone(), 2, 10);

        let p1 = dir.join("1.bin");
        let p2 = dir.join("2.bin");
        let p3 = dir.join("3.bin");
        std::fs::write(&p1, vec![1u8; 4]).unwrap();
        std::fs::write(&p2, vec![2u8; 4]).unwrap();
        std::fs::write(&p3, vec![3u8; 7]).unwrap();

        assert!(cache.record_file("k1".into(), p1.clone(), 4).is_empty());
        assert!(cache.record_file("k2".into(), p2.clone(), 4).is_empty());
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 8);

        // Touch k1 so k2 becomes least recently used
        assert!(cache.get("k1").is_some());

        // Inserting k3 (7 bytes) exceeds 10 byte cap and count=2; k2 then k1 if needed are evicted.
        let evicted = cache.record_file("k3".into(), p3.clone(), 7);
        assert!(evicted.contains(&"k2".to_string()));
        assert!(!p2.exists(), "evicted file must be removed from disk");
        assert!(cache.total_bytes() <= 10);

        cache.clear_all();
        assert!(!p3.exists());
        assert_eq!(cache.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_range_parser_validates_and_rejects_malformed_headers() {
        assert_eq!(
            parse_content_range("bytes 0-1023/4096"),
            Some(ParsedContentRange {
                start: 0,
                end: 1023,
                total: 4096,
            })
        );
        assert_eq!(
            parse_content_range("Bytes 100-199/200"),
            Some(ParsedContentRange {
                start: 100,
                end: 199,
                total: 200,
            })
        );
        assert!(parse_content_range("bytes 0-10/*").is_none());
        assert!(parse_content_range("bytes 10-5/100").is_none());
        assert!(parse_content_range("bytes 0-100/100").is_none());
        assert!(parse_content_range("items 0-10/100").is_none());
        assert!(parse_content_range("invalid").is_none());
    }

    #[test]
    fn http_range_source_reads_seeks_near_end_and_handles_eof_without_full_download() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = build_shared_http_client();
        let total = 2 * 1024 * 1024 + 321;
        let payload = Arc::new(deterministic_large_bytes(total));
        let reqs = Arc::new(AtomicUsize::new(0));
        let base_url = rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            spawn_mock_range_server(
                &handle,
                payload.clone(),
                MockRangeBehavior::Normal206,
                reqs.clone(),
            )
            .await
        });

        let cancel = StreamCancellation::new();
        let mut src = rt
            .block_on(HttpRangeSource::open_with_config(
                rt.handle().clone(),
                client,
                &base_url,
                "track-1",
                "tok",
                cancel,
                64 * 1024,
                8,
                false,
            ))
            .expect("open range stream");

        assert_eq!(src.total_len(), total as u64);

        // Initial read
        let mut head = vec![0u8; 4096];
        src.read_exact(&mut head).unwrap();
        assert_eq!(head.as_slice(), &payload[..4096]);

        // Distant seek near the end (spanning final window boundary) -> must jump straight there without downloading middle chunks!
        let near_end_offset = (total - 1024) as u64;
        assert_eq!(src.seek(SeekFrom::End(-1024)).unwrap(), near_end_offset);
        let mut tail = vec![0u8; 1024];
        src.read_exact(&mut tail).unwrap();
        assert_eq!(&tail[..], &payload[total - 1024..]);

        // EOF read returns 0
        assert_eq!(src.read(&mut tail).unwrap(), 0);
        assert_eq!(src.seek(SeekFrom::End(10)).unwrap(), (total + 10) as u64);
        assert_eq!(src.read(&mut tail).unwrap(), 0);

        // Negative seek rejected cleanly
        assert!(src.seek(SeekFrom::Start(0)).is_ok());
        assert_eq!(
            src.seek(SeekFrom::Current(-1)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );

        // Verify only window 0 + final two tail windows were fetched (no middle windows downloaded!)
        let stats = src.stats();
        assert_eq!(stats.http_requests, 3);
        assert!(
            stats.bytes_fetched <= 192 * 1024,
            "must not download full file, fetched {} bytes",
            stats.bytes_fetched
        );

        // Random backward seek back to header is a 100% cache hit!
        src.seek(SeekFrom::Start(512)).unwrap();
        let mut hdr_again = [0u8; 512];
        src.read_exact(&mut hdr_again).unwrap();
        assert_eq!(&hdr_again[..], &payload[512..1024]);
        let stats_after_hit = src.stats();
        assert_eq!(stats_after_hit.http_requests, 3);
        assert!(stats_after_hit.cache_hits >= 1);
    }

    #[test]
    fn http_range_source_cache_evicts_lru_windows_and_bounds_memory() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = build_shared_http_client();
        let window = 16 * 1024;
        let payload = Arc::new(deterministic_large_bytes(window * 8));
        let reqs = Arc::new(AtomicUsize::new(0));
        let base_url = rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            spawn_mock_range_server(
                &handle,
                payload.clone(),
                MockRangeBehavior::Normal206,
                reqs.clone(),
            )
            .await
        });

        let mut src = rt
            .block_on(HttpRangeSource::open_with_config(
                rt.handle().clone(),
                client,
                &base_url,
                "track-lru",
                "",
                StreamCancellation::new(),
                window,
                3, // max 3 windows => 48 KiB memory bound
                false,
            ))
            .unwrap();

        let mut one = [0u8; 64];
        // Read window 1, 2, 3 -> evicts window 0
        for w in 1u64..=3 {
            src.seek(SeekFrom::Start(w * window as u64)).unwrap();
            src.read_exact(&mut one).unwrap();
            assert_eq!(
                &one[..],
                &payload[(w as usize) * window..(w as usize) * window + 64]
            );
        }
        // Re-touch window 1 (cache hit, promotes above 2)
        src.seek(SeekFrom::Start(1 * window as u64)).unwrap();
        src.read_exact(&mut one).unwrap();

        // Fetch window 4 -> must evict LRU window 2 (keeping 1, 3, 4)
        src.seek(SeekFrom::Start(4 * window as u64)).unwrap();
        src.read_exact(&mut one).unwrap();

        let stats = src.stats();
        assert!(stats.cached_windows <= 3);
        assert!(stats.cached_bytes <= 3 * window);
        assert!(stats.cache_evictions >= 2);

        // Seeking back to promoted window 1 is still a cache hit (no extra HTTP request)
        let reqs_before = stats.http_requests;
        src.seek(SeekFrom::Start(1 * window as u64)).unwrap();
        src.read_exact(&mut one).unwrap();
        assert_eq!(src.stats().http_requests, reqs_before);
    }

    #[test]
    fn http_range_source_sequential_prefetch_warms_next_window() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = build_shared_http_client();
        let window = 32 * 1024;
        let payload = Arc::new(deterministic_large_bytes(window * 4));
        let reqs = Arc::new(AtomicUsize::new(0));
        let base_url = rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            spawn_mock_range_server(
                &handle,
                payload.clone(),
                MockRangeBehavior::Normal206,
                reqs.clone(),
            )
            .await
        });

        let mut src = rt
            .block_on(HttpRangeSource::open_with_config(
                rt.handle().clone(),
                client,
                &base_url,
                "track-prefetch",
                "tok",
                StreamCancellation::new(),
                window,
                16,
                true,
            ))
            .unwrap();

        // Read sequentially past window 0 midpoint + wait briefly for background prefetch of window 1/2
        let mut buf = vec![0u8; window];
        src.read_exact(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), &payload[..window]);

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline && src.stats().cached_windows < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            src.stats().cached_windows >= 2,
            "sequential prefetch should warm window 1"
        );
    }

    #[test]
    fn http_range_source_rejects_200_ok_and_malformed_content_range_without_full_download() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = build_shared_http_client();
        let payload = Arc::new(vec![0x5Au8; 512 * 1024]);

        let reqs_200 = Arc::new(AtomicUsize::new(0));
        let url_200 = rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            spawn_mock_range_server(
                &handle,
                payload.clone(),
                MockRangeBehavior::IgnoreRangeReturn200,
                reqs_200.clone(),
            )
            .await
        });
        let err_200 = rt
            .block_on(HttpRangeSource::open(
                rt.handle().clone(),
                client.clone(),
                &url_200,
                "t",
                "",
                StreamCancellation::new(),
            ))
            .err()
            .expect("server returning 200 OK instead of 206 must be rejected");
        assert_eq!(err_200, RangeStreamError::RangeNotSupported);

        let reqs_bad = Arc::new(AtomicUsize::new(0));
        let url_bad = rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            spawn_mock_range_server(
                &handle,
                payload,
                MockRangeBehavior::MalformedContentRange,
                reqs_bad,
            )
            .await
        });
        let err_bad = rt
            .block_on(HttpRangeSource::open(
                rt.handle().clone(),
                client,
                &url_bad,
                "t",
                "",
                StreamCancellation::new(),
            ))
            .err()
            .expect("malformed Content-Range must be rejected");
        assert!(matches!(
            err_bad,
            RangeStreamError::MalformedRangeResponse(_)
        ));
    }

    #[test]
    fn http_range_source_cancels_inflight_requests_immediately() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = build_shared_http_client();
        let payload = Arc::new(deterministic_large_bytes(128 * 1024));
        let reqs = Arc::new(AtomicUsize::new(0));
        let base_url = rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            spawn_mock_range_server(
                &handle,
                payload,
                MockRangeBehavior::DelayRequests(Duration::from_secs(5)),
                reqs,
            )
            .await
        });

        let cancel = StreamCancellation::new();
        let cancel_trigger = cancel.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            cancel_trigger.cancel();
        });

        let start = std::time::Instant::now();
        let res = rt.block_on(HttpRangeSource::open(
            rt.handle().clone(),
            client,
            &base_url,
            "track-slow",
            "",
            cancel,
        ));
        let elapsed = start.elapsed();
        assert_eq!(res.err(), Some(RangeStreamError::Cancelled));
        assert!(
            elapsed < Duration::from_secs(1),
            "cancellation should abort 5s pending request promptly, took {elapsed:?}"
        );
    }

    #[test]
    fn small_track_still_streams_into_bounded_disk_cache() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = build_shared_http_client();
        let dir = temp_cache_dir("small_disk_cache");
        let payload = Arc::new(deterministic_large_bytes(32 * 1024));
        let reqs = Arc::new(AtomicUsize::new(0));
        let base_url = rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            spawn_mock_range_server(&handle, payload.clone(), MockRangeBehavior::Normal206, reqs)
                .await
        });

        let tr: Track = serde_json::from_value(serde_json::json!({
            "id": "00000000-0000-4000-8000-000000000010",
            "title": "Small",
            "duration_ms": 10_000,
            "track_number": 1,
            "disc_number": 1,
            "album_id": "00000000-0000-4000-8000-000000000020",
            "file_path": "/m/small.flac",
            "file_format": "flac",
            "file_size": payload.len() as i64,
            "bitrate": null,
            "sample_rate": 44_100,
            "channels": 2,
            "created_at": "",
            "updated_at": "",
            "artist_ids": []
        }))
        .expect("construct test Track");

        let (path, bytes) = rt
            .block_on(stream_track_to_bounded_cache(
                &client, &base_url, "", &tr, &dir,
            ))
            .expect("small track cached cleanly");
        assert_eq!(bytes, payload.len() as u64);
        assert_eq!(std::fs::read(&path).unwrap(), *payload);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
