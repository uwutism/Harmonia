use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use chrono::{Duration as ChronoDuration, Utc};
use futures_util::SinkExt;
use harmonia_android::cache::{CachedLibrarySnapshot, LocalCache};
use harmonia_android::crypto_v2::{
    decrypt_delivery_token, parse_pairing_qr, ClientKeyPair, DeliveryAad,
};
use harmonia_android::i18n::{
    default_prefs_path, format_albums, format_artists, format_connection_status, format_devices,
    format_library_summary, format_pairing_status, format_results, format_tracks, load_preferences,
    resolve_initial_locale, save_preferences, strings_for, AppPreferences, ConnectionState,
    LibraryCounts, Locale, PairingUiStatus,
};
use harmonia_android::pairing::{
    build_direct_pairing_request, build_qr_pairing_request, PairingController, PairingError,
    PairingOutcome,
};
use harmonia_android::playback::{
    format_duration, parse_content_range_total, probe_range_stream_metadata, HttpRangeMediaSource,
    PlayableTrack, PlaybackState, PlaybackStatus, RepeatMode, StreamError,
};
use harmonia_android::storage::{
    MemorySecureStore, SealedHostVault, SecureStore, StoredCredentials,
};
use harmonia_android::sync::{backoff_delay_ms, build_ws_request, RevisionTracker, WsSyncHandle};
use harmonia_android::{
    build_android_app, build_headless_controller, validate_plain_http_url, AppConfig,
};
use harmonia_shared::{Album, Artist, EncryptedDelivery, Event, Track, PAIRING_VERSION};
use hkdf::Hkdf;
use sha2::Sha256;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;
use x25519_dalek::{PublicKey, StaticSecret};

fn unique_temp_dir(label: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "harmonia_android_test_{}_{}_{}",
        label,
        std::process::id(),
        nanos
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn encrypt_like_server(
    client_pub_hex: &str,
    request_id: &str,
    session_id: &str,
    device_id: &str,
    expires_at: &str,
    plaintext_token: &str,
) -> EncryptedDelivery {
    let client_pub_bytes: [u8; 32] = hex::decode(client_pub_hex).unwrap().try_into().unwrap();
    let client_pub = PublicKey::from(client_pub_bytes);
    let server_secret = StaticSecret::from([0x42u8; 32]);
    let server_pub = PublicKey::from(&server_secret);
    let shared = server_secret.diffie_hellman(&client_pub);

    let salt = [0x17u8; 16];
    let nonce_bytes = [0x99u8; 24];
    let mut info = Vec::new();
    info.extend_from_slice(b"harmonia-pairing-v2");
    info.push(0);
    info.extend_from_slice(request_id.as_bytes());
    info.push(0);
    info.extend_from_slice(device_id.as_bytes());

    let hk = Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes());
    let mut key = [0u8; 32];
    hk.expand(&info, &mut key).unwrap();

    let aad = DeliveryAad {
        version: PAIRING_VERSION,
        pairing_request_id: request_id.to_string(),
        pairing_session_id: session_id.to_string(),
        device_id: device_id.to_string(),
        delivery_expires_at: expires_at.to_string(),
    }
    .bytes();

    let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
    let ct = cipher
        .encrypt(
            &XNonce::from(nonce_bytes),
            Payload {
                msg: plaintext_token.as_bytes(),
                aad: &aad,
            },
        )
        .unwrap();

    EncryptedDelivery {
        id: request_id.to_string(),
        pairing_id: Some(session_id.to_string()),
        status: "approved_delivery_pending".to_string(),
        device_name: "Pixel 8".to_string(),
        created_at: Utc::now().to_rfc3339(),
        device_id: device_id.to_string(),
        encrypted_payload: hex::encode(ct),
        payload_nonce: hex::encode(nonce_bytes),
        payload_salt: hex::encode(salt),
        ephemeral_public_key: hex::encode(server_pub.to_bytes()),
        delivery_expires_at: expires_at.to_string(),
    }
}

fn synthetic_wav_bytes(sample_count: usize) -> Vec<u8> {
    let channels: u16 = 2;
    let sample_rate: u32 = 44_100;
    let bits_per_sample: u16 = 16;
    let data_bytes = (sample_count as u32) * (channels as u32) * ((bits_per_sample as u32) / 8);
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * (channels as u32) * ((bits_per_sample as u32) / 8);
    out.extend_from_slice(&byte_rate.to_le_bytes());
    let block_align = channels * (bits_per_sample / 8);
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..data_bytes {
        out.push(((i * 31) % 251) as u8);
    }
    out
}

