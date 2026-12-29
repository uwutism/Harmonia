use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone)]
pub struct DiscoveredAudioFile {
    pub path: PathBuf,
    pub file_size: u64,
    pub modified_ns: i64,
}

#[derive(Debug, Clone, Default)]
pub struct WalkReport {
    pub files: Vec<DiscoveredAudioFile>,
    pub root_readable: bool,
    pub unreadable_dirs: Vec<PathBuf>,
    pub directory_errors: Vec<String>,
}

pub fn safe_path(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let rel = PathBuf::from(relative);
    if rel.is_absolute() {
        return Err("absolute path not allowed".into());
    }
    let mut result = base.to_path_buf();
    for component in rel.components() {
        match component {
            std::path::Component::Normal(c) => result.push(c),
            std::path::Component::ParentDir => {
                if !result.pop() {
                    return Err("path traversal detected".into());
                }
            }
            _ => return Err("invalid path component".into()),
        }
    }
    if !result.starts_with(base) {
        return Err("path traversal detected".into());
    }
    Ok(result)
}

pub fn is_audio_file(path: &Path) -> bool {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(".harmonia_tagtmp_"))
    {
        return false;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "flac"
            | "mp3"
            | "wav"
            | "aac"
            | "m4a"
            | "ogg"
            | "opus"
            | "wma"
            | "ape"
            | "alac"
            | "aiff"
            | "aif"
    )
}

pub fn file_format(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn modified_ns_from_meta(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

pub fn file_modified_ns(path: &Path) -> i64 {
    std::fs::metadata(path)
        .map(|m| modified_ns_from_meta(&m))
        .unwrap_or(0)
}

/// Check whether a directory name should never be entered during library scans.
pub fn is_ignored_dir_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    low.starts_with('.')
        || matches!(
            low.as_str(),
            "$recycle.bin"
                | "system volume information"
                | "backups"
                | "backup"
                | "logs"
                | "cache"
                | ".git"
                | "temp"
                | "tmp"
                | "__macosx"
                | "@eadir"
        )
}

pub fn path_is_within(path: &Path, ancestors: &[PathBuf]) -> bool {
    let p_norm = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    for anc in ancestors {
        let a_norm = anc
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        let a_trimmed = a_norm.trim_end_matches('/');
        if p_norm == a_trimmed || p_norm.starts_with(&format!("{a_trimmed}/")) {
            return true;
        }
    }
    false
}

/// Check if an existing file is currently unreadable due to an exclusive write lock on Windows.
pub fn is_file_write_locked(path: &Path) -> bool {
    match std::fs::OpenOptions::new().read(true).open(path) {
        Ok(_) => false,
        Err(e) => {
            matches!(
                e.raw_os_error(),
                Some(32) | Some(33) // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION on Windows
            ) || e.kind() == std::io::ErrorKind::PermissionDenied
        }
    }
}

/// Computes a fast partial SHA-256 fingerprint from `(file_size, first 16 KiB, last 16 KiB)`.
/// Returns `None` if the file cannot be opened or read. Used to detect moved/renamed tracks
/// without full-file reads on HDD storage.
pub fn compute_partial_fingerprint(path: &Path) -> Option<String> {
    const WINDOW: usize = 16 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut hasher = Sha256::new();
    hasher.update(len.to_le_bytes());

    let mut buf = vec![0u8; WINDOW];
    if len <= (WINDOW as u64) * 2 {
        let mut total = 0usize;
        let mut small = Vec::with_capacity(len as usize);
        while let Ok(n) = file.read(&mut buf) {
            if n == 0 {
                break;
            }
            small.extend_from_slice(&buf[..n]);
            total += n;
            if total >= (WINDOW * 2) {
                break;
            }
        }
        hasher.update(&small);
    } else {
        let mut head_read = 0usize;
        while head_read < WINDOW {
            match file.read(&mut buf[head_read..]) {
                Ok(0) => break,
                Ok(n) => head_read += n,
                Err(_) => return None,
            }
        }
        hasher.update(&buf[..head_read]);

        if file.seek(SeekFrom::End(-(WINDOW as i64))).is_err() {
            return None;
        }
        let mut tail_read = 0usize;
        while tail_read < WINDOW {
            match file.read(&mut buf[tail_read..]) {
                Ok(0) => break,
                Ok(n) => tail_read += n,
                Err(_) => return None,
            }
        }
        hasher.update(&buf[..tail_read]);
    }

    let digest = hasher.finalize();
    Some(format!("{:x}:{}", len, hex::encode(digest)))
}

/// Recursive audio file collector returning diagnostics about unreadable directories so the scanner
/// never falsely treats permission-denied or temporarily disconnected folders as deleted tracks.
pub fn walk_audio_files_with_diagnostics(root: &Path, ignored_roots: &[PathBuf]) -> WalkReport {
    const MAX_DEPTH: usize = 64;
    let mut report = WalkReport::default();

    let canon_root = match std::fs::canonicalize(root) {
        Ok(c) => c,
        Err(e) => {
            report.directory_errors.push(format!(
                "cannot access music root {}: {}",
                root.display(),
                e
            ));
            return report;
        }
    };
    let root_rd = match std::fs::read_dir(root) {
        Ok(rd) => rd,
        Err(e) => {
            report.directory_errors.push(format!(
                "cannot read music root {}: {}",
                root.display(),
                e
            ));
            return report;
        }
    };
    report.root_readable = true;

    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    visited_dirs.insert(canon_root.clone());

    let mut stack: Vec<(PathBuf, usize, Option<std::fs::ReadDir>)> =
        vec![(root.to_path_buf(), 0, Some(root_rd))];

    while let Some((dir, depth, preopened_rd)) = stack.pop() {
        if depth >= MAX_DEPTH {
            let msg = format!(
                "skipping directory beyond max depth {MAX_DEPTH}: {}",
                dir.display()
            );
            tracing::warn!("{}", msg);
            report.unreadable_dirs.push(dir);
            report.directory_errors.push(msg);
            continue;
        }
        let rd = match preopened_rd {
            Some(rd) => rd,
            None => match std::fs::read_dir(&dir) {
                Ok(rd) => rd,
                Err(e) => {
                    let msg = format!("unreadable directory {}: {}", dir.display(), e);
                    tracing::warn!("{}", msg);
                    report.unreadable_dirs.push(dir);
                    report.directory_errors.push(msg);
                    continue;
                }
            },
        };

        for entry_res in rd {
            let entry = match entry_res {
                Ok(e) => e,
                Err(e) => {
                    let msg = format!("directory entry error under {}: {}", dir.display(), e);
                    tracing::warn!("{}", msg);
                    report.directory_errors.push(msg);
                    continue;
                }
            };
            let path = entry.path();
            if path_is_within(&path, ignored_roots) {
                continue;
            }

            let Ok(ft) = entry.file_type() else {
                continue;
            };
            // Never traverse directory symlinks or Windows junctions (prevents escaping root & cycles)
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                let name = entry.file_name();
                if is_ignored_dir_name(&name.to_string_lossy()) {
                    continue;
                }
                if let Ok(canon) = std::fs::canonicalize(&path) {
                    if canon.starts_with(&canon_root) && visited_dirs.insert(canon) {
                        stack.push((path, depth + 1, None));
                    }
                }
                continue;
            }
            if ft.is_file() && is_audio_file(&path) {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                report.files.push(DiscoveredAudioFile {
                    path,
                    file_size: meta.len(),
                    modified_ns: modified_ns_from_meta(&meta),
                });
            }
        }
    }

    report.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    report
}

