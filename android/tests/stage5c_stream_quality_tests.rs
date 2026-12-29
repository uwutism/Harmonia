#![cfg(not(feature = "lite"))]

use harmonia_android::playback::{
    network_effective_quality, remove_downloaded_track_path,
    resolve_platform_play_target_with_quality, set_downloaded_track_path, PlayableTrack,
};
use harmonia_android::stream_cache::{
    open_stream_session_with, stream_cache_key, stream_session_close, stream_session_info,
    stream_session_read_at, StreamCache,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "harmonia_stage5c_{}_{}_{}",
        label,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn_variant_server(
    orig_body: Vec<u8>,
    mp3_192_body: Vec<u8>,
    mp3_320_body: Vec<u8>,
) -> (String, Arc<AtomicUsize>, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let req_count = Arc::new(AtomicUsize::new(0));
    let req_clone = req_count.clone();
    let (addr, _jh) = rt.block_on(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let jh = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let req_c = req_clone.clone();
                let o = orig_body.clone();
                let m192 = mp3_192_body.clone();
                let m320 = mp3_320_body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    req_c.fetch_add(1, Ordering::Relaxed);
                    let first_line = raw.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                    let (body, q, fmt, etag) = if path.contains("quality=mp3_192") {
                        (&m192, "mp3_192", "mp3", "\"etag-192\"")
                    } else if path.contains("quality=mp3_320") {
                        (&m320, "mp3_320", "mp3", "\"etag-320\"")
                    } else {
                        (&o, "original", "flac", "\"etag-orig\"")
                    };
                    let range_line = raw
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                        .map(|l| l.trim().to_string());
                    let total = body.len();
                    let (start, end) = if let Some(rl) = range_line {
                        let spec = rl.split_once('=').map(|x| x.1).unwrap_or("0-");
                        let (s, e) = spec.split_once('-').unwrap_or(("0", ""));
                        let start = s.trim().parse::<usize>().unwrap_or(0);
                        let end = if e.trim().is_empty() {
                            total.saturating_sub(1)
                        } else {
                            e.trim()
                                .parse::<usize>()
                                .unwrap_or(total - 1)
                                .min(total - 1)
                        };
                        (start, end)
                    } else {
                        (0, total.saturating_sub(1))
                    };
                    let slice = &body[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\n\
                         Content-Length: {}\r\n\
                         Content-Range: bytes {}-{}/{}\r\n\
                         Accept-Ranges: bytes\r\n\
                         ETag: {}\r\n\
                         X-Harmonia-Stream-Quality: {}\r\n\
                         X-Harmonia-Stream-Format: {}\r\n\
                         Connection: close\r\n\r\n",
                        slice.len(),
                        start,
                        end,
                        total,
                        etag,
                        q,
                        fmt
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(slice).await;
                });
            }
        });
        (addr, jh)
    });
    (format!("http://{}", addr), req_count, rt)
}

