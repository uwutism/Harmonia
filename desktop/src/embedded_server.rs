#![cfg(feature = "embedded-server")]

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DEFAULT_PORT: u16 = 8085;
const DEFAULT_DISCOVERY_PORT: u16 = 8086;
const LOCK_FILE_NAME: &str = ".harmonia-server.lock";
const CONFIG_FILE_NAME: &str = "server.toml";
const HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

struct InstanceLock {
    _file: File,
    #[cfg(not(target_os = "windows"))]
    path: PathBuf,
}

impl InstanceLock {
    fn acquire(data_dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir).map_err(|e| {
            format!(
                "Failed to create embedded server data directory {}: {}",
                data_dir.display(),
                e
            )
        })?;

        let lock_path = data_dir.join(LOCK_FILE_NAME);

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::fs::OpenOptionsExt;

            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .share_mode(0)
                .open(&lock_path)
                .map_err(|e| {
                    format!(
                        "Another Harmonia Desktop Server instance is already running for {}: {}",
                        data_dir.display(),
                        e
                    )
                })?;
            let _ = file.set_len(0);
            let _ = writeln!(file, "pid={}", std::process::id());
            let _ = file.flush();
            Ok(Self { _file: file })
        }

        #[cfg(not(target_os = "windows"))]
        {
            if lock_path.exists() {
                let is_stale = std::fs::read_to_string(&lock_path)
                    .ok()
                    .and_then(|s| {
                        s.lines()
                            .find_map(|l| l.trim().strip_prefix("pid="))
                            .and_then(|p| p.parse::<u32>().ok())
                    })
                    .map(|pid| !Path::new(&format!("/proc/{pid}")).exists())
                    .unwrap_or(false);
                if is_stale {
                    let _ = std::fs::remove_file(&lock_path);
                }
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
                .map_err(|e| {
                    format!(
                        "Another Harmonia Desktop Server instance is already running for {}: {}",
                        data_dir.display(),
                        e
                    )
                })?;
            let _ = writeln!(file, "pid={}", std::process::id());
            let _ = file.flush();
            Ok(Self {
                _file: file,
                path: lock_path,
            })
        }
    }
}

#[cfg(not(target_os = "windows"))]
impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Handle for the in-process Harmonia embedded server and its single-instance lock.
pub struct EmbeddedServer {
    handle: harmonia::EmbeddedServerHandle,
    operator_token: String,
    data_dir: PathBuf,
    _lock: InstanceLock,
}

impl EmbeddedServer {
    /// Resolve `data_dir`, acquire the per-directory instance lock, load or create
    /// `<data_dir>/server.toml`, start the embedded server, and verify `/api/v1/health`.
    pub fn start(rt: &tokio::runtime::Runtime) -> Result<Self, String> {
        let data_dir = resolve_data_dir()?;
        let lock = InstanceLock::acquire(&data_dir)?;
        let (cfg, operator_token) = load_or_create_config(&data_dir)?;
        let remote_hosts = resolve_remote_bind_hosts();

        let handle = rt
            .block_on(harmonia::start_embedded_with_remote(cfg, remote_hosts))
            .map_err(|e| format!("Failed to start embedded Harmonia server: {}", e))?;

        let local_url = handle.local_url();
        if let Err(err) = verify_health(rt, &local_url) {
            rt.block_on(handle.shutdown(SHUTDOWN_TIMEOUT));
            return Err(err);
        }

        Ok(Self {
            handle,
            operator_token,
            data_dir,
            _lock: lock,
        })
    }

    pub fn local_url(&self) -> String {
        self.handle.local_url()
    }

    pub fn remote_url(&self) -> Option<&str> {
        self.handle.remote_urls.first().map(String::as_str)
    }

    pub fn remote_urls(&self) -> &[String] {
        &self.handle.remote_urls
    }

    #[allow(dead_code)]
    pub fn port(&self) -> u16 {
        self.handle.port
    }

    #[allow(dead_code)]
    pub fn server_id(&self) -> &str {
        &self.handle.server_id
    }

    pub fn operator_token(&self) -> &str {
        &self.operator_token
    }

    #[allow(dead_code)]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Gracefully shut down the embedded server and release its instance lock.
    pub fn shutdown(self, rt: &tokio::runtime::Runtime) {
        let Self {
            handle,
            _lock: lock,
            ..
        } = self;
        rt.block_on(handle.shutdown(SHUTDOWN_TIMEOUT));
        drop(lock);
    }
}

