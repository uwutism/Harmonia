use super::filesystem::{
    compute_partial_fingerprint, file_format, is_audio_file, is_file_write_locked,
    modified_ns_from_meta, path_is_within, stat_audio_paths, walk_audio_files_with_diagnostics,
    DiscoveredAudioFile,
};
use crate::database::{
    self, AlbumRow, ArtistRow, ExistingTrackSummary, GenreRow, PreparedAlbumInsert,
    PreparedAlbumMetaUpdate, PreparedArtistInsert, PreparedGenreInsert, PreparedTrackMove,
    PreparedTrackWrite, ScanBatch,
};
use crate::metadata::extractor::{extract_with_options, Metadata, ProbeOptions};
use crate::metadata::normalizer::{self, normalize_lookup_key, normalize_path_key};
use crate::state::AppState;
use futures::stream::{self, StreamExt};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::{fmt::Hyphenated, Uuid};

#[allow(unused_imports)]
pub use crate::metadata::normalizer::{dedupe_artist_names, split_artists};

#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub tracks_added: usize,
    pub tracks_updated: usize,
    pub tracks_removed: usize,
    pub albums_added: usize,
    pub artists_added: usize,
}

impl ScanResult {
    pub fn has_changes(&self) -> bool {
        self.tracks_added > 0
            || self.tracks_updated > 0
            || self.tracks_removed > 0
            || self.albums_added > 0
            || self.artists_added > 0
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScanOutcome {
    pub result: ScanResult,
    /// Files skipped because they appeared incomplete, zero-byte, growing, or exclusively locked.
    pub unstable_paths: Vec<PathBuf>,
    pub files_discovered: usize,
    pub files_processed: usize,
    pub files_skipped_unchanged: usize,
    pub skipped_files: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
    pub db_queries: usize,
    pub db_transactions: usize,
}

pub fn artwork_ext(mime: &str) -> &str {
    match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    }
}

#[derive(Debug)]
struct WorkCandidate {
    file: DiscoveredAudioFile,
    existing_id: Option<Hyphenated>,
}

#[derive(Debug)]
struct ExtractedWorkItem {
    candidate: WorkCandidate,
    meta: Metadata,
    fingerprint: Option<String>,
}

fn find_folder_cover(dir: &Path) -> Option<(Vec<u8>, &'static str)> {
    const NAMES: [&str; 8] = [
        "cover.jpg",
        "folder.jpg",
        "front.jpg",
        "cover.jpeg",
        "folder.jpeg",
        "cover.png",
        "folder.png",
        "front.png",
    ];
    for name in NAMES {
        let p = dir.join(name);
        if let Ok(meta) = std::fs::metadata(&p) {
            if meta.is_file() && meta.len() > 0 && meta.len() <= 16 * 1024 * 1024 {
                if let Ok(bytes) = std::fs::read(&p) {
                    let mime = if name.ends_with(".png") {
                        "image/png"
                    } else {
                        "image/jpeg"
                    };
                    return Some((bytes, mime));
                }
            }
        }
    }
    None
}

async fn filter_stable_candidates(
    discovered: Vec<DiscoveredAudioFile>,
    existing_map: &HashMap<String, ExistingTrackSummary>,
) -> (Vec<WorkCandidate>, Vec<PathBuf>) {
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    let recent_threshold_ns: i64 = 1_500_000_000;

    let mut need_recheck: Vec<DiscoveredAudioFile> = Vec::new();
    let mut ready: Vec<WorkCandidate> = Vec::new();
    let mut unstable: Vec<PathBuf> = Vec::new();

    for f in discovered {
        let pkey = normalize_path_key(&f.path);
        let existing = existing_map.get(&pkey);
        if let Some(ex) = existing {
            if ex.file_size == f.file_size as i64
                && ex.duration_ms > 0
                && (ex.file_mtime == 0 || ex.file_mtime == f.modified_ns)
            {
                // Unchanged track; skip probing and DB writes completely.
                continue;
            }
        }

        let is_zero = f.file_size == 0;
        let is_recent =
            f.modified_ns > 0 && now_ns.saturating_sub(f.modified_ns) < recent_threshold_ns;
        if is_zero || is_recent {
            need_recheck.push(f);
        } else if is_file_write_locked(&f.path) {
            unstable.push(f.path);
        } else {
            ready.push(WorkCandidate {
                file: f,
                existing_id: existing.map(|e| e.id),
            });
        }
    }

    if !need_recheck.is_empty() {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let rechecked = tokio::task::spawn_blocking(move || {
            let mut out = Vec::with_capacity(need_recheck.len());
            for item in need_recheck {
                let Ok(meta) = std::fs::metadata(&item.path) else {
                    out.push((item, None, true));
                    continue;
                };
                let sz2 = meta.len();
                let mtime2 = modified_ns_from_meta(&meta);
                let locked = sz2 == 0 || sz2 != item.file_size || is_file_write_locked(&item.path);
                out.push((item, Some((sz2, mtime2)), locked));
            }
            out
        })
        .await
        .unwrap_or_default();

        for (orig, post_opt, locked) in rechecked {
            if locked {
                unstable.push(orig.path);
                continue;
            }
            if let Some((sz2, mtime2)) = post_opt {
                let pkey = normalize_path_key(&orig.path);
                let existing = existing_map.get(&pkey);
                ready.push(WorkCandidate {
                    file: DiscoveredAudioFile {
                        path: orig.path,
                        file_size: sz2,
                        modified_ns: mtime2,
                    },
                    existing_id: existing.map(|e| e.id),
                });
            }
        }
    }

    (ready, unstable)
}

/// Full recursive music library scan using bounded blocking workers, in-memory catalog caches,
/// and batched SQLite transactions.
pub async fn scan_directory(state: &AppState) -> Result<ScanResult, String> {
    Ok(scan_directory_with_report(state).await?.result)
}

pub async fn scan_directory_with_report(state: &AppState) -> Result<ScanOutcome, String> {
    run_scan_inner(state, None, None).await
}

/// Full library scan driven explicitly by user action with cooperative cancellation & live status updates.
pub async fn scan_directory_with_cancel(
    state: &AppState,
    cancel: Arc<AtomicBool>,
) -> Result<ScanOutcome, String> {
    run_scan_inner(state, None, Some(cancel)).await
}

/// Incremental scan over specific filesystem watcher paths (files or directories).
pub async fn scan_paths_with_report(
    state: &AppState,
    paths: Vec<PathBuf>,
) -> Result<ScanOutcome, String> {
    run_scan_inner(state, Some(paths), None).await
}

fn update_scan_status(state: &AppState, f: impl FnOnce(&mut crate::state::ScanProgressState)) {
    if let Ok(mut st) = state.scan_status.write() {
        f(&mut st);
    }
}

fn push_bounded_error(errors: &mut Vec<String>, msg: String) {
    const MAX_ERRORS: usize = 50;
    if errors.len() < MAX_ERRORS {
        errors.push(msg);
    }
}

fn match_moved_tracks(
    missing_tracks: &mut Vec<ExistingTrackSummary>,
    discovered: &mut Vec<DiscoveredAudioFile>,
    existing_paths: &HashSet<String>,
) -> (Vec<PreparedTrackMove>, HashSet<String>) {
    let mut unmatched_new_indices: Vec<usize> = Vec::new();
    let mut missing_sizes: HashSet<i64> = HashSet::new();
    for m in missing_tracks.iter() {
        missing_sizes.insert(m.file_size);
    }

    for (idx, f) in discovered.iter().enumerate() {
        let pk = normalize_path_key(&f.path);
        if !existing_paths.contains(&pk) && missing_sizes.contains(&(f.file_size as i64)) {
            unmatched_new_indices.push(idx);
        }
    }

    if unmatched_new_indices.is_empty() || missing_tracks.is_empty() {
        return (Vec::new(), HashSet::new());
    }

    let mut moves = Vec::new();
    let mut matched_missing_ids: HashSet<Hyphenated> = HashSet::new();
    let mut matched_new_paths: HashSet<String> = HashSet::new();

    for &disc_idx in &unmatched_new_indices {
        let nf = &discovered[disc_idx];
        let nf_size = nf.file_size as i64;
        let nf_fmt = file_format(&nf.path);
        let nf_name = nf
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        let fp_new = compute_partial_fingerprint(&nf.path);
        let mut chosen_pos: Option<usize> = None;

        // Pass 1: Match by exact (file_size, partial content fingerprint)
        if let Some(ref fp) = fp_new {
            let mut best_score = -1i32;
            for (mi, miss) in missing_tracks.iter().enumerate() {
                if matched_missing_ids.contains(&miss.id) {
                    continue;
                }
                if miss.file_size == nf_size
                    && miss.content_fingerprint.as_deref() == Some(fp.as_str())
                {
                    let m_name = Path::new(&miss.file_path)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    let mut score = 10;
                    if miss.file_format.eq_ignore_ascii_case(&nf_fmt) {
                        score += 5;
                    }
                    if m_name == nf_name {
                        score += 10;
                    }
                    if miss.file_mtime > 0 && miss.file_mtime == nf.modified_ns {
                        score += 3;
                    }
                    if score > best_score {
                        best_score = score;
                        chosen_pos = Some(mi);
                    }
                }
            }
        }

        // Pass 2: Legacy fallback when DB row predates migration 0008 (no stored fingerprint yet):
        // match strictly uniquely by `(file_size, file_mtime, format)` when non-zero.
        if chosen_pos.is_none() && nf.modified_ns > 0 {
            let candidates: Vec<usize> = missing_tracks
                .iter()
                .enumerate()
                .filter(|(_, m)| {
                    !matched_missing_ids.contains(&m.id)
                        && m.content_fingerprint.is_none()
                        && m.file_size == nf_size
                        && m.file_mtime == nf.modified_ns
                        && m.file_format.eq_ignore_ascii_case(&nf_fmt)
                })
                .map(|(mi, _)| mi)
                .collect();
            if candidates.len() == 1 {
                chosen_pos = Some(candidates[0]);
            }
        }

        if let Some(mi) = chosen_pos {
            let miss = &missing_tracks[mi];
            matched_missing_ids.insert(miss.id);
            matched_new_paths.insert(normalize_path_key(&nf.path));
            moves.push(PreparedTrackMove {
                id: miss.id,
                new_path: nf.path.to_string_lossy().to_string(),
                new_format: nf_fmt,
                file_size: nf_size,
                file_mtime: nf.modified_ns,
                content_fingerprint: fp_new,
            });
        }
    }

    if !matched_missing_ids.is_empty() {
        missing_tracks.retain(|m| !matched_missing_ids.contains(&m.id));
    }
    if !matched_new_paths.is_empty() {
        discovered.retain(|f| !matched_new_paths.contains(&normalize_path_key(&f.path)));
    }

    (moves, matched_new_paths)
}

async fn run_scan_inner(
    state: &AppState,
    target_paths: Option<Vec<PathBuf>>,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> Result<ScanOutcome, String> {
    let _guard = state.scan_lock.lock().await;
    database::prepare_scan_connection(&state.db).await;

    let music_dir = state.music_dir();
    let ignored_roots = vec![
        state.config.data_dir.clone(),
        state.config.cache_dir.clone(),
        state.config.logs_dir.clone(),
    ];
    let is_full_scan = target_paths.is_none();

    if is_full_scan {
        update_scan_status(state, |st| {
            st.stage = "discovering".to_string();
            st.files_discovered = 0;
            st.files_processed = 0;
            st.tracks_added = 0;
            st.tracks_updated = 0;
            st.tracks_removed = 0;
            st.skipped_files = 0;
            st.errors.clear();
            st.message = None;
        });
    }

    let (mut discovered, root_readable, unreadable_dirs, mut errors, missing_target_paths) = {
        let mdir = music_dir.clone();
        let ign = ignored_roots.clone();
        tokio::task::spawn_blocking(move || match target_paths {
            Some(cands) => {
                let mut missing_cands = Vec::new();
                for p in &cands {
                    if p.starts_with(&mdir)
                        && !path_is_within(p, &ign)
                        && matches!(
                            std::fs::symlink_metadata(p),
                            Err(ref e) if e.kind() == std::io::ErrorKind::NotFound
                        )
                    {
                        missing_cands.push(p.clone());
                    }
                }
                let files = stat_audio_paths(&mdir, &cands, &ign);
                let ok_root = std::fs::metadata(&mdir)
                    .map(|m| m.is_dir())
                    .unwrap_or(false);
                (files, ok_root, Vec::new(), Vec::new(), missing_cands)
            }
            None => {
                let walk = walk_audio_files_with_diagnostics(&mdir, &ign);
                (
                    walk.files,
                    walk.root_readable,
                    walk.unreadable_dirs,
                    walk.directory_errors,
                    Vec::new(),
                )
            }
        })
        .await
        .map_err(|e| format!("scan discovery task failed: {e}"))?
    };

    if is_full_scan && !root_readable {
        let msg = errors
            .first()
            .cloned()
            .unwrap_or_else(|| format!("music root {} is not accessible", music_dir.display()));
        update_scan_status(state, |st| {
            st.stage = "error".to_string();
            st.errors = errors.clone();
            st.message = Some(msg.clone());
        });
        return Err(msg);
    }

    let files_discovered = discovered.len();
    if is_full_scan {
        update_scan_status(state, |st| {
            st.stage = "reconciling".to_string();
            st.files_discovered = files_discovered;
            for err in &errors {
                push_bounded_error(&mut st.errors, err.clone());
            }
        });
    }

    if cancel_flag
        .as_ref()
        .is_some_and(|c| c.load(Ordering::Relaxed))
    {
        return Ok(ScanOutcome {
            files_discovered,
            errors,
            cancelled: true,
            ..Default::default()
        });
    }

    let mut db_queries = 1usize;
    let mut db_transactions = 0usize;
    let mut result = ScanResult::default();
    let existing_tracks = database::load_existing_tracks_summary(&state.db)
        .await
        .map_err(|e| format!("load tracks summary failed: {e}"))?;

    let mut existing_map: HashMap<String, ExistingTrackSummary> =
        HashMap::with_capacity(existing_tracks.len());
    let mut existing_paths: HashSet<String> = HashSet::with_capacity(existing_tracks.len());
    for t in &existing_tracks {
        let k = normalize_path_key(Path::new(&t.file_path));
        existing_paths.insert(k.clone());
        existing_map.insert(k, t.clone());
    }

    let discovered_keys: HashSet<String> = discovered
        .iter()
        .map(|f| normalize_path_key(&f.path))
        .collect();

    // Identify confirmed missing tracks (safely ignoring any unreadable permission-denied subtrees)
    let missing_candidates: Vec<ExistingTrackSummary> = if is_full_scan {
        existing_tracks
            .iter()
            .filter(|t| {
                let pk = normalize_path_key(Path::new(&t.file_path));
                !discovered_keys.contains(&pk)
                    && !path_is_within(Path::new(&t.file_path), &unreadable_dirs)
            })
            .cloned()
            .collect()
    } else if !missing_target_paths.is_empty() {
        existing_tracks
            .iter()
            .filter(|t| {
                let tp = Path::new(&t.file_path);
                let pk = normalize_path_key(tp);
                !discovered_keys.contains(&pk)
                    && missing_target_paths.iter().any(|mp| {
                        let mpk = normalize_path_key(mp);
                        pk == mpk || (!is_audio_file(mp) && pk.starts_with(&format!("{mpk}/")))
                    })
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    // Double-check filesystem absence on blocking thread (only prune paths confirmed NotFound
    // or outside the active music_dir after a confirmed library folder change!)
    let mut confirmed_missing = if missing_candidates.is_empty() {
        Vec::new()
    } else {
        let mut allowed_roots = vec![crate::config::normalize_display_path(&music_dir)];
        if let Ok(canon) = std::fs::canonicalize(&music_dir) {
            let cn = crate::config::normalize_display_path(&canon);
            if !allowed_roots.contains(&cn) {
                allowed_roots.push(cn);
            }
        }
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for t in missing_candidates {
                if is_full_scan && !path_is_within(Path::new(&t.file_path), &allowed_roots) {
                    out.push(t);
                    continue;
                }
                match std::fs::symlink_metadata(&t.file_path) {
                    Err(ref e) if e.kind() == std::io::ErrorKind::NotFound => out.push(t),
                    Err(e) => {
                        tracing::warn!(
                            "preserving indexed track {} on non-NotFound stat error: {}",
                            t.file_path,
                            e
                        );
                    }
                    Ok(_) => {}
                }
            }
            out
        })
        .await
        .unwrap_or_default()
    };

    // Staged move/rename reconciliation before deleting missing tracks
    if !confirmed_missing.is_empty() && !discovered.is_empty() {
        let (moves, moved_disc_after_fp, remaining_missing) = {
            let ex_paths_clone = existing_paths.clone();
            tokio::task::spawn_blocking(move || {
                let (mvs, _) =
                    match_moved_tracks(&mut confirmed_missing, &mut discovered, &ex_paths_clone);
                (mvs, discovered, confirmed_missing)
            })
            .await
            .unwrap_or_default()
        };
        discovered = moved_disc_after_fp;
        confirmed_missing = remaining_missing;

        if !moves.is_empty() {
            for mv in &moves {
                existing_map.remove(&mv.new_path);
            }
            let moved_count = database::apply_track_moves(&state.db, &moves)
                .await
                .map_err(|e| format!("apply track moves failed: {e}"))?;
            result.tracks_updated += moved_count;
            db_queries += moved_count.max(1);
            db_transactions += 1;
        }
    }

    // Reconcile confirmed deletions (preserving playlists cleanly, pruning orphaned albums/artists)
    if !confirmed_missing.is_empty() {
        let del_ids: Vec<Hyphenated> = confirmed_missing.iter().map(|t| t.id).collect();
        let del_stats = database::reconcile_deleted_tracks(&state.db, &del_ids)
            .await
            .map_err(|e| format!("reconcile deleted tracks failed: {e}"))?;
        result.tracks_removed += del_stats.tracks_removed;
        db_queries += 4;
        db_transactions += 1;
    }

    let (work_items_raw, unstable_paths) =
        filter_stable_candidates(discovered, &existing_map).await;
    let files_skipped_unchanged = files_discovered
        .saturating_sub(result.tracks_updated)
        .saturating_sub(work_items_raw.len() + unstable_paths.len());

    // Pre-screen read permissions on candidate files so permission-denied files are cleanly reported
    // and skipped without aborting the scan
    let mut work_items: Vec<WorkCandidate> = Vec::with_capacity(work_items_raw.len());
    let mut skipped_files = 0usize;
    for cand in work_items_raw {
        match std::fs::OpenOptions::new().read(true).open(&cand.file.path) {
            Ok(_) => work_items.push(cand),
            Err(e) => {
                skipped_files += 1;
                let msg = format!(
                    "skipped unreadable file {}: {}",
                    cand.file.path.display(),
                    e
                );
                tracing::warn!("{}", msg);
                push_bounded_error(&mut errors, msg);
            }
        }
    }

    if is_full_scan {
        update_scan_status(state, |st| {
            st.tracks_updated = result.tracks_updated;
            st.tracks_removed = result.tracks_removed;
            st.skipped_files = skipped_files;
            st.errors = errors.clone();
            if !work_items.is_empty() {
                st.stage = "reading_metadata".to_string();
            }
        });
    }

    if work_items.is_empty() {
        if is_full_scan && unreadable_dirs.is_empty() {
            let _ = database::set_server_metadata(
                &state.db,
                database::SERVER_META_INDEXED_MUSIC_DIR,
                &music_dir.to_string_lossy(),
            )
            .await;
            state.notify_watcher_root(music_dir);
        }
        return Ok(ScanOutcome {
            result,
            unstable_paths,
            files_discovered,
            files_processed: files_discovered.saturating_sub(skipped_files),
            files_skipped_unchanged,
            skipped_files,
            errors,
            cancelled: false,
            db_queries,
            db_transactions,
        });
    }

    // Load artist/album/genre lookup caches once
    let snapshot = database::load_catalog_snapshot(&state.db)
        .await
        .map_err(|e| format!("load catalog snapshot failed: {e}"))?;
    db_queries += 3;

    let mut artist_cache: HashMap<String, ArtistRow> =
        HashMap::with_capacity(snapshot.artists.len() * 2);
    for a in snapshot.artists {
        let key = normalize_lookup_key(&a.name);
        artist_cache.entry(key).or_insert(a);
    }

    let mut album_cache: HashMap<(Option<Hyphenated>, String), AlbumRow> =
        HashMap::with_capacity(snapshot.albums.len() * 2);
    let mut covered_albums: HashSet<Hyphenated> = HashSet::new();
    for al in snapshot.albums {
        if al
            .cover_path
            .as_deref()
            .is_some_and(|p| Path::new(p).exists())
        {
            covered_albums.insert(al.id);
        }
        let key = (al.album_artist_id, normalize_lookup_key(&al.title));
        album_cache.entry(key).or_insert(al);
    }

    let mut genre_cache: HashMap<String, GenreRow> =
        HashMap::with_capacity(snapshot.genres.len() * 2);
    for g in snapshot.genres {
        let key = normalize_lookup_key(&g.name);
        genre_cache.entry(key).or_insert(g);
    }

    // Track parent directories for which we have already processed an album with verified artwork
    let mut dirs_with_artwork: HashSet<PathBuf> = HashSet::new();
    let art_root = state.config.cache_dir.join("artwork");
    let concurrency = state.config.scan_concurrency.clamp(1, 16);
    let batch_size = state.config.scan_batch_size.clamp(10, 1000);

    let mut iter = work_items.into_iter();
    let mut processed_work = files_discovered.saturating_sub(iter.len());
    let mut cancelled = false;
    let mut old_albums_to_check: HashSet<String> = HashSet::new();
    let mut old_artists_to_check: HashSet<String> = HashSet::new();

    loop {
        if cancel_flag
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
        {
            cancelled = true;
            break;
        }

        let chunk: Vec<WorkCandidate> = iter.by_ref().take(batch_size).collect();
        if chunk.is_empty() {
            break;
        }

        let dirs_snapshot = dirs_with_artwork.clone();
        let extracted_batch: Vec<ExtractedWorkItem> = stream::iter(chunk)
            .map(|cand| {
                let skip_art_hint = cand
                    .file
                    .path
                    .parent()
                    .is_some_and(|p| dirs_snapshot.contains(p));
                tokio::task::spawn_blocking(move || {
                    let meta = extract_with_options(
                        &cand.file.path,
                        ProbeOptions {
                            read_artwork: !skip_art_hint,
                        },
                    );
                    let fingerprint = compute_partial_fingerprint(&cand.file.path);
                    ExtractedWorkItem {
                        candidate: cand,
                        meta,
                        fingerprint,
                    }
                })
            })
            .buffer_unordered(concurrency)
            .filter_map(|res| async move { res.ok() })
            .collect()
            .await;

        processed_work += extracted_batch.len();

        let mut scan_batch = ScanBatch::default();
        let mut pending_art_writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        let mut seen_album_updates: HashMap<Hyphenated, usize> = HashMap::new();
        let now_str = chrono::Utc::now().to_rfc3339();

        for item in extracted_batch {
            let path = &item.candidate.file.path;
            let resolved =
                normalizer::resolve_track_metadata(&item.meta, &music_dir, path, None, None);

            // Resolve or queue creation of album artist
            let album_artist_key = normalize_lookup_key(&resolved.album_artist);
            let album_artist_row = if let Some(existing) = artist_cache.get(&album_artist_key) {
                existing.clone()
            } else {
                let id = Uuid::new_v4().hyphenated();
                let row = ArtistRow {
                    id,
                    name: resolved.album_artist.clone(),
                    sort_name: Some(resolved.album_artist.clone()),
                    biography: None,
                    image_path: None,
                    created_at: now_str.clone(),
                    updated_at: now_str.clone(),
                };
                artist_cache.insert(album_artist_key.clone(), row.clone());
                scan_batch.new_artists.push(PreparedArtistInsert {
                    id,
                    name: row.name.clone(),
                    sort_name: row.name.clone(),
                });
                result.artists_added += 1;
                row
            };

            // Resolve or queue creation of album
            let album_key = (
                Some(album_artist_row.id),
                normalize_lookup_key(&resolved.album_title),
            );
            let mut album_is_new = false;
            let album_row = if let Some(existing) = album_cache.get(&album_key) {
                existing.clone()
            } else {
                album_is_new = true;
                let id = Uuid::new_v4().hyphenated();
                let row = AlbumRow {
                    id,
                    title: resolved.album_title.clone(),
                    release_date: resolved.release_date.clone(),
                    year: resolved.year,
                    album_artist_id: Some(album_artist_row.id),
                    cover_path: None,
                    description: None,
                    album_type: None,
                    created_at: now_str.clone(),
                    updated_at: now_str.clone(),
                };
                album_cache.insert(album_key.clone(), row.clone());
                scan_batch.new_albums.push(PreparedAlbumInsert {
                    id,
                    title: row.title.clone(),
                    album_artist_id: album_artist_row.id,
                    release_date: row.release_date.clone(),
                    year: row.year,
                    cover_path: None,
                });
                result.albums_added += 1;
                row
            };

            // Handle release metadata / cover artwork at most ONCE per album
            let mut new_cover_path: Option<String> = None;
            if !covered_albums.contains(&album_row.id) {
                let art_opt = item
                    .meta
                    .artwork
                    .as_ref()
                    .map(|a| (a.data.clone(), a.mime_type.clone()))
                    .or_else(|| {
                        path.parent()
                            .and_then(|dir| find_folder_cover(dir).map(|(b, m)| (b, m.to_string())))
                    });
                if let Some((art_bytes, mime)) = art_opt {
                    let ext = artwork_ext(&mime);
                    let dest = art_root.join(format!("{}.{}", album_row.id, ext));
                    let dest_str = dest.to_string_lossy().to_string();
                    pending_art_writes.push((dest, art_bytes));
                    covered_albums.insert(album_row.id);
                    if let Some(cached) = album_cache.get_mut(&album_key) {
                        cached.cover_path = Some(dest_str.clone());
                    }
                    new_cover_path = Some(dest_str);
                }
            }
            if covered_albums.contains(&album_row.id) {
                if let Some(dir) = path.parent() {
                    dirs_with_artwork.insert(dir.to_path_buf());
                }
            }

            let need_date_update = !album_is_new
                && album_row.release_date.is_none()
                && resolved.release_date.is_some();
            if new_cover_path.is_some() || need_date_update {
                if album_is_new {
                    if let Some(new_alb) = scan_batch
                        .new_albums
                        .iter_mut()
                        .rev()
                        .find(|a| a.id == album_row.id)
                    {
                        if let Some(ref c) = new_cover_path {
                            new_alb.cover_path = Some(c.clone());
                        }
                        if new_alb.release_date.is_none() {
                            new_alb.release_date = resolved.release_date.clone();
                            new_alb.year = resolved.year;
                        }
                    }
                } else if let Some(&idx) = seen_album_updates.get(&album_row.id) {
                    let upd = &mut scan_batch.album_updates[idx];
                    if upd.cover_path.is_none() {
                        upd.cover_path = new_cover_path;
                    }
                    if upd.release_date.is_none() {
                        upd.release_date = resolved.release_date.clone();
                        upd.year = resolved.year;
                    }
                } else {
                    let idx = scan_batch.album_updates.len();
                    seen_album_updates.insert(album_row.id, idx);
                    scan_batch.album_updates.push(PreparedAlbumMetaUpdate {
                        id: album_row.id,
                        release_date: if need_date_update {
                            resolved.release_date.clone()
                        } else {
                            None
                        },
                        year: if need_date_update {
                            resolved.year
                        } else {
                            None
                        },
                        cover_path: new_cover_path,
                    });
                }
            }

            // Credited artists (`track_artists`)
            let mut track_artist_ids: Vec<Hyphenated> =
                Vec::with_capacity(resolved.credited_artists.len());
            for name in &resolved.credited_artists {
                let k = normalize_lookup_key(name);
                let aid = if let Some(existing) = artist_cache.get(&k) {
                    existing.id
                } else {
                    let id = Uuid::new_v4().hyphenated();
                    let row = ArtistRow {
                        id,
                        name: name.clone(),
                        sort_name: Some(name.clone()),
                        biography: None,
                        image_path: None,
                        created_at: now_str.clone(),
                        updated_at: now_str.clone(),
                    };
                    artist_cache.insert(k, row.clone());
                    scan_batch.new_artists.push(PreparedArtistInsert {
                        id,
                        name: row.name.clone(),
                        sort_name: row.name,
                    });
                    result.artists_added += 1;
                    id
                };
                if !track_artist_ids.contains(&aid) {
                    track_artist_ids.push(aid);
                }
            }

            // Genres (`track_genres`)
            let mut track_genre_ids: Vec<Hyphenated> = Vec::new();
            if let Some(ref gname) = resolved.genre {
                let k = normalize_lookup_key(gname);
                let gid = if let Some(existing) = genre_cache.get(&k) {
                    existing.id
                } else {
                    let id = Uuid::new_v4().hyphenated();
                    let row = GenreRow {
                        id,
                        name: gname.clone(),
                    };
                    genre_cache.insert(k, row);
                    scan_batch.new_genres.push(PreparedGenreInsert {
                        id,
                        name: gname.clone(),
                    });
                    id
                };
                track_genre_ids.push(gid);
            }

            let track_id = item
                .candidate
                .existing_id
                .unwrap_or_else(|| Uuid::new_v4().hyphenated());
            if let Some(ex_id) = item.candidate.existing_id {
                let pk = normalize_path_key(path);
                if let Some(prev) = existing_map.get(&pk) {
                    if prev.album_id != album_row.id {
                        old_albums_to_check.insert(prev.album_id.to_string());
                    }
                }
                let _ = ex_id;
                result.tracks_updated += 1;
            } else {
                result.tracks_added += 1;
            }

            scan_batch.tracks.push(PreparedTrackWrite {
                existing_id: item.candidate.existing_id,
                id: track_id,
                album_id: album_row.id,
                title: resolved.title,
                duration_ms: item.meta.duration_ms,
                track_number: resolved.track_number,
                disc_number: resolved.disc_number,
                file_path: path.to_string_lossy().to_string(),
                file_format: file_format(path),
                file_size: item.candidate.file.file_size as i64,
                file_mtime: item.candidate.file.modified_ns,
                bitrate: item.meta.bitrate,
                sample_rate: item.meta.sample_rate,
                channels: item.meta.channels,
                content_fingerprint: item.fingerprint,
                artist_ids: track_artist_ids,
                genre_ids: track_genre_ids,
            });
        }

        // Write unique album artwork files outside DB transactions on blocking pool
        if !pending_art_writes.is_empty() {
            let art_dir = art_root.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = std::fs::create_dir_all(&art_dir);
                for (dest, bytes) in pending_art_writes {
                    if !dest.exists() {
                        let _ = std::fs::write(&dest, &bytes);
                    }
                }
            })
            .await;
        }

        let stats = database::apply_scan_batch(&state.db, &scan_batch)
            .await
            .map_err(|e| format!("batch scan commit failed: {e}"))?;
        db_queries += stats.queries;
        db_transactions += stats.transactions;

        if is_full_scan {
            update_scan_status(state, |st| {
                st.files_processed = processed_work;
                st.tracks_added = result.tracks_added;
                st.tracks_updated = result.tracks_updated;
                st.tracks_removed = result.tracks_removed;
            });
        }
    }

    if !old_albums_to_check.is_empty() {
        if let Ok(mut tx) = state.db.begin().await {
            for alb_id in &old_albums_to_check {
                if let Ok(Some(aa_id)) = sqlx::query_scalar::<_, Option<String>>(
                    "SELECT album_artist_id FROM albums WHERE id = ?",
                )
                .bind(alb_id)
                .fetch_optional(&mut *tx)
                .await
                {
                    if let Some(a) = aa_id {
                        old_artists_to_check.insert(a);
                    }
                }
            }
            let _ = database::prune_orphaned_scoped_entities(
                &mut tx,
                &old_albums_to_check,
                &old_artists_to_check,
            )
            .await;
            let _ = tx.commit().await;
            db_transactions += 1;
        }
    }

    if is_full_scan && !cancelled && unreadable_dirs.is_empty() {
        let _ = database::set_server_metadata(
            &state.db,
            database::SERVER_META_INDEXED_MUSIC_DIR,
            &music_dir.to_string_lossy(),
        )
        .await;
        state.notify_watcher_root(music_dir);
    }

    Ok(ScanOutcome {
        result,
        unstable_paths,
        files_discovered,
        files_processed: processed_work,
        files_skipped_unchanged,
        skipped_files,
        errors,
        cancelled,
        db_queries,
        db_transactions,
    })
}
