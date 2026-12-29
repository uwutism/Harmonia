#![cfg(not(feature = "lite"))]

use harmonia_android::cache::{CachedLibrarySnapshot, LocalCache};
use harmonia_android::downloads::{DownloadManager, DownloadState};
use harmonia_android::i18n::{
    format_bytes_human, load_preferences, save_preferences, AppPreferences,
};
use harmonia_android::playback::{
    is_local_file_target, resolve_platform_play_target, PlayableTrack,
};
use harmonia_android::stream_cache::{
    open_stream_session_with, stream_session_close, stream_session_read_at, StreamCache,
    MAX_STREAM_CACHE_BYTES, MIN_STREAM_CACHE_BYTES,
};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "harmonia_stage5d_{}_{}_{}",
        label,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_track(id: &str) -> PlayableTrack {
    PlayableTrack {
        id: id.to_string(),
        title: format!("Track {id}"),
        artist: "Test Artist".to_string(),
        album: "Test Album".to_string(),
        album_id: "alb-5d".to_string(),
        artist_id: "art-5d".to_string(),
        duration_ms: 180_000,
        file_format: "flac".to_string(),
    }
}

fn deterministic_payload(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| {
            seed.wrapping_add((i % 251) as u8)
                .wrapping_add((i / 256) as u8)
        })
        .collect()
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> String {
    let mut buf = vec![0u8; 4096];
    let mut out = Vec::new();
    loop {
        let n = stream.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if out.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn extract_range(req: &str) -> Option<(u64, Option<u64>)> {
    for line in req.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("range:") {
            let val = rest.trim();
            if let Some(bytes_part) = val.strip_prefix("bytes=") {
                let (s, e) = bytes_part.split_once('-')?;
                let start = s.trim().parse::<u64>().ok()?;
                let end = if e.trim().is_empty() {
                    None
                } else {
                    Some(e.trim().parse::<u64>().ok()?)
                };
                return Some((start, end));
            }
        }
    }
    None
}

async fn wait_for_downloaded(mgr: &DownloadManager, track_id: &str) {
    for _ in 0..120 {
        if let Some(rec) = mgr.get_record(track_id) {
            if rec.state == DownloadState::Downloaded {
                return;
            }
            if matches!(rec.state, DownloadState::Failed | DownloadState::Cancelled) {
                panic!(
                    "download {track_id} ended in {:?}: {:?}",
                    rec.state, rec.error_message
                );
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for download {track_id}");
}

fn spawn_static_server(payload: Vec<u8>, etag: &'static str) -> (String, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let data = Arc::new(payload);
    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let data = data.clone();
                tokio::spawn(async move {
                    let req = read_http_request(&mut stream).await;
                    let total = data.len() as u64;
                    if let Some((start, end_opt)) = extract_range(&req) {
                        let start_usize = (start as usize).min(data.len());
                        let end_inclusive = end_opt
                            .map(|e| (e as usize).min(data.len().saturating_sub(1)))
                            .unwrap_or_else(|| data.len().saturating_sub(1));
                        let slice = if start_usize <= end_inclusive && !data.is_empty() {
                            &data[start_usize..=end_inclusive]
                        } else {
                            &[]
                        };
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nETag: {}\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            start_usize,
                            end_inclusive,
                            total,
                            etag
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(slice).await;
                    } else {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: {}\r\nConnection: close\r\n\r\n",
                            total, etag
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&data).await;
                    }
                });
            }
        });
        addr
    });
    (format!("http://{addr}"), rt)
}

