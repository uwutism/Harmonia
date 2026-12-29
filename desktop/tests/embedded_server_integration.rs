#![cfg(feature = "embedded-server")]

#[path = "../src/embedded_server.rs"]
mod embedded_server;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use embedded_server::EmbeddedServer;
use harmonia_shared::ApiClient;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "harmonia_embedded_test_{}_{}",
            label,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("local_addr").port()
}

fn set_test_env(data_dir: &Path, port: u16) {
    unsafe {
        std::env::set_var("HARMONIA_DATA_DIR", data_dir);
        std::env::set_var("HARMONIA_EMBEDDED_PORT", port.to_string());
        std::env::set_var("HARMONIA_EMBEDDED_DISCOVERY_PORT", "0");
    }
}

fn clear_test_env() {
    unsafe {
        std::env::remove_var("HARMONIA_DATA_DIR");
        std::env::remove_var("HARMONIA_EMBEDDED_PORT");
        std::env::remove_var("HARMONIA_EMBEDDED_DISCOVERY_PORT");
    }
}

fn write_test_wav(path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create music dir");
    }
    let sample_rate: u32 = 44100;
    let num_channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let num_samples: u32 = 4410; // 0.1s
    let data_size: u32 = num_samples * (num_channels as u32) * ((bits_per_sample / 8) as u32);
    let byte_rate: u32 = sample_rate * (num_channels as u32) * ((bits_per_sample / 8) as u32);
    let block_align: u16 = num_channels * (bits_per_sample / 8);

    let mut bytes = Vec::with_capacity(44 + data_size as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&num_channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&bits_per_sample.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_size.to_le_bytes());
    bytes.resize(44 + data_size as usize, 0u8);

    std::fs::write(path, bytes).expect("write test wav");
}

#[test]
fn embedded_server_isolated_startup_api_and_range_streaming() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDirGuard::new("startup_api_stream");
    let port = free_port();
    set_test_env(temp.path(), port);

    write_test_wav(&temp.path().join("music").join("tone.wav"));

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let srv = EmbeddedServer::start(&rt).expect("start embedded server");

    assert_eq!(srv.port(), port);
    assert_eq!(srv.local_url(), format!("http://127.0.0.1:{}", port));
    assert_eq!(srv.operator_token().len(), 64);
    assert!(temp.path().join("server.toml").exists());
    assert!(temp.path().join("harmonia.db").exists());
    assert!(temp.path().join("music").exists());
    assert!(temp.path().join("data").exists());
    assert!(temp.path().join("cache").exists());
    assert!(temp.path().join("logs").exists());

    let base_url = srv.local_url();
    let token = srv.operator_token().to_string();

    rt.block_on(async {
        let http = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("http client");

        // Verify /api/v1/health returns 200 OK
        let health_resp = http
            .get(format!("{}/api/v1/health", base_url))
            .send()
            .await
            .expect("health request");
        assert_eq!(health_resp.status(), reqwest::StatusCode::OK);

        // Local auto-connect with operator token
        let client = ApiClient::new(&base_url, &token);
        let _lib = client.library().await.expect("library info");
        let _ = client.scan().await.expect("scan");

        // Wait briefly for scan to index the WAV file if needed
        let mut tracks = client.tracks().await.expect("tracks");
        if tracks.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let _ = client.scan().await;
            tracks = client.tracks().await.expect("tracks retry");
        }
        assert!(
            !tracks.is_empty(),
            "expected at least 1 scanned WAV track in isolated library"
        );
        let track_id = tracks[0].id;

        // Playlist create / add / list
        let created = client
            .create_playlist("Embedded Test Playlist", Some("local"))
            .await
            .expect("create playlist");
        let _added = client
            .add_playlist_track(created.id, track_id)
            .await
            .expect("add track to playlist");

        let playlists = client.playlists().await.expect("list playlists");
        assert!(playlists.iter().any(|p| p.id == created.id));
        let pl_tracks = client
            .playlist_tracks(created.id)
            .await
            .expect("list playlist tracks");
        assert_eq!(pl_tracks.len(), 1);
        assert_eq!(pl_tracks[0].track_id, Some(track_id));

        // WAV HTTP 206 Range streaming
        let stream_resp = http
            .get(format!("{}/api/v1/stream/{}", base_url, track_id))
            .bearer_auth(&token)
            .header(reqwest::header::RANGE, "bytes=0-63")
            .send()
            .await
            .expect("range stream request");
        assert_eq!(stream_resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
        assert!(stream_resp
            .headers()
            .contains_key(reqwest::header::CONTENT_RANGE));
        let chunk = stream_resp.bytes().await.expect("stream bytes");
        assert_eq!(chunk.len(), 64);
        assert_eq!(&chunk[0..4], b"RIFF");
    });

    srv.shutdown(&rt);
    clear_test_env();
}

#[test]
fn embedded_server_port_in_use_fails_cleanly_and_releases_lock() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDirGuard::new("port_in_use");
    let occupied = TcpListener::bind("127.0.0.1:0").expect("bind occupied port");
    let occupied_port = occupied.local_addr().expect("local_addr").port();
    set_test_env(temp.path(), occupied_port);

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let err = match EmbeddedServer::start(&rt) {
        Ok(srv) => {
            srv.shutdown(&rt);
            panic!("expected startup failure when port is already bound");
        }
        Err(e) => e,
    };
    assert!(
        !err.is_empty(),
        "expected non-empty error message on port-in-use failure"
    );

    // Lock should have been released on startup failure; starting on a free port should now succeed
    drop(occupied);
    let free = free_port();
    set_test_env(temp.path(), free);
    let srv = EmbeddedServer::start(&rt).expect("start after port freed");
    srv.shutdown(&rt);
    clear_test_env();
}

