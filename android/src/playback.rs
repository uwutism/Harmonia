use crate::bridge;
use rand::seq::SliceRandom;
use reqwest::header::RANGE;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::probe::Hint;

const RANGE_WINDOW_BYTES: u64 = 256 * 1024;
const MAX_CACHED_WINDOW_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackStatus {
    Stopped,
    Loading,
    Playing,
    Paused,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayableTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: String,
    pub artist_id: String,
    pub duration_ms: i64,
    pub file_format: String,
}

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("unauthorized or expired credentials")]
    Unauthorized,
    #[error("track audio not found")]
    NotFound,
    #[error("invalid byte range requested")]
    RangeNotSatisfiable,
    #[error("http error {0}")]
    Http(u16),
    #[error("network stream failure: {0}")]
    Network(String),
    #[error("unsupported or corrupt audio format: {0}")]
    Decode(String),
}

/// Demand-paged HTTP `Range` stream reader backed by `Authorization: Bearer <token>`.
/// Avoids buffering full tracks up front and enables direct byte-range seeking.
pub struct HttpRangeMediaSource {
    rt: tokio::runtime::Runtime,
    client: reqwest::Client,
    url: String,
    token: String,
    total_len: u64,
    pos: u64,
    window_start: u64,
    window_buf: Vec<u8>,
}

impl HttpRangeMediaSource {
    /// Probes `/api/v1/stream/{track_id}` using an initial `Range: bytes=0-65535` request.
    /// Does not download the entire track.
    pub fn open(base_url: &str, track_id: &str, token: &str) -> Result<Self, StreamError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| StreamError::Network(e.to_string()))?;
        let url = format!(
            "{}/api/v1/stream/{}",
            base_url.trim_end_matches('/'),
            track_id
        );
        let client = {
            let _guard = rt.enter();
            reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .map_err(|e| StreamError::Network(e.to_string()))?
        };

        let probe_end = (64 * 1024 - 1) as u64;
        let resp = rt
            .block_on(async {
                client
                    .get(&url)
                    .bearer_auth(token)
                    .header(RANGE, format!("bytes=0-{}", probe_end))
                    .send()
                    .await
            })
            .map_err(|e| StreamError::Network(e.to_string()))?;

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(StreamError::Unauthorized);
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(StreamError::NotFound);
        }
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(StreamError::RangeNotSatisfiable);
        }
        if !status.is_success() {
            return Err(StreamError::Http(status.as_u16()));
        }

        let content_range = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let content_len_hdr = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());

        let bytes = rt
            .block_on(resp.bytes())
            .map_err(|e| StreamError::Network(e.to_string()))?
            .to_vec();

        let total_len = if let Some(cr) = content_range.as_deref() {
            parse_content_range_total(cr).unwrap_or(bytes.len() as u64)
        } else if let Some(cl) = content_len_hdr {
            cl.max(bytes.len() as u64)
        } else {
            bytes.len() as u64
        };

        Ok(Self {
            rt,
            client,
            url,
            token: token.to_string(),
            total_len,
            pos: 0,
            window_start: 0,
            window_buf: bytes,
        })
    }

    pub fn total_len(&self) -> u64 {
        self.total_len
    }

    fn fetch_window_at(&mut self, offset: u64) -> io::Result<()> {
        if offset >= self.total_len {
            return Ok(());
        }
        let end = (offset + RANGE_WINDOW_BYTES - 1).min(self.total_len.saturating_sub(1));
        let resp = self
            .rt
            .block_on(async {
                self.client
                    .get(&self.url)
                    .bearer_auth(&self.token)
                    .header(RANGE, format!("bytes={}-{}", offset, end))
                    .send()
                    .await
            })
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unauthorized",
            ));
        }
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "range not satisfiable",
            ));
        }
        if !status.is_success() {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("http {}", status.as_u16()),
            ));
        }

        let mut chunk = self
            .rt
            .block_on(resp.bytes())
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?
            .to_vec();
        if chunk.len() > MAX_CACHED_WINDOW_BYTES {
            chunk.truncate(MAX_CACHED_WINDOW_BYTES);
        }
        self.window_start = offset;
        self.window_buf = chunk;
        Ok(())
    }
}

pub fn parse_content_range_total(header_val: &str) -> Option<u64> {
    let (_, total_str) = header_val.trim().split_once('/')?;
    if total_str == "*" {
        return None;
    }
    total_str.trim().parse::<u64>().ok()
}

