use crate::playback;
use reqwest::header::{
    CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, RANGE,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Semaphore};

const MAX_CONCURRENT_DOWNLOADS: usize = 2;
const PROGRESS_NOTIFY_INTERVAL: Duration = Duration::from_millis(250);
const PROGRESS_NOTIFY_MIN_BYTES: u64 = 64 * 1024;
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(45);
const DOWNLOAD_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TCP_KEEPALIVE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Queued,
    Downloading,
    Downloaded,
    Failed,
    Cancelled,
}

impl DownloadState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Downloaded => "downloaded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadProfile {
    pub id: String,
    pub label: String,
    pub format: String,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadCapabilities {
    pub ffmpeg_available: bool,
    pub profiles: Vec<DownloadProfile>,
}

impl Default for DownloadCapabilities {
    fn default() -> Self {
        default_capabilities()
    }
}

pub fn default_capabilities() -> DownloadCapabilities {
    DownloadCapabilities {
        ffmpeg_available: false,
        profiles: vec![DownloadProfile {
            id: "original".to_string(),
            label: "Original".to_string(),
            format: "source".to_string(),
            bitrate_kbps: None,
        }],
    }
}

/// Relative quality ordering used to prevent silent downgrades during batch or default downloads.
/// Higher number = higher quality (`original` > `mp3_320` > `mp3_256` > `mp3_192` > `mp3_128`).
pub fn quality_rank(quality_id: &str) -> u32 {
    match quality_id.trim().to_ascii_lowercase().as_str() {
        "" | "original" | "source" | "lossless" | "flac" | "wav" => 1000,
        "mp3_320" => 320,
        "mp3_256" => 256,
        "mp3_192" => 192,
        "mp3_128" => 128,
        other => other
            .rsplit('_')
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
    }
}

/// Returns `true` for unmetered networks where Wi-Fi-only downloads are allowed to run.
pub fn is_network_unmetered_for_downloads(network_kind: &str) -> bool {
    matches!(
        network_kind.trim().to_ascii_lowercase().as_str(),
        "wifi" | "ethernet"
    )
}