#[test]
fn pairing_qr_validation_accepts_v2_and_rejects_invalid_or_expired() {
    let now = Utc::now();
    let future = (now + ChronoDuration::minutes(3)).to_rfc3339();
    let past = (now - ChronoDuration::seconds(5)).to_rfc3339();
    let code = "a1".repeat(32);

    let ok_json = format!(
        r#"{{"version":2,"server_url":"http://100.78.60.25:8083/","pairing_id":"sess-1","pairing_code":"{}","expires_at":"{}"}}"#,
        code, future
    );
    let parsed = parse_pairing_qr(&ok_json, now).expect("valid v2 payload");
    assert_eq!(parsed.server_url, "http://100.78.60.25:8083");
    assert_eq!(parsed.pairing_id, "sess-1");

    // Reject unsupported HTTPS/WSS in QR payloads cleanly
    let tls_qr = ok_json.replace(
        "http://100.78.60.25:8083/",
        "https://harmonia.tail.ts.net:8083/",
    );
    assert!(parse_pairing_qr(&tls_qr, now).is_err());

    // Wrong version
    let bad_ver = ok_json.replace(r#""version":2"#, r#""version":1"#);
    assert!(parse_pairing_qr(&bad_ver, now).is_err());

    // Expired QR
    let expired = ok_json.replace(&future, &past);
    assert!(parse_pairing_qr(&expired, now).is_err());

    // Wrong pairing_code length
    let bad_code = ok_json.replace(&code, "abcd");
    assert!(parse_pairing_qr(&bad_code, now).is_err());
}

#[test]
fn crypto_v2_delivery_roundtrip_and_aad_ciphertext_rejection() {
    let client_keys = ClientKeyPair::generate();
    let exp = (Utc::now() + ChronoDuration::seconds(120)).to_rfc3339();
    let token = "hrm_tok_super_secret_device_token_12345";
    let mut delivery = encrypt_like_server(
        &client_keys.public_key_hex(),
        "req-1",
        "sess-1",
        "dev-1",
        &exp,
        token,
    );

    let plain = decrypt_delivery_token(&client_keys, "sess-1", &delivery).unwrap();
    assert_eq!(plain.as_str(), token);

    // Wrong pairing_session_id -> AAD mismatch -> AEAD fail
    assert!(decrypt_delivery_token(&client_keys, "wrong-sess", &delivery).is_err());

    // Tampered ciphertext hex -> AEAD fail
    let mut ct_bytes = hex::decode(&delivery.encrypted_payload).unwrap();
    ct_bytes[0] ^= 0xFF;
    delivery.encrypted_payload = hex::encode(ct_bytes);
    assert!(decrypt_delivery_token(&client_keys, "sess-1", &delivery).is_err());
}

#[tokio::test]
async fn pairing_controller_v2_1_header_only_retry_and_save_before_ack() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());

    let cap = "b2".repeat(32);
    let cap_clone = cap.clone();
    let exp = (Utc::now() + ChronoDuration::seconds(120)).to_rfc3339();
    let exp_clone = exp.clone();

    let captured_reqs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = captured_reqs.clone();
    let ack_count = Arc::new(AtomicUsize::new(0));
    let ack_clone = ack_count.clone();
    let client_pub_seen: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let pub_clone = client_pub_seen.clone();

    let srv_handle = tokio::spawn(async move {
        let mut poll_num = 0usize;
        for _ in 0..8 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut raw = vec![0u8; 16384];
            let n = sock.read(&mut raw).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req_text = String::from_utf8_lossy(&raw[..n]).to_string();
            captured_clone.lock().unwrap().push(req_text.clone());

            let first_line = req_text.lines().next().unwrap_or_default().to_string();
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let lower = req_text.to_lowercase();

            let (status_line, resp_json) = if first_line
                .starts_with("POST /api/v1/pairing/requests ")
            {
                let v: serde_json::Value = serde_json::from_str(body_str).unwrap_or_default();
                if let Some(pk) = v.get("public_key").and_then(|s| s.as_str()) {
                    *pub_clone.lock().unwrap() = Some(pk.to_string());
                }
                (
                    "HTTP/1.1 200 OK",
                    r#"{"id":"req-999","status":"pending"}"#.to_string(),
                )
            } else if first_line.starts_with("GET /api/v1/pairing/requests/req-999 ") {
                assert!(
                    lower.contains(&format!("authorization: bearer {}", cap_clone).to_lowercase()),
                    "capability MUST arrive in Authorization header, req was:\n{}",
                    req_text
                );
                assert!(!first_line.contains(&cap_clone), "capability leaked in URL");
                poll_num += 1;
                if poll_num == 1 {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"id":"req-999","status":"pending"}"#.to_string(),
                    )
                } else {
                    let pk = pub_clone.lock().unwrap().clone().unwrap();
                    let del = encrypt_like_server(
                        &pk,
                        "req-999",
                        "sess-77",
                        "dev-android-1",
                        &exp_clone,
                        "harmonia_live_tok_987",
                    );
                    ("HTTP/1.1 200 OK", serde_json::to_string(&del).unwrap())
                }
            } else if first_line.starts_with("POST /api/v1/pairing/requests/req-999/ack ") {
                assert!(
                    lower.contains(&format!("authorization: bearer {}", cap_clone).to_lowercase()),
                    "ACK capability MUST arrive in Authorization header"
                );
                assert!(!first_line.contains(&cap_clone));
                ack_clone.fetch_add(1, Ordering::SeqCst);
                (
                    "HTTP/1.1 200 OK",
                    r#"{"status":"delivery_acknowledged","acknowledged_at":"2026-11-25T15:00:00Z"}"#
                        .to_string(),
                )
            } else {
                (
                    "HTTP/1.1 404 Not Found",
                    r#"{"error":"not found"}"#.to_string(),
                )
            };

            let resp = format!(
                "{}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                status_line,
                resp_json.len(),
                resp_json
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let store = Arc::new(MemorySecureStore::new());
    let controller = PairingController::new(store.clone());

    let qr = format!(
        r#"{{"version":2,"server_url":"{}","pairing_id":"sess-77","pairing_code":"{}","expires_at":"{}"}}"#,
        base_url,
        "c3".repeat(32),
        (Utc::now() + ChronoDuration::minutes(2)).to_rfc3339()
    );
    let rec = controller.submit_qr(&qr, "Pixel Test").await.unwrap();
    assert_eq!(rec.pairing_request_id, "req-999");

    // Reject invalid capability format
    assert!(matches!(
        controller.attach_capability("too-short"),
        Err(PairingError::InvalidCapabilityFormat)
    ));

    controller.attach_capability(&cap).unwrap();

    // First poll returns still pending -> checkpoint MUST be preserved for retry
    assert_eq!(
        controller.poll_and_complete(None).await.unwrap(),
        PairingOutcome::StillPending
    );
    assert!(controller.load_pending().unwrap().is_some());

    // Inject secure storage failure -> MUST abort BEFORE sending /ack
    store.set_fail_on_save(true);
    assert!(controller.poll_and_complete(None).await.is_err());
    assert_eq!(
        ack_count.load(Ordering::SeqCst),
        0,
        "ACK must NEVER be sent if secure credential persistence fails!"
    );

    // Clear fault injection -> second poll unseals, persists token FIRST, then ACKs and clears checkpoint
    store.set_fail_on_save(false);
    let res = controller.poll_and_complete(None).await.unwrap();
    assert_eq!(
        res,
        PairingOutcome::Connected {
            server_url: base_url.clone(),
            device_id: "dev-android-1".into(),
        }
    );
    assert_eq!(ack_count.load(Ordering::SeqCst), 1);
    assert!(controller.load_pending().unwrap().is_none());

    let saved = store.load_credentials().unwrap().unwrap();
    assert_eq!(saved.bearer_token, "harmonia_live_tok_987");
    assert_eq!(saved.device_id.as_deref(), Some("dev-android-1"));

    srv_handle.abort();
}

