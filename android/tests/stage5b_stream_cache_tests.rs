#![cfg(not(feature = "lite"))]

use harmonia_android::cache::LocalCache;
use harmonia_android::downloads::DownloadManager;
use harmonia_android::playback::{
    remove_downloaded_track_path, resolve_platform_play_target, set_downloaded_track_path,
    PlayableTrack,
};
use harmonia_android::stream_cache::{
    open_stream_session_with, safe_track_dir_name, stream_session_advance_gen,
    stream_session_close, stream_session_read_at, stream_session_size, StreamCache,
    StreamCacheError, STREAM_BLOCK_SIZE,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "harmonia_stage5b_{}_{}_{}",
        label,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn deterministic_payload(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| {
            seed.wrapping_add((i % 251) as u8)
                .wrapping_add((i / 256) as u8)
        })
        .collect()
}

#[derive(Clone)]
enum MockMode {
    Normal {
        data: Arc<Vec<u8>>,
        etag: String,
        last_modified: String,
        delay: Duration,
    },
    Force200 {
        data: Arc<Vec<u8>>,
        etag: String,
    },
    Status(u16, &'static str),
    InvalidContentRange,
    TruncatedBody,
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

fn spawn_mock_stream_server(
    mode: Arc<Mutex<MockMode>>,
) -> (String, Arc<AtomicUsize>, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let req_count = Arc::new(AtomicUsize::new(0));
    let req_count_srv = req_count.clone();

    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mode = mode.clone();
                let counter = req_count_srv.clone();
                tokio::spawn(async move {
                    let req = read_http_request(&mut stream).await;
                    counter.fetch_add(1, Ordering::SeqCst);
                    let cur = mode.lock().unwrap().clone();
                    match cur {
                        MockMode::Normal {
                            data,
                            etag,
                            last_modified,
                            delay,
                        } => {
                            if !delay.is_zero() {
                                tokio::time::sleep(delay).await;
                            }
                            let total = data.len() as u64;
                            if let Some((start, end_opt)) = extract_range(&req) {
                                if start >= total {
                                    let hdr = format!(
                                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                    );
                                    let _ = stream.write_all(hdr.as_bytes()).await;
                                    return;
                                }
                                let end = end_opt.unwrap_or(total - 1).min(total - 1);
                                let slice = &data[start as usize..=end as usize];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: {etag}\r\nLast-Modified: {last_modified}\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    slice.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                let _ = stream.write_all(slice).await;
                            } else {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: {etag}\r\nLast-Modified: {last_modified}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                let _ = stream.write_all(&data).await;
                            }
                        }
                        MockMode::Force200 { data, etag } => {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                data.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes()).await;
                            let _ = stream.write_all(&data).await;
                        }
                        MockMode::Status(code, text) => {
                            let hdr = format!(
                                "HTTP/1.1 {code} {text}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(hdr.as_bytes()).await;
                        }
                        MockMode::InvalidContentRange => {
                            let hdr = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 999-1000/2000\r\nContent-Length: 2\r\nConnection: close\r\n\r\nab";
                            let _ = stream.write_all(hdr.as_bytes()).await;
                        }
                        MockMode::TruncatedBody => {
                            let hdr = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-99/1000\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort";
                            let _ = stream.write_all(hdr.as_bytes()).await;
                        }
                    }
                });
            }
        });
        addr
    });

    (format!("http://{addr}/api/v1/stream/trk"), req_count, rt)
}

