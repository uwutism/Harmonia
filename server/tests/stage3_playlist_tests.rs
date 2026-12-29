use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use harmonia::config::Config;
use harmonia::database;
use harmonia::playlist_artwork::artwork_core;
use harmonia::state::AppState;
use sqlx::migrate::Migrator;
use tower::ServiceExt;
use uuid::Uuid;

fn build_multipart_image_body(
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> (String, Vec<u8>) {
    let boundary = "----harmonia-stage3-test-boundary";
    let mut body = Vec::with_capacity(bytes.len() + 256);
    body.extend_from_slice(
        format!(
            "--{}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            boundary, filename, content_type
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
    (boundary.to_string(), body)
}

fn esc(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

async fn setup_env_with(extra_cfg: &str) -> (Arc<AppState>, PathBuf, sqlx::SqlitePool) {
    let root = std::env::temp_dir().join(format!("harmonia-stage3-{}", Uuid::new_v4()));
    for d in ["music", "data", "cache", "logs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let db = root.join("data").join("test.db");
    std::fs::write(
        root.join("config.toml"),
        format!(
            "[server]\nhost = \"127.0.0.1\"\nport = 8080\n\n\
             [paths]\nmusic_dir = \"{}\"\ndata_dir = \"{}\"\ncache_dir = \"{}\"\nlogs_dir = \"{}\"\n\n\
             [database]\npath = \"{}\"\n\n[sync]\nrevision_table = \"library_revision\"\n{}",
            esc(&root.join("music")),
            esc(&root.join("data")),
            esc(&root.join("cache")),
            esc(&root.join("logs")),
            esc(&db),
            extra_cfg,
        ),
    )
    .unwrap();
    let cfg = Config::load(&root.join("config.toml")).unwrap();
    let pool = database::connect_pool(&db).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let state = Arc::new(AppState::new(cfg, pool.clone()));
    (state, root, pool)
}

fn router_with_auth(state: &Arc<AppState>) -> axum::Router {
    harmonia::api::router()
        .with_state(state.clone())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            harmonia::api::auth_check,
        ))
}

async fn send_req(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Vec<u8>,
    headers: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut b = Request::builder().method(method).uri(uri);
    for &(k, v) in headers {
        b = b.header(k, v);
    }
    let res = app
        .clone()
        .oneshot(b.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let hdrs = res.headers().clone();
    let bytes = to_bytes(res.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, hdrs, bytes.to_vec())
}

async fn api_json(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
    token: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut hdrs: Vec<(&str, String)> = Vec::new();
    let payload = match body {
        Some(v) => {
            hdrs.push(("content-type", "application/json".to_string()));
            v.to_string().into_bytes()
        }
        None => Vec::new(),
    };
    if let Some(tok) = token {
        hdrs.push(("authorization", format!("Bearer {}", tok)));
    }
    let refs: Vec<(&str, &str)> = hdrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (st, _resp_hdrs, raw) = send_req(app, method, uri, payload, &refs).await;
    let val = serde_json::from_slice(&raw).unwrap_or_else(
        |_| serde_json::json!({ "raw": String::from_utf8_lossy(&raw).to_string() }),
    );
    (st, val)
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
    out.extend_from_slice(&8000u32.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

fn valid_minimal_webp() -> Vec<u8> {
    // Valid RIFF/WEBP (>= 30 bytes) with VP8L lossless 2x1 header
    let chunk = vec![
        0x2Fu8, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let riff_size = (4 + 8 + chunk.len()) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(b"VP8L");
    out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
    out.extend_from_slice(&chunk);
    out
}

#[tokio::test]
async fn migration_0009_preserves_legacy_playlists_and_adds_revision() {
    let root = std::env::temp_dir().join(format!("harmonia-mig9-{}", Uuid::new_v4()));
    let mig_legacy = root.join("migrations_legacy");
    std::fs::create_dir_all(&mig_legacy).unwrap();

    // Copy 0001..=0008 only to build a pre-Stage-3 database.
    for entry in std::fs::read_dir("./migrations").unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("0009_") {
            std::fs::copy(entry.path(), mig_legacy.join(name)).unwrap();
        }
    }

    let db = root.join("legacy.db");
    let pool = database::connect_pool(&db).await.unwrap();
    Migrator::new(mig_legacy.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();

    // Seed pre-Stage-3 playlist & track entry directly without Stage 3 columns.
    let pl_id = Uuid::new_v4().to_string();
    let entry_id = Uuid::new_v4().to_string();
    let now = "2026-12-01T10:00:00Z";
    sqlx::query(
        "INSERT INTO playlists (id, name, description, artwork_path, created_at, updated_at) \
         VALUES (?, ?, ?, NULL, ?, ?)",
    )
    .bind(&pl_id)
    .bind("Legacy Favorites")
    .bind("From Stage 2")
    .bind(now)
    .bind(now)
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO playlist_tracks (id, playlist_id, track_id, position, fallback_title, fallback_artist, fallback_album, is_available, added_at) \
         VALUES (?, ?, NULL, 0, 'Saved Title', 'Saved Artist', 'Saved Album', 0, ?)",
    )
    .bind(&entry_id)
    .bind(&pl_id)
    .bind(now)
    .execute(&pool)
    .await
    .unwrap();

    // Now run full Stage 3 migration suite in-place.
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    let pl_uuid = Uuid::parse_str(&pl_id).unwrap();
    let detail = database::get_playlist_detail(&pool, &pl_uuid)
        .await
        .unwrap()
        .expect("legacy playlist preserved across migration 0009");
    assert_eq!(detail.playlist.name, "Legacy Favorites");
    assert_eq!(detail.playlist.revision, 1);
    assert_eq!(detail.playlist.track_count, 1);
    assert_eq!(
        detail.tracks[0].fallback_title.as_deref(),
        Some("Saved Title")
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn playlist_crud_reorder_duplicate_missing_track_unavailable_and_conflicts() {
    let (state, root, _pool) = setup_env_with("").await;
    let app = harmonia::api::router().with_state(state.clone());

    let album_dir = root
        .join("music")
        .join("Stage3 Artist")
        .join("Stage3 Album");
    std::fs::create_dir_all(&album_dir).unwrap();
    std::fs::write(album_dir.join("01 One.wav"), make_wav(8000)).unwrap();
    std::fs::write(album_dir.join("02 Two.wav"), make_wav(8000)).unwrap();

    let (st, _) = api_json(&app, "POST", "/api/v1/library/scan", None, None).await;
    assert_eq!(st, StatusCode::OK);
    let (_, tracks_val) = api_json(&app, "GET", "/api/v1/tracks", None, None).await;
    let tracks = tracks_val.as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    let t1_id = tracks[0]["id"].as_str().unwrap().to_string();
    let t2_id = tracks[1]["id"].as_str().unwrap().to_string();

    // 1. Create playlist -> revision = 1
    let (st, created) = api_json(
        &app,
        "POST",
        "/api/v1/playlists",
        Some(serde_json::json!({ "name": "Chill Mix", "description": "Evening" })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let pid = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["revision"].as_i64(), Some(1));
    assert!(created["artwork_path"].is_null());

    // 2. Rename with expected_revision = 1 -> revision = 2
    let (st, renamed) = api_json(
        &app,
        "PUT",
        &format!("/api/v1/playlists/{}", pid),
        Some(serde_json::json!({
            "name": "Late Night Mix",
            "description": "Updated desc",
            "expected_revision": 1
        })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(renamed["revision"].as_i64(), Some(2));
    assert_eq!(renamed["name"].as_str(), Some("Late Night Mix"));

    // 3. Stale revision conflict (409) must not apply
    let (st, conflict) = api_json(
        &app,
        "PATCH",
        &format!("/api/v1/playlists/{}", pid),
        Some(serde_json::json!({ "name": "Stale Overwrite", "expected_revision": 1 })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(conflict["current_revision"].as_i64(), Some(2));

    // 4. Add two tracks & reject duplicate with 409
    let (st, e1) = api_json(
        &app,
        "POST",
        &format!("/api/v1/playlists/{}/tracks", pid),
        Some(serde_json::json!({ "track_id": t1_id, "expected_revision": 2 })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let e1_id = e1["id"].as_str().unwrap().to_string();

    let (st, e2) = api_json(
        &app,
        "POST",
        &format!("/api/v1/playlists/{}/tracks", pid),
        Some(serde_json::json!({ "track_id": t2_id, "expected_revision": 3 })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let e2_id = e2["id"].as_str().unwrap().to_string();

    let (st, dup) = api_json(
        &app,
        "POST",
        &format!("/api/v1/playlists/{}/tracks", pid),
        Some(serde_json::json!({ "track_id": t1_id, "expected_revision": 4 })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(dup["duplicate"].as_bool(), Some(true));

    // 5. Reject invalid reorder permutation cleanly
    let (st, _) = api_json(
        &app,
        "PUT",
        &format!("/api/v1/playlists/{}/tracks/order", pid),
        Some(serde_json::json!({ "entry_ids": [e1_id], "expected_revision": 4 })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 6. Valid reorder swaps e2 before e1 -> revision = 5
    let (st, reordered) = api_json(
        &app,
        "PUT",
        &format!("/api/v1/playlists/{}/tracks/order", pid),
        Some(serde_json::json!({ "entry_ids": [e2_id, e1_id], "expected_revision": 4 })),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reordered["revision"].as_i64(), Some(5));
    assert_eq!(reordered["tracks"][0]["id"].as_str(), Some(e2_id.as_str()));
    assert_eq!(reordered["tracks"][0]["position"].as_i64(), Some(0));
    assert_eq!(reordered["tracks"][1]["id"].as_str(), Some(e1_id.as_str()));
    assert_eq!(reordered["tracks"][1]["position"].as_i64(), Some(1));

    // 7. Delete first entry (e2) and verify remaining entry compacts to position 0
    let (st, compacted) = api_json(
        &app,
        "DELETE",
        &format!(
            "/api/v1/playlists/{}/tracks/{}?expected_revision=5",
            pid, e2_id
        ),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(compacted["revision"].as_i64(), Some(6));
    let rem_tracks = compacted["tracks"].as_array().unwrap();
    assert_eq!(rem_tracks.len(), 1);
    assert_eq!(rem_tracks[0]["id"].as_str(), Some(e1_id.as_str()));
    assert_eq!(rem_tracks[0]["position"].as_i64(), Some(0));

    // 8. Remove source file from disk & rescan -> entry stays visible as unavailable with fallback metadata + bumped playlist revision
    std::fs::remove_file(album_dir.join("01 One.wav")).unwrap();
    let (st, _) = api_json(&app, "POST", "/api/v1/library/scan", None, None).await;
    assert_eq!(st, StatusCode::OK);

    let (st, after_missing) = api_json(
        &app,
        "GET",
        &format!("/api/v1/playlists/{}", pid),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        after_missing["revision"].as_i64().unwrap() > 6,
        "marking playlist track unavailable must bump playlist revision"
    );
    let tr0 = &after_missing["tracks"][0];
    assert_eq!(tr0["is_available"].as_bool(), Some(false));
    assert!(!tr0["fallback_title"].as_str().unwrap_or("").is_empty());

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn playlist_artwork_validation_replacement_deletion_auth_and_ws_sync() {
    let (state, root, pool) = setup_env_with("[auth]\ntokens = [\"admin-tok\"]\n").await;
    let app = router_with_auth(&state);

    // Seed an active paired Device token in SQLite directly.
    let device_token = "paired_dev_token_123456";
    let dev_id = Uuid::new_v4().to_string();
    let tok_hash = harmonia::crypto::hash_token(device_token);
    sqlx::query(
        "INSERT INTO devices (id, name, device_type, token_hash, created_at) \
         VALUES (?, 'Pixel 8', 'android', ?, '2026-12-02T00:00:00Z')",
    )
    .bind(&dev_id)
    .bind(&tok_hash)
    .execute(&pool)
    .await
    .unwrap();

    // Subscribe to live WS SyncHub event stream
    let mut rx = state.sync.subscribe();

    // 1. Unauthenticated request blocked cleanly
    let (st, _) = api_json(&app, "GET", "/api/v1/playlists", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 2. Paired device token is permitted on playlist routes, while admin routes remain 403 Forbidden
    let (st, _) = api_json(
        &app,
        "POST",
        "/api/v1/library/scan",
        None,
        Some(device_token),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = api_json(
        &app,
        "POST",
        "/api/v1/pairing/sessions",
        None,
        Some(device_token),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, pl) = api_json(
        &app,
        "POST",
        "/api/v1/playlists",
        Some(serde_json::json!({ "name": "Mobile Sync Mix" })),
        Some(device_token),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let pid = pl["id"].as_str().unwrap().to_string();
    let ev1 = rx.recv().await.unwrap();
    assert_eq!(ev1.r#type, "playlist.created");

    // 3. Reject invalid/corrupt artwork uploads (magic spoof, SVG, oversized)
    let upload_uri = format!("/api/v1/playlists/{}/artwork", pid);
    let (boundary, corrupt_body) =
        build_multipart_image_body("cover.png", "image/png", b"NOT_A_PNG_FILE");
    let ctype = format!("multipart/form-data; boundary={}", boundary);
    let auth_hdr = format!("Bearer {}", device_token);
    let (st, _, _) = send_req(
        &app,
        "POST",
        &upload_uri,
        corrupt_body,
        &[("authorization", &auth_hdr), ("content-type", &ctype)],
    )
    .await;
    assert!(st.is_client_error(), "corrupt PNG must be rejected: {}", st);

    let (boundary_svg, svg_body) =
        build_multipart_image_body("evil.svg", "image/svg+xml", b"<svg onload='alert(1)'/>");
    let ctype_svg = format!("multipart/form-data; boundary={}", boundary_svg);
    let (st, _, _) = send_req(
        &app,
        "POST",
        &upload_uri,
        svg_body,
        &[("authorization", &auth_hdr), ("content-type", &ctype_svg)],
    )
    .await;
    assert!(st.is_client_error(), "SVG must be rejected: {}", st);

    let oversized = vec![0x89u8; artwork_core::MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES + 128];
    let (boundary_big, big_body) = build_multipart_image_body("big.png", "image/png", &oversized);
    let ctype_big = format!("multipart/form-data; boundary={}", boundary_big);
    let (st, _, _) = send_req(
        &app,
        "POST",
        &upload_uri,
        big_body,
        &[("authorization", &auth_hdr), ("content-type", &ctype_big)],
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // 4. Upload valid PNG artwork -> GET artwork returns bytes, JSON hides filesystem path!
    let valid_png = artwork_core::encode_rgba_png(
        &[
            120, 191, 232, 255, 8, 10, 12, 255, 1, 2, 3, 255, 4, 5, 6, 255,
        ],
        2,
        2,
    )
    .unwrap();
    let (b_png, body_png) = build_multipart_image_body("cover.png", "image/png", &valid_png);
    let ct_png = format!("multipart/form-data; boundary={}", b_png);
    let (st, _, resp_raw) = send_req(
        &app,
        "POST",
        &upload_uri,
        body_png,
        &[("authorization", &auth_hdr), ("content-type", &ct_png)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let updated_pl: serde_json::Value = serde_json::from_slice(&resp_raw).unwrap();
    assert_eq!(updated_pl["has_artwork"].as_bool(), Some(true));
    assert_eq!(
        updated_pl["artwork_path"].as_str(),
        Some(format!("/api/v1/playlists/{}/artwork", pid).as_str())
    );
    let ev2 = rx.recv().await.unwrap();
    assert_eq!(ev2.r#type, "playlist.artwork_updated");

    let (st, hdrs, img_bytes) = send_req(
        &app,
        "GET",
        &format!("/api/v1/playlists/{}/artwork", pid),
        Vec::new(),
        &[("authorization", &auth_hdr)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(img_bytes, valid_png);
    assert_eq!(
        hdrs.get("content-type").and_then(|v| v.to_str().ok()),
        Some("image/png")
    );

    let art_dir = root.join("cache").join("playlist_artwork");
    assert_eq!(std::fs::read_dir(&art_dir).unwrap().count(), 1);

    // 5. Replace artwork with valid WebP -> previous PNG deleted cleanly!
    let valid_webp = valid_minimal_webp();
    let (b_webp, body_webp) = build_multipart_image_body("cover.webp", "image/webp", &valid_webp);
    let ct_webp = format!("multipart/form-data; boundary={}", b_webp);
    let (st, _, _) = send_req(
        &app,
        "POST",
        &upload_uri,
        body_webp,
        &[("authorization", &auth_hdr), ("content-type", &ct_webp)],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let _ev3 = rx.recv().await.unwrap();
    assert_eq!(
        std::fs::read_dir(&art_dir).unwrap().count(),
        1,
        "replacing artwork must remove old cover file from disk"
    );

    // 6. Delete playlist cleans up artwork on disk and emits WS playlist.deleted event
    let (st, _) = api_json(
        &app,
        "DELETE",
        &format!("/api/v1/playlists/{}", pid),
        None,
        Some(device_token),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(std::fs::read_dir(&art_dir).unwrap().count(), 0);
    let ev_del = rx.recv().await.unwrap();
    assert_eq!(ev_del.r#type, "playlist.deleted");

    let (st, _, _) = send_req(
        &app,
        "GET",
        &format!("/api/v1/playlists/{}/artwork", pid),
        Vec::new(),
        &[("authorization", &auth_hdr)],
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&root);
}