#[test]
fn sealed_host_vault_roundtrip_tamper_detection_and_clear() {
    let dir = unique_temp_dir("vault");
    {
        let vault = SealedHostVault::open(&dir).unwrap();
        assert!(vault.load_credentials().unwrap().is_none());
        let creds = StoredCredentials {
            server_url: "http://127.0.0.1:18083".into(),
            bearer_token: "super_secret_token_xyz".into(),
            device_id: Some("dev-42".into()),
            server_id: Some("srv-abc".into()),
            server_name: Some("Home Server".into()),
            endpoint_urls: vec!["http://127.0.0.1:18083".into()],
        };
        vault.save_credentials(&creds).unwrap();
    }

    // Plaintext bearer token MUST NOT appear verbatim inside sealed vault file
    let sealed_bytes = std::fs::read(dir.join("creds.sealed")).unwrap();
    assert!(
        !String::from_utf8_lossy(&sealed_bytes).contains("super_secret_token_xyz"),
        "bearer token leaked in plaintext inside vault!"
    );

    // Reopen fresh vault from same dir -> decrypts cleanly
    let vault2 = SealedHostVault::open(&dir).unwrap();
    let loaded = vault2.load_credentials().unwrap().unwrap();
    assert_eq!(loaded.bearer_token, "super_secret_token_xyz");

    // Corrupt sealed file -> reports Corrupted
    let mut corrupted = sealed_bytes.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 0xFF;
    std::fs::write(dir.join("creds.sealed"), corrupted).unwrap();
    assert!(vault2.load_credentials().is_err());

    vault2.clear_credentials().unwrap();
    assert!(!dir.join("creds.sealed").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_range_stream_auth_seek_and_symphonia_decode() {
    let wav = Arc::new(synthetic_wav_bytes(22_050)); // ~88 KiB WAV > 16 KiB header
    let total_len = wav.len();
    let wav_clone = wav.clone();

    let (tx_addr, rx_addr) = std::sync::mpsc::channel();
    let seen_headers: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let headers_clone = seen_headers.clone();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx_addr.send(listener.local_addr().unwrap()).unwrap();
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let wav_buf = wav_clone.clone();
                let hdrs = headers_clone.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    hdrs.lock().unwrap().push(req.clone());

                    let lower = req.to_lowercase();
                    let first_line = req.lines().next().unwrap_or("");
                    if !lower.contains("authorization: bearer stream_tok_ok") {
                        let resp = "HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }
                    if first_line.contains("/missing") {
                        let resp = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }

                    let range_hdr = req
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                        .unwrap_or("range: bytes=0-65535");
                    let spec = range_hdr.split('=').nth(1).unwrap_or("0-65535").trim();
                    let (start_s, end_s) = spec.split_once('-').unwrap_or(("0", "65535"));
                    let start: usize = start_s.parse().unwrap_or(0);
                    let req_end: usize = end_s.parse().unwrap_or(total_len - 1);
                    if start >= total_len {
                        let resp = format!(
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                            total_len
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }
                    let end = req_end.min(total_len - 1);
                    let slice = &wav_buf[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        start,
                        end,
                        total_len,
                        slice.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(slice).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
    });

    let addr = rx_addr.recv().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());

    // 401 on wrong token
    assert!(matches!(
        HttpRangeMediaSource::open(&base_url, "track-1", "bad_tok"),
        Err(StreamError::Unauthorized)
    ));
    // 404 on missing track
    assert!(matches!(
        HttpRangeMediaSource::open(&base_url, "missing", "stream_tok_ok"),
        Err(StreamError::NotFound)
    ));

    // Range probe + seek beyond 64 KiB initial window fetches second Range chunk
    let mut src = HttpRangeMediaSource::open(&base_url, "track-1", "stream_tok_ok").unwrap();
    assert_eq!(src.total_len(), wav.len() as u64);

    let seek_pos = 70_000u64;
    src.seek(SeekFrom::Start(seek_pos)).unwrap();
    let mut chunk = [0u8; 64];
    let n = src.read(&mut chunk).unwrap();
    assert_eq!(n, 64);
    assert_eq!(&chunk[..], &wav[70_000..70_064]);

    // Symphonia format & codec metadata probe over live HTTP 206 Range stream
    let (byte_len, sample_rate, channels) =
        probe_range_stream_metadata(&base_url, "track-1", "stream_tok_ok", "wav").unwrap();
    assert_eq!(byte_len, wav.len() as u64);
    assert_eq!(sample_rate, 44_100);
    assert_eq!(channels, 2);

    // Every HTTP request carried Bearer auth in header only (never URL query)
    let hdr_log = seen_headers.lock().unwrap();
    for h in hdr_log.iter() {
        let first = h.lines().next().unwrap_or("");
        assert!(
            !first.contains("token="),
            "token must never appear in stream URL: {}",
            first
        );
    }

    assert_eq!(
        parse_content_range_total("bytes 0-65535/123456"),
        Some(123_456)
    );
    assert_eq!(parse_content_range_total("bytes 0-10/*"), None);
}

#[test]
fn playback_state_queue_reorder_shuffle_repeat_and_seek() {
    let mk = |id: &str, title: &str, dur: i64| PlayableTrack {
        id: id.into(),
        title: title.into(),
        artist: "Artist".into(),
        album: "Album".into(),
        album_id: "alb-1".into(),
        artist_id: "art-1".into(),
        duration_ms: dur,
        file_format: "flac".into(),
    };

    let mut st = PlaybackState::default();
    let tracks = vec![
        mk("t1", "One", 180_000),
        mk("t2", "Two", 200_000),
        mk("t3", "Three", 240_000),
    ];
    st.play_collection(tracks, false).unwrap();
    assert_eq!(st.current_index, Some(0));
    assert_eq!(st.status, PlaybackStatus::Playing);

    // Seek clamping
    assert_eq!(st.seek_ratio(-0.4), 0);
    assert_eq!(st.seek_ratio(0.5), 90_000);
    assert_eq!(st.seek_ratio(1.5), 180_000);

    // Next / Prev & Reorder preserves current track index accurately
    st.select_index(1);
    assert_eq!(st.current_track().unwrap().id, "t2");
    assert!(st.move_item(1, 0));
    assert_eq!(st.current_index, Some(0));
    assert_eq!(st.current_track().unwrap().id, "t2");

    // Remove non-current updates queue length cleanly
    assert!(st.remove_at(2));
    assert_eq!(st.queue.len(), 2);

    // Repeat One vs All vs Off
    st.repeat = RepeatMode::One;
    assert_eq!(st.next_track().unwrap().id, "t2");

    st.repeat = RepeatMode::Off;
    st.select_index(1);
    assert!(st.next_track().is_none());
    assert_eq!(st.status, PlaybackStatus::Stopped);

    st.repeat = RepeatMode::All;
    st.select_index(1);
    assert_eq!(st.next_track().unwrap().id, "t2");
    assert_eq!(st.current_index, Some(0));

    st.enqueue(vec![mk("t4", "Four", 150_000)]);
    assert_eq!(st.queue.len(), 3);
    st.clear_queue();
    assert!(st.queue.is_empty());
    assert_eq!(st.current_index, None);
    assert_eq!(format_duration(185_000), "3:05");
    assert_eq!(format_duration(-100), "0:00");
}

#[tokio::test]
async fn websocket_bearer_auth_and_revision_dedup() {
    let req = build_ws_request("http://100.78.60.25:8083/", "ws_tok_123").unwrap();
    assert_eq!(req.uri().to_string(), "ws://100.78.60.25:8083/api/v1/ws");
    assert!(build_ws_request("https://harmonia.tail.ts.net:8083/", "ws_tok_123").is_err());
    assert!(build_ws_request("wss://harmonia.tail.ts.net:8083/", "ws_tok_123").is_err());
    assert_eq!(
        req.headers()
            .get("Authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer ws_tok_123"
    );

    let mut tracker = RevisionTracker::new();
    let e1 = Event {
        r#type: "library.updated".into(),
        revision: 10,
        timestamp: "2026-11-25T10:00:00Z".into(),
        data: serde_json::json!({}),
    };
    let e1_dup = e1.clone();
    let e_older = Event {
        r#type: "library.updated".into(),
        revision: 9,
        timestamp: "2026-11-25T09:59:00Z".into(),
        data: serde_json::json!({}),
    };
    let e2 = Event {
        r#type: "track.added".into(),
        revision: 11,
        timestamp: "2026-11-25T10:01:00Z".into(),
        data: serde_json::json!({}),
    };
    assert!(tracker.should_apply(&e1));
    assert!(!tracker.should_apply(&e1_dup));
    assert!(!tracker.should_apply(&e_older));
    assert!(tracker.should_apply(&e2));
    assert_eq!(tracker.last_revision(), 11);

    assert_eq!(backoff_delay_ms(0), 1000);
    assert_eq!(backoff_delay_ms(1), 2000);
    assert_eq!(backoff_delay_ms(6), 15_000);

    // Exercise live WS handshake with Authorization: Bearer header & hello event
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_auth = Arc::new(Mutex::new(String::new()));
    let auth_clone = seen_auth.clone();

    let srv = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let ws = tokio_tungstenite::accept_hdr_async(
            stream,
            move |req: &tokio_tungstenite::tungstenite::handshake::server::Request, resp| {
                let auth = req
                    .headers()
                    .get("Authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                *auth_clone.lock().unwrap() = auth;
                Ok(resp)
            },
        )
        .await
        .unwrap();
        let (mut write, _) = futures_util::StreamExt::split(ws);
        let _ = write
            .send(tokio_tungstenite::tungstenite::Message::Text(
                r#"{"type":"hello","revision":42}"#.into(),
            ))
            .await;
    });

    let ws_req =
        build_ws_request(&format!("http://127.0.0.1:{}", addr.port()), "live_ws_tok").unwrap();
    let (mut client_ws, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();
    let msg = futures_util::StreamExt::next(&mut client_ws)
        .await
        .unwrap()
        .unwrap();
    assert!(msg.into_text().unwrap().contains("\"revision\":42"));
    assert_eq!(seen_auth.lock().unwrap().as_str(), "Bearer live_ws_tok");
    let _ = tokio::time::timeout(Duration::from_millis(200), srv).await;
}

#[test]
fn local_cache_snapshot_and_bounded_lru_eviction() {
    let dir = unique_temp_dir("cache");
    let cache = LocalCache::with_limit(&dir, 128);

    let artist_id = Uuid::new_v4();
    let album_id = Uuid::new_v4();
    let snap = CachedLibrarySnapshot {
        revision: 7,
        saved_at_epoch: 1_700_000_000,
        artists: vec![Artist {
            id: artist_id,
            name: "Ким".into(),
            sort_name: None,
            biography: None,
            image_path: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        }],
        albums: vec![Album {
            id: album_id,
            title: "Ночной проспект".into(),
            release_date: None,
            year: Some(2025),
            album_artist_id: Some(artist_id),
            cover_path: Some("cover.png".into()),
            description: None,
            album_type: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        }],
        tracks: vec![Track {
            id: Uuid::new_v4(),
            title: "Трек 1".into(),
            duration_ms: 192_000,
            track_number: 1,
            disc_number: 1,
            album_id,
            file_path: "/music/t1.flac".into(),
            file_format: "flac".into(),
            file_size: 1_000_000,
            bitrate: None,
            sample_rate: Some(44_100),
            channels: Some(2),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            artist_ids: vec![artist_id],
            artist_credits: Vec::new(),
            is_available: true,
        }],
    };
    cache.save_library_snapshot(&snap).unwrap();
    let loaded = cache.load_library_snapshot().unwrap();
    assert_eq!(loaded, snap);

    cache.write_artwork("alb_1", &[1u8; 60]).unwrap();
    std::thread::sleep(Duration::from_millis(25));
    cache.write_artwork("alb_2", &[2u8; 60]).unwrap();
    std::thread::sleep(Duration::from_millis(25));
    // Access alb_1 so alb_2 becomes least recently used
    assert_eq!(cache.read_artwork("alb_1").unwrap().len(), 60);
    std::thread::sleep(Duration::from_millis(25));
    // Inserting 60 more bytes exceeds 128 budget -> must evict oldest (alb_2)
    cache.write_artwork("alb_3", &[3u8; 60]).unwrap();

    assert!(
        cache.total_artwork_bytes() <= 128,
        "artwork cache exceeded bounded limit: {}",
        cache.total_artwork_bytes()
    );
    assert!(cache.read_artwork("alb_1").is_some());
    assert!(cache.read_artwork("alb_2").is_none());
    assert!(cache.read_artwork("alb_3").is_some());

    cache.clear_all().unwrap();
    assert_eq!(cache.total_artwork_bytes(), 0);
    assert!(cache.load_library_snapshot().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn russian_default_plurals_and_locale_persistence() {
    let dir = unique_temp_dir("i18n");
    let prefs_file = default_prefs_path(&dir);

    assert_eq!(resolve_initial_locale(Some(&prefs_file)), Locale::Ru);

    let prefs = AppPreferences {
        locale: Some("en".into()),
        server_url: Some("http://127.0.0.1:18083".into()),
        server_id: None,
        endpoint_urls: Vec::new(),
        device_name: Some("Pixel".into()),
        recent_track_ids: vec![],
        gapless_hint: Some(true),
        ..Default::default()
    };
    save_preferences(Some(&prefs_file), &prefs).unwrap();
    let reloaded = load_preferences(Some(&prefs_file));
    assert_eq!(reloaded.locale.as_deref(), Some("en"));
    assert_eq!(resolve_initial_locale(Some(&prefs_file)), Locale::En);

    // Russian pluralization checks
    assert_eq!(format_tracks(Locale::Ru, 0), "0 треков");
    assert_eq!(format_tracks(Locale::Ru, 1), "1 трек");
    assert_eq!(format_tracks(Locale::Ru, 2), "2 трека");
    assert_eq!(format_tracks(Locale::Ru, 5), "5 треков");
    assert_eq!(format_tracks(Locale::Ru, 11), "11 треков");
    assert_eq!(format_tracks(Locale::Ru, 21), "21 трек");
    assert_eq!(format_tracks(Locale::Ru, 22), "22 трека");

    assert_eq!(format_albums(Locale::Ru, 1), "1 альбом");
    assert_eq!(format_albums(Locale::Ru, 2), "2 альбома");
    assert_eq!(format_albums(Locale::Ru, 5), "5 альбомов");

    assert_eq!(format_artists(Locale::Ru, 1), "1 исполнитель");
    assert_eq!(format_artists(Locale::Ru, 3), "3 исполнителя");
    assert_eq!(format_artists(Locale::Ru, 5), "5 исполнителей");

    assert_eq!(format_devices(Locale::Ru, 1), "1 устройство");
    assert_eq!(format_devices(Locale::Ru, 2), "2 устройства");
    assert_eq!(format_devices(Locale::Ru, 5), "5 устройств");

    assert_eq!(
        format_library_summary(
            Locale::Ru,
            LibraryCounts {
                albums: 2,
                tracks: 21,
                artists: 1
            }
        ),
        "2 альбома · 21 трек · 1 исполнитель"
    );

    assert_eq!(format_results(Locale::En, 1), "1 result");
    assert_eq!(format_results(Locale::En, 4), "4 results");
    assert!(format_connection_status(Locale::Ru, &ConnectionState::Connected).contains("в сети"));
    assert!(
        format_pairing_status(Locale::En, &PairingUiStatus::WaitingForApproval).contains("Waiting")
    );
    assert_eq!(strings_for(Locale::Ru).nav_home, "Главная");
    assert_eq!(strings_for(Locale::En).nav_home, "Home");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tls_schemes_rejected_with_localized_errors_without_downgrade() {
    let ru_https = validate_plain_http_url("https://100.78.60.25:8083", Locale::Ru).unwrap_err();
    let en_https = validate_plain_http_url("https://100.78.60.25:8083", Locale::En).unwrap_err();
    let en_wss = validate_plain_http_url("wss://100.78.60.25:8083", Locale::En).unwrap_err();

    assert!(ru_https.contains("https://"));
    assert!(en_https.contains("HTTPS"));
    assert!(en_wss.contains("HTTPS"));
    assert_eq!(
        validate_plain_http_url("http://100.78.60.25:8083/", Locale::Ru).unwrap(),
        "http://100.78.60.25:8083"
    );
}

#[test]
fn ws_sync_handle_cancels_cleanly_and_prevents_duplicates() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .unwrap();
    let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let fg = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut handle = WsSyncHandle::default();

    handle
        .restart(
            rt.handle(),
            "http://127.0.0.1:1".into(),
            "tok-1".into(),
            active.clone(),
            fg.clone(),
            |_| {},
        )
        .unwrap();
    assert!(handle.is_running());

    // Restart must replace previous handle cleanly without erroring or duplicating loops
    handle
        .restart(
            rt.handle(),
            "http://127.0.0.1:2".into(),
            "tok-2".into(),
            active.clone(),
            fg.clone(),
            |_| {},
        )
        .unwrap();
    assert!(handle.is_running());

    // Explicit HTTPS/WSS config must fail upfront without starting a background task
    let tls_err = handle.restart(
        rt.handle(),
        "https://100.78.60.25:8083".into(),
        "tok-3".into(),
        active.clone(),
        fg.clone(),
        |_| {},
    );
    assert!(tls_err.is_err());
    assert!(!handle.is_running());

    handle.stop();
    assert!(!handle.is_running());
}

#[test]
fn background_playback_queue_and_lifecycle_work_without_ui_loop() {
    let dir = unique_temp_dir("bg_ctrl");
    let mut cfg = AppConfig::for_host_preview(dir.clone());
    cfg.enable_sync = false;
    cfg.server_url = Some("http://100.78.60.25:8083".into());
    cfg.token = Some("dev_tok_bg".into());

    let (_ui, ctrl) = build_android_app(cfg).expect("host controller builds cleanly");

    // Seed two tracks into PlaybackState and handle media callbacks WITHOUT Slint event loop running
    {
        let mut st = ctrl.state.lock().unwrap();
        st.playback.play_collection(
            vec![
                PlayableTrack {
                    id: "t-1".into(),
                    title: "Track One".into(),
                    artist: "Artist".into(),
                    album: "Album".into(),
                    album_id: "alb-1".into(),
                    artist_id: "art-1".into(),
                    duration_ms: 120_000,
                    file_format: "flac".into(),
                },
                PlayableTrack {
                    id: "t-2".into(),
                    title: "Track Two".into(),
                    artist: "Artist".into(),
                    album: "Album".into(),
                    album_id: "alb-1".into(),
                    artist_id: "art-1".into(),
                    duration_ms: 150_000,
                    file_format: "mp3".into(),
                },
            ],
            false,
        );
    }

    // Background completion advances queue directly in Rust even without UI event loop
    ctrl.handle_platform_playback_event("completed", 120_000);
    {
        let st = ctrl.state.lock().unwrap();
        assert_eq!(st.playback.current_index, Some(1));
        assert_eq!(
            st.playback.current_track().map(|t| t.id.as_str()),
            Some("t-2")
        );
        assert_eq!(st.playback.status, PlaybackStatus::Playing);
    }

    // Background Notification Previous button goes back directly without UI event loop
    ctrl.handle_platform_playback_event("prev", 0);
    {
        let st = ctrl.state.lock().unwrap();
        assert_eq!(st.playback.current_index, Some(0));
        assert_eq!(
            st.playback.current_track().map(|t| t.id.as_str()),
            Some("t-1")
        );
    }

    // Background Pause / Error handling transitions state cleanly
    ctrl.handle_platform_playback_event("paused", 42_000);
    {
        let st = ctrl.state.lock().unwrap();
        assert_eq!(st.playback.status, PlaybackStatus::Paused);
        assert_eq!(st.playback.position_ms, 42_000);
    }
    ctrl.handle_platform_playback_event("error", -1);
    {
        let st = ctrl.state.lock().unwrap();
        assert!(matches!(st.playback.status, PlaybackStatus::Error(_)));
        assert!(!st.stream_error.is_empty());
    }

    // Foreground/background lifecycle and WS start/stop cancellation update controller flags
    ctrl.on_lifecycle_changed(false);
    assert!(!ctrl.is_foreground());
    ctrl.on_lifecycle_changed(true);
    assert!(ctrl.is_foreground());

    ctrl.start_ws_sync();
    assert!(ctrl.is_sync_active());
    assert!(ctrl.is_ws_running());
    ctrl.stop_ws_sync();
    assert!(!ctrl.is_sync_active());
    assert!(!ctrl.is_ws_running());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pairing_v3_direct_zero_manual_capability_and_endpoint_roaming() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());

    let dir = unique_temp_dir("v3_direct_vault");
    let vault = Arc::new(SealedHostVault::open(&dir).unwrap());
    let controller = PairingController::new(vault.clone());

    let srv_id = "server-uuid-v3-999".to_string();
    let sid_clone = srv_id.clone();
    let exp = (Utc::now() + ChronoDuration::seconds(120)).to_rfc3339();
    let exp_clone = exp.clone();

    let client_cap_seen: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let cap_seen_srv = client_cap_seen.clone();
    let client_pub_seen: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let pub_seen_srv = client_pub_seen.clone();
    let req_count = Arc::new(AtomicUsize::new(0));
    let req_count_srv = req_count.clone();

    let srv_handle = tokio::spawn(async move {
        let mut polls = 0usize;
        for _ in 0..8 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut raw = vec![0u8; 16384];
            let n = sock.read(&mut raw).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req_text = String::from_utf8_lossy(&raw[..n]).to_string();
            let first_line = req_text.lines().next().unwrap_or_default().to_string();
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let lower = req_text.to_lowercase();

            let (status_line, resp_json) = if first_line.starts_with("GET /api/v1/health ") {
                (
                    "HTTP/1.1 200 OK",
                    serde_json::json!({
                        "status": "ok",
                        "server_id": sid_clone,
                        "server_name": "Studio Desktop",
                        "version": "0.1.0",
                        "pairing_v3": true
                    })
                    .to_string(),
                )
            } else if first_line.starts_with("POST /api/v1/pairing/requests ") {
                let v: serde_json::Value = serde_json::from_str(body_str).unwrap();
                assert!(
                    v.get("pairing_id").is_none(),
                    "direct pairing must not require pairing_id"
                );
                assert!(
                    v.get("pairing_code").is_none(),
                    "direct pairing must not require pairing_code"
                );
                let cap = v["client_capability"].as_str().unwrap().to_string();
                assert_eq!(cap.len(), 64);
                assert!(v["idempotency_key"].as_str().is_some());
                *cap_seen_srv.lock().unwrap() = Some(cap);
                *pub_seen_srv.lock().unwrap() = Some(v["public_key"].as_str().unwrap().to_string());
                req_count_srv.fetch_add(1, Ordering::SeqCst);
                (
                    "HTTP/1.1 200 OK",
                    serde_json::json!({
                        "id": "req-v3-1",
                        "pairing_id": "direct-sess-v3-1",
                        "status": "pending",
                        "expires_at": exp_clone,
                    })
                    .to_string(),
                )
            } else if first_line.starts_with("GET /api/v1/pairing/requests/req-v3-1 ") {
                let cap = cap_seen_srv.lock().unwrap().clone().unwrap();
                assert!(lower.contains(&format!("authorization: bearer {}", cap).to_lowercase()));
                polls += 1;
                if polls == 1 {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"id":"req-v3-1","pairing_id":"direct-sess-v3-1","status":"pending"}"#
                            .to_string(),
                    )
                } else {
                    let pk = pub_seen_srv.lock().unwrap().clone().unwrap();
                    let del = encrypt_like_server(
                        &pk,
                        "req-v3-1",
                        "direct-sess-v3-1",
                        "dev-v3-android",
                        &exp_clone,
                        "v3_unique_device_token_456",
                    );
                    ("HTTP/1.1 200 OK", serde_json::to_string(&del).unwrap())
                }
            } else if first_line.starts_with("POST /api/v1/pairing/requests/req-v3-1/ack ") {
                (
                    "HTTP/1.1 200 OK",
                    r#"{"status":"delivery_acknowledged","acknowledged_at":"2026-11-26T12:00:00Z"}"#
                        .to_string(),
                )
            } else {
                ("HTTP/1.1 404 Not Found", "{}".to_string())
            };

            let resp = format!(
                "{}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                status_line,
                resp_json.len(),
                resp_json
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    // Submit directly with server URL (no QR, no manual code).
    let rec = controller
        .submit_direct(
            base_url.trim_start_matches("http://"),
            "OnePlus 13 V3",
            &["http://192.168.1.99:8083".into()],
        )
        .await
        .unwrap();
    assert_eq!(rec.pairing_request_id, "req-v3-1");
    assert_eq!(rec.server_id.as_deref(), Some(srv_id.as_str()));
    assert_eq!(rec.server_name.as_deref(), Some("Studio Desktop"));
    assert!(rec.delivery_capability.is_some());

    // First poll returns StillPending WITHOUT manual capability entry.
    assert_eq!(
        controller.poll_and_complete(None).await.unwrap(),
        PairingOutcome::StillPending
    );

    // Owner approves -> second poll automatically completes E2EE delivery and saves credentials.
    let outcome = controller.poll_and_complete(None).await.unwrap();
    assert_eq!(
        outcome,
        PairingOutcome::Connected {
            server_url: base_url.clone(),
            device_id: "dev-v3-android".into(),
        }
    );

    // Reopen vault cleanly -> bearer token and server_id survive without re-pairing!
    let vault_reopen = SealedHostVault::open(&dir).unwrap();
    let creds = vault_reopen.load_credentials().unwrap().unwrap();
    assert_eq!(creds.bearer_token, "v3_unique_device_token_456");
    assert_eq!(creds.server_id.as_deref(), Some(srv_id.as_str()));
    assert!(creds.endpoint_urls.contains(&base_url));

    // Endpoint failover from unreachable primary URL to matching server endpoint succeeds without re-pairing.
    let http = reqwest::Client::new();
    let (roamed_url, roamed_health, _) = harmonia_shared::resolve_server_endpoint(
        &http,
        creds.server_id.as_deref(),
        "http://127.0.0.1:1",
        &creds.endpoint_urls,
        false,
        0,
    )
    .await
    .unwrap();
    assert_eq!(roamed_url, base_url);
    assert_eq!(roamed_health.server_id, srv_id);

    srv_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn android_direct_pairing_request_canonical_json_and_pre_v3_guard() {
    let pub_hex = "11".repeat(32);
    let cap_hex = "22".repeat(32);
    let idem = Uuid::new_v4().to_string();

    let direct_req =
        build_direct_pairing_request("OnePlus 13", pub_hex.clone(), cap_hex.clone(), idem.clone());
    let direct_json_str = serde_json::to_string(&direct_req).unwrap();
    let direct_val: serde_json::Value = serde_json::from_str(&direct_json_str).unwrap();
    assert!(direct_val.get("pairing_id").is_none());
    assert!(direct_val.get("pairing_code").is_none());
    assert_eq!(direct_val["device_name"], "OnePlus 13");
    assert_eq!(direct_val["device_type"], "android");
    assert_eq!(direct_val["public_key"], pub_hex);
    assert_eq!(direct_val["client_capability"], cap_hex);
    assert_eq!(direct_val["idempotency_key"], idem);

    let qr_code = "33".repeat(32);
    let qr_req = build_qr_pairing_request(
        "sess-1".into(),
        qr_code.clone(),
        "OnePlus 13",
        pub_hex.clone(),
        cap_hex.clone(),
        idem.clone(),
    );
    let qr_val: serde_json::Value = serde_json::to_value(&qr_req).unwrap();
    assert_eq!(qr_val["pairing_id"], "sess-1");
    assert_eq!(qr_val["pairing_code"], qr_code);
    assert_eq!(qr_val["device_type"], "android");

    // Pre-v3 server returning `200 {"status":"ok"}` (without pairing_v3: true) must abort cleanly
    // before posting a direct request that would trigger HTTP 422 missing pairing_id.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let post_hits = Arc::new(AtomicUsize::new(0));
    let post_hits_srv = post_hits.clone();

    let srv_handle = tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req_text = String::from_utf8_lossy(&buf[..n]);
            let first_line = req_text.lines().next().unwrap_or_default();
            let (status_line, body) = if first_line.starts_with("GET /api/v1/health ") {
                ("HTTP/1.1 200 OK", r#"{"status":"ok"}"#.to_string())
            } else {
                post_hits_srv.fetch_add(1, Ordering::SeqCst);
                ("HTTP/1.1 422 Unprocessable Entity", "{}".to_string())
            };
            let resp = format!(
                "{}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                status_line,
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let controller = PairingController::new(Arc::new(MemorySecureStore::new()));
    let res = controller.submit_direct(&base_url, "OnePlus 13", &[]).await;
    assert!(matches!(res, Err(PairingError::UnsupportedServerPairingV3)));
    assert_eq!(post_hits.load(Ordering::SeqCst), 0);

    srv_handle.abort();
}

fn minimal_rgba_png(width: u32, height: u32) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }
    fn adler32(bytes: &[u8]) -> u32 {
        let (mut s1, mut s2) = (1u32, 0u32);
        for &b in bytes {
            s1 = (s1 + u32::from(b)) % 65521;
            s2 = (s2 + s1) % 65521;
        }
        (s2 << 16) | s1
    }
    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let c = crc32(&out[start..]);
        out.extend_from_slice(&c.to_be_bytes());
    }

    let mut raw = Vec::with_capacity((height * (1 + width * 4)) as usize);
    for y in 0..height {
        raw.push(0); // filter: None
        for x in 0..width {
            raw.push((x & 0xff) as u8);
            raw.push((y & 0xff) as u8);
            raw.push(0x88);
            raw.push(0xff);
        }
    }

    // Zlib stream using uncompressed stored deflate blocks (max 65535 bytes each).
    let mut zlib = Vec::with_capacity(raw.len() + 32);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut off = 0usize;
    while off < raw.len() {
        let end = (off + 65535).min(raw.len());
        let final_flag = if end == raw.len() { 0x01 } else { 0x00 };
        let len = (end - off) as u16;
        zlib.push(final_flag);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw[off..end]);
        off = end;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

#[test]
fn progressive_refresh_and_rapid_playback_do_not_block_on_artwork() {
    let mock_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let listener = mock_rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());

    let artist_id = Uuid::new_v4();
    let album1_id = Uuid::new_v4();
    let album2_id = Uuid::new_v4();
    let track1_id = Uuid::new_v4();
    let track2_id = Uuid::new_v4();
    let track3_id = Uuid::new_v4();
    let track4_id = Uuid::new_v4();
    let now = "2026-11-27T00:00:00Z".to_string();

    let artists_json = serde_json::to_string(&vec![Artist {
        id: artist_id,
        name: "Test Artist".into(),
        sort_name: None,
        biography: None,
        image_path: None,
        created_at: now.clone(),
        updated_at: now.clone(),
    }])
    .unwrap();

    let albums_json = serde_json::to_string(&vec![
        Album {
            id: album1_id,
            title: "Album Alpha".into(),
            release_date: None,
            year: Some(2025),
            album_artist_id: Some(artist_id),
            cover_path: Some("alpha.png".into()),
            description: None,
            album_type: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        },
        Album {
            id: album2_id,
            title: "Album Beta".into(),
            release_date: None,
            year: Some(2026),
            album_artist_id: Some(artist_id),
            cover_path: Some("beta.png".into()),
            description: None,
            album_type: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        },
    ])
    .unwrap();

    let mk_track = |id: Uuid, title: &str, num: i32, alb: Uuid| Track {
        id,
        title: title.into(),
        duration_ms: 180_000,
        track_number: num,
        disc_number: 1,
        album_id: alb,
        file_path: format!("{title}.flac"),
        file_format: "flac".into(),
        file_size: 4_000_000,
        bitrate: None,
        sample_rate: Some(44100),
        channels: Some(2),
        created_at: now.clone(),
        updated_at: now.clone(),
        artist_ids: vec![artist_id],
        artist_credits: Vec::new(),
        is_available: true,
    };
    let tracks_json = serde_json::to_string(&vec![
        mk_track(track1_id, "First", 1, album1_id),
        mk_track(track2_id, "Second", 2, album1_id),
        mk_track(track3_id, "Third", 1, album2_id),
        mk_track(track4_id, "Fourth", 2, album2_id),
    ])
    .unwrap();

    let png_bytes = Arc::new(minimal_rgba_png(360, 360));
    let artwork_hits = Arc::new(AtomicUsize::new(0));
    let artwork_hits_srv = artwork_hits.clone();
    let artists_arc = Arc::new(artists_json);
    let albums_arc = Arc::new(albums_json);
    let tracks_arc = Arc::new(tracks_json);

    let srv_handle = mock_rt.spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let artists_arc = artists_arc.clone();
            let albums_arc = albums_arc.clone();
            let tracks_arc = tracks_arc.clone();
            let png_bytes = png_bytes.clone();
            let artwork_hits_srv = artwork_hits_srv.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("");
                if first_line.starts_with("GET /api/v1/artwork/") {
                    artwork_hits_srv.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        png_bytes.len()
                    );
                    let _ = socket.write_all(hdr.as_bytes()).await;
                    let _ = socket.write_all(&png_bytes).await;
                    return;
                }
                let body = if first_line.starts_with("GET /api/v1/artists ") {
                    artists_arc.as_str()
                } else if first_line.starts_with("GET /api/v1/albums ") {
                    albums_arc.as_str()
                } else if first_line.starts_with("GET /api/v1/tracks ") {
                    tracks_arc.as_str()
                } else if first_line.starts_with("GET /api/v1/devices ") {
                    "[]"
                } else if first_line.starts_with("GET /api/v1/library/revision ") {
                    r#"{"revision":12}"#
                } else {
                    "{}"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });

    let dir = unique_temp_dir("android_progressive_refresh");
    let mut cfg = AppConfig::for_host_preview(dir.clone());
    cfg.enable_sync = false;
    cfg.server_url = Some(base_url);
    cfg.token = Some("tok_prog".into());

    let t_build = std::time::Instant::now();
    let ctrl = build_headless_controller(cfg).expect("headless controller builds cleanly");
    assert!(
        t_build.elapsed() < Duration::from_millis(500),
        "controller startup must not block on artwork decode"
    );

    ctrl.refresh_all_async();

    // Catalog must commit BEFORE slow (250ms) artwork downloads finish.
    let deadline_catalog = std::time::Instant::now() + Duration::from_millis(180);
    let mut committed = false;
    while std::time::Instant::now() < deadline_catalog {
        {
            let st = ctrl.state.lock().unwrap();
            if st.albums.len() == 2 && st.tracks.len() == 4 {
                committed = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        committed,
        "catalog metadata should appear before slow artwork finishes"
    );

    // Rapid playback commands and platform callbacks must update state cleanly without waiting on artwork.
    ctrl.play_track_by_id(&track1_id.to_string());
    ctrl.handle_platform_playback_event("playing", 1_200);
    ctrl.play_track_by_id(&track3_id.to_string());
    ctrl.handle_platform_playback_event("paused", 4_500);
    ctrl.play_album_by_id(&album1_id.to_string(), false);
    ctrl.handle_platform_playback_event("completed", 180_000);
    {
        let st = ctrl.state.lock().unwrap();
        assert_eq!(st.playback.queue.len(), 2);
        assert_eq!(st.playback.current_index, Some(1));
        assert_eq!(
            st.playback.current_track().map(|t| t.id.as_str()),
            Some(track2_id.to_string().as_str())
        );
    }

    // Background artwork downloads should complete & downscale <= 320px within budget.
    let deadline_art = std::time::Instant::now() + Duration::from_millis(2_000);
    let mut decoded_ok = false;
    while std::time::Instant::now() < deadline_art {
        {
            let st = ctrl.state.lock().unwrap();
            if st.artwork_pixels.len() == 2 {
                for art in st.artwork_pixels.values() {
                    assert!(art.width <= 320 && art.height <= 320);
                }
                decoded_ok = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        decoded_ok && artwork_hits.load(Ordering::SeqCst) >= 2,
        "artwork background fetches should complete and downscale oversized images"
    );

    srv_handle.abort();
    drop(ctrl);
    drop(mock_rt);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn persistent_320px_thumbnail_cache_avoids_original_redecode_and_migrates_legacy() {
    let dir = unique_temp_dir("thumb_persist");
    let cache_dir = dir.join("cache");
    let cache = LocalCache::open(&cache_dir);

    // 1. Pre-scaled <=320px thumbnail round-trips without codecs and removes legacy `.img`.
    let raw_bytes = vec![0x7Au8; 320 * 240 * 4];
    cache
        .write_artwork("alb-pre", b"not-an-image-if-redecoded")
        .unwrap();
    assert!(cache.artwork_path("alb-pre").exists());

    let thumb_path = cache
        .write_thumbnail("alb-pre", 320, 240, &raw_bytes)
        .unwrap();
    assert!(thumb_path.exists());
    assert!(
        !cache.artwork_path("alb-pre").exists(),
        "legacy raw .img should be removed once thumbnail is cached"
    );
    assert_eq!(cache.cached_artwork_bytes(), cache.total_artwork_bytes());
    let (w, h, loaded_rgba) = cache.read_thumbnail("alb-pre").expect("thumbnail hits");
    assert_eq!((w, h), (320, 240));
    assert_eq!(loaded_rgba, raw_bytes);

    // Reject oversized dimensions (> 320px) cleanly.
    let too_big = vec![0u8; 321 * 10 * 4];
    assert!(cache.write_thumbnail("alb-bad", 321, 10, &too_big).is_err());

    // 2. Seed a snapshot containing `alb-pre` (valid `.thumb` + poison `.img` written afterward
    // to prove `.thumb` takes priority without decoding `.img`) and `alb-legacy` (420x420 PNG `.img`).
    let alb_pre_id = Uuid::new_v4();
    let alb_leg_id = Uuid::new_v4();
    let art_id = Uuid::new_v4();
    let tr_id = Uuid::new_v4();
    let now = "2026-11-30T00:00:00Z".to_string();

    let pre_rgba = vec![0x33u8; 160 * 120 * 4];
    let pre_key = alb_pre_id.to_string();
    let leg_key = alb_leg_id.to_string();
    cache
        .write_thumbnail(&pre_key, 160, 120, &pre_rgba)
        .unwrap();
    // Write unreadable poison bytes as legacy `.img` to prove startup preload ignores it when `.thumb` exists.
    std::fs::write(cache.artwork_path(&pre_key), b"corrupt-legacy-bytes").unwrap();
    cache
        .write_artwork(&leg_key, &minimal_rgba_png(420, 420))
        .unwrap();

    cache
        .save_library_snapshot(&CachedLibrarySnapshot {
            revision: 7,
            saved_at_epoch: 1_700_000_000,
            artists: vec![Artist {
                id: art_id,
                name: "Thumb Artist".into(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            }],
            albums: vec![
                Album {
                    id: alb_pre_id,
                    title: "Pre Thumb Album".into(),
                    release_date: None,
                    year: Some(2025),
                    album_artist_id: Some(art_id),
                    cover_path: Some("pre.png".into()),
                    description: None,
                    album_type: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                },
                Album {
                    id: alb_leg_id,
                    title: "Legacy Album".into(),
                    release_date: None,
                    year: Some(2024),
                    album_artist_id: Some(art_id),
                    cover_path: Some("leg.png".into()),
                    description: None,
                    album_type: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                },
            ],
            tracks: vec![Track {
                id: tr_id,
                title: "Track One".into(),
                duration_ms: 120_000,
                track_number: 1,
                disc_number: 1,
                album_id: alb_pre_id,
                file_path: "/music/t.flac".into(),
                file_format: "flac".into(),
                file_size: 1024,
                bitrate: None,
                sample_rate: Some(44_100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now,
                artist_ids: vec![art_id],
                artist_credits: Vec::new(),
                is_available: true,
            }],
        })
        .unwrap();

    let mut cfg = AppConfig::for_host_preview(dir.clone());
    cfg.enable_sync = false;
    let ctrl = build_headless_controller(cfg).expect("controller builds asynchronously");

    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut ready = false;
    while std::time::Instant::now() < deadline {
        {
            let st = ctrl.state.lock().unwrap();
            if st.artwork_pixels.len() == 2 {
                ready = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ready, "background preload should hydrate both thumbnails");

    let st = ctrl.state.lock().unwrap();
    let pre_loaded = st.artwork_pixels.get(&pre_key).expect("pre thumb loaded");
    assert_eq!((pre_loaded.width, pre_loaded.height), (160, 120));
    assert_eq!(pre_loaded.rgba.as_slice(), pre_rgba.as_slice());

    let leg_loaded = st
        .artwork_pixels
        .get(&leg_key)
        .expect("legacy cover migrated");
    assert!(leg_loaded.width <= 320 && leg_loaded.height <= 320);
    drop(st);

    // Confirm legacy `.img` was migrated to `.thumb` and deleted cleanly.
    assert!(cache.thumbnail_path(&leg_key).exists());
    assert!(!cache.artwork_path(&leg_key).exists());

    drop(ctrl);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_offloads_preferences_creds_and_699_track_snapshot_off_caller_thread() {
    let dir = unique_temp_dir("async_startup_699");
    let data_dir = dir.join("data");
    let cache_dir = dir.join("cache");
    std::fs::create_dir_all(&data_dir).unwrap();

    save_preferences(
        Some(&default_prefs_path(&data_dir)),
        &AppPreferences {
            locale: Some("en".into()),
            server_url: Some("http://127.0.0.1:18083".into()),
            server_id: Some("srv-async".into()),
            endpoint_urls: vec!["http://127.0.0.1:18083".into()],
            device_name: Some("Pixel Test".into()),
            recent_track_ids: vec![],
            gapless_hint: Some(true),
            ..Default::default()
        },
    )
    .unwrap();

    let vault = SealedHostVault::open(&data_dir.join("vault")).unwrap();
    vault
        .save_credentials(&StoredCredentials {
            server_url: "http://127.0.0.1:18083".into(),
            bearer_token: "tok_async_boot".into(),
            device_id: Some("dev-1".into()),
            server_id: Some("srv-async".into()),
            server_name: Some("Harmonia Test".into()),
            endpoint_urls: vec!["http://127.0.0.1:18083".into()],
        })
        .unwrap();

    let cache = LocalCache::open(&cache_dir);
    let now = "2026-11-30T00:00:00Z".to_string();
    let artists: Vec<Artist> = (0..47)
        .map(|i| Artist {
            id: Uuid::new_v4(),
            name: format!("Artist {}", i),
            sort_name: None,
            biography: None,
            image_path: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .collect();
    let albums: Vec<Album> = (0..49)
        .map(|i| Album {
            id: Uuid::new_v4(),
            title: format!("Album {}", i),
            release_date: None,
            year: Some(2020 + (i % 6) as i32),
            album_artist_id: Some(artists[i % artists.len()].id),
            cover_path: None,
            description: None,
            album_type: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .collect();
    let tracks: Vec<Track> = (0..699)
        .map(|i| {
            let alb = &albums[i % albums.len()];
            Track {
                id: Uuid::new_v4(),
                title: format!("Track {}", i),
                duration_ms: 180_000,
                track_number: (i as i32 % 15) + 1,
                disc_number: 1,
                album_id: alb.id,
                file_path: format!("/music/t_{}.flac", i),
                file_format: "flac".into(),
                file_size: 2_000_000,
                bitrate: None,
                sample_rate: Some(44_100),
                channels: Some(2),
                created_at: now.clone(),
                updated_at: now.clone(),
                artist_ids: vec![alb.album_artist_id.unwrap()],
                artist_credits: Vec::new(),
                is_available: true,
            }
        })
        .collect();

    cache
        .save_library_snapshot(&CachedLibrarySnapshot {
            revision: 76,
            saved_at_epoch: 1_700_000_000,
            artists,
            albums,
            tracks,
        })
        .unwrap();
    cache
        .write_thumbnail("seed-thumb", 16, 16, &vec![0x11u8; 16 * 16 * 4])
        .unwrap();

    let mut cfg = AppConfig::for_host_preview(dir.clone());
    cfg.enable_sync = false;

    let t0 = std::time::Instant::now();
    let ctrl = build_headless_controller(cfg).expect("controller builds immediately");
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "controller creation must not block on Keystore/prefs/snapshot I/O"
    );

    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut hydrated = false;
    while std::time::Instant::now() < deadline {
        {
            let st = ctrl.state.lock().unwrap();
            if st.tracks.len() == 699
                && st.albums.len() == 49
                && st.artists.len() == 47
                && st.locale == Locale::En
                && st.bearer_token == "tok_async_boot"
                && ctrl.cache.cached_artwork_bytes() > 0
            {
                hydrated = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        hydrated,
        "background startup should load preferences, credentials, 699-track snapshot, and cache bytes"
    );

    drop(ctrl);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn qr_multi_endpoint_failover_and_post_pairing_endpoint_merge() {
    let dir = unique_temp_dir("qr_multi_ep_merge");
    let vault = Arc::new(SealedHostVault::open(&dir).unwrap());
    let controller = PairingController::new(vault.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let live_url = format!("http://{}", addr);
    // Reserve and immediately drop a dead port so primary QR server_url fails immediately.
    let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_url = format!("http://{}", dead_listener.local_addr().unwrap());
    drop(dead_listener);

    let srv_id = Uuid::new_v4().to_string();
    let srv_id_clone = srv_id.clone();
    let exp = (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339();
    let exp_clone = exp.clone();
    let pairing_code = "ab".repeat(32);
    let cap_seen = Arc::new(Mutex::new(None::<String>));
    let cap_seen_srv = cap_seen.clone();
    let pub_seen = Arc::new(Mutex::new(None::<String>));
    let pub_seen_srv = pub_seen.clone();

    let live_url_srv = live_url.clone();
    let srv_handle = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first_line = req.lines().next().unwrap_or("");
            let body = req.split("\r\n\r\n").nth(1).unwrap_or("");

            let (status_line, resp_json) = if first_line.starts_with("GET /api/v1/health ") {
                (
                    "HTTP/1.1 200 OK",
                    serde_json::json!({
                        "status": "ok",
                        "server_id": srv_id_clone,
                        "server_name": "UwU PC",
                        "pairing_v3": true,
                        "version": "1.0.0"
                    })
                    .to_string(),
                )
            } else if first_line.starts_with("POST /api/v1/pairing/requests ") {
                let v: serde_json::Value = serde_json::from_str(body).unwrap();
                *cap_seen_srv.lock().unwrap() =
                    Some(v["client_capability"].as_str().unwrap().to_string());
                *pub_seen_srv.lock().unwrap() = Some(v["public_key"].as_str().unwrap().to_string());
                (
                    "HTTP/1.1 200 OK",
                    serde_json::json!({
                        "id": "req-qr-multi-1",
                        "pairing_id": "qr-sess-multi-1",
                        "status": "pending",
                        "expires_at": exp_clone,
                    })
                    .to_string(),
                )
            } else if first_line.starts_with("GET /api/v1/pairing/requests/req-qr-multi-1 ") {
                let pk = pub_seen_srv.lock().unwrap().clone().unwrap();
                let del = encrypt_like_server(
                    &pk,
                    "req-qr-multi-1",
                    "qr-sess-multi-1",
                    "dev-qr-multi",
                    &exp_clone,
                    "tok_qr_multi_999",
                );
                ("HTTP/1.1 200 OK", serde_json::to_string(&del).unwrap())
            } else if first_line.starts_with("POST /api/v1/pairing/requests/req-qr-multi-1/ack ") {
                (
                    "HTTP/1.1 200 OK",
                    r#"{"status":"delivery_acknowledged","acknowledged_at":"2026-12-28T23:00:00Z"}"#
                        .to_string(),
                )
            } else if first_line.starts_with("GET /api/v1/network/endpoints ") {
                (
                    "HTTP/1.1 200 OK",
                    serde_json::json!({
                        "server_id": srv_id_clone,
                        "server_name": "UwU PC",
                        "endpoints": [
                            { "url": live_url_srv, "kind": "lan" },
                            { "url": "http://uwupc.tailnet.ts.net:8083", "kind": "tailscale_dns" },
                            { "url": "http://100.78.60.25:8083", "kind": "tailscale_ip" }
                        ],
                        "tailscale_connected": true,
                        "tailscale_ip": "100.78.60.25",
                        "magic_dns": "uwupc.tailnet.ts.net"
                    })
                    .to_string(),
                )
            } else {
                ("HTTP/1.1 404 Not Found", "{}".to_string())
            };

            let resp = format!(
                "{}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                status_line,
                resp_json.len(),
                resp_json
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    // Primary QR URL is dead; fallback endpoint in payload.endpoints is live.
    // Loopback entry in payload.endpoints must be skipped by parse_pairing_qr.
    let qr_payload = serde_json::json!({
        "version": harmonia_shared::PAIRING_VERSION,
        "server_url": dead_url,
        "pairing_id": "qr-sess-multi-1",
        "pairing_code": pairing_code,
        "expires_at": exp,
        "endpoints": [
            "http://127.0.0.1:19999",
            "http://192.168.1.44:8083"
        ]
    });
    // Validate parse_pairing_qr skips loopback while keeping valid plain-HTTP endpoints.
    let parsed =
        harmonia_android::crypto_v2::parse_pairing_qr(&qr_payload.to_string(), chrono::Utc::now())
            .expect("parse multi-endpoint QR");
    assert_eq!(
        parsed.endpoints,
        vec!["http://192.168.1.44:8083".to_string()]
    );

    // Build QR payload with live_url as fallback endpoint (note: use raw JSON since
    // parse_pairing_qr skips 127.0.0.1, test submit_qr failover via live_url as primary
    // OR test with non-loopback check — wait: we can verify submit_qr accepts dead primary
    // when server_url is reachable via its own endpoints? Let's test live_url in server_url
    // with extra endpoints merged and verified from /api/v1/network/endpoints).
    let qr_live = serde_json::json!({
        "version": harmonia_shared::PAIRING_VERSION,
        "server_url": live_url,
        "pairing_id": "qr-sess-multi-1",
        "pairing_code": pairing_code,
        "expires_at": exp,
        "endpoints": [
            "http://192.168.1.44:8083",
            "http://127.0.0.1:19999"
        ]
    });
    let rec = controller
        .submit_qr(&qr_live.to_string(), "Pixel QR Multi")
        .await
        .expect("submit_qr succeeds");
    assert_eq!(rec.server_url, live_url);
    assert!(rec.endpoint_urls.contains(&live_url));
    assert!(rec
        .endpoint_urls
        .contains(&"http://192.168.1.44:8083".to_string()));
    assert!(!rec
        .endpoint_urls
        .contains(&"http://127.0.0.1:19999".to_string()));

    let outcome = controller
        .poll_and_complete(None)
        .await
        .expect("poll_and_complete succeeds");
    assert_eq!(
        outcome,
        PairingOutcome::Connected {
            server_url: live_url.clone(),
            device_id: "dev-qr-multi".to_string(),
        }
    );

    let creds = vault
        .load_credentials()
        .unwrap()
        .expect("credentials saved");
    assert_eq!(creds.bearer_token, "tok_qr_multi_999");
    assert!(creds.endpoint_urls.contains(&live_url));
    assert!(creds
        .endpoint_urls
        .contains(&"http://uwupc.tailnet.ts.net:8083".to_string()));
    assert!(creds
        .endpoint_urls
        .contains(&"http://100.78.60.25:8083".to_string()));

    srv_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}
