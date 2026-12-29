use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::extract::Extension;
use axum::http::{Request, StatusCode};
use harmonia::audio::transcode::{
    probe_ffmpeg_mp3_available, DownloadCapabilities, DownloadProbeOverride,
};
use harmonia::config::Config;
use harmonia::crypto;
use harmonia::database;
use harmonia::state::AppState;
use tower::ServiceExt;
use uuid::Uuid;

const OPERATOR_TOKEN: &str = "test-operator-token-stage5a";

fn esc(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn make_wav(samples: u32) -> Vec<u8> {
    let data_len = samples * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&44100u32.to_le_bytes());
    out.extend_from_slice(&88200u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..samples {
        let val = (((i as f32) * 0.05).sin() * 12000.0) as i16;
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

async fn setup_env() -> (Arc<AppState>, PathBuf, Uuid, Vec<u8>) {
    let root = std::env::temp_dir().join(format!("harmonia-stage5a-{}", Uuid::new_v4()));
    for d in ["music", "data", "cache", "logs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let db = root.join("data").join("test.db");
    std::fs::write(
        root.join("config.toml"),
        format!(
            "[server]\nhost = \"127.0.0.1\"\nport = 8080\n\n\
             [paths]\nmusic_dir = \"{}\"\ndata_dir = \"{}\"\ncache_dir = \"{}\"\nlogs_dir = \"{}\"\n\n\
             [database]\npath = \"{}\"\n\n[auth]\ntokens = [\"{}\"]\n\n[sync]\nrevision_table = \"library_revision\"\n",
            esc(&root.join("music")),
            esc(&root.join("data")),
            esc(&root.join("cache")),
            esc(&root.join("logs")),
            esc(&db),
            OPERATOR_TOKEN,
        ),
    )
    .unwrap();

    let cfg = Config::load(&root.join("config.toml")).unwrap();
    let pool = database::connect_pool(&db).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let state = Arc::new(AppState::new(cfg, pool.clone()));

    let wav_bytes = make_wav(44100); // 1 second of 44.1kHz mono PCM
    let wav_path = root.join("music").join("test_tone.wav");
    std::fs::write(&wav_path, &wav_bytes).unwrap();

    harmonia::storage::watcher::run_scan_once(&state).await;
    let tracks = database::list_tracks(&pool).await.unwrap();
    assert_eq!(tracks.len(), 1);
    let track_id: Uuid = tracks[0].id.into();

    (state, root, track_id, wav_bytes)
}

fn app_with_probe(state: &Arc<AppState>, probe_override: Option<bool>) -> axum::Router {
    let mut router = harmonia::api::router().with_state(state.clone());
    if let Some(flag) = probe_override {
        router = router.layer(Extension(DownloadProbeOverride(flag)));
    }
    router.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ))
}

async fn send_req(
    app: &axum::Router,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut b = Request::builder().method("GET").uri(uri);
    for &(k, v) in headers {
        b = b.header(k, v);
    }
    let res = app
        .clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let hdrs = res.headers().clone();
    let bytes = to_bytes(res.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, hdrs, bytes.to_vec())
}

#[tokio::test]
async fn auth_and_device_token_enforcement() {
    let (state, root, track_id, _) = setup_env().await;
    let app = app_with_probe(&state, Some(false));

    // No token -> 401
    let (status, _, _) = send_req(&app, "/api/v1/downloads/capabilities", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _, _) =
        send_req(&app, &format!("/api/v1/tracks/{}/download", track_id), &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Paired device token -> allowed on both GET routes
    let device_token = "paired-device-token-stage5a";
    let token_hash = crypto::hash_token(device_token);
    sqlx::query(
        "INSERT INTO devices (id, name, device_type, token_hash, created_at, last_seen_at) VALUES (?, ?, 'android', ?, datetime('now'), datetime('now'))",
    )
    .bind(Uuid::new_v4().to_string())
    .bind("Pixel Test")
    .bind(token_hash)
    .execute(&state.db)
    .await
    .unwrap();

    let auth = format!("Bearer {}", device_token);
    let (status, _, _) = send_req(
        &app,
        "/api/v1/downloads/capabilities",
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download", track_id),
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn capabilities_reflect_probe_override_and_real_ffmpeg() {
    let (state, root, _, _) = setup_env().await;
    let auth = format!("Bearer {}", OPERATOR_TOKEN);

    // ffmpeg_available = false -> only original
    let app_false = app_with_probe(&state, Some(false));
    let (status, _, body) = send_req(
        &app_false,
        "/api/v1/downloads/capabilities",
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let caps: DownloadCapabilities = serde_json::from_slice(&body).unwrap();
    assert!(!caps.ffmpeg_available);
    assert_eq!(caps.profiles.len(), 1);
    assert_eq!(caps.profiles[0].id, "original");

    // ffmpeg_available = true -> original + 4 mp3 profiles
    let app_true = app_with_probe(&state, Some(true));
    let (status, _, body) = send_req(
        &app_true,
        "/api/v1/downloads/capabilities",
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let caps: DownloadCapabilities = serde_json::from_slice(&body).unwrap();
    assert!(caps.ffmpeg_available);
    let ids: Vec<&str> = caps.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["original", "mp3_320", "mp3_256", "mp3_192", "mp3_128"]
    );

    // Real probe on this machine
    assert!(
        probe_ffmpeg_mp3_available().await,
        "expected FFmpeg with libmp3lame on PATH in test environment"
    );

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn original_download_range_resume_and_error_cases() {
    let (state, root, track_id, wav_bytes) = setup_env().await;
    let app = app_with_probe(&state, Some(false));
    let auth = format!("Bearer {}", OPERATOR_TOKEN);

    // Full download (default quality = original)
    let (status, hdrs, body) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download", track_id),
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, wav_bytes);
    assert_eq!(
        hdrs.get("Accept-Ranges").and_then(|v| v.to_str().ok()),
        Some("bytes")
    );
    let cd = hdrs
        .get("Content-Disposition")
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert!(cd.starts_with("attachment; filename=\""));
    assert!(cd.ends_with(".wav\""));
    let etag = hdrs
        .get("ETag")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    assert!(etag.contains("-original-"));

    // Partial Range resume (0-999 then 1000-)
    let (s1, h1, b1) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download?quality=original", track_id),
        &[("Authorization", &auth), ("Range", "bytes=0-999")],
    )
    .await;
    assert_eq!(s1, StatusCode::PARTIAL_CONTENT);
    assert_eq!(b1.len(), 1000);
    assert_eq!(
        h1.get("Content-Range").and_then(|v| v.to_str().ok()),
        Some(format!("bytes 0-999/{}", wav_bytes.len()).as_str())
    );
    assert_eq!(
        h1.get("ETag").and_then(|v| v.to_str().ok()),
        Some(etag.as_str())
    );

    let (s2, h2, b2) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download?quality=original", track_id),
        &[("Authorization", &auth), ("Range", "bytes=1000-")],
    )
    .await;
    assert_eq!(s2, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        h2.get("Content-Range").and_then(|v| v.to_str().ok()),
        Some(format!("bytes 1000-{}/{}", wav_bytes.len() - 1, wav_bytes.len()).as_str())
    );
    let mut reassembled = b1;
    reassembled.extend_from_slice(&b2);
    assert_eq!(reassembled, wav_bytes);

    // Invalid Range -> 416
    let (status, _, _) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download", track_id),
        &[("Authorization", &auth), ("Range", "bytes=999999999-")],
    )
    .await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);

    // Invalid quality -> 400 JSON
    let (status, _, body) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download?quality=flac_999", track_id),
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let err_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(err_json["error"].as_str().unwrap().contains("unsupported"));

    // Missing track -> 404 JSON
    let (status, _, _) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download", Uuid::new_v4()),
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // MP3 requested when FFmpeg unavailable -> 501 JSON (never silent fallback)
    let (status, _, body) = send_req(
        &app,
        &format!("/api/v1/tracks/{}/download?quality=mp3_192", track_id),
        &[("Authorization", &auth)],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    let err_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(err_json["error"].as_str().unwrap().contains("FFmpeg"));

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn mp3_transcode_cache_range_resume_and_coalescing() {
    let (state, root, track_id, wav_bytes) = setup_env().await;
    let app = app_with_probe(&state, None);
    let auth = format!("Bearer {}", OPERATOR_TOKEN);

    let url_192 = format!("/api/v1/tracks/{}/download?quality=mp3_192", track_id);
    let (status, hdrs, mp3_bytes) = send_req(&app, &url_192, &[("Authorization", &auth)]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        hdrs.get("Content-Type").and_then(|v| v.to_str().ok()),
        Some("audio/mpeg")
    );
    let cd = hdrs
        .get("Content-Disposition")
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert!(cd.ends_with(".mp3\""));
    let etag = hdrs
        .get("ETag")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    assert!(etag.contains("-mp3_192-"));
    assert!(mp3_bytes.len() > 100);
    // Valid MP3 starts with ID3 header or MPEG frame sync
    assert!(
        mp3_bytes.starts_with(b"ID3") || (mp3_bytes[0] == 0xFF && (mp3_bytes[1] & 0xE0) == 0xE0),
        "unexpected MP3 header bytes: {:?}",
        &mp3_bytes[..mp3_bytes.len().min(8)]
    );

    // Range resume on transcoded MP3
    let split = 256usize.min(mp3_bytes.len() / 2);
    let (s1, _, p1) = send_req(
        &app,
        &url_192,
        &[
            ("Authorization", &auth),
            ("Range", &format!("bytes=0-{}", split - 1)),
        ],
    )
    .await;
    assert_eq!(s1, StatusCode::PARTIAL_CONTENT);
    let (s2, _, p2) = send_req(
        &app,
        &url_192,
        &[
            ("Authorization", &auth),
            ("Range", &format!("bytes={}-", split)),
        ],
    )
    .await;
    assert_eq!(s2, StatusCode::PARTIAL_CONTENT);
    let mut reassembled = p1;
    reassembled.extend_from_slice(&p2);
    assert_eq!(reassembled, mp3_bytes);

    // Concurrent requests for mp3_128 coalesce cleanly
    let url_128 = format!("/api/v1/tracks/{}/download?quality=mp3_128", track_id);
    let auth_hdr = [("Authorization", auth.as_str())];
    let (r1, r2) = tokio::join!(
        send_req(&app, &url_128, &auth_hdr),
        send_req(&app, &url_128, &auth_hdr),
    );
    assert_eq!(r1.0, StatusCode::OK);
    assert_eq!(r2.0, StatusCode::OK);
    assert_eq!(r1.2, r2.2);

    // Verify no leftover .part files in cache/downloads and source music/ untouched
    let downloads_cache = root.join("cache").join("downloads");
    for entry in std::fs::read_dir(&downloads_cache).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        assert!(!name.ends_with(".part"), "leftover .part file: {}", name);
    }
    let disk_wav = std::fs::read(root.join("music").join("test_tone.wav")).unwrap();
    assert_eq!(disk_wav, wav_bytes);

    let _ = std::fs::remove_dir_all(root);
}
