use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::sync::{watch, Mutex, Semaphore};
use uuid::Uuid;

const MAX_CONCURRENT_TRANSCODES: usize = 2;
const FFMPEG_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const FFMPEG_PROBE_CACHE_TTL: Duration = Duration::from_secs(30);
const TRANSCODE_TIMEOUT: Duration = Duration::from_secs(120);
const TRANSCODE_CACHE_MAX_BYTES: u64 = 512 * 1024 * 1024;
const TRANSCODE_CACHE_MAX_FILES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadQuality {
    Original,
    Mp3320,
    Mp3256,
    Mp3192,
    Mp3128,
}

impl DownloadQuality {
    pub fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("original") => Ok(Self::Original),
            Some("mp3_320") => Ok(Self::Mp3320),
            Some("mp3_256") => Ok(Self::Mp3256),
            Some("mp3_192") => Ok(Self::Mp3192),
            Some("mp3_128") => Ok(Self::Mp3128),
            Some(other) => Err(format!("unsupported download quality '{}'", other)),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Mp3320 => "mp3_320",
            Self::Mp3256 => "mp3_256",
            Self::Mp3192 => "mp3_192",
            Self::Mp3128 => "mp3_128",
        }
    }

    pub fn mp3_bitrate_kbps(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::Mp3320 => Some(320),
            Self::Mp3256 => Some(256),
            Self::Mp3192 => Some(192),
            Self::Mp3128 => Some(128),
        }
    }

    pub fn is_transcoded(self) -> bool {
        self != Self::Original
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadProfile {
    pub id: String,
    pub label: String,
    pub format: String,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadCapabilities {
    pub ffmpeg_available: bool,
    pub profiles: Vec<DownloadProfile>,
}

/// Optional Axum request/router extension to override FFmpeg capability probing in tests.
#[derive(Debug, Clone, Copy)]
pub struct DownloadProbeOverride(pub bool);

pub fn capabilities_from_ffmpeg_status(ffmpeg_available: bool) -> DownloadCapabilities {
    let mut profiles = vec![DownloadProfile {
        id: "original".to_string(),
        label: "Original".to_string(),
        format: "source".to_string(),
        bitrate_kbps: None,
    }];
    if ffmpeg_available {
        profiles.extend([
            DownloadProfile {
                id: "mp3_320".to_string(),
                label: "MP3 320 kbps".to_string(),
                format: "mp3".to_string(),
                bitrate_kbps: Some(320),
            },
            DownloadProfile {
                id: "mp3_256".to_string(),
                label: "MP3 256 kbps".to_string(),
                format: "mp3".to_string(),
                bitrate_kbps: Some(256),
            },
            DownloadProfile {
                id: "mp3_192".to_string(),
                label: "MP3 192 kbps".to_string(),
                format: "mp3".to_string(),
                bitrate_kbps: Some(192),
            },
            DownloadProfile {
                id: "mp3_128".to_string(),
                label: "MP3 128 kbps".to_string(),
                format: "mp3".to_string(),
                bitrate_kbps: Some(128),
            },
        ]);
    }
    DownloadCapabilities {
        ffmpeg_available,
        profiles,
    }
}

pub fn ffmpeg_binary() -> String {
    std::env::var("HARMONIA_FFMPEG_PATH")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ffmpeg".to_string())
}

fn configure_ffmpeg_command(cmd: &mut Command) {
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

#[derive(Debug, Clone)]
struct ProbeCacheEntry {
    binary: String,
    available: bool,
    checked_at: Instant,
}

fn probe_cache() -> &'static Mutex<Option<ProbeCacheEntry>> {
    static CACHE: OnceLock<Mutex<Option<ProbeCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Dynamically probes `ffmpeg -hide_banner -encoders` for `libmp3lame`,
/// caching the result for `FFMPEG_PROBE_CACHE_TTL` (30s) per FFmpeg binary path.
pub async fn probe_ffmpeg_mp3_available() -> bool {
    let binary = ffmpeg_binary();
    let mut guard = probe_cache().lock().await;
    if let Some(entry) = guard.as_ref() {
        if entry.binary == binary && entry.checked_at.elapsed() < FFMPEG_PROBE_CACHE_TTL {
            return entry.available;
        }
    }

    let mut cmd = Command::new(&binary);
    cmd.args(["-hide_banner", "-encoders"]);
    configure_ffmpeg_command(&mut cmd);

    let available = match tokio::time::timeout(FFMPEG_PROBE_TIMEOUT, cmd.output()).await {
        Ok(Ok(output)) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            encoder_output_has_libmp3lame(&stdout)
        }
        _ => false,
    };

    *guard = Some(ProbeCacheEntry {
        binary,
        available,
        checked_at: Instant::now(),
    });
    available
}

pub fn encoder_output_has_libmp3lame(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with('A') && trimmed.split_whitespace().any(|tok| tok == "libmp3lame")
    })
}

