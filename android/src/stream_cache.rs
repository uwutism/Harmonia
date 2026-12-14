use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, ETAG, LAST_MODIFIED, RANGE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const STREAM_BLOCK_SIZE: u64 = 256 * 1024; // 256 KiB
pub const INITIAL_PROBE_BYTES: u64 = 64 * 1024; // 64 KiB initial probe
pub const DEFAULT_MAX_STREAM_CACHE_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB
pub const MIN_STREAM_CACHE_BYTES: u64 = 32 * 1024 * 1024; // 32 MiB
pub const MAX_STREAM_CACHE_BYTES: u64 = 2048 * 1024 * 1024; // 2048 MiB
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(45);
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(15);
const TCP_KEEPALIVE: Duration = Duration::from_secs(30);
const MAX_TRANSIENT_RETRIES: usize = 2;
const RETRY_BACKOFF_MS: [u64; MAX_TRANSIENT_RETRIES] = [200, 500];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamCacheError {
    #[error("unauthorized or expired credentials")]
    Unauthorized,
    #[error("track audio not found")]
    NotFound,
    #[error("invalid byte range requested")]
    RangeNotSatisfiable,
    #[error("invalid server response: {0}")]
    InvalidResponse(String),
    #[error("http error {0}")]
    Http(u16),
    #[error("network stream failure: {0}")]
    Network(String),
    #[error("stale generation")]
    StaleGeneration,
    #[error("stream session closed or unknown")]
    SessionClosed,
    #[error("io error: {0}")]
    Io(String),
}

impl StreamCacheError {
    /// Maps a stream cache failure into a structured negative JNI open error code:
    /// `-401` auth, `-404` not found, `-416` range, `-501` unsupported/no ffmpeg,
    /// `-408` timeout, `-500` 5xx, `-2` network, `-3` cancelled/stale, `-1` generic.
    pub fn to_jni_open_code(&self) -> i64 {
        match self {
            Self::Unauthorized => -401,
            Self::NotFound => -404,
            Self::RangeNotSatisfiable => -416,
            Self::Http(501) => -501,
            Self::Http(408) => -408,
            Self::Http(code) if *code >= 500 => -500,
            Self::Http(code) => -(*code as i64),
            Self::StaleGeneration | Self::SessionClosed => -3,
            Self::Network(msg) => {
                let lower = msg.to_ascii_lowercase();
                if lower.contains("timed out") || lower.contains("timeout") {
                    -408
                } else {
                    -2
                }
            }
            Self::InvalidResponse(_) | Self::Io(_) => -1,
        }
    }

    pub fn is_cancelled_or_closed(&self) -> bool {
        matches!(self, Self::StaleGeneration | Self::SessionClosed)
    }
}

static LAST_STREAM_ERROR: OnceLock<Mutex<String>> = OnceLock::new();
static CANCELLED_OPEN_TOKENS: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();

fn cancelled_open_tokens() -> &'static Mutex<HashSet<u64>> {
    CANCELLED_OPEN_TOKENS.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn record_last_stream_error(msg: impl Into<String>) {
    let text = msg.into();
    if !text.is_empty() {
        eprintln!("[harmonia-stream-cache] {text}");
    }
    let lock = LAST_STREAM_ERROR.get_or_init(|| Mutex::new(String::new()));
    *lock.lock().unwrap() = text;
}

pub fn last_stream_error() -> String {
    LAST_STREAM_ERROR
        .get()
        .map(|l| l.lock().unwrap().clone())
        .unwrap_or_default()
}

pub fn cancel_stream_open(open_token: u64) {
    if open_token == 0 {
        return;
    }
    let mut set = cancelled_open_tokens().lock().unwrap();
    if set.len() > 256 {
        set.clear();
    }
    set.insert(open_token);
}

fn is_open_cancelled(open_token: u64) -> bool {
    if open_token == 0 {
        return false;
    }
    cancelled_open_tokens().lock().unwrap().contains(&open_token)
}

fn clear_open_token(open_token: u64) {
    if open_token != 0 {
        cancelled_open_tokens().lock().unwrap().remove(&open_token);
    }
}

