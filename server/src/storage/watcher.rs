use super::filesystem::{is_audio_file, is_ignored_dir_name, path_is_within};
use super::scanner::{scan_directory_with_report, scan_paths_with_report, ScanResult};
use crate::database;
use crate::state::AppState;
use crate::sync::events::make_event;
use notify::event::EventKind;
use notify::{RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;
use tokio::time::{sleep_until, Instant};

/// Run a full scan once and publish `library.updated` ONLY when catalog changes occurred.
pub async fn run_scan_once(state: &AppState) {
    match scan_directory_with_report(state).await {
        Ok(outcome) => {
            tracing::debug!(
                "scan telemetry: discovered={}, skipped_unchanged={}, db_queries={}, db_txs={}",
                outcome.files_discovered,
                outcome.files_skipped_unchanged,
                outcome.db_queries,
                outcome.db_transactions
            );
            publish_scan_result(state, &outcome.result).await;
            if !outcome.unstable_paths.is_empty() {
                tracing::info!(
                    "initial scan deferred {} unstable/incomplete file(s)",
                    outcome.unstable_paths.len()
                );
            }
        }
        Err(e) => {
            tracing::error!("scan failed: {}", e);
        }
    }
}

async fn publish_scan_result(state: &AppState, result: &ScanResult) {
    if !result.has_changes() {
        let _ = database::record_scan_timestamp(&state.db).await;
        return;
    }
    tracing::info!(
        "scan complete: +{} tracks (~{} updated, -{} removed), +{} albums, +{} artists",
        result.tracks_added,
        result.tracks_updated,
        result.tracks_removed,
        result.albums_added,
        result.artists_added
    );
    bump_and_publish(
        state,
        "library.updated",
        serde_json::json!({
            "tracks_added": result.tracks_added,
            "tracks_updated": result.tracks_updated,
            "tracks_removed": result.tracks_removed,
            "albums_added": result.albums_added,
            "artists_added": result.artists_added,
        }),
    )
    .await;
}

pub async fn bump_and_publish(state: &AppState, r#type: &str, extra: serde_json::Value) {
    let ts = chrono::Utc::now().to_rfc3339();
    match database::bump_revision(&state.db, Some(&ts)).await {
        Ok(rev) => {
            state.revision.store(rev, Ordering::SeqCst);
            let mut data = extra;
            if let Some(obj) = data.as_object_mut() {
                obj.insert("last_scan".into(), serde_json::json!(ts));
            }
            state.sync.publish(make_event(r#type, rev, data));
        }
        Err(e) => {
            tracing::error!("failed to bump revision: {}", e);
        }
    }
}

/// Wait until a sliding quiet period elapses with no further unit signals arriving.
pub async fn wait_quiet_period(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<()>,
    debounce: Duration,
) -> bool {
    if rx.recv().await.is_none() {
        return false;
    }
    loop {
        let deadline = Instant::now() + debounce;
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Some(()) => continue,
                    None => return false,
                }
            }
            _ = sleep_until(deadline) => return true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum WatchSignal {
    Paths(Vec<PathBuf>),
    FullRescan,
}

#[derive(Debug, Default)]
pub struct WatchBatch {
    pub full_scan: bool,
    pub paths: HashSet<PathBuf>,
}

/// Wait until `debounce` elapses cleanly after the latest incoming watch signal, coalescing
/// all changed paths or promoting to `full_scan` when structural directory events occur.
pub async fn wait_quiet_watch_batch(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<WatchSignal>,
    debounce: Duration,
    first_timeout: Option<Duration>,
) -> Option<WatchBatch> {
    let mut batch = WatchBatch::default();

    let first = if let Some(t) = first_timeout {
        match tokio::time::timeout(t, rx.recv()).await {
            Ok(Some(sig)) => Some(sig),
            Ok(None) => return None,
            Err(_) => return Some(batch),
        }
    } else {
        match rx.recv().await {
            Some(sig) => Some(sig),
            None => return None,
        }
    };

    if let Some(sig) = first {
        apply_signal(&mut batch, sig);
    }

    loop {
        let deadline = Instant::now() + debounce;
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Some(sig) => {
                        apply_signal(&mut batch, sig);
                        if batch.paths.len() > 2000 {
                            batch.full_scan = true;
                            batch.paths.clear();
                        }
                    }
                    None => return None,
                }
            }
            _ = sleep_until(deadline) => return Some(batch),
        }
    }
}

fn apply_signal(batch: &mut WatchBatch, sig: WatchSignal) {
    match sig {
        WatchSignal::FullRescan => {
            batch.full_scan = true;
            batch.paths.clear();
        }
        WatchSignal::Paths(paths) => {
            if !batch.full_scan {
                for p in paths {
                    batch.paths.insert(p);
                }
            }
        }
    }
}