#[test]
fn disjoint_storage_breakdown_and_zero_double_counting() {
    let dir = unique_temp_dir("breakdown");
    let app_data = dir.join("app_data");
    let app_cache = dir.join("app_cache");
    let user_music = dir.join("user_music");
    fs::create_dir_all(&app_data).unwrap();
    fs::create_dir_all(&app_cache).unwrap();
    fs::create_dir_all(&user_music).unwrap();
    fs::write(user_music.join("external.flac"), vec![9u8; 4096]).unwrap();

    let dl_payload = deterministic_payload(65_536, 11);
    let stream_payload = deterministic_payload(131_072, 22);
    let (dl_base, dl_rt) = spawn_static_server(dl_payload.clone(), "\"dl-1\"");
    let (stream_base, _stream_rt) = spawn_static_server(stream_payload.clone(), "\"st-1\"");

    let mgr = Arc::new(DownloadManager::open(&app_data).unwrap());
    let mgr_clone = mgr.clone();
    let dl_base_clone = dl_base.clone();
    dl_rt.block_on(async move {
        let handle = tokio::runtime::Handle::current();
        mgr_clone
            .enqueue_download(
                &handle,
                dl_base_clone,
                "tok".to_string(),
                "t5d-dl-1".to_string(),
                "original".to_string(),
                Arc::new(|| {}),
            )
            .unwrap();
        wait_for_downloaded(&mgr_clone, "t5d-dl-1").await;
    });

    // Add a deterministic .part file in downloads/tmp/
    let tmp_part = app_data.join("downloads").join("tmp").join("pending.part");
    fs::write(&tmp_part, vec![3u8; 2048]).unwrap();

    // Populate stream cache (inside app_cache/stream_cache)
    let sc = Arc::new(StreamCache::open(&app_cache).unwrap());
    let sess = open_stream_session_with(
        sc.clone(),
        "t5d-st-1",
        &format!("{stream_base}/api/v1/stream/t5d-st-1"),
        "tok",
        1,
    )
    .unwrap();
    let mut buf = vec![0u8; 64 * 1024];
    let n = stream_session_read_at(sess, 1, 0, &mut buf).unwrap();
    assert_eq!(n, 64 * 1024);
    stream_session_close(sess);

    // Populate artwork + snapshots (inside app_cache)
    let lc = LocalCache::open(&app_cache);
    let rgba = vec![255u8; 16 * 16 * 4];
    lc.write_thumbnail("alb-5d-1", 16, 16, &rgba).unwrap();
    lc.save_library_snapshot(&CachedLibrarySnapshot::default())
        .unwrap();

    let dl_stats = mgr.storage_breakdown();
    assert_eq!(dl_stats.completed_count, 1);
    assert_eq!(dl_stats.completed_bytes, dl_payload.len() as u64);
    assert_eq!(dl_stats.temp_bytes, 2048);
    assert_eq!(dl_stats.total_bytes, dl_payload.len() as u64 + 2048);

    let sc_stats = sc.stats();
    assert!(sc_stats.total_bytes >= 64 * 1024);

    let (art_bytes, art_count) = lc.artwork_stats();
    assert_eq!(art_count, 1);
    assert_eq!(art_bytes, (12 + 16 * 16 * 4) as u64);

    // Ensure artwork_stats did not double-count stream_cache or snapshots
    assert!(art_bytes < sc_stats.total_bytes);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn download_batch_and_clear_all_protect_active_playback() {
    let dir = unique_temp_dir("dl_protect");
    let payload = deterministic_payload(8192, 5);
    let (base, rt) = spawn_static_server(payload, "\"dl-prot\"");
    let mgr = Arc::new(DownloadManager::open(&dir).unwrap());

    rt.block_on(async {
        let handle = tokio::runtime::Handle::current();
        for id in ["t5d-p1", "t5d-p2", "t5d-p3"] {
            mgr.enqueue_download(
                &handle,
                base.clone(),
                "tok".to_string(),
                id.to_string(),
                "original".to_string(),
                Arc::new(|| {}),
            )
            .unwrap();
            wait_for_downloaded(&mgr, id).await;
        }
    });

    assert!(mgr.resolved_file_path("t5d-p1").is_some());
    assert!(mgr.resolved_file_path("t5d-p2").is_some());
    assert!(mgr.resolved_file_path("t5d-p3").is_some());

    // Batch remove p1 and p2 while p2 is actively playing
    let batch = mgr.remove_downloads_batch(
        &["t5d-p1".to_string(), "t5d-p2".to_string()],
        Some("t5d-p2"),
    );
    assert_eq!(batch.removed_count, 1);
    assert!(batch.skipped_active);
    assert!(batch.errors.is_empty());
    assert!(mgr.resolved_file_path("t5d-p1").is_none());
    assert!(mgr.resolved_file_path("t5d-p2").is_some());
    assert!(mgr.resolved_file_path("t5d-p3").is_some());

    // Clear all while p2 is still active -> p3 removed, p2 preserved
    let clear_safe = mgr.remove_all_downloads_safe(Some("t5d-p2"));
    assert_eq!(clear_safe.removed_count, 1);
    assert!(clear_safe.skipped_active);
    assert!(mgr.resolved_file_path("t5d-p3").is_none());
    assert!(mgr.resolved_file_path("t5d-p2").is_some());
    assert_eq!(mgr.storage_breakdown().completed_count, 1);

    // Clear all with no active track -> p2 removed
    let clear_final = mgr.remove_all_downloads_safe(None);
    assert_eq!(clear_final.removed_count, 1);
    assert!(!clear_final.skipped_active);
    assert!(mgr.resolved_file_path("t5d-p2").is_none());
    assert_eq!(mgr.storage_breakdown().completed_count, 0);
    assert_eq!(mgr.storage_breakdown().total_bytes, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stream_cache_dynamic_limit_clamps_evicts_and_preserves_pinned_on_clear() {
    let dir = unique_temp_dir("sc_limit");
    let sc = Arc::new(StreamCache::with_limit(&dir, 64 * 1024 * 1024).unwrap());
    assert_eq!(sc.max_bytes(), 64 * 1024 * 1024);

    // Clamping bounds
    sc.set_max_bytes(1024);
    assert_eq!(sc.max_bytes(), MIN_STREAM_CACHE_BYTES);
    sc.set_max_bytes(10 * 1024 * 1024 * 1024);
    assert_eq!(sc.max_bytes(), MAX_STREAM_CACHE_BYTES);

    // Raise to 64 MiB, populate 1 MiB pinned + 33 MiB unpinned, then lower to 32 MiB
    sc.set_max_bytes(64 * 1024 * 1024);

    let pinned_data = deterministic_payload(1024 * 1024, 3);
    let unpinned_data = deterministic_payload(33 * 1024 * 1024, 7);
    let (pinned_base, _rt1) = spawn_static_server(pinned_data.clone(), "\"pin-1\"");
    let (unpinned_base, _rt2) = spawn_static_server(unpinned_data.clone(), "\"unpin-1\"");

    // Stream & keep pinned session open
    let pinned_sess = open_stream_session_with(
        sc.clone(),
        "t5d-pin",
        &format!("{pinned_base}/api/v1/stream/t5d-pin"),
        "tok",
        1,
    )
    .unwrap();
    let mut p_buf = vec![0u8; 256 * 1024];
    let pn = stream_session_read_at(pinned_sess, 1, 0, &mut p_buf).unwrap();
    assert_eq!(pn, 256 * 1024);
    assert_eq!(&p_buf[..pn], &pinned_data[..pn]);

    // Stream 33 MiB unpinned track and close its session
    let unpinned_sess = open_stream_session_with(
        sc.clone(),
        "t5d-unpin",
        &format!("{unpinned_base}/api/v1/stream/t5d-unpin"),
        "tok",
        1,
    )
    .unwrap();
    let mut offset = 0u64;
    let mut chunk = vec![0u8; 512 * 1024];
    while (offset as usize) < unpinned_data.len() {
        let got = stream_session_read_at(unpinned_sess, 1, offset, &mut chunk).unwrap();
        if got == 0 {
            break;
        }
        offset += got as u64;
    }
    assert_eq!(offset as usize, unpinned_data.len());
    stream_session_close(unpinned_sess);

    assert!(sc.stats().total_bytes > MIN_STREAM_CACHE_BYTES);

    // Lowering max_bytes to 32 MiB must evict unpinned track while protecting pinned track
    sc.set_max_bytes(MIN_STREAM_CACHE_BYTES);
    assert_eq!(sc.max_bytes(), MIN_STREAM_CACHE_BYTES);
    let after_evict = sc.stats();
    assert!(after_evict.total_bytes <= MIN_STREAM_CACHE_BYTES);
    assert_eq!(after_evict.pinned_count, 1);

    // clear_all() must preserve active pinned session
    sc.clear_all().unwrap();
    let after_clear = sc.stats();
    assert_eq!(after_clear.pinned_count, 1);
    assert!(after_clear.total_bytes > 0);

    // Reading from pinned session still succeeds
    let pn2 = stream_session_read_at(pinned_sess, 1, 256 * 1024, &mut p_buf).unwrap();
    assert!(pn2 > 0);
    stream_session_close(pinned_sess);

    // Now clear_all() with no pins empties the cache
    sc.clear_all().unwrap();
    assert_eq!(sc.stats().total_bytes, 0);
    assert_eq!(sc.stats().entry_count, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clear_artwork_cache_preserves_snapshots_and_downloads() {
    let dir = unique_temp_dir("art_clear");
    let app_data = dir.join("app_data");
    let app_cache = dir.join("app_cache");
    fs::create_dir_all(&app_data).unwrap();
    fs::create_dir_all(&app_cache).unwrap();

    let lc = LocalCache::open(&app_cache);
    let rgba = vec![128u8; 10 * 10 * 4];
    lc.write_thumbnail("alb-art-1", 10, 10, &rgba).unwrap();
    lc.save_library_snapshot(&CachedLibrarySnapshot::default())
        .unwrap();
    fs::write(app_cache.join("playlists_snapshot.json"), b"{}").unwrap();

    let dl_file = app_data.join("downloads").join("files").join("keep.flac");
    fs::create_dir_all(dl_file.parent().unwrap()).unwrap();
    fs::write(&dl_file, b"audio").unwrap();

    assert_eq!(lc.artwork_stats().1, 1);
    lc.clear_artwork_cache().unwrap();
    assert_eq!(lc.artwork_stats(), (0, 0));

    // Snapshots and downloads must remain untouched
    assert!(app_cache.join("library_snapshot.json").is_file());
    assert!(app_cache.join("playlists_snapshot.json").is_file());
    assert!(dl_file.is_file());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reconcile_cleans_orphans_strictly_inside_managed_dirs() {
    let dir = unique_temp_dir("reconcile");
    let app_data = dir.join("app_data");
    let sc_dir = dir.join("stream_cache");
    let user_music = dir.join("user_music");
    fs::create_dir_all(&app_data).unwrap();
    fs::create_dir_all(&sc_dir).unwrap();
    fs::create_dir_all(&user_music).unwrap();
    let user_file = user_music.join("keep_me.flac");
    fs::write(&user_file, b"user-owned-audio").unwrap();

    let payload = deterministic_payload(4096, 9);
    let (base, rt) = spawn_static_server(payload, "\"rec-1\"");
    let mgr = Arc::new(DownloadManager::open(&app_data).unwrap());

    rt.block_on(async {
        let handle = tokio::runtime::Handle::current();
        mgr.enqueue_download(
            &handle,
            base,
            "tok".to_string(),
            "t5d-rec-1".to_string(),
            "original".to_string(),
            Arc::new(|| {}),
        )
        .unwrap();
        wait_for_downloaded(&mgr, "t5d-rec-1").await;
    });

    // Delete the downloaded file behind DownloadManager's back (stale record)
    let dl_path = mgr.resolved_file_path("t5d-rec-1").unwrap();
    fs::remove_file(&dl_path).unwrap();

    // Plant orphaned files in downloads/files and downloads/tmp
    fs::write(
        app_data.join("downloads").join("files").join("orphan.flac"),
        vec![1u8; 1024],
    )
    .unwrap();
    fs::write(
        app_data.join("downloads").join("tmp").join("orphan.part"),
        vec![2u8; 512],
    )
    .unwrap();

    let dl_report = mgr.reconcile();
    assert_eq!(dl_report.stale_records_marked, 1);
    assert_eq!(dl_report.orphaned_files_removed, 2);
    assert_eq!(dl_report.orphaned_bytes_reclaimed, 1536);
    assert!(mgr.resolved_file_path("t5d-rec-1").is_none());
    assert_eq!(
        mgr.get_record("t5d-rec-1").unwrap().state,
        DownloadState::Failed
    );

    // StreamCache reconcile: plant an orphaned dir in stream_cache/blocks
    let sc = StreamCache::open(&sc_dir).unwrap();
    let orphan_sc = sc.root_dir().join("blocks").join("orphan_track_dir");
    fs::create_dir_all(&orphan_sc).unwrap();
    fs::write(orphan_sc.join("0.blk"), vec![4u8; 2048]).unwrap();

    let sc_report = sc.reconcile();
    assert_eq!(sc_report.orphaned_dirs_removed, 1);
    assert!(!orphan_sc.exists());

    // User music untouched
    assert!(user_file.is_file());
    assert_eq!(fs::read(&user_file).unwrap(), b"user-owned-audio");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn preferences_and_downloads_persist_across_restart() {
    let dir = unique_temp_dir("persist");
    let prefs_path = dir.join("prefs.json");
    let app_data = dir.join("app_data");
    fs::create_dir_all(&app_data).unwrap();

    let mut prefs = AppPreferences::default();
    prefs.stream_cache_max_bytes = Some(512 * 1024 * 1024);
    save_preferences(Some(&prefs_path), &prefs).unwrap();

    let reloaded = load_preferences(Some(&prefs_path));
    assert_eq!(reloaded.stream_cache_max_bytes, Some(512 * 1024 * 1024));
    assert_eq!(format_bytes_human(512 * 1024 * 1024), "512.0 MB");

    let payload = deterministic_payload(4096, 17);
    let (base, rt) = spawn_static_server(payload, "\"persist-1\"");
    {
        let mgr = DownloadManager::open(&app_data).unwrap();
        rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            mgr.enqueue_download(
                &handle,
                base,
                "tok".to_string(),
                "t5d-persist".to_string(),
                "original".to_string(),
                Arc::new(|| {}),
            )
            .unwrap();
            wait_for_downloaded(&mgr, "t5d-persist").await;
        });
    }

    // Reopen DownloadManager from disk and verify offline playback resolution
    let mgr_reopened = DownloadManager::open(&app_data).unwrap();
    assert_eq!(mgr_reopened.storage_breakdown().completed_count, 1);
    let (play_url, play_tok, _) =
        resolve_platform_play_target("", "", &sample_track("t5d-persist"), None);
    assert!(is_local_file_target(&play_url));
    assert!(play_tok.is_empty());

    let _ = mgr_reopened.remove_all_downloads_safe(None);
    let _ = fs::remove_dir_all(&dir);
}