impl Read for HttpRangeMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.total_len || buf.is_empty() {
            return Ok(0);
        }
        let win_end = self.window_start + (self.window_buf.len() as u64);
        if self.pos < self.window_start || self.pos >= win_end {
            self.fetch_window_at(self.pos)?;
        }
        let win_end = self.window_start + (self.window_buf.len() as u64);
        if self.pos < self.window_start || self.pos >= win_end {
            return Ok(0);
        }
        let rel = (self.pos - self.window_start) as usize;
        let avail = self.window_buf.len() - rel;
        let to_copy = avail.min(buf.len());
        buf[..to_copy].copy_from_slice(&self.window_buf[rel..rel + to_copy]);
        self.pos += to_copy as u64;
        Ok(to_copy)
    }
}

impl Seek for HttpRangeMediaSource {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(s) => s as i128,
            SeekFrom::Current(d) => (self.pos as i128) + (d as i128),
            SeekFrom::End(d) => (self.total_len as i128) + (d as i128),
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "negative seek position",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

impl MediaSource for HttpRangeMediaSource {
    fn is_seekable(&self) -> bool {
        self.total_len > 0
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.total_len)
    }
}

/// Probes container & codec metadata over an active HTTP Range stream using Symphonia.
pub fn probe_range_stream_metadata(
    base_url: &str,
    track_id: &str,
    token: &str,
    format_hint: &str,
) -> Result<(u64, u32, usize), StreamError> {
    let source = HttpRangeMediaSource::open(base_url, track_id, token)?;
    let byte_len = source.total_len();
    let mss = MediaSourceStream::new(Box::new(source), Default::default());
    let mut hint = Hint::new();
    let ext = format_hint.trim().to_ascii_lowercase();
    if !ext.is_empty() {
        hint.with_extension(&ext);
    }

    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &Default::default(), &Default::default())
        .map_err(|e| StreamError::Decode(e.to_string()))?;

    let track = probed
        .format
        .default_track()
        .ok_or_else(|| StreamError::Decode("no decodable audio stream".into()))?;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(2);
    Ok((byte_len, sample_rate, channels))
}

/// Authoritative Rust-owned playback queue & transport state machine.
pub struct PlaybackState {
    pub queue: Vec<PlayableTrack>,
    pub current_index: Option<usize>,
    pub status: PlaybackStatus,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            current_index: None,
            status: PlaybackStatus::Stopped,
            position_ms: 0,
            duration_ms: 0,
            volume: 1.0,
            shuffle: false,
            repeat: RepeatMode::Off,
        }
    }
}

impl PlaybackState {
    pub fn current_track(&self) -> Option<&PlayableTrack> {
        self.current_index.and_then(|idx| self.queue.get(idx))
    }

    pub fn play_collection(
        &mut self,
        mut tracks: Vec<PlayableTrack>,
        shuffle_first: bool,
    ) -> Option<PlayableTrack> {
        if tracks.is_empty() {
            return None;
        }
        if shuffle_first {
            let mut rng = rand::rng();
            tracks.shuffle(&mut rng);
        }
        self.shuffle = shuffle_first;
        self.queue = tracks;
        self.current_index = Some(0);
        self.position_ms = 0;
        self.duration_ms = self.queue[0].duration_ms;
        self.status = PlaybackStatus::Playing;
        self.queue.first().cloned()
    }

    pub fn play_single(&mut self, track: PlayableTrack) -> PlayableTrack {
        if let Some(pos) = self.queue.iter().position(|t| t.id == track.id) {
            self.current_index = Some(pos);
        } else {
            self.queue.push(track.clone());
            self.current_index = Some(self.queue.len() - 1);
        }
        self.position_ms = 0;
        self.duration_ms = track.duration_ms;
        self.status = PlaybackStatus::Playing;
        track
    }

    pub fn enqueue(&mut self, tracks: Vec<PlayableTrack>) {
        self.queue.extend(tracks);
    }