fn is_known_non_audio_file_ext(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "webp"
            | "gif"
            | "bmp"
            | "txt"
            | "md"
            | "nfo"
            | "cue"
            | "log"
            | "m3u"
            | "m3u8"
            | "lrc"
            | "tmp"
            | "part"
            | "crdownload"
            | "db"
            | "db-wal"
            | "db-shm"
            | "ini"
            | "ds_store"
            | "json"
            | "xml"
    )
}

pub fn classify_notify_event(ev: &notify::Event, ignored_roots: &[PathBuf]) -> Option<WatchSignal> {
    // Never wake up on read/access notifications (streaming playback, thumbnail views, etc.)
    if matches!(ev.kind, EventKind::Access(_)) {
        return None;
    }
    if ev.need_rescan() {
        return Some(WatchSignal::FullRescan);
    }

    let is_rename_or_remove = matches!(
        ev.kind,
        EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_))
    );
    let mut relevant: Vec<PathBuf> = Vec::new();
    for p in &ev.paths {
        if path_is_within(p, ignored_roots) {
            continue;
        }
        if let Some(name) = p.file_name() {
            if is_ignored_dir_name(&name.to_string_lossy()) {
                continue;
            }
        }
        if is_audio_file(p) {
            relevant.push(p.clone());
            continue;
        }
        if is_known_non_audio_file_ext(p) && !p.is_dir() {
            continue;
        }
        // Handle directories (including directories containing dots like "Vol. 1" or "St. Vincent")
        // on create, rename, remove, or generic events cleanly.
        if matches!(
            ev.kind,
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
        ) {
            if is_rename_or_remove && !p.is_file() {
                return Some(WatchSignal::FullRescan);
            }
            relevant.push(p.clone());
        }
    }

    if relevant.is_empty() {
        None
    } else {
        Some(WatchSignal::Paths(relevant))
    }
}

/// Start a debounced, noise-filtered filesystem watcher with scheduled retries for in-progress file copies.
pub fn start(state: Arc<AppState>) {
    let _ = start_inner(state, None);
}