pub async fn resolve_capabilities(
    override_flag: Option<DownloadProbeOverride>,
) -> DownloadCapabilities {
    let available = match override_flag {
        Some(DownloadProbeOverride(v)) => v,
        None => probe_ffmpeg_mp3_available().await,
    };
    capabilities_from_ffmpeg_status(available)
}

pub fn source_stamp(path: &Path) -> std::io::Result<(u64, u64)> {
    let meta = std::fs::metadata(path)?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok((mtime, size))
}

pub fn build_etag(
    track_id: Uuid,
    quality: DownloadQuality,
    mtime_secs: u64,
    file_size: u64,
) -> String {
    format!(
        "\"{}-{}-{}-{}\"",
        track_id,
        quality.id(),
        mtime_secs,
        file_size
    )
}

pub fn sanitize_download_filename(title: &str, ext: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let stem = cleaned.trim().trim_matches('.');
    let stem = if stem.is_empty() { "track" } else { stem };
    let clean_ext = ext.trim_start_matches('.').trim();
    if clean_ext.is_empty() {
        stem.to_string()
    } else {
        format!("{}.{}", stem, clean_ext)
    }
}

fn encode_rfc5987(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.as_bytes() {
        let is_attr_char = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if is_attr_char {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

fn ascii_fallback_filename(filename: &str) -> String {
    let (stem_raw, ext_raw) = match filename.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.is_ascii() => (s, Some(e)),
        _ => (filename, None),
    };
    let ascii_stem: String = stem_raw
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_control() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = ascii_stem.trim().trim_matches('.');
    let final_stem = if trimmed.chars().any(|c| c.is_ascii_alphanumeric()) {
        trimmed
    } else {
        "track"
    };
    match ext_raw {
        Some(ext) => {
            let clean_ext: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            if clean_ext.is_empty() {
                final_stem.to_string()
            } else {
                format!("{}.{}", final_stem, clean_ext)
            }
        }
        None => final_stem.to_string(),
    }
}

pub fn content_disposition_attachment(filename: &str) -> String {
    let safe: String = filename
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    let safe = if safe.trim().is_empty() {
        "track".to_string()
    } else {
        safe
    };
    if safe.is_ascii() {
        format!("attachment; filename=\"{}\"", safe)
    } else {
        let fallback = ascii_fallback_filename(&safe);
        let encoded = encode_rfc5987(&safe);
        format!(
            "attachment; filename=\"{}\"; filename*=UTF-8''{}",
            fallback, encoded
        )
    }
}

fn transcode_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSCODES)))
}

type InFlightResult = Result<PathBuf, String>;

fn in_flight_map() -> &'static Mutex<HashMap<String, watch::Receiver<Option<InFlightResult>>>> {
    static MAP: OnceLock<Mutex<HashMap<String, watch::Receiver<Option<InFlightResult>>>>> =
        OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn transcode_cache_key(
    track_id: Uuid,
    quality: DownloadQuality,
    mtime_secs: u64,
    source_size: u64,
) -> String {
    format!(
        "{}_{}_{}_{}",
        track_id,
        quality.id(),
        mtime_secs,
        source_size
    )
}

fn transcode_final_path(cache_dir: &Path, cache_key: &str) -> PathBuf {
    cache_dir
        .join("downloads")
        .join(format!("{}.mp3", cache_key))
}

/// Checks whether a non-empty transcoded MP3 already exists on disk for `(track_id, quality, mtime, size)`.
pub async fn cached_mp3_transcode(
    cache_dir: &Path,
    track_id: Uuid,
    quality: DownloadQuality,
    mtime_secs: u64,
    source_size: u64,
) -> Option<PathBuf> {
    quality.mp3_bitrate_kbps()?;
    let cache_key = transcode_cache_key(track_id, quality, mtime_secs, source_size);
    let final_path = transcode_final_path(cache_dir, &cache_key);
    if let Ok(meta) = tokio::fs::metadata(&final_path).await {
        if meta.is_file() && meta.len() > 0 {
            return Some(final_path);
        }
    }
    None
}

struct PartCleanupGuard {
    path: PathBuf,
    armed: bool,
}

impl PartCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartCleanupGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