/// Iterative, symlink-safe recursive audio file collector under `root`.
pub fn walk_audio_files_under(root: &Path, ignored_roots: &[PathBuf]) -> Vec<DiscoveredAudioFile> {
    walk_audio_files_with_diagnostics(root, ignored_roots).files
}

/// Inspect a specific subset of changed paths (files or directories) returned by filesystem watcher.
pub fn stat_audio_paths(
    root: &Path,
    candidates: &[PathBuf],
    ignored_roots: &[PathBuf],
) -> Vec<DiscoveredAudioFile> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in candidates {
        if !p.starts_with(root) || path_is_within(p, ignored_roots) {
            continue;
        }
        let Ok(lmeta) = std::fs::symlink_metadata(p) else {
            continue;
        };
        if lmeta.file_type().is_symlink() {
            continue;
        }
        if lmeta.is_dir() {
            if let Some(name) = p.file_name() {
                if is_ignored_dir_name(&name.to_string_lossy()) {
                    continue;
                }
            }
            for item in walk_audio_files_under(p, ignored_roots) {
                if seen.insert(item.path.clone()) {
                    out.push(item);
                }
            }
        } else if lmeta.is_file() && is_audio_file(p) && seen.insert(p.clone()) {
            out.push(DiscoveredAudioFile {
                path: p.clone(),
                file_size: lmeta.len(),
                modified_ns: modified_ns_from_meta(&lmeta),
            });
        }
    }
    out.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    out
}