fn resolve_remote_bind_hosts() -> Vec<String> {
    if let Ok(raw) = std::env::var("HARMONIA_EMBEDDED_REMOTE_HOST") {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("off") {
            return Vec::new();
        }
        if !trimmed.is_empty() {
            return vec![trimmed.to_string()];
        }
    }
    harmonia::netdiag::tailscale_ipv4().into_iter().collect()
}

fn resolve_data_dir() -> Result<PathBuf, String> {
    if let Ok(raw) = std::env::var("HARMONIA_DATA_DIR") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }

    #[cfg(target_os = "windows")]
    {
        let local_app_data = std::env::var("LOCALAPPDATA")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| "LOCALAPPDATA environment variable is not set".to_string())?;
        Ok(PathBuf::from(local_app_data)
            .join("Harmonia")
            .join("DesktopServer"))
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed).join("harmonia-desktop-server"));
            }
        }
        let home = std::env::var("HOME")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                "Neither XDG_DATA_HOME nor HOME environment variable is set".to_string()
            })?;
        Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("harmonia-desktop-server"))
    }
}

fn toml_string(value: &str) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| format!("Failed to serialize TOML string: {}", e))
}

fn load_or_create_config(data_dir: &Path) -> Result<(harmonia::config::Config, String), String> {
    let config_path = data_dir.join(CONFIG_FILE_NAME);
    if !config_path.exists() {
        let token = harmonia::crypto::generate_token();
        let music_dir = data_dir.join("music");
        let server_data_dir = data_dir.join("data");
        let cache_dir = data_dir.join("cache");
        let logs_dir = data_dir.join("logs");
        let db_path = data_dir.join("harmonia.db");

        let content = format!(
            "[server]\nhost = \"127.0.0.1\"\nport = {DEFAULT_PORT}\nname = \"Harmonia Desktop\"\ndiscovery_port = {DEFAULT_DISCOVERY_PORT}\n\n[paths]\nmusic_dir = {}\ndata_dir = {}\ncache_dir = {}\nlogs_dir = {}\n\n[database]\npath = {}\n\n[sync]\nrevision_table = \"sync_state\"\n\n[auth]\ntokens = [{}]\n",
            toml_string(&music_dir.to_string_lossy())?,
            toml_string(&server_data_dir.to_string_lossy())?,
            toml_string(&cache_dir.to_string_lossy())?,
            toml_string(&logs_dir.to_string_lossy())?,
            toml_string(&db_path.to_string_lossy())?,
            toml_string(&token)?,
        );
        std::fs::write(&config_path, content).map_err(|e| {
            format!(
                "Failed to write embedded server config {}: {}",
                config_path.display(),
                e
            )
        })?;
    }

    let mut cfg = harmonia::config::Config::load(&config_path)?;

    if let Ok(raw_port) = std::env::var("HARMONIA_EMBEDDED_PORT") {
        let trimmed = raw_port.trim();
        if !trimmed.is_empty() {
            let port: u16 = trimmed
                .parse()
                .map_err(|e| format!("Invalid HARMONIA_EMBEDDED_PORT '{}': {}", trimmed, e))?;
            if port == 0 {
                return Err("HARMONIA_EMBEDDED_PORT must be non-zero".to_string());
            }
            cfg.port = port;
        }
    }

    if let Ok(raw_disc_port) = std::env::var("HARMONIA_EMBEDDED_DISCOVERY_PORT") {
        let trimmed = raw_disc_port.trim();
        if !trimmed.is_empty() {
            cfg.discovery_port = trimmed.parse().map_err(|e| {
                format!(
                    "Invalid HARMONIA_EMBEDDED_DISCOVERY_PORT '{}': {}",
                    trimmed, e
                )
            })?;
        }
    }

    let operator_token = cfg
        .api_tokens
        .iter()
        .find(|t| !t.trim().is_empty())
        .cloned()
        .ok_or_else(|| {
            format!(
                "No operator token configured in [auth].tokens in {}",
                config_path.display()
            )
        })?;

    Ok((cfg, operator_token))
}

fn verify_health(rt: &tokio::runtime::Runtime, base_url: &str) -> Result<(), String> {
    let health_url = format!("{}/api/v1/health", base_url.trim_end_matches('/'));
    let resp = rt.block_on(async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(HEALTH_CHECK_TIMEOUT)
            .build()
            .map_err(|e| format!("Failed to build health check HTTP client: {}", e))?;

        client.get(&health_url).send().await.map_err(|e| {
            format!(
                "Embedded server health check failed for {}: {}",
                health_url, e
            )
        })
    })?;

    if resp.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "Embedded server health check returned unexpected status {}",
            resp.status()
        ));
    }

    Ok(())
}
