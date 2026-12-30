use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
struct RawConfig {
    server: ServerSection,
    paths: PathsSection,
    database: DatabaseSection,
    sync: SyncSection,
    #[serde(default)]
    auth: AuthSection,
    #[serde(default)]
    scanner: ScannerSection,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct AuthSection {
    /// One token per device. Empty = authentication disabled.
    tokens: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ScannerSection {
    /// Bounded worker concurrency for blocking HDD metadata reads (default: 3).
    concurrency: Option<usize>,
    /// Tracks committed per SQLite transaction batch (default: 100).
    batch_size: Option<usize>,
    /// Sliding debounce delay before running watcher scan (default: 2000 ms).
    debounce_ms: Option<u64>,
    /// Retry delay for unstable / in-progress copied files (default: 3000 ms).
    retry_delay_ms: Option<u64>,
    /// Periodic background reconciliation interval in seconds (default: 1800, 0 disables).
    recovery_interval_secs: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
struct ServerSection {
    host: String,
    port: u16,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    discovery_port: Option<u16>,
}

#[derive(Debug, Clone, Deserialize)]
struct PathsSection {
    music_dir: String,
    data_dir: String,
    cache_dir: String,
    logs_dir: String,
}

#[derive(Debug, Clone, Deserialize)]
struct DatabaseSection {
    path: String,
}

#[derive(Debug, Clone, Deserialize)]
struct SyncSection {
    revision_table: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub server_name: Option<String>,
    pub discovery_port: u16,
    pub music_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub database_path: PathBuf,
    pub revision_table: String,
    pub api_tokens: Vec<String>,
    pub scan_concurrency: usize,
    pub scan_batch_size: usize,
    pub watcher_debounce_ms: u64,
    pub watcher_retry_delay_ms: u64,
    pub watcher_recovery_interval_secs: u64,
}

impl Config {
    pub fn load(path: &PathBuf) -> Result<Self, String> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read config {}: {}", path.display(), e))?;
        let raw: RawConfig = toml::from_str(&content)
            .map_err(|e| format!("failed to parse config {}: {}", path.display(), e))?;
        let cfg = Config {
            host: raw.server.host,
            port: raw.server.port,
            server_name: raw
                .server
                .name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            discovery_port: raw.server.discovery_port.unwrap_or(8084),
            music_dir: PathBuf::from(raw.paths.music_dir),
            data_dir: PathBuf::from(raw.paths.data_dir),
            cache_dir: PathBuf::from(raw.paths.cache_dir),
            logs_dir: PathBuf::from(raw.paths.logs_dir),
            database_path: PathBuf::from(raw.database.path),
            revision_table: raw.sync.revision_table,
            api_tokens: raw.auth.tokens,
            scan_concurrency: raw.scanner.concurrency.unwrap_or(3).clamp(1, 16),
            scan_batch_size: raw.scanner.batch_size.unwrap_or(100).clamp(10, 1000),
            watcher_debounce_ms: raw.scanner.debounce_ms.unwrap_or(2000).clamp(50, 30_000),
            watcher_retry_delay_ms: raw
                .scanner
                .retry_delay_ms
                .unwrap_or(3000)
                .clamp(250, 60_000),
            watcher_recovery_interval_secs: raw.scanner.recovery_interval_secs.unwrap_or(1800),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), String> {
        if self.host.is_empty() {
            return Err("server host is empty".into());
        }
        if self.port == 0 {
            return Err("server port is 0".into());
        }
        if self.music_dir.as_os_str().is_empty() {
            return Err("music_dir is empty".into());
        }
        if self.database_path.as_os_str().is_empty() {
            return Err("database path is empty".into());
        }
        Ok(())
    }

    pub fn bind_host(&self) -> &str {
        if self.host.trim().eq_ignore_ascii_case("auto") {
            "0.0.0.0"
        } else {
            self.host.as_str()
        }
    }

    pub fn ensure_directories(&self) -> Result<(), String> {
        for dir in [
            &self.music_dir,
            &self.data_dir,
            &self.cache_dir,
            &self.logs_dir,
        ] {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("failed to create directory {}: {}", dir.display(), e))?;
        }
        Ok(())
    }
}

/// Strip Windows verbatim `\\?\` prefix for clean storage/display while preserving UNC paths.
pub fn normalize_display_path(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let s = path.to_string_lossy();
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{}", unc));
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path.to_path_buf()
}

/// Validates a candidate music library directory on the host OS:
/// - must be non-empty, exist, be a directory (resolving junctions/symlinks), and be readable
/// - must not be a filesystem root, OS system directory, or Harmonia internal storage folder.
pub fn validate_music_folder_candidate(
    raw_path: &str,
    reserved_dirs: &[&Path],
) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Music folder path cannot be empty".into());
    }
    let path = Path::new(trimmed);
    let meta = std::fs::metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("Selected folder does not exist: {}", path.display())
        } else {
            format!("Cannot access selected folder {}: {}", path.display(), e)
        }
    })?;
    if !meta.is_dir() {
        return Err(format!(
            "Selected path is not a directory: {}",
            path.display()
        ));
    }
    // Verify readability via read_dir before accepting
    std::fs::read_dir(path).map_err(|e| {
        format!(
            "Selected folder is not readable ({}): {}",
            path.display(),
            e
        )
    })?;

    let canonical = std::fs::canonicalize(path)
        .map(|p| normalize_display_path(&p))
        .unwrap_or_else(|_| normalize_display_path(path));

    // Reject filesystem / drive roots (e.g. C:\ or /)
    if canonical.parent().is_none() {
        return Err(format!(
            "Selecting an entire drive or filesystem root is not allowed: {}",
            canonical.display()
        ));
    }

    let canon_cmp = canonical.to_string_lossy().to_lowercase();
    #[cfg(target_os = "windows")]
    for env_key in [
        "WINDIR",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ] {
        if let Some(sys_val) = std::env::var_os(env_key).and_then(|v| v.into_string().ok()) {
            let sys_norm = std::fs::canonicalize(&sys_val)
                .map(|p| normalize_display_path(&p))
                .unwrap_or_else(|_| PathBuf::from(&sys_val));
            let sys_cmp = sys_norm.to_string_lossy().to_lowercase();
            if !sys_cmp.is_empty()
                && (canon_cmp == sys_cmp || canon_cmp.starts_with(&format!("{sys_cmp}\\")))
            {
                return Err(format!(
                    "System directory cannot be used as a music library: {}",
                    canonical.display()
                ));
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let disp = canonical.to_string_lossy();
        for sys_dir in [
            "/proc", "/sys", "/dev", "/boot", "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64",
        ] {
            if disp == sys_dir || disp.starts_with(&format!("{sys_dir}/")) {
                return Err(format!(
                    "System directory cannot be used as a music library: {}",
                    canonical.display()
                ));
            }
        }
    }

    for reserved in reserved_dirs {
        let res_canon = std::fs::canonicalize(reserved)
            .map(|p| normalize_display_path(&p))
            .unwrap_or_else(|_| normalize_display_path(reserved));
        let res_cmp = res_canon.to_string_lossy().to_lowercase();
        if !res_cmp.is_empty()
            && (canon_cmp == res_cmp
                || canon_cmp.starts_with(&format!("{res_cmp}\\"))
                || canon_cmp.starts_with(&format!("{res_cmp}/")))
        {
            return Err(format!(
                "Harmonia internal data/cache/logs directory cannot be used as a music library: {}",
                canonical.display()
            ));
        }
    }

    let abs_display = std::path::absolute(path)
        .map(|p| normalize_display_path(&p))
        .unwrap_or_else(|_| normalize_display_path(path));
    Ok(abs_display)
}