    pub fn remove_at(&mut self, index: usize) -> bool {
        if index >= self.queue.len() {
            return false;
        }
        self.queue.remove(index);
        if self.queue.is_empty() {
            self.current_index = None;
            self.status = PlaybackStatus::Stopped;
            self.position_ms = 0;
            self.duration_ms = 0;
            return true;
        }
        if let Some(cur) = self.current_index {
            if index < cur {
                self.current_index = Some(cur - 1);
            } else if index == cur {
                let next_idx = cur.min(self.queue.len() - 1);
                self.current_index = Some(next_idx);
                self.position_ms = 0;
                self.duration_ms = self.queue[next_idx].duration_ms;
            }
        }
        true
    }

    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.queue.len() || to >= self.queue.len() || from == to {
            return false;
        }
        let item = self.queue.remove(from);
        self.queue.insert(to, item);
        if let Some(cur) = self.current_index {
            if cur == from {
                self.current_index = Some(to);
            } else if from < cur && to >= cur {
                self.current_index = Some(cur - 1);
            } else if from > cur && to <= cur {
                self.current_index = Some(cur + 1);
            }
        }
        true
    }

    pub fn clear_queue(&mut self) {
        self.queue.clear();
        self.current_index = None;
        self.status = PlaybackStatus::Stopped;
        self.position_ms = 0;
        self.duration_ms = 0;
    }

    pub fn select_index(&mut self, index: usize) -> Option<PlayableTrack> {
        if index >= self.queue.len() {
            return None;
        }
        self.current_index = Some(index);
        self.position_ms = 0;
        self.duration_ms = self.queue[index].duration_ms;
        self.status = PlaybackStatus::Playing;
        self.queue.get(index).cloned()
    }

    pub fn toggle_play_pause(&mut self) -> PlaybackStatus {
        match self.status {
            PlaybackStatus::Playing => self.status = PlaybackStatus::Paused,
            PlaybackStatus::Paused if self.current_track().is_some() => {
                self.status = PlaybackStatus::Playing;
            }
            PlaybackStatus::Stopped | PlaybackStatus::Error(_)
                if self.current_track().is_some() =>
            {
                self.status = PlaybackStatus::Playing;
            }
            _ => {}
        }
        self.status.clone()
    }

    pub fn stop(&mut self) {
        self.status = PlaybackStatus::Stopped;
        self.position_ms = 0;
    }

    pub fn seek_ratio(&mut self, ratio: f32) -> i64 {
        let clamped = ratio.clamp(0.0, 1.0);
        let dur = self.duration_ms.max(0);
        let target = ((dur as f64) * (clamped as f64)).round() as i64;
        self.position_ms = target.clamp(0, dur);
        self.position_ms
    }

    pub fn next_track(&mut self) -> Option<PlayableTrack> {
        if self.queue.is_empty() {
            return None;
        }
        let cur = self.current_index.unwrap_or(0);
        if self.repeat == RepeatMode::One {
            self.position_ms = 0;
            self.status = PlaybackStatus::Playing;
            return self.queue.get(cur).cloned();
        }
        if self.shuffle && self.queue.len() > 1 {
            use rand::RngExt;
            let mut next_idx = cur;
            let mut rng = rand::rng();
            while next_idx == cur {
                next_idx = rng.random_range(0..self.queue.len());
            }
            return self.select_index(next_idx);
        }
        if cur + 1 < self.queue.len() {
            self.select_index(cur + 1)
        } else if self.repeat == RepeatMode::All {
            self.select_index(0)
        } else {
            self.status = PlaybackStatus::Stopped;
            self.position_ms = 0;
            None
        }
    }

    pub fn prev_track(&mut self) -> Option<PlayableTrack> {
        if self.queue.is_empty() {
            return None;
        }
        if self.position_ms > 3000 {
            self.position_ms = 0;
            return self.current_track().cloned();
        }
        let cur = self.current_index.unwrap_or(0);
        if cur > 0 {
            self.select_index(cur - 1)
        } else if self.repeat == RepeatMode::All {
            self.select_index(self.queue.len() - 1)
        } else {
            self.position_ms = 0;
            self.current_track().cloned()
        }
    }
}

pub fn format_duration(ms: i64) -> String {
    let total_sec = (ms.max(0)) / 1000;
    let m = total_sec / 60;
    let s = total_sec % 60;
    format!("{}:{:02}", m, s)
}

static LITE_TRACK_URIS: std::sync::OnceLock<Mutex<std::collections::HashMap<String, String>>> =
    std::sync::OnceLock::new();

/// Registers `(track_id, content_uri)` mappings for Lite local SAF playback.
pub fn register_lite_track_uris(pairs: impl IntoIterator<Item = (String, String)>) {
    let lock = LITE_TRACK_URIS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let mut map = lock.lock().unwrap();
    map.clear();
    for (id, uri) in pairs {
        map.insert(id, uri);
    }
}

/// Looks up the registered `content://` URI for a Lite track ID.
pub fn lite_track_uri(track_id: &str) -> Option<String> {
    LITE_TRACK_URIS
        .get()
        .and_then(|lock| lock.lock().unwrap().get(track_id).cloned())
}

static DOWNLOADED_TRACK_PATHS: std::sync::OnceLock<
    Mutex<std::collections::HashMap<String, std::path::PathBuf>>,
> = std::sync::OnceLock::new();

/// Replaces the registry of completed permanent download paths keyed by `track_id`.
pub fn register_downloaded_track_paths(
    pairs: impl IntoIterator<Item = (String, std::path::PathBuf)>,
) {
    let lock = DOWNLOADED_TRACK_PATHS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let mut map = lock.lock().unwrap();
    map.clear();
    for (id, path) in pairs {
        map.insert(id, path);
    }
}

/// Registers or updates a single completed permanent download path for `track_id`.
pub fn set_downloaded_track_path(track_id: &str, path: std::path::PathBuf) {
    let lock = DOWNLOADED_TRACK_PATHS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    lock.lock().unwrap().insert(track_id.to_string(), path);
}