async fn run_cancellable<F, T>(
    fut: F,
    gen_check: &dyn Fn() -> bool,
) -> Result<T, StreamCacheError>
where
    F: std::future::Future<Output = T>,
{
    tokio::pin!(fut);
    loop {
        if !gen_check() {
            return Err(StreamCacheError::StaleGeneration);
        }
        tokio::select! {
            biased;
            val = &mut fut => return Ok(val),
            _ = tokio::time::sleep(Duration::from_millis(100)) => {
                if !gen_check() {
                    return Err(StreamCacheError::StaleGeneration);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StreamCacheEntry {
    pub track_id: String,
    pub dir_name: String,
    #[serde(default)]
    pub quality_id: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    pub total_size: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub cached_blocks: BTreeSet<u64>,
    pub bytes_on_disk: u64,
    pub last_accessed_ms: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StreamCacheIndex {
    entries: HashMap<String, StreamCacheEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamCacheReconcileReport {
    pub orphaned_dirs_removed: usize,
    pub stale_entries_removed: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamCacheStats {
    pub total_bytes: u64,
    pub entry_count: usize,
    pub pinned_count: usize,
    pub http_requests: u64,
    pub bytes_fetched: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
}

struct InFlightBlock {
    state: Mutex<Option<Result<Arc<Vec<u8>>, StreamCacheError>>>,
    cvar: Condvar,
}

impl InFlightBlock {
    fn new() -> Self {
        Self {
            state: Mutex::new(None),
            cvar: Condvar::new(),
        }
    }

    fn complete(&self, res: Result<Arc<Vec<u8>>, StreamCacheError>) {
        let mut guard = self.state.lock().unwrap();
        *guard = Some(res);
        self.cvar.notify_all();
    }

    fn wait(&self) -> Result<Arc<Vec<u8>>, StreamCacheError> {
        let mut guard = self.state.lock().unwrap();
        while guard.is_none() {
            guard = self.cvar.wait(guard).unwrap();
        }
        guard.as_ref().unwrap().clone()
    }
}

/// Bounded, block-based temporary streaming cache stored under `<app_cache_dir>/stream_cache/`.
/// Strictly isolated from `<app_data_dir>/downloads/` (Stage 5A) and `<app_cache_dir>/artwork/`.
/// Never persists bearer tokens.
pub struct StreamCache {
    root_dir: PathBuf,
    blocks_dir: PathBuf,
    index_path: PathBuf,
    max_bytes: AtomicU64,
    entries: Mutex<HashMap<String, StreamCacheEntry>>,
    active_pins: Mutex<HashMap<String, usize>>,
    in_flight: Mutex<HashMap<(String, u64), Arc<InFlightBlock>>>,
    io_lock: Mutex<()>,
    rt: tokio::runtime::Runtime,
    client: RwLock<reqwest::Client>,
    http_requests: AtomicU64,
    bytes_fetched: AtomicU64,
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
}

impl StreamCache {
    pub fn open(app_cache_dir: &Path) -> Result<Self, String> {
        Self::with_limit(app_cache_dir, DEFAULT_MAX_STREAM_CACHE_BYTES)
    }

    pub fn with_limit(app_cache_dir: &Path, max_bytes: u64) -> Result<Self, String> {
        let root_dir = app_cache_dir.join("stream_cache");
        let blocks_dir = root_dir.join("blocks");
        let index_path = root_dir.join("index.json");

        fs::create_dir_all(&blocks_dir)
            .map_err(|e| format!("failed to create stream_cache/blocks: {e}"))?;

        let mut entries = load_index_safe(&index_path);
        let mut changed = false;

        // Reconcile index against actual block files on disk.
        entries.retain(|_, entry| {
            let track_dir = blocks_dir.join(&entry.dir_name);
            if !track_dir.is_dir() {
                changed = true;
                return false;
            }
            let mut actual_bytes = 0u64;
            let mut valid_blocks = BTreeSet::new();
            for &blk_idx in &entry.cached_blocks {
                let blk_path = track_dir.join(format!("{blk_idx}.blk"));
                if let Ok(meta) = fs::metadata(&blk_path) {
                    if meta.is_file() && meta.len() > 0 {
                        actual_bytes = actual_bytes.saturating_add(meta.len());
                        valid_blocks.insert(blk_idx);
                        continue;
                    }
                }
                changed = true;
            }
            if valid_blocks.len() != entry.cached_blocks.len() || actual_bytes != entry.bytes_on_disk
            {
                entry.cached_blocks = valid_blocks;
                entry.bytes_on_disk = actual_bytes;
                changed = true;
            }
            !entry.cached_blocks.is_empty() || entry.total_size.is_some()
        });

        // Clean up any leftover .tmp files in blocks_dir subdirectories.
        if let Ok(dirs) = fs::read_dir(&blocks_dir) {
            for dir_entry in dirs.flatten() {
                let p = dir_entry.path();
                if p.is_dir() {
                    if let Ok(files) = fs::read_dir(&p) {
                        for f in files.flatten() {
                            let fp = f.path();
                            if fp
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(|s| s.ends_with(".tmp"))
                                .unwrap_or(false)
                            {
                                let _ = fs::remove_file(fp);
                            }
                        }
                    }
                }
            }
        }

        if changed {
            let _ = save_index_atomic(&index_path, &entries);
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build stream_cache runtime: {e}"))?;

        let client = build_http_client(&rt)?;

        let cache = Self {
            root_dir,
            blocks_dir,
            index_path,
            max_bytes: AtomicU64::new(max_bytes),
            entries: Mutex::new(entries),
            active_pins: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
            io_lock: Mutex::new(()),
            rt,
            client: RwLock::new(client),
            http_requests: AtomicU64::new(0),
            bytes_fetched: AtomicU64::new(0),
            cache_hits: AtomicU64::new(0),
            cache_misses: AtomicU64::new(0),
        };
        cache.evict_if_over_budget();
        Ok(cache)
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    fn http_client(&self) -> reqwest::Client {
        self.client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Rebuilds the internal `reqwest::Client`, dropping any stale keep-alive
    /// TCP connections (for example after a Wi-Fi <-> cellular or VPN handover).
    pub fn reset_http_client(&self) {
        if let Ok(fresh) = build_http_client(&self.rt) {
            let mut guard = self.client.write().unwrap_or_else(|e| e.into_inner());
            *guard = fresh;
        }
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes.load(Ordering::Relaxed)
    }

    pub fn set_max_bytes(&self, new_max: u64) {
        let clamped = new_max.clamp(MIN_STREAM_CACHE_BYTES, MAX_STREAM_CACHE_BYTES);
        self.max_bytes.store(clamped, Ordering::Relaxed);
        self.evict_if_over_budget();
    }

    pub fn stats(&self) -> StreamCacheStats {
        let entries = self.entries.lock().unwrap();
        let pins = self.active_pins.lock().unwrap();
        let total_bytes: u64 = entries.values().map(|e| e.bytes_on_disk).sum();
        StreamCacheStats {
            total_bytes,
            entry_count: entries.len(),
            pinned_count: pins.values().filter(|&&c| c > 0).count(),
            http_requests: self.http_requests.load(Ordering::Relaxed),
            bytes_fetched: self.bytes_fetched.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            cache_misses: self.cache_misses.load(Ordering::Relaxed),
        }
    }

    pub fn entry_snapshot(&self, track_id: &str) -> Option<StreamCacheEntry> {
        self.entries.lock().unwrap().get(track_id).cloned()
    }

    pub fn clear_all(&self) -> Result<(), String> {
        let _io = self.io_lock.lock().unwrap();
        let mut entries = self.entries.lock().unwrap();
        let pins = self.active_pins.lock().unwrap();
        entries.retain(|tid, _| pins.get(tid).copied().unwrap_or(0) > 0);
        if let Ok(dirs) = fs::read_dir(&self.blocks_dir) {
            for dir_entry in dirs.flatten() {
                let p = dir_entry.path();
                let dir_name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();
                let is_pinned = entries.values().any(|e| e.dir_name == dir_name);
                if !is_pinned && p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                }
            }
        }
        save_index_atomic(&self.index_path, &entries)
    }

    fn pin_track(&self, track_id: &str) {
        let mut pins = self.active_pins.lock().unwrap();
        *pins.entry(track_id.to_string()).or_insert(0) += 1;
    }

    fn unpin_track(&self, track_id: &str) {
        let mut pins = self.active_pins.lock().unwrap();
        if let Some(count) = pins.get_mut(track_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                pins.remove(track_id);
            }
        }
    }

    fn block_path(&self, dir_name: &str, block_idx: u64) -> PathBuf {
        self.blocks_dir
            .join(dir_name)
            .join(format!("{block_idx}.blk"))
    }

    fn read_cached_block(&self, track_id: &str, block_idx: u64) -> Option<Arc<Vec<u8>>> {
        let (dir_name, has_block) = {
            let mut entries = self.entries.lock().unwrap();
            let entry = entries.get_mut(track_id)?;
            if !entry.cached_blocks.contains(&block_idx) {
                return None;
            }
            entry.last_accessed_ms = now_epoch_ms();
            (entry.dir_name.clone(), true)
        };
        if !has_block {
            return None;
        }
        let path = self.block_path(&dir_name, block_idx);
        let bytes = fs::read(&path).ok()?;
        if bytes.is_empty() {
            return None;
        }
        Some(Arc::new(bytes))
    }

    fn ensure_total_size(
        &self,
        track_id: &str,
        url: &str,
        token: &str,
        gen_check: &dyn Fn() -> bool,
    ) -> Result<u64, StreamCacheError> {
        if !gen_check() {
            return Err(StreamCacheError::StaleGeneration);
        }
        if let Some(total) = self
            .entries
            .lock()
            .unwrap()
            .get(track_id)
            .and_then(|e| e.total_size)
        {
            return Ok(total);
        }
        // Probe block 0 (first 64 KiB if unknown, or full block 0) to discover total_size + validators.
        if url.trim().is_empty() || token.trim().is_empty() {
            return Err(StreamCacheError::Network(
                "offline and track not in stream cache".into(),
            ));
        }
        self.fetch_and_cache_probe(track_id, url, token, gen_check)
    }

    fn fetch_and_cache_probe(
        &self,
        track_id: &str,
        url: &str,
        token: &str,
        gen_check: &dyn Fn() -> bool,
    ) -> Result<u64, StreamCacheError> {
        if !gen_check() {
            return Err(StreamCacheError::StaleGeneration);
        }
        // Fetch block 0 (256 KiB) so the first read at offset 0 is immediately cached too.
        let _ = self.get_or_fetch_block(track_id, url, token, 0, gen_check)?;
        self.entries
            .lock()
            .unwrap()
            .get(track_id)
            .and_then(|e| e.total_size)
            .ok_or_else(|| StreamCacheError::InvalidResponse("missing total track size".into()))
    }

    fn get_or_fetch_block(
        &self,
        track_id: &str,
        url: &str,
        token: &str,
        block_idx: u64,
        gen_check: &dyn Fn() -> bool,
    ) -> Result<Arc<Vec<u8>>, StreamCacheError> {
        if !gen_check() {
            return Err(StreamCacheError::StaleGeneration);
        }
        if let Some(cached) = self.read_cached_block(track_id, block_idx) {
            self.cache_hits.fetch_add(1, Ordering::Relaxed);
            return Ok(cached);
        }
        self.cache_misses.fetch_add(1, Ordering::Relaxed);

        if url.trim().is_empty() || token.trim().is_empty() {
            return Err(StreamCacheError::Network(
                "offline and requested block not cached".into(),
            ));
        }

        // Coalesce concurrent requests for the same (track_id, block_idx).
        let key = (track_id.to_string(), block_idx);
        let (flight, is_leader) = {
            let mut map = self.in_flight.lock().unwrap();
            if let Some(existing) = map.get(&key) {
                (existing.clone(), false)
            } else {
                let created = Arc::new(InFlightBlock::new());
                map.insert(key.clone(), created.clone());
                (created, true)
            }
        };

        if !is_leader {
            let res = flight.wait();
            if !gen_check() {
                return Err(StreamCacheError::StaleGeneration);
            }
            // If the leader was cancelled by its own stale generation, retry as a fresh leader.
            if matches!(res, Err(StreamCacheError::StaleGeneration)) {
                return self.get_or_fetch_block(track_id, url, token, block_idx, gen_check);
            }
            return res;
        }

        let result = self.fetch_block_upstream(track_id, url, token, block_idx, gen_check);
        {
            let mut map = self.in_flight.lock().unwrap();
            map.remove(&key);
        }
        flight.complete(result.clone());
        result
    }

    fn fetch_block_upstream(
        &self,
        track_id: &str,
        url: &str,
        token: &str,
        block_idx: u64,
        gen_check: &dyn Fn() -> bool,
    ) -> Result<Arc<Vec<u8>>, StreamCacheError> {
        let mut last_err: Option<StreamCacheError> = None;
        for attempt in 0..=MAX_TRANSIENT_RETRIES {
            if !gen_check() {
                return Err(StreamCacheError::StaleGeneration);
            }
            match self.fetch_block_upstream_once(track_id, url, token, block_idx, gen_check) {
                Ok(bytes) => return Ok(bytes),
                Err(err) => {
                    let retryable = is_transient_retryable_error(&err);
                    if !retryable || attempt == MAX_TRANSIENT_RETRIES || !gen_check() {
                        return Err(err);
                    }
                    last_err = Some(err);
                    // Drop potentially dead keep-alive sockets before retrying on the active route.
                    self.reset_http_client();
                    let delay_ms = RETRY_BACKOFF_MS[attempt];
                    if !sleep_with_gen_check(delay_ms, gen_check) {
                        return Err(StreamCacheError::StaleGeneration);
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| StreamCacheError::Network("retry exhausted".into())))
    }

    fn fetch_block_upstream_once(
        &self,
        track_id: &str,
        url: &str,
        token: &str,
        block_idx: u64,
        gen_check: &dyn Fn() -> bool,
    ) -> Result<Arc<Vec<u8>>, StreamCacheError> {
        if !gen_check() {
            return Err(StreamCacheError::StaleGeneration);
        }

        let known_total = self
            .entries
            .lock()
            .unwrap()
            .get(track_id)
            .and_then(|e| e.total_size);
        let req_start = block_idx.saturating_mul(STREAM_BLOCK_SIZE);
        if let Some(total) = known_total {
            if req_start >= total {
                return Err(StreamCacheError::RangeNotSatisfiable);
            }
        }
        let req_end = match known_total {
            Some(total) => (req_start + STREAM_BLOCK_SIZE - 1).min(total.saturating_sub(1)),
            None => req_start + STREAM_BLOCK_SIZE - 1,
        };

        self.http_requests.fetch_add(1, Ordering::Relaxed);
        let client = self.http_client();
        let mut resp = self
            .rt
            .block_on(async {
                run_cancellable(
                    client
                        .get(url)
                        .bearer_auth(token)
                        .header(RANGE, format!("bytes={req_start}-{req_end}"))
                        .send(),
                    gen_check,
                )
                .await
            })?
            .map_err(|e| StreamCacheError::Network(e.to_string()))?;

        if !gen_check() {
            return Err(StreamCacheError::StaleGeneration);
        }

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(StreamCacheError::Unauthorized);
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(StreamCacheError::NotFound);
        }
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(StreamCacheError::RangeNotSatisfiable);
        }
        if !status.is_success() {
            return Err(StreamCacheError::Http(status.as_u16()));
        }

        let resp_etag = header_str(resp.headers(), ETAG);
        let resp_last_mod = header_str(resp.headers(), LAST_MODIFIED);
        let resp_quality = resp
            .headers()
            .get("X-Harmonia-Stream-Quality")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let resp_format = resp
            .headers()
            .get("X-Harmonia-Stream-Format")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let content_range_hdr = header_str(resp.headers(), CONTENT_RANGE);
        let content_len_hdr = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());

        let is_partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
        let parsed_range = if is_partial {
            let cr = content_range_hdr
                .as_deref()
                .ok_or_else(|| StreamCacheError::InvalidResponse("206 missing Content-Range".into()))?;
            let (start, end, total) = parse_206_content_range(cr).ok_or_else(|| {
                StreamCacheError::InvalidResponse(format!("invalid Content-Range: {cr}"))
            })?;
            if start != req_start || end < start {
                return Err(StreamCacheError::InvalidResponse(format!(
                    "unexpected Content-Range {start}-{end} for requested {req_start}-{req_end}"
                )));
            }
            if let Some(t) = total {
                if end >= t {
                    return Err(StreamCacheError::InvalidResponse(format!(
                        "Content-Range end {end} >= total {t}"
                    )));
                }
            }
            Some((start, end, total))
        } else {
            None
        };

        if let Some((start, end, total_opt)) = parsed_range {
            let expected_span = end - start + 1;
            let mut body = Vec::with_capacity(expected_span.min(STREAM_BLOCK_SIZE) as usize);
            loop {
                let next_chunk = self
                    .rt
                    .block_on(async { run_cancellable(resp.chunk(), gen_check).await })?
                    .map_err(|e| StreamCacheError::Network(e.to_string()))?;
                let Some(chunk) = next_chunk else {
                    break;
                };
                body.extend_from_slice(&chunk);
            }

            if !gen_check() {
                return Err(StreamCacheError::StaleGeneration);
            }

            if let Some(cl) = content_len_hdr {
                if cl != body.len() as u64 {
                    return Err(StreamCacheError::Network(format!(
                        "truncated response: expected {cl} bytes, got {}",
                        body.len()
                    )));
                }
            }

            self.bytes_fetched
                .fetch_add(body.len() as u64, Ordering::Relaxed);

            if body.len() as u64 != expected_span {
                return Err(StreamCacheError::InvalidResponse(format!(
                    "206 body length {} != Content-Range span {expected_span}",
                    body.len()
                )));
            }
            let resolved_total = total_opt.or(known_total);
            self.commit_block_with_validation(
                track_id,
                block_idx,
                &body,
                resolved_total,
                resp_etag,
                resp_last_mod,
                resp_quality,
                resp_format,
            )?;
            Ok(Arc::new(body))
        } else {
            // 200 OK fallback: stream chunks directly into 256 KiB block files without
            // buffering an entire large FLAC track in RAM.
            self.stream_full_body_blocks(
                track_id,
                block_idx,
                &mut resp,
                content_len_hdr,
                resp_etag,
                resp_last_mod,
                resp_quality,
                resp_format,
                gen_check,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stream_full_body_blocks(
        &self,
        track_id: &str,
        requested_block_idx: u64,
        resp: &mut reqwest::Response,
        content_len_hdr: Option<u64>,
        etag: Option<String>,
        last_modified: Option<String>,
        quality_id: Option<String>,
        format: Option<String>,
        gen_check: &dyn Fn() -> bool,
    ) -> Result<Arc<Vec<u8>>, StreamCacheError> {
        let dir_name = {
            let entries = self.entries.lock().unwrap();
            entries
                .get(track_id)
                .map(|e| e.dir_name.clone())
                .unwrap_or_else(|| safe_track_dir_name(track_id))
        };
        let staging_dir_name = format!(
            "{}__200tmp_{}",
            dir_name,
            now_epoch_ms()
        );
        let staging_dir = self.blocks_dir.join(&staging_dir_name);
        let _ = fs::remove_dir_all(&staging_dir);
        fs::create_dir_all(&staging_dir).map_err(|e| StreamCacheError::Io(e.to_string()))?;

        let block_cap = STREAM_BLOCK_SIZE as usize;
        let mut block_buf: Vec<u8> = Vec::with_capacity(block_cap);
        let mut cur_blk_idx: u64 = 0;
        let mut total_written: u64 = 0;
        let mut inserted_blocks = BTreeSet::new();
        let mut requested_block: Option<Vec<u8>> = None;

        let stream_res: Result<(), StreamCacheError> = (|| {
            loop {
                let next_chunk = self
                    .rt
                    .block_on(async { run_cancellable(resp.chunk(), gen_check).await })?
                    .map_err(|e| StreamCacheError::Network(e.to_string()))?;
                let Some(chunk) = next_chunk else {
                    break;
                };
                self.bytes_fetched
                    .fetch_add(chunk.len() as u64, Ordering::Relaxed);
                let mut slice = chunk.as_ref();
                while !slice.is_empty() {
                    let room = block_cap - block_buf.len();
                    let take = room.min(slice.len());
                    block_buf.extend_from_slice(&slice[..take]);
                    slice = &slice[take..];
                    if block_buf.len() == block_cap {
                        self.write_block_file(&staging_dir_name, cur_blk_idx, &block_buf)?;
                        if cur_blk_idx == requested_block_idx {
                            requested_block = Some(block_buf.clone());
                        }
                        inserted_blocks.insert(cur_blk_idx);
                        total_written = total_written.saturating_add(block_buf.len() as u64);
                        block_buf.clear();
                        cur_blk_idx += 1;
                    }
                }
            }
            if !gen_check() {
                return Err(StreamCacheError::StaleGeneration);
            }
            if !block_buf.is_empty() {
                self.write_block_file(&staging_dir_name, cur_blk_idx, &block_buf)?;
                if cur_blk_idx == requested_block_idx {
                    requested_block = Some(block_buf.clone());
                }
                inserted_blocks.insert(cur_blk_idx);
                total_written = total_written.saturating_add(block_buf.len() as u64);
                block_buf.clear();
            }
            if let Some(cl) = content_len_hdr {
                if cl != total_written {
                    return Err(StreamCacheError::Network(format!(
                        "200 response length mismatch: expected {cl}, got {total_written}"
                    )));
                }
            }
            Ok(())
        })();

        if let Err(err) = stream_res {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err);
        }

        let _io = self.io_lock.lock().unwrap();
        let target_dir = self.blocks_dir.join(&dir_name);
        let _ = fs::remove_dir_all(&target_dir);
        if let Err(err) = fs::rename(&staging_dir, &target_dir) {
            // Fallback copy if cross-device or transient lock on Windows.
            fs::create_dir_all(&target_dir).map_err(|e| StreamCacheError::Io(e.to_string()))?;
            for &blk_idx in &inserted_blocks {
                let src = staging_dir.join(format!("{blk_idx}.blk"));
                let dst = target_dir.join(format!("{blk_idx}.blk"));
                if let Err(e2) = fs::rename(&src, &dst) {
                    let _ = fs::remove_dir_all(&staging_dir);
                    return Err(StreamCacheError::Io(format!(
                        "failed to finalize streamed 200 block {blk_idx}: {err}; {e2}"
                    )));
                }
            }
            let _ = fs::remove_dir_all(&staging_dir);
        }

        {
            let mut entries = self.entries.lock().unwrap();
            let entry = entries
                .entry(track_id.to_string())
                .or_insert_with(|| StreamCacheEntry {
                    track_id: track_id.to_string(),
                    dir_name: dir_name.clone(),
                    quality_id: quality_id.clone(),
                    format: format.clone(),
                    total_size: Some(total_written),
                    etag: etag.clone(),
                    last_modified: last_modified.clone(),
                    cached_blocks: BTreeSet::new(),
                    bytes_on_disk: 0,
                    last_accessed_ms: now_epoch_ms(),
                });
            entry.dir_name = dir_name;
            entry.total_size = Some(total_written);
            entry.etag = etag;
            entry.last_modified = last_modified;
            if quality_id.is_some() {
                entry.quality_id = quality_id;
            }
            if format.is_some() {
                entry.format = format;
            }
            entry.cached_blocks = inserted_blocks;
            entry.bytes_on_disk = total_written;
            entry.last_accessed_ms = now_epoch_ms();
            let _ = save_index_atomic(&self.index_path, &entries);
        }
        self.evict_if_over_budget_locked();

        requested_block
            .map(Arc::new)
            .ok_or(StreamCacheError::RangeNotSatisfiable)
    }

    fn commit_block_with_validation(
        &self,
        track_id: &str,
        block_idx: u64,
        data: &[u8],
        total_size: Option<u64>,
        etag: Option<String>,
        last_modified: Option<String>,
        quality_id: Option<String>,
        format: Option<String>,
    ) -> Result<(), StreamCacheError> {
        let _io = self.io_lock.lock().unwrap();
        let (dir_name, prev_len) = {
            let mut entries = self.entries.lock().unwrap();
            let entry = entries
                .entry(track_id.to_string())
                .or_insert_with(|| StreamCacheEntry {
                    track_id: track_id.to_string(),
                    dir_name: safe_track_dir_name(track_id),
                    quality_id: quality_id.clone(),
                    format: format.clone(),
                    total_size,
                    etag: etag.clone(),
                    last_modified: last_modified.clone(),
                    cached_blocks: BTreeSet::new(),
                    bytes_on_disk: 0,
                    last_accessed_ms: now_epoch_ms(),
                });

            if source_changed(entry, total_size, etag.as_deref(), last_modified.as_deref()) {
                let track_dir = self.blocks_dir.join(&entry.dir_name);
                let _ = fs::remove_dir_all(&track_dir);
                entry.cached_blocks.clear();
                entry.bytes_on_disk = 0;
                entry.total_size = total_size;
                entry.etag = etag.clone();
                entry.last_modified = last_modified.clone();
                entry.quality_id = quality_id.clone();
                entry.format = format.clone();
            } else {
                if entry.total_size.is_none() {
                    entry.total_size = total_size;
                }
                if entry.etag.is_none() {
                    entry.etag = etag;
                }
                if entry.last_modified.is_none() {
                    entry.last_modified = last_modified;
                }
            }
            let prev_len = if entry.cached_blocks.contains(&block_idx) {
                fs::metadata(self.block_path(&entry.dir_name, block_idx))
                    .map(|m| m.len())
                    .unwrap_or(0)
            } else {
                0
            };
            entry.last_accessed_ms = now_epoch_ms();
            (entry.dir_name.clone(), prev_len)
        };

        self.write_block_file(&dir_name, block_idx, data)?;

        {
            let mut entries = self.entries.lock().unwrap();
            if let Some(entry) = entries.get_mut(track_id) {
                if entry.quality_id.is_none() {
                    entry.quality_id = quality_id;
                }
                if entry.format.is_none() {
                    entry.format = format;
                }
                entry.cached_blocks.insert(block_idx);
                entry.bytes_on_disk = entry
                    .bytes_on_disk
                    .saturating_sub(prev_len)
                    .saturating_add(data.len() as u64);
                entry.last_accessed_ms = now_epoch_ms();
            }
            let _ = save_index_atomic(&self.index_path, &entries);
        }
        self.evict_if_over_budget_locked();
        Ok(())
    }

    fn write_block_file(
        &self,
        dir_name: &str,
        block_idx: u64,
        data: &[u8],
    ) -> Result<(), StreamCacheError> {
        let track_dir = self.blocks_dir.join(dir_name);
        fs::create_dir_all(&track_dir).map_err(|e| StreamCacheError::Io(e.to_string()))?;
        let dest = track_dir.join(format!("{block_idx}.blk"));
        let tmp = track_dir.join(format!("{block_idx}.blk.tmp"));
        {
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|e| StreamCacheError::Io(e.to_string()))?;
            f.write_all(data)
                .map_err(|e| StreamCacheError::Io(e.to_string()))?;
            f.sync_all()
                .map_err(|e| StreamCacheError::Io(e.to_string()))?;
        }
        if let Err(err) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&dest);
            if let Err(err2) = fs::rename(&tmp, &dest) {
                let _ = fs::remove_file(&tmp);
                return Err(StreamCacheError::Io(format!(
                    "failed to commit block {block_idx}: {err}; {err2}"
                )));
            }
        }
        Ok(())
    }

    pub fn evict_if_over_budget(&self) {
        let _io = self.io_lock.lock().unwrap();
        self.evict_if_over_budget_locked();
    }

    /// Reconciles `stream_cache/` entries and `blocks/` directories against disk,
    /// respecting active playback pins.
    pub fn reconcile(&self) -> StreamCacheReconcileReport {
        let mut report = StreamCacheReconcileReport::default();
        let _io = self.io_lock.lock().unwrap();
        let mut entries = self.entries.lock().unwrap();
        let pins = self.active_pins.lock().unwrap();
        let mut changed = false;

        entries.retain(|tid, entry| {
            if pins.get(tid).copied().unwrap_or(0) > 0 {
                return true;
            }
            let track_dir = self.blocks_dir.join(&entry.dir_name);
            if !track_dir.is_dir() {
                report.stale_entries_removed += 1;
                changed = true;
                return false;
            }
            if let Ok(files) = fs::read_dir(&track_dir) {
                for f in files.flatten() {
                    let fp = f.path();
                    if fp
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|s| s.ends_with(".tmp"))
                        .unwrap_or(false)
                    {
                        let _ = fs::remove_file(fp);
                    }
                }
            }
            let mut actual_bytes = 0u64;
            let mut valid_blocks = BTreeSet::new();
            for &blk_idx in &entry.cached_blocks {
                let blk_path = track_dir.join(format!("{blk_idx}.blk"));
                if let Ok(meta) = fs::metadata(&blk_path) {
                    if meta.is_file() && meta.len() > 0 {
                        actual_bytes = actual_bytes.saturating_add(meta.len());
                        valid_blocks.insert(blk_idx);
                        continue;
                    }
                }
                changed = true;
            }
            if valid_blocks.len() != entry.cached_blocks.len() || actual_bytes != entry.bytes_on_disk
            {
                entry.cached_blocks = valid_blocks;
                entry.bytes_on_disk = actual_bytes;
                changed = true;
            }
            let keep = !entry.cached_blocks.is_empty() || entry.total_size.is_some();
            if !keep {
                let _ = fs::remove_dir_all(&track_dir);
                report.stale_entries_removed += 1;
                changed = true;
            }
            keep
        });

        let referenced_dirs: HashSet<String> =
            entries.values().map(|e| e.dir_name.clone()).collect();
        if let Ok(dirs) = fs::read_dir(&self.blocks_dir) {
            for dir_entry in dirs.flatten() {
                let p = dir_entry.path();
                if !p.is_dir() {
                    continue;
                }
                let dir_name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if !referenced_dirs.contains(dir_name) && fs::remove_dir_all(&p).is_ok() {
                    report.orphaned_dirs_removed += 1;
                }
            }
        }

        if changed {
            let _ = save_index_atomic(&self.index_path, &entries);
        }
        report
    }

    fn evict_if_over_budget_locked(&self) {
        let max_bytes = self.max_bytes();
        let mut entries = self.entries.lock().unwrap();
        let pins = self.active_pins.lock().unwrap();
        let mut total: u64 = entries.values().map(|e| e.bytes_on_disk).sum();
        if total <= max_bytes {
            return;
        }

        let mut candidates: Vec<(String, String, u64, u64)> = entries
            .values()
            .filter(|e| pins.get(&e.track_id).copied().unwrap_or(0) == 0)
            .map(|e| {
                (
                    e.track_id.clone(),
                    e.dir_name.clone(),
                    e.bytes_on_disk,
                    e.last_accessed_ms,
                )
            })
            .collect();
        // Oldest last_accessed_ms first.
        candidates.sort_by_key(|(_, _, _, ts)| *ts);

        let mut removed_any = false;
        for (tid, dir_name, bytes, _) in candidates {
            if total <= max_bytes {
                break;
            }
            let track_dir = self.blocks_dir.join(&dir_name);
            let _ = fs::remove_dir_all(&track_dir);
            entries.remove(&tid);
            total = total.saturating_sub(bytes);
            removed_any = true;
        }
        if removed_any {
            let _ = save_index_atomic(&self.index_path, &entries);
        }
    }
}

fn source_changed(
    entry: &StreamCacheEntry,
    new_total: Option<u64>,
    new_etag: Option<&str>,
    new_last_mod: Option<&str>,
) -> bool {
    if let (Some(old_t), Some(new_t)) = (entry.total_size, new_total) {
        if old_t != new_t {
            return true;
        }
    }
    if let (Some(old_e), Some(new_e)) = (entry.etag.as_deref(), new_etag) {
        if old_e != new_e {
            return true;
        }
    }
    if let (Some(old_m), Some(new_m)) = (entry.last_modified.as_deref(), new_last_mod) {
        if old_m != new_m {
            return true;
        }
    }
    false
}

/// Active pinned stream session backed by `StreamCache`.
pub struct StreamSession {
    cache: Arc<StreamCache>,
    track_id: String,
    url: String,
    token: String,
    total_len: u64,
    active_gen: AtomicU64,
    closed: AtomicBool,
}

impl StreamSession {
    pub fn total_len(&self) -> u64 {
        self.total_len
    }

    pub fn advance_generation(&self, new_gen: u64) {
        self.active_gen.store(new_gen, Ordering::Release);
    }

    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.cache.unpin_track(&self.track_id);
            self.cache.evict_if_over_budget();
        }
    }

    pub fn read_at(
        &self,
        gen: u64,
        position: u64,
        buf: &mut [u8],
    ) -> Result<usize, StreamCacheError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(StreamCacheError::SessionClosed);
        }
        if self.active_gen.load(Ordering::Acquire) != gen {
            return Err(StreamCacheError::StaleGeneration);
        }
        if buf.is_empty() {
            return Ok(0);
        }
        if position >= self.total_len {
            return Ok(0);
        }

        let gen_check = || {
            !self.closed.load(Ordering::Acquire)
                && self.active_gen.load(Ordering::Acquire) == gen
        };

        let block_idx = position / STREAM_BLOCK_SIZE;
        let block_offset = (position % STREAM_BLOCK_SIZE) as usize;
        let block = self.cache.get_or_fetch_block(
            &self.track_id,
            &self.url,
            &self.token,
            block_idx,
            &gen_check,
        )?;

        if !gen_check() {
            return Err(StreamCacheError::StaleGeneration);
        }

        if block_offset >= block.len() {
            return Ok(0);
        }
        let avail = block.len() - block_offset;
        let to_copy = avail.min(buf.len());
        buf[..to_copy].copy_from_slice(&block[block_offset..block_offset + to_copy]);
        Ok(to_copy)
    }
}

impl Drop for StreamSession {
    fn drop(&mut self) {
        self.close();
    }
}

static GLOBAL_STREAM_CACHE: OnceLock<Arc<StreamCache>> = OnceLock::new();
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
static SESSIONS: OnceLock<Mutex<HashMap<u64, Arc<StreamSession>>>> = OnceLock::new();

fn sessions_map() -> &'static Mutex<HashMap<u64, Arc<StreamSession>>> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn init_global_stream_cache(app_cache_dir: &Path) -> Result<Arc<StreamCache>, String> {
    if let Some(existing) = GLOBAL_STREAM_CACHE.get() {
        return Ok(existing.clone());
    }
    let cache = Arc::new(StreamCache::open(app_cache_dir)?);
    let _ = GLOBAL_STREAM_CACHE.set(cache.clone());
    Ok(GLOBAL_STREAM_CACHE.get().cloned().unwrap_or(cache))
}

pub fn global_stream_cache() -> Option<Arc<StreamCache>> {
    GLOBAL_STREAM_CACHE.get().cloned()
}

/// Drops idle HTTP keep-alive connections in the global `StreamCache` pool.
/// Safe no-op if the global cache has not been initialized yet.
pub fn reset_global_http_client() {
    if let Some(cache) = global_stream_cache() {
        cache.reset_http_client();
    }
}

fn build_http_client(rt: &tokio::runtime::Runtime) -> Result<reqwest::Client, String> {
    let _guard = rt.enter();
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .pool_idle_timeout(POOL_IDLE_TIMEOUT)
        .tcp_keepalive(Some(TCP_KEEPALIVE))
        .build()
        .map_err(|e| format!("failed to build stream_cache HTTP client: {e}"))
}

fn is_transient_retryable_error(err: &StreamCacheError) -> bool {
    matches!(
        err,
        StreamCacheError::Network(_) | StreamCacheError::Http(502 | 503 | 504)
    )
}

fn sleep_with_gen_check(total_ms: u64, gen_check: &dyn Fn() -> bool) -> bool {
    let mut remaining = total_ms;
    while remaining > 0 {
        if !gen_check() {
            return false;
        }
        let step = remaining.min(50);
        std::thread::sleep(Duration::from_millis(step));
        remaining -= step;
    }
    gen_check()
}

pub fn stream_cache_key(track_id: &str, quality_id: &str) -> String {
    let q = quality_id.trim();
    if q.is_empty() || q == "original" {
        track_id.to_string()
    } else {
        format!("{track_id}@{q}")
    }
}

pub fn quality_from_stream_url(url: &str) -> String {
    if let Some((_, q)) = url.split_once("quality=") {
        let raw = q.split('&').next().unwrap_or("").trim();
        if !raw.is_empty() {
            return raw.to_string();
        }
    }
    "original".to_string()
}

pub fn open_stream_session(
    track_id: &str,
    url: &str,
    token: &str,
    gen: u64,
) -> Result<u64, StreamCacheError> {
    open_stream_session_cancellable(track_id, url, token, gen, 0)
}

pub fn open_stream_session_cancellable(
    track_id: &str,
    url: &str,
    token: &str,
    gen: u64,
    open_token: u64,
) -> Result<u64, StreamCacheError> {
    if is_open_cancelled(open_token) {
        clear_open_token(open_token);
        return Err(StreamCacheError::StaleGeneration);
    }
    let quality = quality_from_stream_url(url);
    let cache_key = stream_cache_key(track_id, &quality);
    let cache = global_stream_cache()
        .ok_or_else(|| StreamCacheError::Io("global stream cache not initialized".into()))?;
    let gen_check = || !is_open_cancelled(open_token);
    let res = open_stream_session_with_cancel(cache, &cache_key, url, token, gen, &gen_check);
    clear_open_token(open_token);
    match &res {
        Ok(_) => record_last_stream_error(""),
        Err(err) if !err.is_cancelled_or_closed() => {
            record_last_stream_error(format!("open({track_id}, q={quality}): {err}"));
        }
        Err(_) => {}
    }
    res
}

pub fn stream_session_info(session_id: u64) -> Option<(String, String)> {
    let session = sessions_map().lock().unwrap().get(&session_id).cloned()?;
    let entry = session.cache.entry_snapshot(&session.track_id);
    let q = entry
        .as_ref()
        .and_then(|e| e.quality_id.clone())
        .unwrap_or_else(|| quality_from_stream_url(&session.url));
    let fmt = entry
        .as_ref()
        .and_then(|e| e.format.clone())
        .unwrap_or_else(|| {
            if q.starts_with("mp3_") {
                "mp3".to_string()
            } else {
                "source".to_string()
            }
        });
    Some((q, fmt))
}

pub fn open_stream_session_with(
    cache: Arc<StreamCache>,
    track_id: &str,
    url: &str,
    token: &str,
    gen: u64,
) -> Result<u64, StreamCacheError> {
    let gen_check = || true;
    open_stream_session_with_cancel(cache, track_id, url, token, gen, &gen_check)
}

pub fn open_stream_session_with_cancel(
    cache: Arc<StreamCache>,
    track_id: &str,
    url: &str,
    token: &str,
    gen: u64,
    gen_check: &dyn Fn() -> bool,
) -> Result<u64, StreamCacheError> {
    if !gen_check() {
        return Err(StreamCacheError::StaleGeneration);
    }
    cache.pin_track(track_id);
    let total_len = match cache.ensure_total_size(track_id, url, token, gen_check) {
        Ok(len) => len,
        Err(err) => {
            cache.unpin_track(track_id);
            return Err(err);
        }
    };
    if !gen_check() {
        cache.unpin_track(track_id);
        return Err(StreamCacheError::StaleGeneration);
    }

    let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
    let session = Arc::new(StreamSession {
        cache,
        track_id: track_id.to_string(),
        url: url.to_string(),
        token: token.to_string(),
        total_len,
        active_gen: AtomicU64::new(gen),
        closed: AtomicBool::new(false),
    });
    sessions_map().lock().unwrap().insert(session_id, session);
    Ok(session_id)
}

pub fn stream_session_size(session_id: u64) -> Result<u64, StreamCacheError> {
    let session = sessions_map()
        .lock()
        .unwrap()
        .get(&session_id)
        .cloned()
        .ok_or(StreamCacheError::SessionClosed)?;
    if session.closed.load(Ordering::Acquire) {
        return Err(StreamCacheError::SessionClosed);
    }
    Ok(session.total_len())
}

pub fn stream_session_read_at(
    session_id: u64,
    gen: u64,
    position: u64,
    buf: &mut [u8],
) -> Result<usize, StreamCacheError> {
    let session = sessions_map()
        .lock()
        .unwrap()
        .get(&session_id)
        .cloned()
        .ok_or(StreamCacheError::SessionClosed)?;
    session.read_at(gen, position, buf)
}

pub fn stream_session_advance_gen(session_id: u64, new_gen: u64) {
    if let Some(session) = sessions_map().lock().unwrap().get(&session_id).cloned() {
        session.advance_generation(new_gen);
    }
}

pub fn stream_session_close(session_id: u64) {
    if let Some(session) = sessions_map().lock().unwrap().remove(&session_id) {
        session.close();
    }
}

pub fn safe_track_dir_name(track_id: &str) -> String {
    let sanitized: String = track_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    let mut hasher = Sha256::new();
    hasher.update(track_id.as_bytes());
    let digest = hex::encode(hasher.finalize());
    let short_hash = &digest[..12];
    if sanitized.is_empty() || sanitized != track_id {
        if sanitized.is_empty() {
            format!("trk_{short_hash}")
        } else {
            format!("{sanitized}_{short_hash}")
        }
    } else {
        sanitized
    }
}

fn header_str(headers: &reqwest::header::HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn parse_206_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let trimmed = header.trim();
    let rest = trimmed.strip_prefix("bytes ")?;
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_s, end_s) = range_part.split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    let end = end_s.trim().parse::<u64>().ok()?;
    let total = if total_part.trim() == "*" {
        None
    } else {
        Some(total_part.trim().parse::<u64>().ok()?)
    };
    Some((start, end, total))
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn load_index_safe(index_path: &Path) -> HashMap<String, StreamCacheEntry> {
    let Ok(mut f) = File::open(index_path) else {
        return HashMap::new();
    };
    let mut bytes = Vec::new();
    if f.read_to_end(&mut bytes).is_err() {
        return HashMap::new();
    }
    serde_json::from_slice::<StreamCacheIndex>(&bytes)
        .map(|idx| idx.entries)
        .unwrap_or_default()
}

fn save_index_atomic(
    index_path: &Path,
    entries: &HashMap<String, StreamCacheEntry>,
) -> Result<(), String> {
    if let Some(parent) = index_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create stream_cache dir: {e}"))?;
    }
    let tmp_path = index_path.with_extension("json.tmp");
    let payload = StreamCacheIndex {
        entries: entries.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| format!("serialize index: {e}"))?;
    {
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|e| format!("open stream_cache index.tmp: {e}"))?;
        f.write_all(&bytes)
            .map_err(|e| format!("write stream_cache index.tmp: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("sync stream_cache index.tmp: {e}"))?;
    }
    if let Err(err) = fs::rename(&tmp_path, index_path) {
        let _ = fs::remove_file(index_path);
        fs::rename(&tmp_path, index_path)
            .map_err(|err2| format!("rename stream_cache index.tmp: {err}; {err2}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn jni_open_error_codes_and_last_error_preserve_diagnostics() {
        assert_eq!(StreamCacheError::Unauthorized.to_jni_open_code(), -401);
        assert_eq!(StreamCacheError::NotFound.to_jni_open_code(), -404);
        assert_eq!(StreamCacheError::RangeNotSatisfiable.to_jni_open_code(), -416);
        assert_eq!(StreamCacheError::Http(501).to_jni_open_code(), -501);
        assert_eq!(StreamCacheError::Http(408).to_jni_open_code(), -408);
        assert_eq!(StreamCacheError::Http(503).to_jni_open_code(), -500);
        assert_eq!(
            StreamCacheError::Network("operation timed out".into()).to_jni_open_code(),
            -408
        );
        assert_eq!(
            StreamCacheError::Network("connection reset by peer".into()).to_jni_open_code(),
            -2
        );
        assert_eq!(StreamCacheError::StaleGeneration.to_jni_open_code(), -3);
        assert_eq!(StreamCacheError::SessionClosed.to_jni_open_code(), -3);
        assert_eq!(StreamCacheError::InvalidResponse("bad".into()).to_jni_open_code(), -1);
        assert!(StreamCacheError::StaleGeneration.is_cancelled_or_closed());
        assert!(!StreamCacheError::Network("drop".into()).is_cancelled_or_closed());

        record_last_stream_error("open(t1, q=mp3_192): http error 501");
        assert!(last_stream_error().contains("501"));
        record_last_stream_error("");
        assert!(last_stream_error().is_empty());
    }

    #[test]
    fn open_stream_session_with_cancel_aborts_stalled_request_promptly() {
        let dir = std::env::temp_dir().join(format!(
            "harmonia_sc_cancel_{}_{}",
            std::process::id(),
            now_epoch_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let cache = Arc::new(StreamCache::open(&dir).unwrap());

        let rt = tokio::runtime::Runtime::new().unwrap();
        let addr = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    // Stall 5s to simulate slow cellular transcode.
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
            addr
        });

        let alive = Arc::new(AtomicBool::new(true));
        let alive_bg = alive.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180));
            alive_bg.store(false, Ordering::Release);
        });

        let t0 = std::time::Instant::now();
        let url = format!("http://{addr}/api/v1/stream/slow?quality=mp3_192");
        let res = open_stream_session_with_cancel(
            cache.clone(),
            "slow@mp3_192",
            &url,
            "tok",
            1,
            &|| alive.load(Ordering::Acquire),
        );
        let elapsed = t0.elapsed();
        assert_eq!(res, Err(StreamCacheError::StaleGeneration));
        assert!(
            elapsed < Duration::from_secs(2),
            "expected prompt cancellation, took {:?}",
            elapsed
        );
        assert_eq!(cache.stats().pinned_count, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stream_200_fallback_chunks_directly_into_blocks_without_data_loss() {
        let dir = std::env::temp_dir().join(format!(
            "harmonia_sc_200stream_{}_{}",
            std::process::id(),
            now_epoch_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let cache = Arc::new(StreamCache::open(&dir).unwrap());

        let total_len = (STREAM_BLOCK_SIZE as usize) * 2 + 12345;
        let payload: Vec<u8> = (0..total_len).map(|i| ((i * 31) % 251) as u8).collect();
        let srv_payload = Arc::new(payload.clone());

        let rt = tokio::runtime::Runtime::new().unwrap();
        let addr = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let data = srv_payload.clone();
            tokio::spawn(async move {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = [0u8; 2048];
                    let _ = sock.read(&mut buf).await;
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"stream-200\"\r\nX-Harmonia-Stream-Quality: original\r\nX-Harmonia-Stream-Format: flac\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    for piece in data.chunks(16 * 1024) {
                        let _ = sock.write_all(piece).await;
                    }
                }
            });
            addr
        });

        let url = format!("http://{addr}/api/v1/stream/big200");
        let sid = open_stream_session_with(cache.clone(), "big200", &url, "tok", 1).unwrap();
        assert_eq!(stream_session_size(sid).unwrap(), total_len as u64);

        let mut tail = vec![0u8; 12345];
        let n = stream_session_read_at(sid, 1, STREAM_BLOCK_SIZE * 2, &mut tail).unwrap();
        assert_eq!(n, 12345);
        assert_eq!(&tail[..], &payload[(STREAM_BLOCK_SIZE as usize) * 2..]);
        stream_session_close(sid);

        let snap = cache.entry_snapshot("big200").unwrap();
        assert_eq!(snap.cached_blocks.len(), 3);
        assert_eq!(snap.bytes_on_disk, total_len as u64);
        assert_eq!(snap.quality_id.as_deref(), Some("original"));
        assert_eq!(snap.format.as_deref(), Some("flac"));
        let _ = fs::remove_dir_all(&dir);
    }
}