/// Returns `true` if active downloads may transfer bytes under the current network & mobile-data setting.
pub fn network_allows_download(is_wifi_or_unmetered: bool, allow_mobile_data: bool) -> bool {
    is_wifi_or_unmetered || allow_mobile_data
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupersededDownload {
    pub file_name: String,
    pub quality_id: String,
    pub format: String,
    pub bitrate_kbps: Option<u32>,
    pub file_size: u64,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadRecord {
    pub track_id: String,
    pub quality_id: String,
    pub format: String,
    pub bitrate_kbps: Option<u32>,
    pub file_name: String,
    pub file_size: u64,
    pub expected_size: Option<u64>,
    pub etag: Option<String>,
    pub downloaded_bytes: u64,
    pub state: DownloadState,
    pub error_message: Option<String>,
    #[serde(default)]
    pub paused_for_wifi: bool,
    #[serde(default)]
    pub queued_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_file: Option<SupersededDownload>,
}

impl DownloadRecord {
    pub fn progress(&self) -> f32 {
        match self.state {
            DownloadState::Downloaded => 1.0,
            DownloadState::Queued
            | DownloadState::Downloading
            | DownloadState::Failed
            | DownloadState::Cancelled => match self.expected_size {
                Some(total) if total > 0 => {
                    (self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32
                }
                _ => 0.0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DownloadTransferStats {
    pub bytes_per_sec: u64,
    pub eta_secs: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct EnqueueOptions {
    pub quality_id: String,
    pub allow_downgrade: bool,
    pub is_wifi_or_unmetered: bool,
    pub allow_mobile_data: bool,
}

impl Default for EnqueueOptions {
    fn default() -> Self {
        Self {
            quality_id: "original".to_string(),
            allow_downgrade: false,
            is_wifi_or_unmetered: true,
            allow_mobile_data: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueOutcome {
    Enqueued,
    DeferredForWifi,
    SkippedExisting,
    SkippedHigherQuality,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchEnqueueReport {
    pub enqueued: usize,
    pub deferred_wifi: usize,
    pub skipped_existing: usize,
    pub skipped_higher_quality: usize,
    pub skipped_duplicate: usize,
    pub failed: usize,
}

impl BatchEnqueueReport {
    pub fn started_or_deferred(&self) -> usize {
        self.enqueued + self.deferred_wifi
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BatchProgressSummary {
    pub total: usize,
    pub completed: usize,
    pub active: usize,
    pub queued: usize,
    pub paused_for_wifi: usize,
    pub failed: usize,
    pub progress: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadStorageBreakdown {
    pub completed_count: usize,
    pub active_count: usize,
    pub queued_count: usize,
    pub failed_count: usize,
    pub completed_bytes: u64,
    pub temp_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchRemoveResult {
    pub removed_count: usize,
    pub removed_bytes: u64,
    pub skipped_active: bool,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadReconcileReport {
    pub orphaned_files_removed: usize,
    pub orphaned_bytes_reclaimed: u64,
    pub stale_records_marked: usize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct DownloadIndex {
    records: HashMap<String, DownloadRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerSignal {
    Run,
    PauseForWifi,
    Cancel,
}

fn build_download_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .read_timeout(DOWNLOAD_READ_TIMEOUT)
        .pool_idle_timeout(DOWNLOAD_POOL_IDLE_TIMEOUT)
        .tcp_keepalive(DOWNLOAD_TCP_KEEPALIVE)
        .build()
        .map_err(|e| format!("failed to build download HTTP client: {e}"))
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct DownloadManager {
    downloads_dir: PathBuf,
    files_dir: PathBuf,
    tmp_dir: PathBuf,
    index_path: PathBuf,
    records: Arc<Mutex<HashMap<String, DownloadRecord>>>,
    active_signals: Arc<Mutex<HashMap<String, watch::Sender<WorkerSignal>>>>,
    current_task_gen: Arc<Mutex<HashMap<String, u64>>>,
    next_task_id: Arc<AtomicU64>,
    transfer_stats: Arc<Mutex<HashMap<String, DownloadTransferStats>>>,
    semaphore: Arc<Semaphore>,
    client: Arc<RwLock<reqwest::Client>>,
}

impl DownloadManager {
    /// Opens or creates `<app_data_dir>/downloads/` (`files/`, `tmp/`, `index.json`),
    /// performs startup recovery on interrupted downloads (preserving queues paused for Wi-Fi),
    /// and registers completed files with `playback`.
    pub fn open(app_data_dir: &Path) -> Result<Self, String> {
        let downloads_dir = app_data_dir.join("downloads");
        let files_dir = downloads_dir.join("files");
        let tmp_dir = downloads_dir.join("tmp");
        let index_path = downloads_dir.join("index.json");

        fs::create_dir_all(&files_dir)
            .map_err(|e| format!("failed to create downloads/files: {e}"))?;
        fs::create_dir_all(&tmp_dir).map_err(|e| format!("failed to create downloads/tmp: {e}"))?;

        let mut records = load_index(&index_path);
        let mut changed = false;

        for rec in records.values_mut() {
            match rec.state {
                DownloadState::Queued if rec.paused_for_wifi => {
                    // Preserve Wi-Fi-only deferred queues cleanly across restarts.
                }
                DownloadState::Queued | DownloadState::Downloading => {
                    rec.state = DownloadState::Failed;
                    rec.paused_for_wifi = false;
                    rec.error_message = Some("Download interrupted".to_string());
                    changed = true;
                }
                DownloadState::Downloaded => {
                    let final_path = files_dir.join(&rec.file_name);
                    let valid = !rec.file_name.is_empty()
                        && final_path.is_file()
                        && fs::metadata(&final_path)
                            .map(|m| m.len() > 0)
                            .unwrap_or(false);
                    if !valid {
                        rec.state = DownloadState::Failed;
                        rec.paused_for_wifi = false;
                        rec.error_message = Some("Downloaded file missing".to_string());
                        changed = true;
                    }
                }
                DownloadState::Failed | DownloadState::Cancelled => {
                    if rec.paused_for_wifi {
                        rec.paused_for_wifi = false;
                        changed = true;
                    }
                }
            }
        }

        if changed {
            save_index_atomic(&index_path, &records)?;
        }

        let mut completed_pairs: Vec<(String, PathBuf)> = Vec::new();
        for rec in records.values() {
            if rec.state == DownloadState::Downloaded && !rec.file_name.is_empty() {
                completed_pairs.push((rec.track_id.clone(), files_dir.join(&rec.file_name)));
            } else if let Some(ref sup) = rec.superseded_file {
                let p = files_dir.join(&sup.file_name);
                if !sup.file_name.is_empty()
                    && p.is_file()
                    && fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)
                {
                    completed_pairs.push((rec.track_id.clone(), p));
                }
            }
        }
        playback::register_downloaded_track_paths(completed_pairs);

        let client = build_download_http_client()?;

        Ok(Self {
            downloads_dir,
            files_dir,
            tmp_dir,
            index_path,
            records: Arc::new(Mutex::new(records)),
            active_signals: Arc::new(Mutex::new(HashMap::new())),
            current_task_gen: Arc::new(Mutex::new(HashMap::new())),
            next_task_id: Arc::new(AtomicU64::new(1)),
            transfer_stats: Arc::new(Mutex::new(HashMap::new())),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS)),
            client: Arc::new(RwLock::new(client)),
        })
    }

    fn bump_task_gen(&self, track_id: &str) -> u64 {
        let gen_id = self.next_task_id.fetch_add(1, Ordering::SeqCst);
        self.current_task_gen
            .lock()
            .unwrap()
            .insert(track_id.to_string(), gen_id);
        gen_id
    }

    /// Rebuilds the underlying `reqwest::Client` so stale keep-alive sockets are evicted
    /// across Wi-Fi <-> cellular or VPN/Tailscale transitions.
    pub fn reset_http_client(&self) {
        if let Ok(fresh) = build_download_http_client() {
            if let Ok(mut guard) = self.client.write() {
                *guard = fresh;
            }
        }
    }

    fn current_client(&self) -> reqwest::Client {
        self.client.read().unwrap().clone()
    }

    pub fn downloads_dir(&self) -> &Path {
        &self.downloads_dir
    }

    pub fn files_dir(&self) -> &Path {
        &self.files_dir
    }

    pub fn tmp_dir(&self) -> &Path {
        &self.tmp_dir
    }

    pub fn get_record(&self, track_id: &str) -> Option<DownloadRecord> {
        self.records.lock().unwrap().get(track_id).cloned()
    }

    pub fn all_records(&self) -> HashMap<String, DownloadRecord> {
        self.records.lock().unwrap().clone()
    }

    pub fn transfer_stats(&self, track_id: &str) -> Option<DownloadTransferStats> {
        self.transfer_stats.lock().unwrap().get(track_id).copied()
    }

    pub fn all_transfer_stats(&self) -> HashMap<String, DownloadTransferStats> {
        self.transfer_stats.lock().unwrap().clone()
    }

    pub fn resolved_file_path(&self, track_id: &str) -> Option<PathBuf> {
        let rec = self.records.lock().unwrap().get(track_id).cloned()?;
        if rec.state == DownloadState::Downloaded && !rec.file_name.is_empty() {
            let path = self.files_dir.join(&rec.file_name);
            if path.is_file() && fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false) {
                return Some(path);
            }
        }
        if let Some(ref sup) = rec.superseded_file {
            if !sup.file_name.is_empty() {
                let path = self.files_dir.join(&sup.file_name);
                if path.is_file() && fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false) {
                    return Some(path);
                }
            }
        }
        None
    }

    /// Queries `GET /api/v1/downloads/capabilities` with Bearer auth.
    /// Gracefully returns original-only `default_capabilities()` when talking to pre-5A servers
    /// that respond with `400` or `404`.
    pub async fn fetch_capabilities(
        &self,
        base_url: &str,
        token: &str,
    ) -> Result<DownloadCapabilities, String> {
        let trimmed = base_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return Err("server URL is empty".to_string());
        }
        let url = format!("{trimmed}/api/v1/downloads/capabilities");
        let client = self.current_client();
        let mut req = client.get(&url).timeout(Duration::from_secs(10));
        if !token.trim().is_empty() {
            req = req.bearer_auth(token.trim());
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("capabilities request failed: {e}"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::BAD_REQUEST {
            return Ok(default_capabilities());
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(extract_error_message(status.as_u16(), &body));
        }
        resp.json::<DownloadCapabilities>()
            .await
            .map_err(|e| format!("invalid capabilities response: {e}"))
    }

    /// Legacy single-track enqueue entrypoint preserved for backward compatibility.
    /// Defaults to unmetered network / explicit quality replacement disabled unless upgrading.
    pub fn enqueue_download(
        &self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        track_id: String,
        quality_id: String,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        self.enqueue_download_with_options(
            runtime,
            base_url,
            token,
            track_id,
            EnqueueOptions {
                quality_id,
                allow_downgrade: false,
                is_wifi_or_unmetered: true,
                allow_mobile_data: true,
            },
            on_change,
        )
        .map(|_| ())
    }

    /// Enqueues or resumes a track download with bounded concurrency, per-`track_id` deduplication,
    /// higher-quality protection, atomic quality replacement, and Wi-Fi-only mobile data policy.
    pub fn enqueue_download_with_options(
        &self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        track_id: String,
        opts: EnqueueOptions,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<EnqueueOutcome, String> {
        let trimmed_base = base_url.trim().trim_end_matches('/').to_string();
        if trimmed_base.is_empty() || token.trim().is_empty() {
            return Err("server connection required to download".to_string());
        }
        let normalized_quality = if opts.quality_id.trim().is_empty() {
            "original".to_string()
        } else {
            opts.quality_id.trim().to_string()
        };
        let can_run_now =
            network_allows_download(opts.is_wifi_or_unmetered, opts.allow_mobile_data);

        // Deduplicate active / already-completed downloads & enforce higher-quality protection.
        let mut resume_existing_paused = false;
        {
            let guard = self.records.lock().unwrap();
            if let Some(existing) = guard.get(&track_id) {
                match existing.state {
                    DownloadState::Queued | DownloadState::Downloading
                        if existing.quality_id == normalized_quality =>
                    {
                        if existing.state == DownloadState::Queued
                            && existing.paused_for_wifi
                            && can_run_now
                        {
                            resume_existing_paused = true;
                        } else {
                            return Ok(EnqueueOutcome::SkippedExisting);
                        }
                    }
                    DownloadState::Downloaded => {
                        let p = self.files_dir.join(&existing.file_name);
                        let valid_on_disk = !existing.file_name.is_empty()
                            && p.is_file()
                            && fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false);
                        if valid_on_disk {
                            if existing.quality_id == normalized_quality {
                                return Ok(EnqueueOutcome::SkippedExisting);
                            }
                            if !opts.allow_downgrade
                                && quality_rank(&existing.quality_id)
                                    >= quality_rank(&normalized_quality)
                            {
                                return Ok(EnqueueOutcome::SkippedHigherQuality);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        if resume_existing_paused {
            {
                let mut guard = self.records.lock().unwrap();
                if let Some(rec) = guard.get_mut(&track_id) {
                    rec.paused_for_wifi = false;
                    rec.error_message = None;
                    save_index_atomic(&self.index_path, &guard)?;
                }
            }
            on_change();
            self.spawn_worker_for(
                runtime,
                trimmed_base,
                token.trim().to_string(),
                track_id,
                normalized_quality,
                on_change,
            );
            return Ok(EnqueueOutcome::Enqueued);
        }

        // Cancel any previous active task for this track_id before replacing.
        let _ = self.bump_task_gen(&track_id);
        if let Some(tx) = self.active_signals.lock().unwrap().remove(&track_id) {
            let _ = tx.send(WorkerSignal::Cancel);
        }
        self.transfer_stats.lock().unwrap().remove(&track_id);

        // Preserve existing .part progress if retrying same quality, or keep existing completed
        // file playable via `superseded_file` until the replacement finishes committing.
        let mut initial_downloaded = 0u64;
        let mut initial_expected = None;
        let mut initial_etag = None;
        let mut initial_format = format_for_quality(&normalized_quality);
        let mut superseded_file: Option<SupersededDownload> = None;
        {
            let mut guard = self.records.lock().unwrap();
            if let Some(prev) = guard.get(&track_id).cloned() {
                if prev.quality_id == normalized_quality
                    && matches!(
                        prev.state,
                        DownloadState::Failed | DownloadState::Cancelled | DownloadState::Queued
                    )
                {
                    let part = self.part_path_for(&track_id, &normalized_quality);
                    if part.is_file() {
                        initial_downloaded = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                        initial_expected = prev.expected_size;
                        initial_etag = prev.etag.clone();
                        initial_format = prev.format.clone();
                    }
                    superseded_file = prev.superseded_file;
                } else {
                    if prev.state == DownloadState::Downloaded && !prev.file_name.is_empty() {
                        let p = self.files_dir.join(&prev.file_name);
                        if p.is_file() && fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false) {
                            // Keep old file on disk & registered in playback until new file commits.
                            superseded_file = Some(SupersededDownload {
                                file_name: prev.file_name.clone(),
                                quality_id: prev.quality_id.clone(),
                                format: prev.format.clone(),
                                bitrate_kbps: prev.bitrate_kbps,
                                file_size: prev.file_size,
                                etag: prev.etag.clone(),
                            });
                        } else {
                            playback::remove_downloaded_track_path(&track_id);
                        }
                    } else if prev.superseded_file.is_some() {
                        superseded_file = prev.superseded_file;
                    } else {
                        if !prev.file_name.is_empty() {
                            let old_file = self.files_dir.join(&prev.file_name);
                            let _ = fs::remove_file(old_file);
                        }
                        playback::remove_downloaded_track_path(&track_id);
                    }
                    let old_part = self.part_path_for(&track_id, &prev.quality_id);
                    let _ = fs::remove_file(old_part);
                }
            }
            let rec = DownloadRecord {
                track_id: track_id.clone(),
                quality_id: normalized_quality.clone(),
                format: initial_format,
                bitrate_kbps: bitrate_for_quality(&normalized_quality),
                file_name: String::new(),
                file_size: 0,
                expected_size: initial_expected,
                etag: initial_etag,
                downloaded_bytes: initial_downloaded,
                state: DownloadState::Queued,
                error_message: None,
                paused_for_wifi: !can_run_now,
                queued_at_ms: now_epoch_ms(),
                superseded_file,
            };
            guard.insert(track_id.clone(), rec);
            save_index_atomic(&self.index_path, &guard)?;
        }
        on_change();

        if can_run_now {
            self.spawn_worker_for(
                runtime,
                trimmed_base,
                token.trim().to_string(),
                track_id,
                normalized_quality,
                on_change,
            );
            Ok(EnqueueOutcome::Enqueued)
        } else {
            Ok(EnqueueOutcome::DeferredForWifi)
        }
    }

    /// Batch-enqueues a list of tracks (e.g. an album or playlist), deduplicating duplicate IDs,
    /// applying optional per-track quality overrides, respecting higher-quality protection,
    /// and honoring the Wi-Fi-only mobile data policy.
    pub fn enqueue_batch_download(
        &self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        track_ids: &[String],
        per_track_overrides: &HashMap<String, String>,
        opts: EnqueueOptions,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<BatchEnqueueReport, String> {
        let trimmed_base = base_url.trim().trim_end_matches('/').to_string();
        if trimmed_base.is_empty() || token.trim().is_empty() {
            return Err("server connection required to download".to_string());
        }
        let mut report = BatchEnqueueReport::default();
        let mut seen = HashSet::with_capacity(track_ids.len());

        for raw_id in track_ids {
            let tid = raw_id.trim();
            if tid.is_empty() {
                continue;
            }
            if !seen.insert(tid.to_string()) {
                report.skipped_duplicate += 1;
                continue;
            }
            let effective_quality = per_track_overrides
                .get(tid)
                .filter(|v| !v.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| opts.quality_id.clone());
            let track_opts = EnqueueOptions {
                quality_id: effective_quality,
                allow_downgrade: opts.allow_downgrade,
                is_wifi_or_unmetered: opts.is_wifi_or_unmetered,
                allow_mobile_data: opts.allow_mobile_data,
            };
            match self.enqueue_download_with_options(
                runtime,
                trimmed_base.clone(),
                token.clone(),
                tid.to_string(),
                track_opts,
                Arc::clone(&on_change),
            ) {
                Ok(EnqueueOutcome::Enqueued) => report.enqueued += 1,
                Ok(EnqueueOutcome::DeferredForWifi) => report.deferred_wifi += 1,
                Ok(EnqueueOutcome::SkippedExisting) => report.skipped_existing += 1,
                Ok(EnqueueOutcome::SkippedHigherQuality) => report.skipped_higher_quality += 1,
                Err(_) => report.failed += 1,
            }
        }
        Ok(report)
    }

    /// Cancels all active/queued downloads belonging to `track_ids` (e.g. cancelling an album/playlist batch).
    pub fn cancel_batch(&self, track_ids: &[String]) -> Result<usize, String> {
        let mut cancelled = 0usize;
        let mut seen = HashSet::with_capacity(track_ids.len());
        for tid in track_ids {
            if !seen.insert(tid.as_str()) {
                continue;
            }
            if self.cancel_download_inner(tid)? {
                cancelled += 1;
            }
        }
        Ok(cancelled)
    }

    /// Retries all failed downloads at their recorded quality, honoring Wi-Fi-only policy.
    pub fn retry_all_failed(
        &self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        is_wifi_or_unmetered: bool,
        allow_mobile_data: bool,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<usize, String> {
        let failed_items: Vec<(String, String)> = {
            let guard = self.records.lock().unwrap();
            let mut items: Vec<(u64, String, String)> = guard
                .values()
                .filter(|r| r.state == DownloadState::Failed)
                .map(|r| (r.queued_at_ms, r.track_id.clone(), r.quality_id.clone()))
                .collect();
            items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            items.into_iter().map(|(_, id, q)| (id, q)).collect()
        };
        let mut retried = 0usize;
        for (tid, q) in failed_items {
            match self.enqueue_download_with_options(
                runtime,
                base_url.clone(),
                token.clone(),
                tid,
                EnqueueOptions {
                    quality_id: q,
                    allow_downgrade: true,
                    is_wifi_or_unmetered,
                    allow_mobile_data,
                },
                Arc::clone(&on_change),
            ) {
                Ok(EnqueueOutcome::Enqueued | EnqueueOutcome::DeferredForWifi) => {
                    retried += 1;
                }
                Ok(_) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(retried)
    }

    /// Responds to network transitions or `download_over_mobile_data` policy changes:
    /// - Rebuilds HTTP client pool when `network_changed == true`.
    /// - When downloads are no longer permitted (e.g. Wi-Fi -> cellular with Wi-Fi-only enabled),
    ///   pauses active workers *without* deleting `.part` files or ETag and preserves the queue.
    /// - When downloads become permitted (e.g. cellular -> Wi-Fi or toggle ON), automatically
    ///   resumes queued/paused downloads in queue order via HTTP 206 resume.
    #[allow(clippy::too_many_arguments)]
    pub fn on_network_or_policy_changed(
        &self,
        is_wifi_or_unmetered: bool,
        allow_mobile_data: bool,
        network_changed: bool,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> usize {
        if network_changed {
            self.reset_http_client();
        }
        let allow_now = network_allows_download(is_wifi_or_unmetered, allow_mobile_data);

        if !allow_now {
            // Pause all active workers non-destructively (keep .part + ETag + queue).
            let senders: Vec<watch::Sender<WorkerSignal>> = {
                let mut sigs = self.active_signals.lock().unwrap();
                sigs.drain().map(|(_, tx)| tx).collect()
            };
            for tx in senders {
                let _ = tx.send(WorkerSignal::PauseForWifi);
            }
            self.transfer_stats.lock().unwrap().clear();

            let mut paused_count = 0usize;
            {
                let mut guard = self.records.lock().unwrap();
                let mut changed = false;
                for rec in guard.values_mut() {
                    if matches!(
                        rec.state,
                        DownloadState::Downloading | DownloadState::Queued
                    ) {
                        if rec.state != DownloadState::Queued || !rec.paused_for_wifi {
                            rec.state = DownloadState::Queued;
                            rec.paused_for_wifi = true;
                            rec.error_message = None;
                            changed = true;
                        }
                        paused_count += 1;
                    }
                }
                if changed {
                    let _ = save_index_atomic(&self.index_path, &guard);
                }
            }
            on_change();
            return paused_count;
        }

        // Downloads allowed now: resume any Queued (including paused_for_wifi) items without active workers.
        let trimmed_base = base_url.trim().trim_end_matches('/').to_string();
        let trimmed_tok = token.trim().to_string();
        if trimmed_base.is_empty() || trimmed_tok.is_empty() {
            return 0;
        }

        let to_resume: Vec<(String, String)> = {
            let active_ids: HashSet<String> = self
                .active_signals
                .lock()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            let mut guard = self.records.lock().unwrap();
            let mut list: Vec<(u64, String, String)> = Vec::new();
            let mut changed = false;
            for rec in guard.values_mut() {
                if rec.state == DownloadState::Queued && !active_ids.contains(&rec.track_id) {
                    if rec.paused_for_wifi {
                        rec.paused_for_wifi = false;
                        changed = true;
                    }
                    rec.error_message = None;
                    list.push((
                        rec.queued_at_ms,
                        rec.track_id.clone(),
                        rec.quality_id.clone(),
                    ));
                }
            }
            if changed {
                let _ = save_index_atomic(&self.index_path, &guard);
            }
            list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            list.into_iter().map(|(_, id, q)| (id, q)).collect()
        };

        if !to_resume.is_empty() {
            on_change();
        }
        let resumed = to_resume.len();
        for (tid, q) in to_resume {
            self.spawn_worker_for(
                runtime,
                trimmed_base.clone(),
                trimmed_tok.clone(),
                tid,
                q,
                Arc::clone(&on_change),
            );
        }
        resumed
    }

    /// Computes aggregate download progress across a set of track IDs (album or playlist).
    pub fn batch_progress(&self, track_ids: &[String]) -> BatchProgressSummary {
        let guard = self.records.lock().unwrap();
        let mut seen = HashSet::with_capacity(track_ids.len());
        let mut summary = BatchProgressSummary::default();
        let mut progress_sum = 0.0f64;

        for raw in track_ids {
            let tid = raw.trim();
            if tid.is_empty() || !seen.insert(tid) {
                continue;
            }
            summary.total += 1;
            if let Some(rec) = guard.get(tid) {
                match rec.state {
                    DownloadState::Downloaded => {
                        summary.completed += 1;
                        progress_sum += 1.0;
                    }
                    DownloadState::Downloading => {
                        summary.active += 1;
                        progress_sum += rec.progress() as f64;
                    }
                    DownloadState::Queued => {
                        summary.queued += 1;
                        if rec.paused_for_wifi {
                            summary.paused_for_wifi += 1;
                        }
                        progress_sum += rec.progress() as f64;
                    }
                    DownloadState::Failed => {
                        summary.failed += 1;
                    }
                    DownloadState::Cancelled => {}
                }
            }
        }
        if summary.total > 0 {
            summary.progress = (progress_sum / summary.total as f64).clamp(0.0, 1.0) as f32;
        }
        summary
    }

    fn spawn_worker_for(
        &self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        track_id: String,
        quality_id: String,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) {
        let task_id = self.bump_task_gen(&track_id);
        let (signal_tx, signal_rx) = watch::channel(WorkerSignal::Run);
        self.active_signals
            .lock()
            .unwrap()
            .insert(track_id.clone(), signal_tx);

        let ctx = WorkerCtx {
            task_id,
            files_dir: self.files_dir.clone(),
            tmp_dir: self.tmp_dir.clone(),
            index_path: self.index_path.clone(),
            records: Arc::clone(&self.records),
            active_signals: Arc::clone(&self.active_signals),
            current_task_gen: Arc::clone(&self.current_task_gen),
            transfer_stats: Arc::clone(&self.transfer_stats),
            semaphore: Arc::clone(&self.semaphore),
            client_slot: Arc::clone(&self.client),
            base_url,
            token,
            track_id,
            quality_id,
            signal_rx,
            on_change,
        };

        runtime.spawn(async move {
            run_download_task(ctx).await;
        });
    }

    pub fn retry_download(
        &self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        track_id: String,
        quality_override: Option<String>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        let quality = quality_override.unwrap_or_else(|| {
            self.get_record(&track_id)
                .map(|r| r.quality_id)
                .unwrap_or_else(|| "original".to_string())
        });
        self.enqueue_download_with_options(
            runtime,
            base_url,
            token,
            track_id,
            EnqueueOptions {
                quality_id: quality,
                allow_downgrade: true,
                is_wifi_or_unmetered: true,
                allow_mobile_data: true,
            },
            on_change,
        )
        .map(|_| ())
    }

    pub fn retry_download_with_policy(
        &self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        track_id: String,
        quality_override: Option<String>,
        is_wifi_or_unmetered: bool,
        allow_mobile_data: bool,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<EnqueueOutcome, String> {
        let quality = quality_override
            .filter(|q| !q.trim().is_empty())
            .unwrap_or_else(|| {
                self.get_record(&track_id)
                    .map(|r| r.quality_id)
                    .unwrap_or_else(|| "original".to_string())
            });
        self.enqueue_download_with_options(
            runtime,
            base_url,
            token,
            track_id,
            EnqueueOptions {
                quality_id: quality,
                allow_downgrade: true,
                is_wifi_or_unmetered,
                allow_mobile_data,
            },
            on_change,
        )
    }

    pub fn cancel_download(&self, track_id: &str) -> Result<(), String> {
        self.cancel_download_inner(track_id).map(|_| ())
    }

    fn cancel_download_inner(&self, track_id: &str) -> Result<bool, String> {
        let _ = self.bump_task_gen(track_id);
        if let Some(tx) = self.active_signals.lock().unwrap().remove(track_id) {
            let _ = tx.send(WorkerSignal::Cancel);
        }
        self.transfer_stats.lock().unwrap().remove(track_id);
        let mut guard = self.records.lock().unwrap();
        if let Some(rec) = guard.get_mut(track_id) {
            if matches!(
                rec.state,
                DownloadState::Queued | DownloadState::Downloading
            ) {
                let part = part_path_in(&self.tmp_dir, track_id, &rec.quality_id);
                let _ = fs::remove_file(part);
                restore_or_mark_cancelled(&self.files_dir, rec);
                save_index_atomic(&self.index_path, &guard)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Removes a downloaded track (or failed/cancelled entry) locally without touching the server.
    pub fn remove_download(&self, track_id: &str) -> Result<(), String> {
        let _ = self.bump_task_gen(track_id);
        if let Some(tx) = self.active_signals.lock().unwrap().remove(track_id) {
            let _ = tx.send(WorkerSignal::Cancel);
        }
        self.transfer_stats.lock().unwrap().remove(track_id);
        playback::remove_downloaded_track_path(track_id);
        let mut guard = self.records.lock().unwrap();
        if let Some(rec) = guard.remove(track_id) {
            if !rec.file_name.is_empty() {
                let _ = fs::remove_file(self.files_dir.join(&rec.file_name));
            }
            if let Some(ref sup) = rec.superseded_file {
                if !sup.file_name.is_empty() {
                    let _ = fs::remove_file(self.files_dir.join(&sup.file_name));
                }
            }
            let part = part_path_in(&self.tmp_dir, track_id, &rec.quality_id);
            let _ = fs::remove_file(part);
            save_index_atomic(&self.index_path, &guard)?;
        }
        Ok(())
    }

    /// Computes disjoint storage usage and state counts across `downloads/files/` and `downloads/tmp/`
    /// without double-counting.
    pub fn storage_breakdown(&self) -> DownloadStorageBreakdown {
        let (completed_count, active_count, queued_count, failed_count) = {
            let guard = self.records.lock().unwrap();
            let mut completed = 0usize;
            let mut active = 0usize;
            let mut queued = 0usize;
            let mut failed = 0usize;
            for r in guard.values() {
                match r.state {
                    DownloadState::Downloaded => {
                        if !r.file_name.is_empty() && self.files_dir.join(&r.file_name).is_file() {
                            completed += 1;
                        }
                    }
                    DownloadState::Downloading => active += 1,
                    DownloadState::Queued => queued += 1,
                    DownloadState::Failed => failed += 1,
                    DownloadState::Cancelled => {}
                }
            }
            (completed, active, queued, failed)
        };
        let completed_bytes = sum_dir_file_bytes(&self.files_dir);
        let temp_bytes = sum_dir_file_bytes(&self.tmp_dir);
        DownloadStorageBreakdown {
            completed_count,
            active_count,
            queued_count,
            failed_count,
            completed_bytes,
            temp_bytes,
            total_bytes: completed_bytes.saturating_add(temp_bytes),
        }
    }

    /// Removes the specified downloaded/failed/cancelled tracks in a single atomic `index.json`
    /// update, skipping `active_track_id` if present.
    pub fn remove_downloads_batch(
        &self,
        track_ids: &[String],
        active_track_id: Option<&str>,
    ) -> BatchRemoveResult {
        self.remove_downloads_inner(Some(track_ids), active_track_id)
    }

    /// Removes all downloaded/failed/cancelled tracks in a single atomic `index.json` update,
    /// skipping `active_track_id` if present.
    pub fn remove_all_downloads_safe(&self, active_track_id: Option<&str>) -> BatchRemoveResult {
        self.remove_downloads_inner(None, active_track_id)
    }

    fn remove_downloads_inner(
        &self,
        target_ids: Option<&[String]>,
        active_track_id: Option<&str>,
    ) -> BatchRemoveResult {
        let mut result = BatchRemoveResult::default();
        let mut guard = self.records.lock().unwrap();

        let ids_to_process: Vec<String> = match target_ids {
            Some(ids) => {
                let mut seen = HashSet::with_capacity(ids.len());
                ids.iter()
                    .filter(|id| seen.insert((*id).clone()))
                    .cloned()
                    .collect()
            }
            None => guard.keys().cloned().collect(),
        };

        let mut modified = false;
        for id in ids_to_process {
            if active_track_id == Some(id.as_str()) {
                if guard.contains_key(&id) {
                    result.skipped_active = true;
                }
                continue;
            }
            let Some(rec) = guard.remove(&id) else {
                continue;
            };
            modified = true;

            let _ = self.bump_task_gen(&id);
            if let Some(tx) = self.active_signals.lock().unwrap().remove(&id) {
                let _ = tx.send(WorkerSignal::Cancel);
            }
            self.transfer_stats.lock().unwrap().remove(&id);
            playback::remove_downloaded_track_path(&id);

            let mut track_bytes = 0u64;
            if !rec.file_name.is_empty() {
                let path = self.files_dir.join(&rec.file_name);
                if let Err(err) = remove_file_and_count(&path, &mut track_bytes) {
                    result.errors.push(err);
                }
            }
            if let Some(ref sup) = rec.superseded_file {
                if !sup.file_name.is_empty() && sup.file_name != rec.file_name {
                    let path = self.files_dir.join(&sup.file_name);
                    if let Err(err) = remove_file_and_count(&path, &mut track_bytes) {
                        result.errors.push(err);
                    }
                }
            }
            let part = part_path_in(&self.tmp_dir, &id, &rec.quality_id);
            if let Err(err) = remove_file_and_count(&part, &mut track_bytes) {
                result.errors.push(err);
            }
            result.removed_count += 1;
            result.removed_bytes = result.removed_bytes.saturating_add(track_bytes);
        }

        if modified {
            if let Err(err) = save_index_atomic(&self.index_path, &guard) {
                result.errors.push(err);
            }
        }
        result
    }

    /// Reconciles `downloads/files/` and `downloads/tmp/` against `index.json`.
    /// Strictly restricted to the managed `downloads/` subdirectories.
    pub fn reconcile(&self) -> DownloadReconcileReport {
        let mut report = DownloadReconcileReport::default();
        let mut guard = self.records.lock().unwrap();

        let mut referenced_files: HashSet<String> = HashSet::new();
        let mut referenced_parts: HashSet<String> = HashSet::new();
        let mut index_changed = false;

        for rec in guard.values_mut() {
            if let Some(ref sup) = rec.superseded_file {
                if !sup.file_name.is_empty() && self.files_dir.join(&sup.file_name).is_file() {
                    referenced_files.insert(sup.file_name.clone());
                }
            }
            match rec.state {
                DownloadState::Downloaded => {
                    let final_path = self.files_dir.join(&rec.file_name);
                    let valid = !rec.file_name.is_empty()
                        && final_path.is_file()
                        && fs::metadata(&final_path)
                            .map(|m| m.len() > 0)
                            .unwrap_or(false);
                    if valid {
                        referenced_files.insert(rec.file_name.clone());
                    } else {
                        rec.state = DownloadState::Failed;
                        rec.paused_for_wifi = false;
                        rec.error_message = Some("Downloaded file missing".to_string());
                        playback::remove_downloaded_track_path(&rec.track_id);
                        report.stale_records_marked += 1;
                        index_changed = true;
                    }
                }
                DownloadState::Queued
                | DownloadState::Downloading
                | DownloadState::Failed
                | DownloadState::Cancelled => {
                    if let Some(name) = part_path_in(&self.tmp_dir, &rec.track_id, &rec.quality_id)
                        .file_name()
                        .and_then(|n| n.to_str())
                    {
                        referenced_parts.insert(name.to_string());
                    }
                }
            }
        }

        if index_changed {
            let _ = save_index_atomic(&self.index_path, &guard);
        }

        clean_orphaned_dir_files(&self.files_dir, &referenced_files, &mut report);
        clean_orphaned_dir_files(&self.tmp_dir, &referenced_parts, &mut report);

        report
    }

    fn part_path_for(&self, track_id: &str, quality_id: &str) -> PathBuf {
        part_path_in(&self.tmp_dir, track_id, quality_id)
    }
}

fn restore_or_mark_cancelled(files_dir: &Path, rec: &mut DownloadRecord) {
    if let Some(sup) = rec.superseded_file.take() {
        let p = files_dir.join(&sup.file_name);
        if !sup.file_name.is_empty()
            && p.is_file()
            && fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)
        {
            playback::set_downloaded_track_path(&rec.track_id, p);
            rec.state = DownloadState::Downloaded;
            rec.quality_id = sup.quality_id;
            rec.format = sup.format;
            rec.bitrate_kbps = sup.bitrate_kbps;
            rec.file_name = sup.file_name;
            rec.file_size = sup.file_size;
            rec.expected_size = Some(sup.file_size);
            rec.downloaded_bytes = sup.file_size;
            rec.etag = sup.etag;
            rec.paused_for_wifi = false;
            rec.error_message = None;
            return;
        }
    }
    rec.state = DownloadState::Cancelled;
    rec.paused_for_wifi = false;
    rec.downloaded_bytes = 0;
    rec.error_message = None;
}

fn sum_dir_file_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

fn remove_file_and_count(path: &Path, total_bytes: &mut u64) -> Result<(), String> {
    let size = match fs::metadata(path) {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("stat {}: {e}", path.display())),
    };
    match fs::remove_file(path) {
        Ok(()) => {
            *total_bytes = total_bytes.saturating_add(size);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("remove {}: {e}", path.display())),
    }
}

fn clean_orphaned_dir_files(
    dir: &Path,
    referenced: &HashSet<String>,
    report: &mut DownloadReconcileReport,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !referenced.contains(name) {
            let len = meta.len();
            if fs::remove_file(&path).is_ok() {
                report.orphaned_files_removed += 1;
                report.orphaned_bytes_reclaimed =
                    report.orphaned_bytes_reclaimed.saturating_add(len);
            }
        }
    }
}

struct WorkerCtx {
    task_id: u64,
    files_dir: PathBuf,
    tmp_dir: PathBuf,
    index_path: PathBuf,
    records: Arc<Mutex<HashMap<String, DownloadRecord>>>,
    active_signals: Arc<Mutex<HashMap<String, watch::Sender<WorkerSignal>>>>,
    current_task_gen: Arc<Mutex<HashMap<String, u64>>>,
    transfer_stats: Arc<Mutex<HashMap<String, DownloadTransferStats>>>,
    semaphore: Arc<Semaphore>,
    client_slot: Arc<RwLock<reqwest::Client>>,
    base_url: String,
    token: String,
    track_id: String,
    quality_id: String,
    signal_rx: watch::Receiver<WorkerSignal>,
    on_change: Arc<dyn Fn() + Send + Sync>,
}

impl WorkerCtx {
    fn is_current(&self) -> bool {
        self.current_task_gen
            .lock()
            .unwrap()
            .get(&self.track_id)
            .copied()
            == Some(self.task_id)
    }

    fn current_client(&self) -> reqwest::Client {
        self.client_slot.read().unwrap().clone()
    }

    fn refresh_client(&self) -> reqwest::Client {
        if let Ok(fresh) = build_download_http_client() {
            if let Ok(mut guard) = self.client_slot.write() {
                *guard = fresh.clone();
                return fresh;
            }
        }
        self.current_client()
    }
}

async fn run_download_task(mut ctx: WorkerCtx) {
    let permit = tokio::select! {
        biased;
        sig = wait_stop_signal(&mut ctx.signal_rx) => {
            handle_stop_signal(&ctx, sig, None);
            return;
        }
        res = ctx.semaphore.clone().acquire_owned() => {
            match res {
                Ok(p) => p,
                Err(_) => return,
            }
        }
    };

    let current_sig = *ctx.signal_rx.borrow();
    if current_sig != WorkerSignal::Run || !ctx.is_current() {
        drop(permit);
        handle_stop_signal(&ctx, current_sig, None);
        return;
    }

    let part_path = part_path_in(&ctx.tmp_dir, &ctx.track_id, &ctx.quality_id);
    let mut existing_offset = if part_path.is_file() {
        fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };
    let mut saved_etag = {
        let mut guard = ctx.records.lock().unwrap();
        if let Some(rec) = guard.get_mut(&ctx.track_id) {
            rec.state = DownloadState::Downloading;
            rec.paused_for_wifi = false;
            rec.downloaded_bytes = existing_offset;
            rec.error_message = None;
            let etag = rec.etag.clone();
            let _ = save_index_atomic(&ctx.index_path, &guard);
            etag
        } else {
            None
        }
    };
    (ctx.on_change)();

    let result =
        download_with_resume(&mut ctx, &part_path, &mut existing_offset, &mut saved_etag).await;

    drop(permit);
    if !ctx.is_current() {
        return;
    }
    ctx.active_signals.lock().unwrap().remove(&ctx.track_id);
    ctx.transfer_stats.lock().unwrap().remove(&ctx.track_id);

    match result {
        Ok(done) => {
            playback::set_downloaded_track_path(&ctx.track_id, done.final_path.clone());
            let mut old_to_remove: Option<PathBuf> = None;
            {
                let mut guard = ctx.records.lock().unwrap();
                if let Some(rec) = guard.get_mut(&ctx.track_id) {
                    if let Some(sup) = rec.superseded_file.take() {
                        if !sup.file_name.is_empty() && sup.file_name != done.file_name {
                            old_to_remove = Some(ctx.files_dir.join(&sup.file_name));
                        }
                    }
                    rec.state = DownloadState::Downloaded;
                    rec.paused_for_wifi = false;
                    rec.file_name = done.file_name;
                    rec.file_size = done.total_bytes;
                    rec.expected_size = Some(done.total_bytes);
                    rec.downloaded_bytes = done.total_bytes;
                    rec.format = done.format;
                    rec.etag = done.etag;
                    rec.error_message = None;
                    let _ = save_index_atomic(&ctx.index_path, &guard);
                }
            }
            if let Some(old_path) = old_to_remove {
                let _ = fs::remove_file(old_path);
            }
            (ctx.on_change)();
        }
        Err(DownloadOutcome::Cancelled) => {
            handle_stop_signal(&ctx, WorkerSignal::Cancel, Some(&part_path));
        }
        Err(DownloadOutcome::PausedForWifi) => {
            handle_stop_signal(&ctx, WorkerSignal::PauseForWifi, Some(&part_path));
        }
        Err(DownloadOutcome::Failed(msg)) => {
            let current_part_len = if part_path.is_file() {
                fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0)
            } else {
                0
            };
            let mut guard = ctx.records.lock().unwrap();
            if let Some(rec) = guard.get_mut(&ctx.track_id) {
                rec.state = DownloadState::Failed;
                rec.paused_for_wifi = false;
                rec.downloaded_bytes = current_part_len;
                rec.error_message = Some(msg);
                let _ = save_index_atomic(&ctx.index_path, &guard);
            }
            (ctx.on_change)();
        }
    }
}

fn handle_stop_signal(ctx: &WorkerCtx, sig: WorkerSignal, part_path_opt: Option<&Path>) {
    if !ctx.is_current() {
        return;
    }
    ctx.active_signals.lock().unwrap().remove(&ctx.track_id);
    ctx.transfer_stats.lock().unwrap().remove(&ctx.track_id);
    let part_path = part_path_opt
        .map(Path::to_path_buf)
        .unwrap_or_else(|| part_path_in(&ctx.tmp_dir, &ctx.track_id, &ctx.quality_id));

    match sig {
        WorkerSignal::Cancel => {
            let _ = fs::remove_file(&part_path);
            let mut guard = ctx.records.lock().unwrap();
            if let Some(rec) = guard.get_mut(&ctx.track_id) {
                restore_or_mark_cancelled(&ctx.files_dir, rec);
                let _ = save_index_atomic(&ctx.index_path, &guard);
            }
        }
        WorkerSignal::PauseForWifi => {
            // Preserve .part + ETag for seamless HTTP 206 resume when Wi-Fi returns.
            let current_len = if part_path.is_file() {
                fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0)
            } else {
                0
            };
            let mut guard = ctx.records.lock().unwrap();
            if let Some(rec) = guard.get_mut(&ctx.track_id) {
                if matches!(
                    rec.state,
                    DownloadState::Downloading | DownloadState::Queued
                ) {
                    rec.state = DownloadState::Queued;
                    rec.paused_for_wifi = true;
                    rec.downloaded_bytes = current_len;
                    rec.error_message = None;
                    let _ = save_index_atomic(&ctx.index_path, &guard);
                }
            }
        }
        WorkerSignal::Run => {}
    }
    (ctx.on_change)();
}

struct CompletedFile {
    file_name: String,
    final_path: PathBuf,
    total_bytes: u64,
    format: String,
    etag: Option<String>,
}

enum DownloadOutcome {
    Cancelled,
    PausedForWifi,
    Failed(String),
}

impl From<WorkerSignal> for DownloadOutcome {
    fn from(sig: WorkerSignal) -> Self {
        match sig {
            WorkerSignal::PauseForWifi => Self::PausedForWifi,
            WorkerSignal::Cancel | WorkerSignal::Run => Self::Cancelled,
        }
    }
}

async fn download_with_resume(
    ctx: &mut WorkerCtx,
    part_path: &Path,
    offset: &mut u64,
    saved_etag: &mut Option<String>,
) -> Result<CompletedFile, DownloadOutcome> {
    let mut url = format!(
        "{}/api/v1/tracks/{}/download?quality={}",
        ctx.base_url, ctx.track_id, ctx.quality_id
    );
    let mut used_stream_fallback = false;
    let mut transport_retries = 0u8;

    // Up to 3 loop passes to accommodate:
    // - 1 fallback from `/tracks/{id}/download` (404 on pre-5A server) -> `/stream/{id}` for `original`
    // - 1 clean restart from byte 0 if 206/ETag/416 mismatches
    // - 1 fresh-client retry on transient network connect/reset error
    for attempt in 0..4 {
        let sig = *ctx.signal_rx.borrow();
        if sig != WorkerSignal::Run {
            return Err(sig.into());
        }

        let client = ctx.current_client();
        let mut req = client.get(&url).bearer_auth(&ctx.token);
        let requesting_range = *offset > 0;
        if requesting_range {
            req = req.header(RANGE, format!("bytes={}-", *offset));
        }

        let send_res = tokio::select! {
            biased;
            sig = wait_stop_signal(&mut ctx.signal_rx) => return Err(sig.into()),
            res = req.send() => res,
        };
        let mut resp = match send_res {
            Ok(r) => r,
            Err(e) => {
                if transport_retries < 1 {
                    transport_retries += 1;
                    let _ = ctx.refresh_client();
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
                return Err(DownloadOutcome::Failed(format!("network error: {e}")));
            }
        };

        let status = resp.status();

        // Pre-5A server compatibility: fall back to `/api/v1/stream/{id}` ONLY for `original`.
        if status == reqwest::StatusCode::NOT_FOUND
            && ctx.quality_id == "original"
            && !used_stream_fallback
        {
            used_stream_fallback = true;
            url = format!("{}/api/v1/stream/{}", ctx.base_url, ctx.track_id);
            continue;
        }

        let resp_etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let content_range_hdr = resp
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let content_len_hdr = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let content_disp = resp
            .headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            let total_from_416 = content_range_hdr.as_deref().and_then(parse_416_total);
            if let Some(total) = total_from_416 {
                if *offset == total && total > 0 && part_path.is_file() {
                    return finalize_part_file(
                        ctx,
                        part_path,
                        total,
                        content_disp.as_deref(),
                        content_type.as_deref(),
                        saved_etag.clone().or(resp_etag),
                    );
                }
            }
            let _ = fs::remove_file(part_path);
            *offset = 0;
            *saved_etag = None;
            continue;
        }

        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(DownloadOutcome::Failed(extract_error_message(
                status.as_u16(),
                &body,
            )));
        }

        let (mut file, mut written, expected_total, active_etag) =
            if status == reqwest::StatusCode::PARTIAL_CONTENT && requesting_range {
                let etag_mismatch = match (saved_etag.as_deref(), resp_etag.as_deref()) {
                    (Some(prev), Some(curr)) => prev != curr,
                    _ => false,
                };
                let parsed_range = content_range_hdr
                    .as_deref()
                    .and_then(parse_206_content_range);
                let range_valid = parsed_range
                    .map(|(start, _, _)| start == *offset)
                    .unwrap_or(false);

                if etag_mismatch || !range_valid {
                    let _ = fs::remove_file(part_path);
                    *offset = 0;
                    *saved_etag = None;
                    if attempt < 3 {
                        continue;
                    }
                    return Err(DownloadOutcome::Failed(
                        "range resume validation failed".to_string(),
                    ));
                }

                let total_from_range = parsed_range.and_then(|(_, _, total)| total);
                let expected = total_from_range.or_else(|| content_len_hdr.map(|cl| *offset + cl));
                let mut f = OpenOptions::new()
                    .create(true)
                    .write(true)
                    .open(part_path)
                    .map_err(|e| DownloadOutcome::Failed(format!("file open failed: {e}")))?;
                f.seek(SeekFrom::Start(*offset))
                    .map_err(|e| DownloadOutcome::Failed(format!("file seek failed: {e}")))?;
                f.set_len(*offset)
                    .map_err(|e| DownloadOutcome::Failed(format!("file truncate failed: {e}")))?;
                (
                    f,
                    *offset,
                    expected,
                    resp_etag.or_else(|| saved_etag.clone()),
                )
            } else {
                let f = OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(part_path)
                    .map_err(|e| DownloadOutcome::Failed(format!("file create failed: {e}")))?;
                (f, 0u64, content_len_hdr, resp_etag)
            };

        let ext = resolve_extension(
            &ctx.quality_id,
            content_disp.as_deref(),
            content_type.as_deref(),
        );
        let format_label = ext.clone();
        {
            let mut guard = ctx.records.lock().unwrap();
            if let Some(rec) = guard.get_mut(&ctx.track_id) {
                rec.expected_size = expected_total;
                rec.etag = active_etag.clone();
                rec.downloaded_bytes = written;
                rec.format = format_label;
                let _ = save_index_atomic(&ctx.index_path, &guard);
            }
        }
        (ctx.on_change)();

        let mut last_notify = Instant::now();
        let mut last_notified_bytes = written;
        let mut ema_bps: f64 = 0.0;

        loop {
            let chunk_opt = tokio::select! {
                biased;
                sig = wait_stop_signal(&mut ctx.signal_rx) => {
                    let _ = file.flush();
                    let _ = file.sync_all();
                    drop(file);
                    return Err(sig.into());
                }
                chunk = resp.chunk() => {
                    chunk.map_err(|e| DownloadOutcome::Failed(format!("stream interrupted: {e}")))?
                }
            };
            let Some(chunk) = chunk_opt else {
                break;
            };
            if chunk.is_empty() {
                continue;
            }
            file.write_all(&chunk)
                .map_err(|e| DownloadOutcome::Failed(format!("disk write failed: {e}")))?;
            written = written.saturating_add(chunk.len() as u64);

            let elapsed = last_notify.elapsed();
            let delta_bytes = written.saturating_sub(last_notified_bytes);
            if delta_bytes >= PROGRESS_NOTIFY_MIN_BYTES || elapsed >= PROGRESS_NOTIFY_INTERVAL {
                let secs = elapsed.as_secs_f64();
                if secs > 0.005 && delta_bytes > 0 {
                    let inst_bps = delta_bytes as f64 / secs;
                    ema_bps = if ema_bps <= 0.0 {
                        inst_bps
                    } else {
                        0.3 * inst_bps + 0.7 * ema_bps
                    };
                    let bps_u64 = ema_bps.round().max(0.0) as u64;
                    let eta_secs = expected_total.and_then(|tot| {
                        if bps_u64 > 0 && tot > written {
                            Some((tot - written) / bps_u64)
                        } else if tot <= written {
                            Some(0)
                        } else {
                            None
                        }
                    });
                    ctx.transfer_stats.lock().unwrap().insert(
                        ctx.track_id.clone(),
                        DownloadTransferStats {
                            bytes_per_sec: bps_u64,
                            eta_secs,
                        },
                    );
                }
                {
                    let mut guard = ctx.records.lock().unwrap();
                    if let Some(rec) = guard.get_mut(&ctx.track_id) {
                        rec.downloaded_bytes = written;
                    }
                }
                last_notified_bytes = written;
                last_notify = Instant::now();
                (ctx.on_change)();
            }
        }

        file.flush()
            .map_err(|e| DownloadOutcome::Failed(format!("disk flush failed: {e}")))?;
        file.sync_all()
            .map_err(|e| DownloadOutcome::Failed(format!("disk sync failed: {e}")))?;
        drop(file);

        if written == 0 {
            let _ = fs::remove_file(part_path);
            return Err(DownloadOutcome::Failed(
                "server returned empty audio stream".to_string(),
            ));
        }
        if let Some(exp) = expected_total {
            if written != exp {
                return Err(DownloadOutcome::Failed(format!(
                    "incomplete download ({written} of {exp} bytes)"
                )));
            }
        }

        return finalize_part_file(
            ctx,
            part_path,
            written,
            content_disp.as_deref(),
            content_type.as_deref(),
            active_etag,
        );
    }

    Err(DownloadOutcome::Failed(
        "download failed after retry".to_string(),
    ))
}

fn finalize_part_file(
    ctx: &WorkerCtx,
    part_path: &Path,
    total_bytes: u64,
    content_disp: Option<&str>,
    content_type: Option<&str>,
    etag: Option<String>,
) -> Result<CompletedFile, DownloadOutcome> {
    let ext = resolve_extension(&ctx.quality_id, content_disp, content_type);
    let file_name = format!(
        "{}__{}.{}",
        sanitize_id(&ctx.track_id),
        sanitize_id(&ctx.quality_id),
        ext
    );
    let final_path = ctx.files_dir.join(&file_name);
    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(part_path, &final_path)
        .map_err(|e| DownloadOutcome::Failed(format!("failed to commit download: {e}")))?;

    Ok(CompletedFile {
        file_name,
        final_path,
        total_bytes,
        format: ext,
        etag,
    })
}

async fn wait_stop_signal(rx: &mut watch::Receiver<WorkerSignal>) -> WorkerSignal {
    let cur = *rx.borrow();
    if cur != WorkerSignal::Run {
        return cur;
    }
    while rx.changed().await.is_ok() {
        let next = *rx.borrow();
        if next != WorkerSignal::Run {
            return next;
        }
    }
    std::future::pending::<WorkerSignal>().await
}

fn part_path_in(tmp_dir: &Path, track_id: &str, quality_id: &str) -> PathBuf {
    tmp_dir.join(format!(
        "{}__{}.part",
        sanitize_id(track_id),
        sanitize_id(quality_id)
    ))
}

fn sanitize_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "track".to_string()
    } else {
        cleaned
    }
}

fn format_for_quality(quality_id: &str) -> String {
    if quality_id.starts_with("mp3_") {
        "mp3".to_string()
    } else {
        "source".to_string()
    }
}

fn bitrate_for_quality(quality_id: &str) -> Option<u32> {
    match quality_id {
        "mp3_320" => Some(320),
        "mp3_256" => Some(256),
        "mp3_192" => Some(192),
        "mp3_128" => Some(128),
        _ => None,
    }
}

fn resolve_extension(
    quality_id: &str,
    content_disp: Option<&str>,
    content_type: Option<&str>,
) -> String {
    if quality_id.starts_with("mp3_") {
        return "mp3".to_string();
    }
    if let Some(disp) = content_disp {
        if let Some(ext) = parse_ext_from_content_disposition(disp) {
            return ext;
        }
    }
    if let Some(ct) = content_type {
        let lower = ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let mapped = match lower.as_str() {
            "audio/mpeg" | "audio/mp3" => Some("mp3"),
            "audio/flac" | "audio/x-flac" => Some("flac"),
            "audio/wav" | "audio/x-wav" | "audio/wave" => Some("wav"),
            "audio/ogg" => Some("ogg"),
            "audio/opus" => Some("opus"),
            "audio/mp4" | "audio/aac" | "audio/x-m4a" => Some("m4a"),
            _ => None,
        };
        if let Some(ext) = mapped {
            return ext.to_string();
        }
    }
    "bin".to_string()
}

fn parse_ext_from_content_disposition(header: &str) -> Option<String> {
    let lower = header.to_ascii_lowercase();
    let idx = lower.find("filename=")?;
    let rest = header[idx + "filename=".len()..].trim();
    let name = rest
        .trim_start_matches('"')
        .split('"')
        .next()
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim();
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))?;
    Some(ext)
}

pub fn parse_206_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let trimmed = header.trim();
    let rest = trimmed.strip_prefix("bytes ")?.trim();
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

pub fn parse_416_total(header: &str) -> Option<u64> {
    let trimmed = header.trim();
    let rest = trimmed.strip_prefix("bytes ")?.trim();
    let (range_part, total_part) = rest.split_once('/')?;
    if range_part.trim() != "*" {
        return None;
    }
    total_part.trim().parse::<u64>().ok()
}

fn extract_error_message(status: u16, body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(msg) = val
            .get("error")
            .or_else(|| val.get("message"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return msg.to_string();
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {trimmed}")
    }
}

fn load_index(path: &Path) -> HashMap<String, DownloadRecord> {
    let Ok(bytes) = fs::read(path) else {
        return HashMap::new();
    };
    serde_json::from_slice::<DownloadIndex>(&bytes)
        .map(|idx| idx.records)
        .unwrap_or_default()
}

fn save_index_atomic(path: &Path, records: &HashMap<String, DownloadRecord>) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let index = DownloadIndex {
        records: records.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&index).map_err(|e| format!("serialize index: {e}"))?;
    {
        let mut f = File::create(&tmp).map_err(|e| format!("create index.tmp: {e}"))?;
        f.write_all(&bytes)
            .map_err(|e| format!("write index.tmp: {e}"))?;
        f.sync_all().map_err(|e| format!("sync index.tmp: {e}"))?;
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path).map_err(|e| format!("commit index.json: {e}"))?;
    Ok(())
}