#[test]
fn partial_block_range_hit_miss_and_replay_benchmark() {
    let dir = unique_temp_dir("bench");
    let data = Arc::new(deterministic_payload((STREAM_BLOCK_SIZE * 3) as usize, 17));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data: data.clone(),
        etag: "\"v1\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::from_millis(5),
    }));
    let (url, req_count, _srv_rt) = spawn_mock_stream_server(mode);

    let cache = Arc::new(StreamCache::open(&dir).unwrap());

    // First play: read 64 KiB at 0 (block 0) and seek to block 2 (offset 512 KiB).
    let t0 = Instant::now();
    let sid1 = open_stream_session_with(cache.clone(), "trk-bench", &url, "tok-secret", 1).unwrap();
    assert_eq!(stream_session_size(sid1).unwrap(), data.len() as u64);
    let mut buf0 = vec![0u8; 64 * 1024];
    let n0 = stream_session_read_at(sid1, 1, 0, &mut buf0).unwrap();
    assert_eq!(n0, buf0.len());
    assert_eq!(&buf0[..], &data[..buf0.len()]);
    let first_play_us = t0.elapsed().as_micros();

    let t_seek = Instant::now();
    let seek_pos = STREAM_BLOCK_SIZE * 2;
    let mut buf2 = vec![0u8; 64 * 1024];
    let n2 = stream_session_read_at(sid1, 1, seek_pos, &mut buf2).unwrap();
    assert_eq!(n2, buf2.len());
    assert_eq!(
        &buf2[..],
        &data[seek_pos as usize..seek_pos as usize + buf2.len()]
    );
    let cold_seek_us = t_seek.elapsed().as_micros();
    stream_session_close(sid1);

    // Block 1 must NOT have been fetched!
    assert_eq!(req_count.load(Ordering::SeqCst), 2);
    let entry = cache.entry_snapshot("trk-bench").unwrap();
    assert!(entry.cached_blocks.contains(&0));
    assert!(!entry.cached_blocks.contains(&1));
    assert!(entry.cached_blocks.contains(&2));

    // Replay: zero additional HTTP requests.
    let t_replay = Instant::now();
    let sid2 = open_stream_session_with(cache.clone(), "trk-bench", &url, "tok-secret", 2).unwrap();
    let mut replay_buf = vec![0u8; 64 * 1024];
    assert_eq!(
        stream_session_read_at(sid2, 2, 0, &mut replay_buf).unwrap(),
        replay_buf.len()
    );
    let t_warm_seek = Instant::now();
    assert_eq!(
        stream_session_read_at(sid2, 2, seek_pos, &mut replay_buf).unwrap(),
        replay_buf.len()
    );
    let warm_seek_us = t_warm_seek.elapsed().as_micros();
    let replay_us = t_replay.elapsed().as_micros();
    stream_session_close(sid2);

    assert_eq!(req_count.load(Ordering::SeqCst), 2);
    let stats = cache.stats();
    let total_lookups = stats.cache_hits + stats.cache_misses;
    let hit_rate = if total_lookups > 0 {
        (stats.cache_hits as f64 / total_lookups as f64) * 100.0
    } else {
        0.0
    };
    println!(
        "STAGE5B_BENCHMARK first_play_us={} replay_us={} cold_seek_us={} warm_seek_us={} http_requests={} bytes_fetched={} cache_hits={} cache_misses={} hit_rate_pct={:.1} cache_bytes={}",
        first_play_us,
        replay_us,
        cold_seek_us,
        warm_seek_us,
        stats.http_requests,
        stats.bytes_fetched,
        stats.cache_hits,
        stats.cache_misses,
        hit_rate,
        stats.total_bytes
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn request_coalescing_deduplicates_concurrent_block_reads() {
    let dir = unique_temp_dir("coalesce");
    let data = Arc::new(deterministic_payload((STREAM_BLOCK_SIZE * 2) as usize, 33));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data: data.clone(),
        etag: "\"c1\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::from_millis(60),
    }));
    let (url, req_count, _srv_rt) = spawn_mock_stream_server(mode);

    let cache = Arc::new(StreamCache::open(&dir).unwrap());
    let sid = open_stream_session_with(cache.clone(), "trk-coal", &url, "tok", 1).unwrap();
    // Block 0 was fetched during open; reset counter and read block 1 from 4 threads simultaneously.
    req_count.store(0, Ordering::SeqCst);

    let mut handles = Vec::new();
    for _ in 0..4 {
        let url_c = url.clone();
        let _ = url_c;
        handles.push(std::thread::spawn(move || {
            let mut buf = vec![0u8; 4096];
            let n = stream_session_read_at(sid, 1, STREAM_BLOCK_SIZE + 100, &mut buf).unwrap();
            assert_eq!(n, 4096);
            buf
        }));
    }

    for h in handles {
        let buf = h.join().unwrap();
        let start = (STREAM_BLOCK_SIZE + 100) as usize;
        assert_eq!(&buf[..], &data[start..start + 4096]);
    }
    assert_eq!(req_count.load(Ordering::SeqCst), 1);

    stream_session_close(sid);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn http_200_fallback_and_error_handling() {
    let dir = unique_temp_dir("http_errors");
    let data = Arc::new(deterministic_payload(
        (STREAM_BLOCK_SIZE + 1024) as usize,
        9,
    ));
    let mode = Arc::new(Mutex::new(MockMode::Force200 {
        data: data.clone(),
        etag: "\"f200\"".into(),
    }));
    let (url, _, _srv_rt) = spawn_mock_stream_server(mode.clone());
    let cache = Arc::new(StreamCache::open(&dir).unwrap());

    // 200 OK fallback caches both blocks.
    let sid = open_stream_session_with(cache.clone(), "trk-200", &url, "tok", 1).unwrap();
    let mut buf = vec![0u8; 512];
    let n = stream_session_read_at(sid, 1, STREAM_BLOCK_SIZE, &mut buf).unwrap();
    assert_eq!(n, 512);
    assert_eq!(
        &buf[..],
        &data[STREAM_BLOCK_SIZE as usize..STREAM_BLOCK_SIZE as usize + 512]
    );
    stream_session_close(sid);

    // 401/403 -> Unauthorized
    *mode.lock().unwrap() = MockMode::Status(401, "Unauthorized");
    assert_eq!(
        open_stream_session_with(cache.clone(), "trk-401", &url, "bad", 1).unwrap_err(),
        StreamCacheError::Unauthorized
    );
    *mode.lock().unwrap() = MockMode::Status(403, "Forbidden");
    assert_eq!(
        open_stream_session_with(cache.clone(), "trk-403", &url, "bad", 1).unwrap_err(),
        StreamCacheError::Unauthorized
    );

    // Invalid Content-Range -> InvalidResponse
    *mode.lock().unwrap() = MockMode::InvalidContentRange;
    assert!(matches!(
        open_stream_session_with(cache.clone(), "trk-badcr", &url, "tok", 1),
        Err(StreamCacheError::InvalidResponse(_))
    ));

    // Truncated body -> Network error & nothing cached
    *mode.lock().unwrap() = MockMode::TruncatedBody;
    assert!(matches!(
        open_stream_session_with(cache.clone(), "trk-trunc", &url, "tok", 1),
        Err(StreamCacheError::Network(_))
    ));
    assert!(cache.entry_snapshot("trk-trunc").is_none());

    // 416 -> RangeNotSatisfiable
    *mode.lock().unwrap() = MockMode::Status(416, "Range Not Satisfiable");
    assert_eq!(
        open_stream_session_with(cache.clone(), "trk-416", &url, "tok", 1).unwrap_err(),
        StreamCacheError::RangeNotSatisfiable
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn etag_and_size_invalidation_purges_stale_blocks() {
    let dir = unique_temp_dir("etag");
    let data_v1 = Arc::new(deterministic_payload((STREAM_BLOCK_SIZE * 2) as usize, 1));
    let data_v2 = Arc::new(deterministic_payload((STREAM_BLOCK_SIZE * 2) as usize, 99));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data: data_v1.clone(),
        etag: "\"v1\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::ZERO,
    }));
    let (url, _, _srv_rt) = spawn_mock_stream_server(mode.clone());
    let cache = Arc::new(StreamCache::open(&dir).unwrap());

    // Cache block 0 with v1.
    let sid = open_stream_session_with(cache.clone(), "trk-etag", &url, "tok", 1).unwrap();
    let mut b0 = vec![0u8; 64];
    stream_session_read_at(sid, 1, 0, &mut b0).unwrap();
    assert_eq!(&b0[..], &data_v1[..64]);

    // Server file changes to v2 before block 1 is requested.
    *mode.lock().unwrap() = MockMode::Normal {
        data: data_v2.clone(),
        etag: "\"v2\"".into(),
        last_modified: "Wed, 09 Dec 2026 11:00:00 GMT".into(),
        delay: Duration::ZERO,
    };
    let mut b1 = vec![0u8; 64];
    stream_session_read_at(sid, 1, STREAM_BLOCK_SIZE, &mut b1).unwrap();
    assert_eq!(
        &b1[..],
        &data_v2[STREAM_BLOCK_SIZE as usize..STREAM_BLOCK_SIZE as usize + 64]
    );

    // Block 0 must have been purged on ETag mismatch and now re-fetches v2.
    let entry = cache.entry_snapshot("trk-etag").unwrap();
    assert_eq!(entry.etag.as_deref(), Some("\"v2\""));
    assert!(!entry.cached_blocks.contains(&0));
    stream_session_read_at(sid, 1, 0, &mut b0).unwrap();
    assert_eq!(&b0[..], &data_v2[..64]);

    stream_session_close(sid);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bounded_lru_eviction_respects_active_pin_and_isolates_downloads_and_artwork() {
    let dir = unique_temp_dir("lru_pin");
    let data_dir = dir.join("data");
    let cache_dir = dir.join("cache");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();

    // Stage 5A permanent download + LocalCache artwork that must remain untouched.
    let _dl_mgr = DownloadManager::open(&data_dir).unwrap();
    let dl_sentinel = data_dir.join("downloads").join("files").join("keep.flac");
    fs::write(&dl_sentinel, b"permanent-download-audio").unwrap();
    let art_cache = LocalCache::open(&cache_dir);
    art_cache.write_artwork("alb-1", b"artwork-bytes").unwrap();

    let data = Arc::new(deterministic_payload((STREAM_BLOCK_SIZE * 2) as usize, 42));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data: data.clone(),
        etag: "\"lru\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::ZERO,
    }));
    let (url, _, _srv_rt) = spawn_mock_stream_server(mode);

    // Budget = 512 KiB (2 blocks).
    let cache = Arc::new(StreamCache::with_limit(&cache_dir, STREAM_BLOCK_SIZE * 2).unwrap());

    // Open & pin trk-pinned (1 block = 256 KiB).
    let sid_pinned = open_stream_session_with(cache.clone(), "trk-pinned", &url, "tok", 1).unwrap();

    // Cache trk-old (2 blocks = 512 KiB) and unpin.
    let sid_old = open_stream_session_with(cache.clone(), "trk-old", &url, "tok", 1).unwrap();
    let mut buf = vec![0u8; 64];
    stream_session_read_at(sid_old, 1, STREAM_BLOCK_SIZE, &mut buf).unwrap();
    stream_session_close(sid_old);

    // trk-pinned must still be intact even though total > 512 KiB while trk-old was unpinned.
    // Specifically, trk-old was evicted to keep budget <= 512 KiB, while trk-pinned stayed!
    assert!(cache.entry_snapshot("trk-pinned").is_some());
    assert!(cache.entry_snapshot("trk-old").is_none());
    assert!(cache.stats().total_bytes <= STREAM_BLOCK_SIZE * 2);

    stream_session_close(sid_pinned);

    // Stage 5A permanent downloads & artwork cache must be 100% untouched.
    assert_eq!(fs::read(&dl_sentinel).unwrap(), b"permanent-download-audio");
    assert_eq!(art_cache.read_artwork("alb-1").unwrap(), b"artwork-bytes");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn restart_persistence_and_corrupt_index_recovery() {
    let dir = unique_temp_dir("restart");
    let data = Arc::new(deterministic_payload(STREAM_BLOCK_SIZE as usize, 77));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data: data.clone(),
        etag: "\"rst\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::ZERO,
    }));
    let (url, req_count, _srv_rt) = spawn_mock_stream_server(mode);

    {
        let cache = Arc::new(StreamCache::open(&dir).unwrap());
        let sid = open_stream_session_with(cache, "trk-rst", &url, "tok", 1).unwrap();
        stream_session_close(sid);
    }
    assert_eq!(req_count.load(Ordering::SeqCst), 1);

    // Reopen StreamCache from disk and read block 0 with 0 network requests.
    let reopened = Arc::new(StreamCache::open(&dir).unwrap());
    let sid2 = open_stream_session_with(reopened.clone(), "trk-rst", "", "", 1).unwrap();
    let mut buf = vec![0u8; 128];
    let n = stream_session_read_at(sid2, 1, 0, &mut buf).unwrap();
    assert_eq!(n, 128);
    assert_eq!(&buf[..], &data[..128]);
    assert_eq!(req_count.load(Ordering::SeqCst), 1);
    stream_session_close(sid2);
    drop(reopened);

    // Corrupt index.json and verify clean recovery.
    fs::write(
        dir.join("stream_cache").join("index.json"),
        b"{not-valid-json",
    )
    .unwrap();
    let recovered = StreamCache::open(&dir).unwrap();
    assert_eq!(recovered.stats().entry_count, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn generation_id_cancels_stale_seeks() {
    let dir = unique_temp_dir("gen");
    let data = Arc::new(deterministic_payload((STREAM_BLOCK_SIZE * 2) as usize, 5));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data: data.clone(),
        etag: "\"gen\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::ZERO,
    }));
    let (url, req_count, _srv_rt) = spawn_mock_stream_server(mode);

    let cache = Arc::new(StreamCache::open(&dir).unwrap());
    let sid = open_stream_session_with(cache, "trk-gen", &url, "tok", 10).unwrap();
    req_count.store(0, Ordering::SeqCst);

    // Advance generation to 11; read with stale gen=10 must abort immediately with 0 HTTP requests.
    stream_session_advance_gen(sid, 11);
    let mut buf = vec![0u8; 64];
    assert_eq!(
        stream_session_read_at(sid, 10, STREAM_BLOCK_SIZE, &mut buf).unwrap_err(),
        StreamCacheError::StaleGeneration
    );
    assert_eq!(req_count.load(Ordering::SeqCst), 0);

    // Reading with current gen=11 succeeds.
    assert_eq!(
        stream_session_read_at(sid, 11, STREAM_BLOCK_SIZE, &mut buf).unwrap(),
        64
    );
    stream_session_close(sid);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn offline_fallback_and_stage5a_priority() {
    let dir = unique_temp_dir("offline_prio");
    let data = Arc::new(deterministic_payload((STREAM_BLOCK_SIZE * 2) as usize, 11));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data: data.clone(),
        etag: "\"off\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::ZERO,
    }));
    let (url, _, _srv_rt) = spawn_mock_stream_server(mode);
    let cache = Arc::new(StreamCache::open(&dir).unwrap());

    // Cache only block 0.
    let sid = open_stream_session_with(cache.clone(), "trk-off", &url, "tok", 1).unwrap();
    stream_session_close(sid);

    // Offline session: block 0 works, uncached block 1 fails cleanly.
    let sid_off = open_stream_session_with(cache.clone(), "trk-off", "", "", 2).unwrap();
    let mut buf = vec![0u8; 64];
    assert_eq!(stream_session_read_at(sid_off, 2, 0, &mut buf).unwrap(), 64);
    assert!(matches!(
        stream_session_read_at(sid_off, 2, STREAM_BLOCK_SIZE, &mut buf),
        Err(StreamCacheError::Network(_))
    ));
    stream_session_close(sid_off);

    // Stage 5A permanent download priority #1.
    let perm_file = dir.join("perm.flac");
    fs::write(&perm_file, b"offline-perm").unwrap();
    set_downloaded_track_path("trk-off", perm_file.clone());
    let track = PlayableTrack {
        id: "trk-off".into(),
        title: "T".into(),
        artist: "A".into(),
        album: "Al".into(),
        album_id: "al1".into(),
        artist_id: "ar1".into(),
        duration_ms: 1000,
        file_format: "flac".into(),
    };
    let (resolved, tok, _) =
        resolve_platform_play_target("http://127.0.0.1:8080", "tok", &track, None);
    assert!(resolved.starts_with("file://"));
    assert!(tok.is_empty());
    remove_downloaded_track_path("trk-off");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn path_traversal_sanitization_and_no_token_persisted() {
    let dir = unique_temp_dir("sec");
    let data = Arc::new(deterministic_payload(1024, 3));
    let mode = Arc::new(Mutex::new(MockMode::Normal {
        data,
        etag: "\"sec\"".into(),
        last_modified: "Wed, 09 Dec 2026 10:00:00 GMT".into(),
        delay: Duration::ZERO,
    }));
    let (url, _, _srv_rt) = spawn_mock_stream_server(mode);
    let cache = Arc::new(StreamCache::open(&dir).unwrap());

    let evil_id = "../../etc/passwd";
    let safe = safe_track_dir_name(evil_id);
    assert!(!safe.contains('/'));
    assert!(!safe.contains('\\'));
    assert!(!safe.contains(".."));

    let secret_token = "super_secret_bearer_token_12345";
    let sid = open_stream_session_with(cache.clone(), evil_id, &url, secret_token, 1).unwrap();
    stream_session_close(sid);

    let index_raw = fs::read_to_string(dir.join("stream_cache").join("index.json")).unwrap();
    assert!(!index_raw.contains(secret_token));

    let _ = fs::remove_dir_all(&dir);
}