async fn run_mp3_transcode(
    downloads_dir: PathBuf,
    source_path: PathBuf,
    final_path: PathBuf,
    cache_key: String,
    bitrate: u32,
) -> Result<PathBuf, String> {
    tokio::fs::create_dir_all(&downloads_dir)
        .await
        .map_err(|e| format!("failed to create transcode cache dir: {}", e))?;

    if let Ok(meta) = tokio::fs::metadata(&final_path).await {
        if meta.is_file() && meta.len() > 0 {
            return Ok(final_path);
        }
    }

    let _permit = transcode_semaphore()
        .acquire()
        .await
        .map_err(|_| "transcode semaphore closed".to_string())?;

    let part_path = downloads_dir.join(format!("{}.{}.part", cache_key, Uuid::new_v4()));
    let mut cleanup = PartCleanupGuard::new(part_path.clone());

    let mut cmd = Command::new(ffmpeg_binary());
    cmd.arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(&source_path)
        .arg("-vn")
        .arg("-map_metadata")
        .arg("0")
        .arg("-c:a")
        .arg("libmp3lame")
        .arg("-b:a")
        .arg(format!("{}k", bitrate))
        .arg("-id3v2_version")
        .arg("3")
        .arg("-f")
        .arg("mp3")
        .arg(&part_path);
    configure_ffmpeg_command(&mut cmd);

    let output = match tokio::time::timeout(TRANSCODE_TIMEOUT, cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(format!("failed to spawn ffmpeg: {}", e)),
        Err(_) => {
            return Err(format!(
                "ffmpeg transcode timed out after {}s",
                TRANSCODE_TIMEOUT.as_secs()
            ));
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("ffmpeg exited with status {}", output.status)
        } else {
            format!("ffmpeg transcode failed: {}", stderr)
        });
    }

    let part_meta = tokio::fs::metadata(&part_path)
        .await
        .map_err(|e| format!("transcode output missing: {}", e))?;
    if !part_meta.is_file() || part_meta.len() == 0 {
        return Err("ffmpeg produced an empty output file".to_string());
    }

    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| format!("failed to commit transcode cache file: {}", e))?;
    cleanup.disarm();

    let dir_clone = downloads_dir.clone();
    let keep_clone = final_path.clone();
    tokio::task::spawn_blocking(move || {
        prune_transcode_cache(&dir_clone, &keep_clone);
    });

    Ok(final_path)
}

/// Ensures an MP3 transcode exists in `<cache_dir>/downloads/` for `(track_id, quality, mtime, size)`.
/// Uses a detached coalesced background task with bounded concurrency (2), a 120s transcode timeout,
/// atomic `.part` -> `.mp3` rename, and cleanup of finished keys from `in_flight_map()` so a single
/// client disconnect/retry does not kill an active nearly-finished transcode.
pub async fn ensure_mp3_transcode(
    cache_dir: &Path,
    track_id: Uuid,
    source_path: &Path,
    quality: DownloadQuality,
    mtime_secs: u64,
    source_size: u64,
) -> Result<PathBuf, String> {
    let bitrate = quality
        .mp3_bitrate_kbps()
        .ok_or_else(|| "cannot transcode original quality".to_string())?;

    let downloads_dir = cache_dir.join("downloads");
    let cache_key = transcode_cache_key(track_id, quality, mtime_secs, source_size);
    let final_path = transcode_final_path(cache_dir, &cache_key);

    // Fast path: already cached.
    if let Ok(meta) = tokio::fs::metadata(&final_path).await {
        if meta.is_file() && meta.len() > 0 {
            return Ok(final_path);
        }
    }

    // Coalesce concurrent requests on a detached task so a client disconnect does not abort ffmpeg.
    let mut rx = {
        let mut map = in_flight_map().lock().await;
        if let Some(existing_rx) = map.get(&cache_key) {
            existing_rx.clone()
        } else {
            // Re-check disk cache under lock in case a previous task just committed and removed its key.
            if let Ok(meta) = tokio::fs::metadata(&final_path).await {
                if meta.is_file() && meta.len() > 0 {
                    return Ok(final_path);
                }
            }
            let (tx, rx) = watch::channel::<Option<InFlightResult>>(None);
            map.insert(cache_key.clone(), rx.clone());

            let key_for_task = cache_key.clone();
            let source_for_task = source_path.to_path_buf();
            let final_for_task = final_path.clone();
            tokio::spawn(async move {
                let res = run_mp3_transcode(
                    downloads_dir,
                    source_for_task,
                    final_for_task,
                    key_for_task.clone(),
                    bitrate,
                )
                .await;
                {
                    let mut map = in_flight_map().lock().await;
                    map.remove(&key_for_task);
                }
                let _ = tx.send(Some(res));
            });
            rx
        }
    };

    loop {
        if let Some(res) = rx.borrow().clone() {
            return res;
        }
        if rx.changed().await.is_err() {
            return rx
                .borrow()
                .clone()
                .unwrap_or_else(|| Err("transcode task terminated unexpectedly".to_string()));
        }
    }
}

fn prune_transcode_cache(downloads_dir: &Path, keep_path: &Path) {
    let Ok(entries) = std::fs::read_dir(downloads_dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("mp3") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(size);
        files.push((path, size, mtime));
    }

    if total_bytes <= TRANSCODE_CACHE_MAX_BYTES && files.len() <= TRANSCODE_CACHE_MAX_FILES {
        return;
    }

    // Oldest first.
    files.sort_by_key(|(_, _, mtime)| *mtime);
    let mut count = files.len();
    for (path, size, _) in files {
        if total_bytes <= TRANSCODE_CACHE_MAX_BYTES && count <= TRANSCODE_CACHE_MAX_FILES {
            break;
        }
        if path == keep_path {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(size);
            count = count.saturating_sub(1);
        }
    }
}
