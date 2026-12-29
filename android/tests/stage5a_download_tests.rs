#![cfg(not(feature = "lite"))]

use harmonia_android::cache::LocalCache;
use harmonia_android::downloads::{DownloadManager, DownloadState};
use harmonia_android::playback::{
    is_local_file_target, resolve_platform_play_target, PlayableTrack,
};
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
        "harmonia_stage5a_{}_{}_{}",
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
        title: "Test Track".to_string(),
        artist: "Test Artist".to_string(),
        album: "Test Album".to_string(),
        album_id: "alb-1".to_string(),
        artist_id: "art-1".to_string(),
        duration_ms: 180_000,
        file_format: "flac".to_string(),
    }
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

async fn wait_for_terminal(
    mgr: &DownloadManager,
    track_id: &str,
) -> harmonia_android::downloads::DownloadRecord {
    for _ in 0..100 {
        if let Some(rec) = mgr.get_record(track_id) {
            if matches!(
                rec.state,
                DownloadState::Downloaded | DownloadState::Failed | DownloadState::Cancelled
            ) {
                return rec;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for download terminal state for {track_id}");
}

#[tokio::test]
async fn capabilities_fetch_parses_verified_profiles() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let req = read_http_request(&mut sock).await;
        assert!(req.contains("GET /api/v1/downloads/capabilities"));
        assert!(req
            .to_ascii_lowercase()
            .contains("authorization: bearer test-tok"));

        let body = r#"{"ffmpeg_available":true,"profiles":[{"id":"original","label":"Original","format":"source","bitrate_kbps":null},{"id":"mp3_320","label":"MP3 320 kbps","format":"mp3","bitrate_kbps":320}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        sock.write_all(resp.as_bytes()).await.unwrap();
    });

    let dir = unique_temp_dir("caps");
    let mgr = DownloadManager::open(&dir).unwrap();
    let caps = mgr
        .fetch_capabilities(&format!("http://{addr}"), "test-tok")
        .await
        .unwrap();
    assert!(caps.ffmpeg_available);
    assert_eq!(caps.profiles.len(), 2);
    assert_eq!(caps.profiles[1].id, "mp3_320");
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn range_206_resume_commits_atomically_and_resolves_local_playback() {
    let payload: Vec<u8> = (0..16_384).map(|i| (i % 251) as u8).collect();
    let total_len = payload.len() as u64;
    let seen_ranges = Arc::new(Mutex::new(Vec::<Option<u64>>::new()));
    let seen_clone = Arc::clone(&seen_ranges);
    let payload_clone = payload.clone();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        // First request: send only first 4096 bytes of 16384 to simulate interrupted stream
        // OR serve 206 when Range is present.
        for req_idx in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut sock).await;
            let range_start = extract_range_start(&req);
            seen_clone.lock().unwrap().push(range_start);

            if req_idx == 0 {
                // Advertise full Content-Length 16384 but close after 4096 bytes.
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nContent-Disposition: attachment; filename=\"song.flac\"\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    total_len
                );
                sock.write_all(hdr.as_bytes()).await.unwrap();
                sock.write_all(&payload_clone[..4096]).await.unwrap();
                let _ = sock.shutdown().await;
            } else {
                let start = range_start.unwrap_or(0) as usize;
                let slice = &payload_clone[start..];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/flac\r\nContent-Disposition: attachment; filename=\"song.flac\"\r\nETag: \"v1\"\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    start,
                    total_len - 1,
                    total_len,
                    slice.len()
                );
                sock.write_all(hdr.as_bytes()).await.unwrap();
                sock.write_all(slice).await.unwrap();
            }
        }
    });

    let dir = unique_temp_dir("resume_206");
    let mgr = DownloadManager::open(&dir).unwrap();
    let handle = tokio::runtime::Handle::current();
    let base_url = format!("http://{addr}");

    mgr.enqueue_download(
        &handle,
        base_url.clone(),
        "tok".to_string(),
        "trk-1".to_string(),
        "original".to_string(),
        Arc::new(|| {}),
    )
    .unwrap();

    let first = wait_for_terminal(&mgr, "trk-1").await;
    assert_eq!(first.state, DownloadState::Failed);
    assert_eq!(first.downloaded_bytes, 4096);

    // Retry should resume from byte 4096 via Range header.
    mgr.retry_download(
        &handle,
        base_url.clone(),
        "tok".to_string(),
        "trk-1".to_string(),
        None,
        Arc::new(|| {}),
    )
    .unwrap();

    let done = wait_for_terminal(&mgr, "trk-1").await;
    assert_eq!(done.state, DownloadState::Downloaded);
    assert_eq!(done.file_size, total_len);
    assert_eq!(done.format, "flac");
    assert_eq!(seen_ranges.lock().unwrap().as_slice(), &[None, Some(4096)]);

    let final_path = mgr.resolved_file_path("trk-1").unwrap();
    assert_eq!(fs::read(&final_path).unwrap(), payload);

    // Playback must resolve to file:// even when offline (empty base_url & token).
    let (play_url, play_tok, _) =
        resolve_platform_play_target("", "", &sample_track("trk-1"), None);
    assert!(is_local_file_target(&play_url));
    assert!(play_tok.is_empty());

    // LocalCache::clear_all() on app_cache_dir must NOT touch permanent downloads.
    let cache = LocalCache::open(&dir.join("cache"));
    cache.clear_all().unwrap();
    assert!(final_path.is_file());

    // remove_download deletes local file and unregisters playback path.
    mgr.remove_download("trk-1").unwrap();
    assert!(!final_path.exists());
    assert!(mgr.resolved_file_path("trk-1").is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn range_etag_mismatch_restarts_from_zero() {
    let new_payload = b"NEW-AUDIO-PAYLOAD-BYTES-1234567890".to_vec();
    let new_len = new_payload.len() as u64;
    let payload_clone = new_payload.clone();
    let req_count = Arc::new(AtomicUsize::new(0));
    let req_clone = Arc::clone(&req_count);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        for i in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _req = read_http_request(&mut sock).await;
            req_clone.fetch_add(1, Ordering::SeqCst);
            if i == 0 {
                // 206 with DIFFERENT ETag -> client must discard .part and restart from 0
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mpeg\r\nETag: \"v2\"\r\nContent-Range: bytes 5-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    new_len - 1,
                    new_len,
                    new_len - 5
                );
                sock.write_all(hdr.as_bytes()).await.unwrap();
                sock.write_all(&payload_clone[5..]).await.unwrap();
            } else {
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nETag: \"v2\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    new_len
                );
                sock.write_all(hdr.as_bytes()).await.unwrap();
                sock.write_all(&payload_clone).await.unwrap();
            }
        }
    });

    let dir = unique_temp_dir("etag_mismatch");
    let downloads_dir = dir.join("downloads");
    fs::create_dir_all(downloads_dir.join("files")).unwrap();
    fs::create_dir_all(downloads_dir.join("tmp")).unwrap();
    fs::write(downloads_dir.join("tmp/trk-2__mp3_192.part"), b"STALE").unwrap();
    fs::write(
        downloads_dir.join("index.json"),
        r#"{"records":{"trk-2":{"track_id":"trk-2","quality_id":"mp3_192","format":"mp3","bitrate_kbps":192,"file_name":"","file_size":0,"expected_size":100,"etag":"\"v1\"","downloaded_bytes":5,"state":"failed","error_message":"interrupted"}}}"#,
    )
    .unwrap();

    let mgr = DownloadManager::open(&dir).unwrap();
    let handle = tokio::runtime::Handle::current();
    mgr.retry_download(
        &handle,
        format!("http://{addr}"),
        "tok".to_string(),
        "trk-2".to_string(),
        None,
        Arc::new(|| {}),
    )
    .unwrap();

    let done = wait_for_terminal(&mgr, "trk-2").await;
    assert_eq!(done.state, DownloadState::Downloaded);
    assert_eq!(req_count.load(Ordering::SeqCst), 2);
    let final_path = mgr.resolved_file_path("trk-2").unwrap();
    assert_eq!(fs::read(&final_path).unwrap(), new_payload);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn server_501_surfaces_error_without_silent_fallback() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _req = read_http_request(&mut sock).await;
        let body = r#"{"error":"FFmpeg MP3 encoder unavailable on server"}"#;
        let resp = format!(
            "HTTP/1.1 501 Not Implemented\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        sock.write_all(resp.as_bytes()).await.unwrap();
    });

    let dir = unique_temp_dir("err_501");
    let mgr = DownloadManager::open(&dir).unwrap();
    let handle = tokio::runtime::Handle::current();
    mgr.enqueue_download(
        &handle,
        format!("http://{addr}"),
        "tok".to_string(),
        "trk-3".to_string(),
        "mp3_320".to_string(),
        Arc::new(|| {}),
    )
    .unwrap();

    let rec = wait_for_terminal(&mgr, "trk-3").await;
    assert_eq!(rec.state, DownloadState::Failed);
    assert_eq!(
        rec.error_message.as_deref(),
        Some("FFmpeg MP3 encoder unavailable on server")
    );
    assert!(mgr.resolved_file_path("trk-3").is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn startup_recovery_marks_interrupted_downloads_as_failed() {
    let dir = unique_temp_dir("recovery");
    let downloads_dir = dir.join("downloads");
    fs::create_dir_all(downloads_dir.join("files")).unwrap();
    fs::create_dir_all(downloads_dir.join("tmp")).unwrap();
    fs::write(downloads_dir.join("tmp/trk-4__original.part"), b"PARTIAL").unwrap();
    fs::write(
        downloads_dir.join("index.json"),
        r#"{"records":{"trk-4":{"track_id":"trk-4","quality_id":"original","format":"source","bitrate_kbps":null,"file_name":"","file_size":0,"expected_size":1000,"etag":null,"downloaded_bytes":7,"state":"downloading","error_message":null}}}"#,
    )
    .unwrap();

    let mgr = DownloadManager::open(&dir).unwrap();
    let rec = mgr.get_record("trk-4").unwrap();
    assert_eq!(rec.state, DownloadState::Failed);
    assert!(mgr.resolved_file_path("trk-4").is_none());
    let _ = fs::remove_dir_all(&dir);
}