/// Removes `track_id` from the permanent download path registry.
pub fn remove_downloaded_track_path(track_id: &str) {
    if let Some(lock) = DOWNLOADED_TRACK_PATHS.get() {
        lock.lock().unwrap().remove(track_id);
    }
}

/// Looks up a registered local permanent download path if it still exists and is non-empty.
pub fn downloaded_track_path(track_id: &str) -> Option<std::path::PathBuf> {
    let path = DOWNLOADED_TRACK_PATHS
        .get()
        .and_then(|lock| lock.lock().unwrap().get(track_id).cloned())?;
    if path.is_file()
        && std::fs::metadata(&path)
            .map(|m| m.len() > 0)
            .unwrap_or(false)
    {
        Some(path)
    } else {
        None
    }
}

/// Returns `true` when `url` targets a local `file://` audio file.
pub fn is_local_file_target(url: &str) -> bool {
    url.trim().to_ascii_lowercase().starts_with("file://")
}

/// Resolves `(stream_url, token, artwork_url)` for `HarmoniaAudioService`.
/// Resolves the effective streaming quality profile based on network mode & transport.
/// When `auto_network` is disabled, uses `global_q`.
/// When enabled: `wifi`/`ethernet` -> `wifi_q`, `cellular` -> `mobile_q`, `other`/`offline` -> `global_q`.
pub fn network_effective_quality(
    auto_network: bool,
    network_kind: &str,
    global_q: &str,
    wifi_q: &str,
    mobile_q: &str,
) -> String {
    let normalize = |raw: &str| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            "original".to_string()
        } else {
            trimmed.to_string()
        }
    };
    if !auto_network {
        return normalize(global_q);
    }
    match network_kind.trim().to_ascii_lowercase().as_str() {
        "wifi" | "ethernet" => normalize(wifi_q),
        "cellular" | "mobile" => normalize(mobile_q),
        _ => normalize(global_q),
    }
}

/// In `lite` mode, returns the local `content://` URI with empty token and artwork URL.
/// In `full` mode, prefers a verified completed permanent download (`file://...`) over streaming.
pub fn resolve_platform_play_target(
    base_url: &str,
    token: &str,
    track: &PlayableTrack,
    lite_uri_override: Option<&str>,
) -> (String, String, String) {
    resolve_platform_play_target_with_quality(base_url, token, track, lite_uri_override, "original")
}

pub fn resolve_platform_play_target_with_quality(
    base_url: &str,
    token: &str,
    track: &PlayableTrack,
    lite_uri_override: Option<&str>,
    stream_quality: &str,
) -> (String, String, String) {
    if cfg!(feature = "lite") {
        let uri = lite_uri_override
            .map(str::to_string)
            .or_else(|| lite_track_uri(&track.id))
            .unwrap_or_default();
        return (uri, String::new(), String::new());
    }
    let trimmed_base = base_url.trim().trim_end_matches('/');
    let art_url = if !trimmed_base.is_empty() && !track.album_id.is_empty() {
        format!("{}/api/v1/artwork/{}", trimmed_base, track.album_id)
    } else {
        String::new()
    };
    if let Some(local_path) = downloaded_track_path(&track.id) {
        return (
            format!("file://{}", local_path.to_string_lossy()),
            String::new(),
            art_url,
        );
    }
    if trimmed_base.is_empty() || token.trim().is_empty() {
        return (String::new(), String::new(), String::new());
    }
    let q = stream_quality.trim();
    let stream_url = if q.is_empty() || q == "original" {
        format!("{}/api/v1/stream/{}", trimmed_base, track.id)
    } else {
        format!("{}/api/v1/stream/{}?quality={}", trimmed_base, track.id, q)
    };
    (stream_url, token.to_string(), art_url)
}

/// Dispatches track start/seek/pause/resume to Android's native `HarmoniaAudioService`
/// over JNI while keeping state owned in `PlaybackState`.
pub fn dispatch_platform_play(
    state: &Arc<Mutex<PlaybackState>>,
    base_url: &str,
    token: &str,
    track: &PlayableTrack,
) {
    dispatch_platform_play_with_quality(state, base_url, token, track, "original");
}

pub fn dispatch_platform_play_with_quality(
    state: &Arc<Mutex<PlaybackState>>,
    base_url: &str,
    token: &str,
    track: &PlayableTrack,
    stream_quality: &str,
) {
    let (stream_url, resolved_token, art_url) =
        resolve_platform_play_target_with_quality(base_url, token, track, None, stream_quality);
    let vol = state.lock().unwrap().volume;
    bridge::audio_play(
        &stream_url,
        &resolved_token,
        &track.id,
        &track.title,
        &track.artist,
        &track.album,
        &art_url,
        track.duration_ms,
        vol,
    );
}