/// Start the filesystem watcher with a `watch::Receiver<bool>` shutdown signal.
pub fn start_with_shutdown(
    state: Arc<AppState>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Option<tokio::task::JoinHandle<()>> {
    start_inner(state, Some(shutdown_rx))
}

fn shutdown_requested(shutdown_rx: &Option<tokio::sync::watch::Receiver<bool>>) -> bool {
    shutdown_rx
        .as_ref()
        .map(|rx| *rx.borrow())
        .unwrap_or(false)
}

async fn wait_for_shutdown(shutdown_rx: &mut Option<tokio::sync::watch::Receiver<bool>>) {
    match shutdown_rx {
        Some(rx) => loop {
            if *rx.borrow() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        },
        None => std::future::pending().await,
    }
}

fn start_inner(
    state: Arc<AppState>,
    mut shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) -> Option<tokio::task::JoinHandle<()>> {
    let music_dir = state.music_dir();
    let ignored_roots = vec![
        state.config.data_dir.clone(),
        state.config.cache_dir.clone(),
        state.config.logs_dir.clone(),
    ];
    let (tx, rx) = mpsc::channel::<notify::Event>();

    let mut watcher =
        match notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
            if let Ok(ev) = res {
                let _ = tx.send(ev);
            }
        }) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("failed to create filesystem watcher: {}", e);
                return None;
            }
        };

    if let Err(e) = watcher.watch(&music_dir, RecursiveMode::Recursive) {
        tracing::error!("failed to watch {}: {}", music_dir.display(), e);
        return None;
    }

    let (atok, mut atok_rx) = tokio::sync::mpsc::unbounded_channel::<WatchSignal>();
    tokio::task::spawn_blocking(move || {
        while let Ok(ev) = rx.recv() {
            if let Some(sig) = classify_notify_event(&ev, &ignored_roots) {
                if atok.send(sig).is_err() {
                    break;
                }
            }
        }
    });

    let (root_tx, mut root_rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
    if let Ok(mut guard) = state.watcher_root_tx.lock() {
        *guard = Some(root_tx);
    }

    let handle = tokio::spawn(async move {
        let mut watcher = watcher;
        let mut current_root = music_dir;
        let debounce = Duration::from_millis(state.config.watcher_debounce_ms);
        let retry_delay = Duration::from_millis(state.config.watcher_retry_delay_ms);
        let recovery_secs = state.config.watcher_recovery_interval_secs;
        let mut last_full_recovery = Instant::now();

        // Map unstable file path -> (last_observed_size, stagnant_retry_attempts)
        let mut retry_map: HashMap<PathBuf, (u64, u32)> = HashMap::new();

        loop {
            if shutdown_requested(&shutdown_rx) {
                break;
            }

            while let Ok(new_root) = root_rx.try_recv() {
                switch_watcher_root(&mut watcher, &mut current_root, new_root, &mut retry_map);
            }

            let mut next_timeout: Option<Duration> = None;
            if !retry_map.is_empty() {
                next_timeout = Some(retry_delay);
            } else if recovery_secs > 0 {
                let interval = Duration::from_secs(recovery_secs);
                let remaining = interval.saturating_sub(last_full_recovery.elapsed());
                next_timeout = Some(remaining.max(Duration::from_secs(1)));
            }

            let maybe_batch = tokio::select! {
                _ = wait_for_shutdown(&mut shutdown_rx) => {
                    tracing::debug!("filesystem watcher shutting down");
                    break;
                }
                new_root_opt = root_rx.recv() => {
                    if let Some(new_root) = new_root_opt {
                        switch_watcher_root(&mut watcher, &mut current_root, new_root, &mut retry_map);
                    }
                    continue;
                }
                batch_opt = wait_quiet_watch_batch(&mut atok_rx, debounce, next_timeout) => batch_opt,
            };
            let Some(mut batch) = maybe_batch else {
                break;
            };

            if shutdown_requested(&shutdown_rx) {
                break;
            }

            if is_folder_switch_pending(&state).await {
                tracing::debug!(
                    "skipping automatic background scan while folder change awaits explicit confirmation"
                );
                continue;
            }

            let due_recovery = recovery_secs > 0
                && last_full_recovery.elapsed() >= Duration::from_secs(recovery_secs);
            if batch.full_scan || due_recovery {
                match scan_directory_with_report(&state).await {
                    Ok(outcome) => {
                        last_full_recovery = Instant::now();
                        publish_scan_result(&state, &outcome.result).await;
                        update_retry_map(&mut retry_map, outcome.unstable_paths);
                    }
                    Err(e) => tracing::error!("watcher full scan failed: {}", e),
                }
                continue;
            }

            for p in retry_map.keys() {
                batch.paths.insert(p.clone());
            }
            if batch.paths.is_empty() {
                continue;
            }

            let targets: Vec<PathBuf> = batch.paths.into_iter().collect();
            match scan_paths_with_report(&state, targets.clone()).await {
                Ok(outcome) => {
                    publish_scan_result(&state, &outcome.result).await;
                    let still_unstable: HashSet<PathBuf> =
                        outcome.unstable_paths.into_iter().collect();
                    retry_map.retain(|p, _| still_unstable.contains(p));
                    update_retry_map(&mut retry_map, still_unstable.into_iter().collect());
                }
                Err(e) => tracing::error!("watcher incremental scan failed: {}", e),
            }
        }
    });

    Some(handle)
}

fn update_retry_map(retry_map: &mut HashMap<PathBuf, (u64, u32)>, unstable: Vec<PathBuf>) {
    const MAX_STAGNANT_RETRIES: u32 = 20;
    let mut updated = HashMap::with_capacity(unstable.len());
    for p in unstable {
        if !Path::new(&p).exists() {
            continue;
        }
        let sz = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let next_stagnant = match retry_map.get(&p) {
            Some(&(prev_sz, count)) if prev_sz == sz => count + 1,
            _ => 0, // Reset stagnant counter whenever the file made copy progress
        };
        if next_stagnant < MAX_STAGNANT_RETRIES {
            updated.insert(p, (sz, next_stagnant));
        } else {
            tracing::warn!(
                "stopping retries for persistently locked/empty file: {}",
                p.display()
            );
        }
    }
    *retry_map = updated;
}

fn switch_watcher_root<W: Watcher>(
    watcher: &mut W,
    current_root: &mut PathBuf,
    new_root: PathBuf,
    retry_map: &mut HashMap<PathBuf, (u64, u32)>,
) {
    if *current_root == new_root {
        return;
    }
    let _ = watcher.unwatch(&*current_root);
    match watcher.watch(&new_root, RecursiveMode::Recursive) {
        Ok(()) => {
            tracing::info!(
                "Filesystem watcher switched root: {} -> {}",
                current_root.display(),
                new_root.display()
            );
            *current_root = new_root;
            retry_map.clear();
        }
        Err(e) => {
            tracing::error!(
                "Failed to watch new library root {}: {}",
                new_root.display(),
                e
            );
            let _ = watcher.watch(&*current_root, RecursiveMode::Recursive);
        }
    }
}

async fn is_folder_switch_pending(state: &AppState) -> bool {
    let Ok(Some(indexed)) =
        database::get_server_metadata(&state.db, database::SERVER_META_INDEXED_MUSIC_DIR).await
    else {
        return false;
    };
    let configured = state.music_dir();
    Path::new(&indexed) != configured.as_path()
}