#[test]
fn network_profile_selection_and_local_download_precedence() {
    assert_eq!(
        network_effective_quality(true, "wifi", "mp3_128", "original", "mp3_192"),
        "original"
    );
    assert_eq!(
        network_effective_quality(true, "ethernet", "mp3_128", "original", "mp3_192"),
        "original"
    );
    assert_eq!(
        network_effective_quality(true, "cellular", "original", "original", "mp3_192"),
        "mp3_192"
    );
    assert_eq!(
        network_effective_quality(true, "offline", "mp3_256", "original", "mp3_192"),
        "mp3_256"
    );
    assert_eq!(
        network_effective_quality(false, "cellular", "mp3_320", "original", "mp3_128"),
        "mp3_320"
    );

    let track = PlayableTrack {
        id: "stage5c-track-1".to_string(),
        title: "Test".to_string(),
        artist: "Artist".to_string(),
        album: "Album".to_string(),
        album_id: "alb-1".to_string(),
        artist_id: "art-1".to_string(),
        duration_ms: 1000,
        file_format: "flac".to_string(),
    };

    let (u_orig, _, _) = resolve_platform_play_target_with_quality(
        "http://127.0.0.1:8080",
        "tok",
        &track,
        None,
        "original",
    );
    assert_eq!(
        u_orig,
        "http://127.0.0.1:8080/api/v1/stream/stage5c-track-1"
    );

    let (u_192, _, _) = resolve_platform_play_target_with_quality(
        "http://127.0.0.1:8080",
        "tok",
        &track,
        None,
        "mp3_192",
    );
    assert_eq!(
        u_192,
        "http://127.0.0.1:8080/api/v1/stream/stage5c-track-1?quality=mp3_192"
    );

    // Stage 5A permanent download must NEVER be replaced by streaming quality
    let dir = unique_temp_dir("perm_precedence");
    let local = dir.join("perm.flac");
    fs::write(&local, b"LOCAL_FLAC").unwrap();
    set_downloaded_track_path(&track.id, local.clone());
    let (u_perm, tok_perm, _) = resolve_platform_play_target_with_quality(
        "http://127.0.0.1:8080",
        "tok",
        &track,
        None,
        "mp3_128",
    );
    assert!(u_perm.starts_with("file://"));
    assert!(tok_perm.is_empty());
    remove_downloaded_track_path(&track.id);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn stream_cache_separates_quality_variants_and_preserves_entries_on_switch() {
    let dir = unique_temp_dir("variant_cache");
    let cache = Arc::new(StreamCache::with_limit(&dir, 8 * 1024 * 1024).unwrap());

    let orig_data = vec![b'O'; 300 * 1024];
    let mp3_192_data = vec![b'M'; 180 * 1024];
    let mp3_320_data = vec![b'H'; 240 * 1024];
    let (base_url, req_count, _rt) = spawn_variant_server(
        orig_data.clone(),
        mp3_192_data.clone(),
        mp3_320_data.clone(),
    );

    let tid = "track-variant-test";
    let key_orig = stream_cache_key(tid, "original");
    let key_192 = stream_cache_key(tid, "mp3_192");
    let key_320 = stream_cache_key(tid, "mp3_320");
    assert_ne!(key_orig, key_192);
    assert_ne!(key_192, key_320);

    // 1. Stream Original
    let s1 = open_stream_session_with(
        cache.clone(),
        &key_orig,
        &format!("{}/api/v1/stream/{}", base_url, tid),
        "tok",
        1,
    )
    .unwrap();
    let mut buf1 = vec![0u8; 4096];
    let n1 = stream_session_read_at(s1, 1, 0, &mut buf1).unwrap();
    assert_eq!(&buf1[..n1], &orig_data[..n1]);
    assert_eq!(
        stream_session_info(s1),
        Some(("original".to_string(), "flac".to_string()))
    );
    stream_session_close(s1);

    // 2. Switch to MP3 192 — must NOT reuse Original bytes
    let t_switch = Instant::now();
    let s2 = open_stream_session_with(
        cache.clone(),
        &key_192,
        &format!("{}/api/v1/stream/{}?quality=mp3_192", base_url, tid),
        "tok",
        2,
    )
    .unwrap();
    let mut buf2 = vec![0u8; 4096];
    let n2 = stream_session_read_at(s2, 2, 0, &mut buf2).unwrap();
    let switch_us = t_switch.elapsed().as_micros();
    assert_eq!(&buf2[..n2], &mp3_192_data[..n2]);
    assert_eq!(
        stream_session_info(s2),
        Some(("mp3_192".to_string(), "mp3".to_string()))
    );
    stream_session_close(s2);

    // 3. Switch to MP3 320 — must NOT reuse MP3 192 bytes
    let s3 = open_stream_session_with(
        cache.clone(),
        &key_320,
        &format!("{}/api/v1/stream/{}?quality=mp3_320", base_url, tid),
        "tok",
        3,
    )
    .unwrap();
    let mut buf3 = vec![0u8; 4096];
    let n3 = stream_session_read_at(s3, 3, 0, &mut buf3).unwrap();
    assert_eq!(&buf3[..n3], &mp3_320_data[..n3]);
    stream_session_close(s3);

    // 4. Switching back to Original must hit existing cached block 0 (0 extra HTTP requests)
    let reqs_before_return = req_count.load(Ordering::Relaxed);
    let s4 = open_stream_session_with(
        cache.clone(),
        &key_orig,
        &format!("{}/api/v1/stream/{}", base_url, tid),
        "tok",
        4,
    )
    .unwrap();
    let mut buf4 = vec![0u8; 4096];
    let n4 = stream_session_read_at(s4, 4, 0, &mut buf4).unwrap();
    assert_eq!(&buf4[..n4], &orig_data[..n4]);
    assert_eq!(req_count.load(Ordering::Relaxed), reqs_before_return);
    stream_session_close(s4);

    println!(
        "STAGE5C_SWITCH_BENCHMARK: switch_to_mp3_192_us={} reqs_before_return={} cache_bytes={}",
        switch_us,
        reqs_before_return,
        cache.stats().total_bytes
    );

    let _ = fs::remove_dir_all(dir);
}