#[test]
fn embedded_server_duplicate_instance_guard_and_graceful_shutdown_release() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDirGuard::new("dup_guard");
    let port = free_port();
    set_test_env(temp.path(), port);

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let srv = EmbeddedServer::start(&rt).expect("start first instance");

    // Second instance with the same data_dir must be rejected
    let dup_port = free_port();
    set_test_env(temp.path(), dup_port);
    let dup_err = match EmbeddedServer::start(&rt) {
        Ok(second) => {
            second.shutdown(&rt);
            panic!("expected duplicate-instance guard to reject second server on same data_dir");
        }
        Err(e) => e,
    };
    assert!(
        dup_err.contains("already running"),
        "unexpected duplicate-instance error: {}",
        dup_err
    );

    // Graceful shutdown must release both the lock and the port
    srv.shutdown(&rt);

    let rebind = TcpListener::bind(("127.0.0.1", port))
        .expect("port should be released after graceful shutdown");
    drop(rebind);

    set_test_env(temp.path(), port);
    let restarted = EmbeddedServer::start(&rt).expect("restart on same data_dir and port");
    assert_eq!(restarted.port(), port);
    restarted.shutdown(&rt);
    clear_test_env();
}

#[test]
fn embedded_server_tailscale_remote_access_pairing_and_isolation() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(ts_ip) = harmonia::netdiag::tailscale_ipv4() else {
        return;
    };

    let temp = TempDirGuard::new("tailscale");
    let port = free_port();
    set_test_env(temp.path(), port);
    unsafe {
        std::env::set_var("HARMONIA_EMBEDDED_REMOTE_HOST", &ts_ip);
    }

    let music_dir = temp.path().join("music");
    std::fs::create_dir_all(&music_dir).unwrap();
    write_test_wav(&music_dir.join("remote_sample.wav"));

    let rt = tokio::runtime::Runtime::new().unwrap();
    let srv = EmbeddedServer::start(&rt).expect("embedded server with tailscale remote bind");
    let local_url = srv.local_url();
    let remote_url = srv
        .remote_url()
        .expect("tailscale remote_url should be bound")
        .to_string();
    assert_eq!(local_url, format!("http://127.0.0.1:{port}"));
    assert_eq!(remote_url, format!("http://{ts_ip}:{port}"));

    rt.block_on(async {
        let http = reqwest::Client::new();

        // 1. Desktop localhost health works
        let local_health = http
            .get(format!("{local_url}/api/v1/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(local_health.status(), reqwest::StatusCode::OK);

        // 2. Tailscale remote health works; unauthenticated library is rejected (401)
        let remote_health = http
            .get(format!("{remote_url}/api/v1/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(remote_health.status(), reqwest::StatusCode::OK);

        let unauth_lib = http
            .get(format!("{remote_url}/api/v1/library"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_lib.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 3. Remote Android pairing request -> operator approve -> authenticated library & Range playback
        let desktop_client = ApiClient::new(&local_url, srv.operator_token());
        let session = desktop_client.create_pairing_session().await.unwrap();

        let remote_anon = ApiClient::new(&remote_url, "");
        let pair_req = harmonia_shared::PairingRequest {
            pairing_id: Some(session.pairing_id.clone()),
            device_name: "Test Android Phone".into(),
            device_type: Some("android".into()),
            public_key: "01".repeat(32),
            pairing_code: Some(session.pairing_code.clone()),
            client_capability: None,
            idempotency_key: Some(format!("idem-{}", harmonia_shared::Uuid::new_v4())),
        };
        let sub_res = remote_anon.submit_pairing_request(&pair_req).await.unwrap();
        let req_id = sub_res["id"]
            .as_str()
            .or_else(|| sub_res["request_id"].as_str())
            .expect("pairing response id")
            .to_string();

        let approved = desktop_client
            .approve_pairing_request(&req_id)
            .await
            .unwrap();
        assert!(!approved.delivery_capability.is_empty());

        // 4. Operator-authenticated library + HTTP 206 Range streaming over Tailscale URL
        let ts_op_client = ApiClient::new(&remote_url, srv.operator_token());
        let mut found_track = None;
        for _ in 0..20 {
            let tracks = ts_op_client.tracks().await.unwrap();
            if let Some(t) = tracks.into_iter().next() {
                found_track = Some(t);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let track = found_track.expect("fixture WAV should be indexed");
        let range_res = http
            .get(format!("{remote_url}/api/v1/stream/{}", track.id))
            .header("Authorization", format!("Bearer {}", srv.operator_token()))
            .header("Range", "bytes=0-127")
            .send()
            .await
            .unwrap();
        assert_eq!(range_res.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    });

    srv.shutdown(&rt);
    unsafe {
        std::env::remove_var("HARMONIA_EMBEDDED_REMOTE_HOST");
    }
    clear_test_env();

    // Both local and Tailscale ports are released after shutdown
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
    assert!(TcpListener::bind((ts_ip.as_str(), port)).is_ok());
}
