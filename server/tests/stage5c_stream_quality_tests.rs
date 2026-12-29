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

const OPERATOR_TOKEN: &str = "test-operator-token-stage5c";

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
    let root = std::env::temp_dir().join(format!("harmonia-stage5c-{}", Uuid::new_v4()));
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

    let wav_bytes = make_wav(44100);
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
    token: Option<&str>,
    range: Option<&str>,
) -> axum::response::Response {
    let mut builder = Request::builder().uri(uri);
    if let Some(t) = token {
        builder = builder.header("Authorization", format!("Bearer {}", t));
    }
    if let Some(r) = range {
        builder = builder.header("Range", r);
    }
    app.clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn stream_capabilities_and_auth_enforced() {
    let (state, root, track_id, _) = setup_env().await;
    let app = app_with_probe(&state, Some(false));

    let unauth = send_req(&app, "/api/v1/stream/capabilities", None, None).await;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let unauth_stream = send_req(
        &app,
        &format!("/api/v1/stream/{}?quality=original", track_id),
        None,
        None,
    )
    .await;
    assert_eq!(unauth_stream.status(), StatusCode::UNAUTHORIZED);

    let device_token = "device-token-stage5c";
    let token_hash = crypto::hash_token(device_token);
    sqlx::query(
        "INSERT INTO devices (id, name, device_type, token_hash, created_at, last_seen_at) VALUES (?, ?, 'android', ?, datetime('now'), datetime('now'))",
    )
    .bind(Uuid::new_v4().to_string())
    .bind("Android Stage5C")
    .bind(&token_hash)
    .execute(&state.db)
    .await
    .unwrap();

    let caps_res = send_req(
        &app,
        "/api/v1/stream/capabilities",
        Some(device_token),
        None,
    )
    .await;
    assert_eq!(caps_res.status(), StatusCode::OK);
    let body = to_bytes(caps_res.into_body(), usize::MAX).await.unwrap();
    let caps: DownloadCapabilities = serde_json::from_slice(&body).unwrap();
    assert!(!caps.ffmpeg_available);
    assert_eq!(caps.profiles.len(), 1);
    assert_eq!(caps.profiles[0].id, "original");

    // Unavailable MP3 profile must return 501 without silently falling back to original
    let unavailable = send_req(
        &app,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(device_token),
        None,
    )
    .await;
    assert_eq!(unavailable.status(), StatusCode::NOT_IMPLEMENTED);

    // Invalid quality returns 400
    let invalid = send_req(
        &app,
        &format!("/api/v1/stream/{}?quality=flac_lossless", track_id),
        Some(device_token),
        None,
    )
    .await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn stream_quality_transcodes_with_range_and_skips_redundant_mp3() {
    let (state, root, track_id, wav_bytes) = setup_env().await;
    let real_ffmpeg = probe_ffmpeg_mp3_available().await;
    assert!(
        real_ffmpeg,
        "FFmpeg with libmp3lame must be available for Stage 5C MP3 streaming verification"
    );

    let app = app_with_probe(&state, None);

    // 1. Default / original quality
    let orig = send_req(
        &app,
        &format!("/api/v1/stream/{}", track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(orig.status(), StatusCode::OK);
    assert_eq!(
        orig.headers().get("X-Harmonia-Stream-Quality").unwrap(),
        "original"
    );
    let orig_etag = orig
        .headers()
        .get("ETag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let orig_body = to_bytes(orig.into_body(), usize::MAX).await.unwrap();
    assert_eq!(orig_body.as_ref(), wav_bytes.as_slice());

    // 2. Transcoded MP3 192 kbps + Range 206 + distinct ETag
    let mp3_full = send_req(
        &app,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(mp3_full.status(), StatusCode::OK);
    assert_eq!(
        mp3_full.headers().get("X-Harmonia-Stream-Quality").unwrap(),
        "mp3_192"
    );
    assert_eq!(
        mp3_full.headers().get("X-Harmonia-Stream-Format").unwrap(),
        "mp3"
    );
    let mp3_etag = mp3_full
        .headers()
        .get("ETag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_ne!(orig_etag, mp3_etag);
    let mp3_bytes = to_bytes(mp3_full.into_body(), usize::MAX).await.unwrap();
    assert!(mp3_bytes.len() > 200);
    assert!(
        mp3_bytes.starts_with(b"ID3") || (mp3_bytes[0] == 0xFF && (mp3_bytes[1] & 0xE0) == 0xE0),
        "transcoded output must be valid MP3"
    );

    // 3. Range 206 on transcoded MP3 stream
    let mp3_range = send_req(
        &app,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        Some("bytes=0-127"),
    )
    .await;
    assert_eq!(mp3_range.status(), StatusCode::PARTIAL_CONTENT);
    let slice = to_bytes(mp3_range.into_body(), usize::MAX).await.unwrap();
    assert_eq!(slice.as_ref(), &mp3_bytes[..128]);

    // 4. Already-MP3 track at 192 kbps requesting mp3_320 or mp3_192 must NOT transcode unnecessarily
    let mp3_src_path = root.join("music").join("already_192.mp3");
    std::fs::write(&mp3_src_path, &mp3_bytes).unwrap();
    harmonia::storage::watcher::run_scan_once(&state).await;
    let all_tracks = database::list_tracks(&state.db).await.unwrap();
    let mp3_src_id: Uuid = all_tracks
        .into_iter()
        .find(|t| t.file_path.ends_with("already_192.mp3"))
        .expect("scanned already_192.mp3")
        .id
        .into();

    let no_retranscode = send_req(
        &app,
        &format!("/api/v1/stream/{}?quality=mp3_320", mp3_src_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(no_retranscode.status(), StatusCode::OK);
    assert_eq!(
        no_retranscode
            .headers()
            .get("X-Harmonia-Stream-Quality")
            .unwrap(),
        "original"
    );
    let served = to_bytes(no_retranscode.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(served.as_ref(), &mp3_bytes[..]);

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn cached_transcode_serves_before_probe_with_range_416_and_etag() {
    let (state, root, track_id, _) = setup_env().await;
    assert!(
        probe_ffmpeg_mp3_available().await,
        "FFmpeg with libmp3lame must be available for cache-before-probe verification"
    );

    // Populate transcode cache using real FFmpeg
    let app_live = app_with_probe(&state, None);
    let seed = send_req(
        &app_live,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(seed.status(), StatusCode::OK);
    let expected_etag = seed
        .headers()
        .get("ETag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let mp3_bytes = to_bytes(seed.into_body(), usize::MAX).await.unwrap();
    assert!(mp3_bytes.len() > 200);

    // Now simulate FFmpeg probe disabled/unavailable: cached mp3_192 must still serve without probing
    let app_probe_disabled = app_with_probe(&state, Some(false));

    let cached_stream = send_req(
        &app_probe_disabled,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(cached_stream.status(), StatusCode::OK);
    assert_eq!(
        cached_stream
            .headers()
            .get("ETag")
            .unwrap()
            .to_str()
            .unwrap(),
        expected_etag
    );
    assert_eq!(
        cached_stream
            .headers()
            .get("X-Harmonia-Stream-Quality")
            .unwrap(),
        "mp3_192"
    );
    assert_eq!(
        cached_stream.headers().get("Content-Type").unwrap(),
        "audio/mpeg"
    );
    let cached_body = to_bytes(cached_stream.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(cached_body, mp3_bytes);

    // Range 206 on cached stream
    let range_res = send_req(
        &app_probe_disabled,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        Some("bytes=0-127"),
    )
    .await;
    assert_eq!(range_res.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        range_res
            .headers()
            .get("Content-Range")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("bytes 0-127/{}", mp3_bytes.len())
    );
    assert_eq!(
        range_res.headers().get("ETag").unwrap().to_str().unwrap(),
        expected_etag
    );
    let slice = to_bytes(range_res.into_body(), usize::MAX).await.unwrap();
    assert_eq!(slice.as_ref(), &mp3_bytes[..128]);

    // Invalid Range 416 on cached stream
    let r416 = send_req(
        &app_probe_disabled,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        Some("bytes=99999999-"),
    )
    .await;
    assert_eq!(r416.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        r416.headers()
            .get("Content-Range")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("bytes */{}", mp3_bytes.len())
    );

    // Download endpoint also serves cached transcode before probing FFmpeg
    let cached_dl = send_req(
        &app_probe_disabled,
        &format!("/api/v1/tracks/{}/download?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        Some("bytes=128-255"),
    )
    .await;
    assert_eq!(cached_dl.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        cached_dl.headers().get("ETag").unwrap().to_str().unwrap(),
        expected_etag
    );
    let dl_slice = to_bytes(cached_dl.into_body(), usize::MAX).await.unwrap();
    assert_eq!(dl_slice.as_ref(), &mp3_bytes[128..256]);

    // Uncached quality must still hit capability check and return 501
    let uncached = send_req(
        &app_probe_disabled,
        &format!("/api/v1/stream/{}?quality=mp3_128", track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(uncached.status(), StatusCode::NOT_IMPLEMENTED);

    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn non_ascii_content_disposition_and_download_skip_redundant_mp3() {
    let (state, root, track_id, _) = setup_env().await;
    assert!(
        probe_ffmpeg_mp3_available().await,
        "FFmpeg with libmp3lame must be available for redundant MP3 download test"
    );

    // Update track title to non-ASCII Unicode (Cyrillic)
    sqlx::query("UPDATE tracks SET title = ? WHERE id = ?")
        .bind("Кино - Группа крови")
        .bind(track_id.to_string())
        .execute(&state.db)
        .await
        .unwrap();

    let app_probe_disabled = app_with_probe(&state, Some(false));
    let dl_unicode = send_req(
        &app_probe_disabled,
        &format!("/api/v1/tracks/{}/download?quality=original", track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(dl_unicode.status(), StatusCode::OK);
    let cd = dl_unicode
        .headers()
        .get("Content-Disposition")
        .expect("Content-Disposition must be emitted for non-ASCII titles")
        .to_str()
        .expect("Content-Disposition must be valid ASCII header");
    assert!(cd.starts_with("attachment; filename=\"track.wav\"; filename*=UTF-8''"));
    assert!(cd.contains("%D0%9A%D0%B8%D0%BD%D0%BE"));
    assert!(cd.ends_with(".wav"));

    // Mixed Latin + accented non-ASCII keeps readable ASCII fallback + RFC 5987 UTF-8
    let mixed = harmonia::audio::transcode::content_disposition_attachment("Björk - Jóga.mp3");
    assert!(mixed.is_ascii());
    assert!(
        mixed.starts_with("attachment; filename=\"Bj_rk - J_ga.mp3\"; filename*=UTF-8''Bj%C3%B6rk")
    );

    // Generate a 192 kbps MP3 file and scan it as a source track
    let app_live = app_with_probe(&state, None);
    let mp3_seed = send_req(
        &app_live,
        &format!("/api/v1/stream/{}?quality=mp3_192", track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(mp3_seed.status(), StatusCode::OK);
    let mp3_bytes = to_bytes(mp3_seed.into_body(), usize::MAX).await.unwrap();

    let mp3_src_path = root.join("music").join("source_192.mp3");
    std::fs::write(&mp3_src_path, &mp3_bytes).unwrap();
    harmonia::storage::watcher::run_scan_once(&state).await;
    let all_tracks = database::list_tracks(&state.db).await.unwrap();
    let mp3_track_id: Uuid = all_tracks
        .into_iter()
        .find(|t| t.file_path.ends_with("source_192.mp3"))
        .expect("scanned source_192.mp3")
        .id
        .into();

    // Requesting mp3_320 on a 192 kbps MP3 download must skip transcoding (works even with probe disabled!)
    let dl_skip = send_req(
        &app_probe_disabled,
        &format!("/api/v1/tracks/{}/download?quality=mp3_320", mp3_track_id),
        Some(OPERATOR_TOKEN),
        None,
    )
    .await;
    assert_eq!(dl_skip.status(), StatusCode::OK);
    let etag = dl_skip
        .headers()
        .get("ETag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        etag.contains("-original-"),
        "expected original ETag when skipping redundant MP3 transcode, got {}",
        etag
    );
    assert_eq!(dl_skip.headers().get("Content-Type").unwrap(), "audio/mpeg");
    let body = to_bytes(dl_skip.into_body(), usize::MAX).await.unwrap();
    assert_eq!(body.as_ref(), mp3_bytes.as_ref());

    // Range 206 & 416 on skipped-transcode download preserve consistent ETag
    let dl_range = send_req(
        &app_probe_disabled,
        &format!("/api/v1/tracks/{}/download?quality=mp3_320", mp3_track_id),
        Some(OPERATOR_TOKEN),
        Some("bytes=0-63"),
    )
    .await;
    assert_eq!(dl_range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        dl_range.headers().get("ETag").unwrap().to_str().unwrap(),
        etag
    );
    assert_eq!(
        dl_range
            .headers()
            .get("Content-Range")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("bytes 0-63/{}", mp3_bytes.len())
    );

    let dl_416 = send_req(
        &app_probe_disabled,
        &format!("/api/v1/tracks/{}/download?quality=mp3_320", mp3_track_id),
        Some(OPERATOR_TOKEN),
        Some("bytes=99999999-"),
    )
    .await;
    assert_eq!(dl_416.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    let _ = std::fs::remove_dir_all(root);
}
