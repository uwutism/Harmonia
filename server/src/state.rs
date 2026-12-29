use crate::config::{normalize_display_path, validate_music_folder_candidate, Config};
use crate::database;
use crate::sync::events::SyncHub;
use serde::Serialize;
use sqlx::SqlitePool;
use std::path::PathBuf;
use std::sync::{atomic::AtomicBool, Arc, RwLock};
use tokio::sync::{mpsc::UnboundedSender, OnceCell};
use uuid::Uuid;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanProgressState {
    pub active: bool,
    pub already_running: bool,
    pub stage: String,
    pub cancel_requested: bool,
    pub files_discovered: usize,
    pub files_processed: usize,
    pub tracks_added: usize,
    pub tracks_updated: usize,
    pub tracks_removed: usize,
    pub skipped_files: usize,
    pub errors: Vec<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub message: Option<String>,
}

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub db: SqlitePool,
    pub revision: Arc<std::sync::atomic::AtomicI64>,
    pub sync: SyncHub,
    pub server_identity: Arc<OnceCell<(String, String)>>,
    pub scan_lock: Arc<tokio::sync::Mutex<()>>,
    pub configured_music_dir: Arc<RwLock<PathBuf>>,
    pub watcher_root_tx: Arc<std::sync::Mutex<Option<UnboundedSender<PathBuf>>>>,
    pub scan_status: Arc<RwLock<ScanProgressState>>,
    pub scan_cancel_flag: Arc<std::sync::Mutex<Option<Arc<AtomicBool>>>>,
    pub bound_port: Arc<std::sync::atomic::AtomicU16>,
    pub bound_remote_urls: Arc<RwLock<Vec<String>>>,
}

impl AppState {
    pub fn new(config: Config, db: SqlitePool) -> Self {
        let initial_dir = normalize_display_path(&config.music_dir);
        let initial_port = config.port;
        Self {
            config,
            db,
            revision: Arc::new(std::sync::atomic::AtomicI64::new(0)),
            sync: SyncHub::new(),
            server_identity: Arc::new(OnceCell::new()),
            scan_lock: Arc::new(tokio::sync::Mutex::new(())),
            configured_music_dir: Arc::new(RwLock::new(initial_dir)),
            watcher_root_tx: Arc::new(std::sync::Mutex::new(None)),
            scan_status: Arc::new(RwLock::new(ScanProgressState {
                stage: "idle".to_string(),
                ..Default::default()
            })),
            scan_cancel_flag: Arc::new(std::sync::Mutex::new(None)),
            bound_port: Arc::new(std::sync::atomic::AtomicU16::new(initial_port)),
            bound_remote_urls: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn effective_port(&self) -> u16 {
        self.bound_port.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn remote_urls(&self) -> Vec<String> {
        self.bound_remote_urls
            .read()
            .map(|u| u.clone())
            .unwrap_or_default()
    }

    pub fn set_bound_network(&self, port: u16, remote_urls: Vec<String>) {
        self.bound_port
            .store(port, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut guard) = self.bound_remote_urls.write() {
            *guard = remote_urls;
        }
    }

    pub fn music_dir(&self) -> PathBuf {
        self.configured_music_dir
            .read()
            .map(|p| p.clone())
            .unwrap_or_else(|_| self.config.music_dir.clone())
    }

    pub fn set_music_dir(&self, dir: PathBuf) {
        if let Ok(mut guard) = self.configured_music_dir.write() {
            *guard = normalize_display_path(&dir);
        }
    }

    pub fn notify_watcher_root(&self, dir: PathBuf) {
        if let Ok(guard) = self.watcher_root_tx.lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(dir);
            }
        }
    }

    pub fn scan_progress_snapshot(&self) -> ScanProgressState {
        self.scan_status
            .read()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    pub async fn load_persisted_music_dir(&self) {
        if let Ok(Some(saved)) =
            database::get_server_metadata(&self.db, database::SERVER_META_CONFIGURED_MUSIC_DIR)
                .await
        {
            let reserved = [
                self.config.data_dir.as_path(),
                self.config.cache_dir.as_path(),
                self.config.logs_dir.as_path(),
            ];
            match validate_music_folder_candidate(&saved, &reserved) {
                Ok(valid_dir) => {
                    tracing::info!(
                        "Restored persisted library music folder: {}",
                        valid_dir.display()
                    );
                    self.set_music_dir(valid_dir);
                }
                Err(reason) => {
                    tracing::warn!(
                        "Persisted library music folder '{}' is currently invalid ({}); using fallback configured path {}",
                        saved,
                        reason,
                        self.config.music_dir.display()
                    );
                }
            }
        }
    }

    /// Returns persistent `(server_id, server_name)` backed by `server_metadata` in SQLite.
    /// Safe under concurrent access and preserves server identity across restarts and endpoint changes.
    pub async fn server_identity(&self) -> (String, String) {
        self.server_identity
            .get_or_init(|| async {
                let candidate_id = Uuid::new_v4().to_string();
                let _ = sqlx::query(
                    "INSERT OR IGNORE INTO server_metadata (key, value) VALUES ('server_id', ?)",
                )
                .bind(&candidate_id)
                .execute(&self.db)
                .await;

                let persisted_id = sqlx::query_scalar::<_, String>(
                    "SELECT value FROM server_metadata WHERE key = 'server_id' LIMIT 1",
                )
                .fetch_optional(&self.db)
                .await
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(candidate_id);

                let server_name = resolve_server_name(&self.config);
                (persisted_id, server_name)
            })
            .await
            .clone()
    }
}

fn resolve_server_name(config: &Config) -> String {
    if let Some(ref configured) = config.server_name {
        let trimmed = configured.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(host) = std::env::var_os("COMPUTERNAME")
        .or_else(|| std::env::var_os("HOSTNAME"))
        .and_then(|s| s.into_string().ok())
    {
        let trimmed = host.trim();
        if !trimmed.is_empty() {
            return format!("Harmonia ({})", trimmed);
        }
    }
    "Harmonia Server".to_string()
}
