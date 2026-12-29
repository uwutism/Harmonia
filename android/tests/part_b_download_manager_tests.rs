#![cfg(not(feature = "lite"))]

use harmonia_android::downloads::{
    is_network_unmetered_for_downloads, network_allows_download, quality_rank, DownloadManager,
    DownloadState, EnqueueOptions, EnqueueOutcome,
};
use harmonia_android::i18n::{
    format_eta_human, format_speed_human, format_storage_downloads_summary, load_preferences,
    save_preferences, AppPreferences, Locale,
};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "harmonia_partb_{}_{}_{}",
        label,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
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

fn extract_range_start(req: &str) -> Option<u64> {
    for line in req.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("range:") {
            let val = rest.trim();
            if let Some(bytes_part) = val.strip_prefix("bytes=") {
                let start_s = bytes_part.split('-').next()?.trim();
                return start_s.parse::<u64>().ok();
            }
        }
    }
    None
}

async fn wait_for_state(
    mgr: &DownloadManager,
    track_id: &str,
    expected: DownloadState,
) -> harmonia_android::downloads::DownloadRecord {
    for _ in 0..200 {
        if let Some(rec) = mgr.get_record(track_id) {
            if rec.state == expected {
                return rec;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!(
        "timed out waiting for {track_id} to reach {:?}; current={:?}",
        expected,
        mgr.get_record(track_id)
    );
}

#[tokio::test]
async fn batch_download_deduplicates_protects_higher_quality_and_tracks_progress() {
    let seen_paths = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_clone = Arc::clone(&seen_paths);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let seen = Arc::clone(&seen_clone);
            tokio::spawn(async move {
                let req = read_http_request(&mut sock).await;
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                seen.lock().unwrap().push(path.clone());
                let (ct, body) = if path.contains("quality=mp3_") {
                    ("audio/mpeg", vec![0xAAu8; 4096])
                } else {
                    ("audio/flac", vec![0xFFu8; 8192])
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nETag: \"e1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(&body).await;
            });
        }
    });

    let dir = unique_temp_dir("batch_dedup_hq");
    let mgr = DownloadManager::open(&dir).unwrap();
    let rt = tokio::runtime::Handle::current();
    let base_url = format!("http://{addr}");

    // Pre-download trk-hi at original (FLAC).
    mgr.enqueue_download_with_options(
        &rt,
        base_url.clone(),
        "tok".into(),
        "trk-hi".into(),
        EnqueueOptions {
            quality_id: "original".into(),
            allow_downgrade: false,
            is_wifi_or_unmetered: true,
            allow_mobile_data: false,
        },
        Arc::new(|| {}),
    )
    .unwrap();
    wait_for_state(&mgr, "trk-hi", DownloadState::Downloaded).await;

    // Now batch-download an album/playlist containing trk-hi (higher quality already present),
    // duplicate trk-a, and trk-ov (which has a persisted per-track override to mp3_320).
    let ids = vec![
        "trk-hi".to_string(),
        "trk-a".to_string(),
        "trk-a".to_string(), // duplicate
        "trk-ov".to_string(),
    ];
    let mut overrides = HashMap::new();
    overrides.insert("trk-ov".to_string(), "mp3_320".to_string());

    let report = mgr
        .enqueue_batch_download(
            &rt,
            base_url.clone(),
            "tok".into(),
            &ids,
            &overrides,
            EnqueueOptions {
                quality_id: "mp3_192".into(),
                allow_downgrade: false,
                is_wifi_or_unmetered: true,
                allow_mobile_data: false,
            },
            Arc::new(|| {}),
        )
        .unwrap();

    assert_eq!(report.skipped_higher_quality, 1);
    assert_eq!(report.skipped_duplicate, 1);
    assert_eq!(report.enqueued, 2);

    wait_for_state(&mgr, "trk-a", DownloadState::Downloaded).await;
    wait_for_state(&mgr, "trk-ov", DownloadState::Downloaded).await;

    // Verify trk-hi stayed original FLAC (never downgraded).
    assert_eq!(mgr.get_record("trk-hi").unwrap().quality_id, "original");
    assert_eq!(mgr.get_record("trk-a").unwrap().quality_id, "mp3_192");
    assert_eq!(mgr.get_record("trk-ov").unwrap().quality_id, "mp3_320");

    let prog = mgr.batch_progress(&ids);
    assert_eq!(prog.total, 3);
    assert_eq!(prog.completed, 3);
    assert_eq!(prog.active, 0);
    assert_eq!(prog.queued, 0);
    assert!((prog.progress - 1.0).abs() < 0.001);

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn wifi_only_policy_defers_pauses_preserves_part_and_auto_resumes_on_wifi() {
    let payload: Vec<u8> = (0..16_384).map(|i| (i % 251) as u8).collect();
    let total_len = payload.len() as u64;
    let payload_clone = payload.clone();
    let req_hits = Arc::new(AtomicUsize::new(0));
    let req_hits_clone = Arc::clone(&req_hits);
    let seen_ranges = Arc::new(Mutex::new(Vec::<Option<u64>>::new()));
    let seen_ranges_clone = Arc::clone(&seen_ranges);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let hit = req_hits_clone.fetch_add(1, Ordering::SeqCst);
            let data = payload_clone.clone();
            let ranges = Arc::clone(&seen_ranges_clone);
            tokio::spawn(async move {
                let req = read_http_request(&mut sock).await;
                let r_start = extract_range_start(&req);
                ranges.lock().unwrap().push(r_start);

                if hit == 0 {
                    // First active transfer: stream first 4096 bytes, then stall briefly so client pauses on cellular.
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nETag: \"v-wifi\"\r\nContent-Length: {total_len}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&data[..4096]).await;
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                } else {
                    let start = r_start.unwrap_or(0) as usize;
                    let slice = &data[start..];
                    let hdr = if start > 0 {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/flac\r\nETag: \"v-wifi\"\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            start,
                            total_len - 1,
                            total_len,
                            slice.len()
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nETag: \"v-wifi\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            slice.len()
                        )
                    };
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(slice).await;
                }
            });
        }
    });

    let dir = unique_temp_dir("wifi_only_policy");
    let base_url = format!("http://{addr}");
    let rt = tokio::runtime::Handle::current();

    // Verify Wi-Fi-only default helper semantics.
    assert!(is_network_unmetered_for_downloads("wifi"));
    assert!(is_network_unmetered_for_downloads("ethernet"));
    assert!(!is_network_unmetered_for_downloads("cellular"));
    assert!(!network_allows_download(false, false));
    assert!(network_allows_download(false, true));
    assert!(network_allows_download(true, false));

    let mgr = DownloadManager::open(&dir).unwrap();

    // 1. Enqueue while on cellular with Wi-Fi-only (default = false) -> deferred, ZERO HTTP hits.
    let outcome = mgr
        .enqueue_download_with_options(
            &rt,
            base_url.clone(),
            "tok".into(),
            "trk-deferred".into(),
            EnqueueOptions {
                quality_id: "original".into(),
                allow_downgrade: false,
                is_wifi_or_unmetered: false,
                allow_mobile_data: false,
            },
            Arc::new(|| {}),
        )
        .unwrap();
    assert_eq!(outcome, EnqueueOutcome::DeferredForWifi);
    assert_eq!(req_hits.load(Ordering::SeqCst), 0);
    let deferred_rec = mgr.get_record("trk-deferred").unwrap();
    assert_eq!(deferred_rec.state, DownloadState::Queued);
    assert!(deferred_rec.paused_for_wifi);

    // 2. Re-open manager (simulating app restart): deferred Wi-Fi queue is preserved as Queued!
    drop(mgr);
    let mgr = DownloadManager::open(&dir).unwrap();
    let after_restart = mgr.get_record("trk-deferred").unwrap();
    assert_eq!(after_restart.state, DownloadState::Queued);
    assert!(after_restart.paused_for_wifi);

    // 3. Switch to Wi-Fi -> auto-resumes deferred download.
    let resumed = mgr.on_network_or_policy_changed(
        true,
        false,
        true,
        &rt,
        base_url.clone(),
        "tok".into(),
        Arc::new(|| {}),
    );
    assert_eq!(resumed, 1);

    // Wait until first 4096 bytes hit the .part file during the slow first response.
    let part_path = mgr.tmp_dir().join("trk-deferred__original.part");
    for _ in 0..80 {
        if fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0) >= 4096 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0) >= 4096);

    // 4. Switch Wi-Fi -> cellular (Wi-Fi-only still active): pauses WITHOUT deleting .part!
    let paused = mgr.on_network_or_policy_changed(
        false,
        false,
        true,
        &rt,
        base_url.clone(),
        "tok".into(),
        Arc::new(|| {}),
    );
    assert!(paused >= 1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let paused_rec = mgr.get_record("trk-deferred").unwrap();
    assert_eq!(paused_rec.state, DownloadState::Queued);
    assert!(paused_rec.paused_for_wifi);
    assert!(part_path.is_file());
    assert_eq!(fs::metadata(&part_path).unwrap().len(), 4096);

    // 5. Toggle `Download over mobile data = true`: auto-resumes via HTTP 206 from byte 4096!
    let resumed_cellular = mgr.on_network_or_policy_changed(
        false,
        true,
        false,
        &rt,
        base_url.clone(),
        "tok".into(),
        Arc::new(|| {}),
    );
    assert_eq!(resumed_cellular, 1);

    let done = wait_for_state(&mgr, "trk-deferred", DownloadState::Downloaded).await;
    assert_eq!(done.file_size, total_len);
    assert_eq!(
        fs::read(mgr.resolved_file_path("trk-deferred").unwrap()).unwrap(),
        payload
    );
    let ranges = seen_ranges.lock().unwrap().clone();
    assert!(
        ranges.contains(&Some(4096)),
        "expected HTTP 206 resume from byte 4096, got {:?}",
        ranges
    );

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn persisted_overrides_and_atomic_explicit_downgrade_protect_offline_copy() {
    let dir = unique_temp_dir("atomic_downgrade");
    let prefs_path = dir.join("android_preferences.json");

    // 1. Verify AppPreferences persistence for mobile data toggle & per-track overrides.
    let mut prefs = AppPreferences::default();
    assert_eq!(prefs.download_over_mobile_data, None); // Wi-Fi only by default
    prefs.download_over_mobile_data = Some(true);
    prefs
        .track_download_quality_overrides
        .insert("trk-x".into(), "mp3_320".into());
    save_preferences(Some(&prefs_path), &prefs).unwrap();
    let loaded = load_preferences(Some(&prefs_path));
    assert_eq!(loaded.download_over_mobile_data, Some(true));
    assert_eq!(
        loaded
            .track_download_quality_overrides
            .get("trk-x")
            .map(String::as_str),
        Some("mp3_320")
    );

    // 2. Verify quality_rank ordering.
    assert!(quality_rank("original") > quality_rank("mp3_320"));
    assert!(quality_rank("mp3_320") > quality_rank("mp3_256"));
    assert!(quality_rank("mp3_256") > quality_rank("mp3_192"));
    assert!(quality_rank("mp3_192") > quality_rank("mp3_128"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let req_num = Arc::new(AtomicUsize::new(0));
    let req_num_clone = Arc::clone(&req_num);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let n = req_num_clone.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _req = read_http_request(&mut sock).await;
                match n {
                    0 => {
                        let body = b"ORIGINAL-FLAC-DATA-1234567890";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    }
                    1 => {
                        // Stall so cancel restores superseded original copy cleanly.
                        let hdr = "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 99999\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(b"PART").await;
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    _ => {
                        let body = b"MP3-192-BYTES";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    }
                }
            });
        }
    });

    let mgr = DownloadManager::open(&dir).unwrap();
    let rt = tokio::runtime::Handle::current();
    let base_url = format!("http://{addr}");

    // Download original first.
    mgr.enqueue_download_with_options(
        &rt,
        base_url.clone(),
        "tok".into(),
        "trk-x".into(),
        EnqueueOptions {
            quality_id: "original".into(),
            allow_downgrade: false,
            is_wifi_or_unmetered: true,
            allow_mobile_data: false,
        },
        Arc::new(|| {}),
    )
    .unwrap();
    wait_for_state(&mgr, "trk-x", DownloadState::Downloaded).await;
    let orig_path = mgr.resolved_file_path("trk-x").unwrap();
    assert!(orig_path.is_file());

    // Implicit downgrade blocked by higher-quality protection.
    let blocked = mgr
        .enqueue_download_with_options(
            &rt,
            base_url.clone(),
            "tok".into(),
            "trk-x".into(),
            EnqueueOptions {
                quality_id: "mp3_192".into(),
                allow_downgrade: false,
                is_wifi_or_unmetered: true,
                allow_mobile_data: false,
            },
            Arc::new(|| {}),
        )
        .unwrap();
    assert_eq!(blocked, EnqueueOutcome::SkippedHigherQuality);

    // Explicit downgrade starts; cancelling restores original copy intact!
    let started = mgr
        .enqueue_download_with_options(
            &rt,
            base_url.clone(),
            "tok".into(),
            "trk-x".into(),
            EnqueueOptions {
                quality_id: "mp3_192".into(),
                allow_downgrade: true,
                is_wifi_or_unmetered: true,
                allow_mobile_data: false,
            },
            Arc::new(|| {}),
        )
        .unwrap();
    assert_eq!(started, EnqueueOutcome::Enqueued);
    tokio::time::sleep(Duration::from_millis(80)).await;
    // While downloading replacement, existing original file is STILL resolved & playable!
    assert_eq!(mgr.resolved_file_path("trk-x").as_ref(), Some(&orig_path));

    mgr.cancel_download("trk-x").unwrap();
    let restored = mgr.get_record("trk-x").unwrap();
    assert_eq!(restored.state, DownloadState::Downloaded);
    assert_eq!(restored.quality_id, "original");
    assert!(orig_path.is_file());

    // Explicit downgrade succeeds -> atomically swaps and deletes old original file.
    mgr.enqueue_download_with_options(
        &rt,
        base_url.clone(),
        "tok".into(),
        "trk-x".into(),
        EnqueueOptions {
            quality_id: "mp3_192".into(),
            allow_downgrade: true,
            is_wifi_or_unmetered: true,
            allow_mobile_data: false,
        },
        Arc::new(|| {}),
    )
    .unwrap();
    wait_for_state(&mgr, "trk-x", DownloadState::Downloaded).await;
    let final_rec = mgr.get_record("trk-x").unwrap();
    assert_eq!(final_rec.quality_id, "mp3_192");
    assert!(!orig_path.exists());
    assert_eq!(
        fs::read(mgr.resolved_file_path("trk-x").unwrap()).unwrap(),
        b"MP3-192-BYTES"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pre_5a_server_404_capabilities_and_original_fallback_without_mp3_fallback() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let req = read_http_request(&mut sock).await;
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("");
                if path.starts_with("/api/v1/downloads/capabilities")
                    || path.starts_with("/api/v1/tracks/")
                {
                    let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found";
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else if path.starts_with("/api/v1/stream/") {
                    let body = b"LEGACY-STREAM-FLAC";
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                }
            });
        }
    });

    let dir = unique_temp_dir("pre5a_fallback");
    let mgr = DownloadManager::open(&dir).unwrap();
    let rt = tokio::runtime::Handle::current();
    let base_url = format!("http://{addr}");

    // Capabilities 404 -> graceful original-only default.
    let caps = mgr.fetch_capabilities(&base_url, "tok").await.unwrap();
    assert!(!caps.ffmpeg_available);
    assert_eq!(caps.profiles.len(), 1);
    assert_eq!(caps.profiles[0].id, "original");

    // Original download 404 -> falls back cleanly to /api/v1/stream/{id}.
    mgr.enqueue_download(
        &rt,
        base_url.clone(),
        "tok".into(),
        "trk-orig".into(),
        "original".into(),
        Arc::new(|| {}),
    )
    .unwrap();
    let orig = wait_for_state(&mgr, "trk-orig", DownloadState::Downloaded).await;
    assert_eq!(orig.format, "flac");

    // MP3 download 404 -> MUST fail honestly, never silently fall back to raw stream.
    mgr.enqueue_download(
        &rt,
        base_url.clone(),
        "tok".into(),
        "trk-mp3".into(),
        "mp3_192".into(),
        Arc::new(|| {}),
    )
    .unwrap();
    let mp3 = wait_for_state(&mgr, "trk-mp3", DownloadState::Failed).await;
    assert!(mp3.error_message.unwrap_or_default().contains("404"));
    assert!(mgr.resolved_file_path("trk-mp3").is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn stage5d_storage_breakdown_counts_completed_queued_failed_and_formats_summaries() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let req = read_http_request(&mut sock).await;
                if req.contains("trk-ok") {
                    let body = vec![7u8; 2048];
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&body).await;
                } else {
                    let resp = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail";
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
            });
        }
    });

    let dir = unique_temp_dir("stage5d_counts");
    let mgr = DownloadManager::open(&dir).unwrap();
    let rt = tokio::runtime::Handle::current();
    let base_url = format!("http://{addr}");

    // 1 completed
    mgr.enqueue_download(
        &rt,
        base_url.clone(),
        "tok".into(),
        "trk-ok".into(),
        "original".into(),
        Arc::new(|| {}),
    )
    .unwrap();
    wait_for_state(&mgr, "trk-ok", DownloadState::Downloaded).await;

    // 1 failed
    mgr.enqueue_download(
        &rt,
        base_url.clone(),
        "tok".into(),
        "trk-err".into(),
        "original".into(),
        Arc::new(|| {}),
    )
    .unwrap();
    wait_for_state(&mgr, "trk-err", DownloadState::Failed).await;

    // 2 queued (paused for Wi-Fi)
    for id in ["trk-q1", "trk-q2"] {
        mgr.enqueue_download_with_options(
            &rt,
            base_url.clone(),
            "tok".into(),
            id.into(),
            EnqueueOptions {
                quality_id: "original".into(),
                allow_downgrade: false,
                is_wifi_or_unmetered: false,
                allow_mobile_data: false,
            },
            Arc::new(|| {}),
        )
        .unwrap();
    }

    let br = mgr.storage_breakdown();
    assert_eq!(br.completed_count, 1);
    assert_eq!(br.active_count, 0);
    assert_eq!(br.queued_count, 2);
    assert_eq!(br.failed_count, 1);
    assert_eq!(br.completed_bytes, 2048);

    // Cancel batch removes queued items cleanly without touching completed item.
    let cancelled = mgr
        .cancel_batch(&["trk-q1".to_string(), "trk-q2".to_string()])
        .unwrap();
    assert_eq!(cancelled, 2);
    let br2 = mgr.storage_breakdown();
    assert_eq!(br2.completed_count, 1);
    assert_eq!(br2.queued_count, 0);
    assert_eq!(br2.failed_count, 1);

    // Formatters sanity check.
    assert_eq!(format_speed_human(1_572_864), "1.5 MB/s");
    assert_eq!(format_eta_human(75), "1:15");
    assert_eq!(format_eta_human(3661), "1:01:01");
    let en = format_storage_downloads_summary(Locale::En, 2048, 1, 2, 1);
    assert!(
        en.contains("1 completed") && en.contains("2 active/queued") && en.contains("1 failed")
    );
    let ru = format_storage_downloads_summary(Locale::Ru, 2048, 1, 2, 1);
    assert!(ru.contains("скачано: 1") && ru.contains("в очереди: 2") && ru.contains("ошибок: 1"));

    let _ = fs::remove_dir_all(&dir);
}
