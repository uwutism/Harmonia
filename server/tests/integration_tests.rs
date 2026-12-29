use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use harmonia::state::AppState;
use tower::ServiceExt;

fn esc(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Temp config + database in a throwaway directory, mirroring main.rs startup.
async fn test_env() -> (Arc<AppState>, PathBuf) {
    test_env_with("").await
}

/// Same as test_env, with extra config sections appended (e.g. [auth]).
async fn test_env_with(extra: &str) -> (Arc<AppState>, PathBuf) {
    let root = std::env::temp_dir().join(format!("harmonia-test-{}", uuid::Uuid::new_v4()));
    for d in ["music", "data", "cache", "logs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let db = root.join("data").join("test.db");
    std::fs::write(
        root.join("config.toml"),
        format!(
            "[server]\nhost = \"127.0.0.1\"\nport = 8080\n\n[paths]\nmusic_dir = \"{}\"\ndata_dir = \"{}\"\ncache_dir = \"{}\"\nlogs_dir = \"{}\"\n\n[database]\npath = \"{}\"\n\n[sync]\nrevision_table = \"library_revision\"\n{}",
            esc(root.join("music").as_path()),
            esc(root.join("data").as_path()),
            esc(root.join("cache").as_path()),
            esc(root.join("logs").as_path()),
            esc(&db),
            extra,
        ),
    )
    .unwrap();

    let config = harmonia::config::Config::load(&root.join("config.toml")).unwrap();
    let pool = sqlx::SqlitePool::connect(&format!("sqlite:{}?mode=rwc", esc(&db)))
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    (Arc::new(AppState::new(config, pool)), root)
}

fn app(state: &Arc<AppState>) -> axum::Router {
    harmonia::api::router().with_state(state.clone())
}

async fn req(
    state: &Arc<AppState>,
    method: &str,
    uri: &str,
    body: Vec<u8>,
    content_type: &str,
) -> (StatusCode, Vec<u8>) {
    let r = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", content_type)
        .body(Body::from(body))
        .unwrap();
    let res = app(state).oneshot(r).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, bytes.to_vec())
}

/// GET/POST without a Range header (helper above adds one; build manually here).
async fn req_range(
    state: &Arc<AppState>,
    method: &str,
    uri: &str,
    range: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(r) = range {
        b = b.header("range", r);
    }
    let r = b.body(Body::empty()).unwrap();
    let res = app(state).oneshot(r).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, headers, bytes.to_vec())
}

/// Minimal valid mono 16-bit PCM WAV; Lofty can read its properties.
fn make_wav(samples: u32) -> Vec<u8> {
    let mut data = vec![0u8; samples as usize * 2];
    for (i, s) in data.chunks_exact_mut(2).enumerate() {
        let v = ((i as f32 * 0.05).sin() * 10_000.0) as i16;
        s.copy_from_slice(&v.to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&8_000u32.to_le_bytes());
    out.extend_from_slice(&16_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

#[test]
fn parse_range_behavior() {
    use harmonia::audio::streaming::parse_range;
    assert_eq!(parse_range(None, 100), Ok(None));
    assert_eq!(parse_range(Some("bytes=0-"), 100), Ok(Some((0, 99))));
    assert_eq!(parse_range(Some("bytes=10-19"), 100), Ok(Some((10, 19))));
    assert_eq!(parse_range(Some("bytes=10-9999"), 100), Ok(Some((10, 99))));
    assert_eq!(parse_range(Some("bytes=-5"), 100), Ok(Some((95, 99))));
    assert_eq!(parse_range(Some("bytes=5-0"), 100), Err(()));
    assert_eq!(parse_range(Some("bytes=100-"), 100), Err(()));
    assert_eq!(parse_range(Some("garbage"), 100), Err(()));
}

#[tokio::test]
async fn scan_idempotent_crud_and_stream() {
    let (state, root) = test_env().await;
    let wav = make_wav(8000); // 1 second at 8 kHz
    std::fs::write(root.join("music").join("song.wav"), &wav).unwrap();

    // initial scan registers the track
    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["tracks_added"], 1);

    // second scan is a no-op
    let (_, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["tracks_added"], 0);

    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(tracks.len(), 1);
    let track_id = tracks[0]["id"].as_str().unwrap().to_string();

    // track detail exposes the artists array (multiple artists per track)
    let (st, b) = req(
        &state,
        "GET",
        &format!("/api/v1/tracks/{track_id}"),
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["title"], "song");
    assert!(v["artists"].is_array());

    // full stream: 200 + Content-Length + Accept-Ranges
    let (st, h, body) = req_range(&state, "GET", &format!("/api/v1/stream/{track_id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body.len(), wav.len());
    assert_eq!(
        h.get("content-length").unwrap().to_str().unwrap(),
        wav.len().to_string()
    );
    assert_eq!(h.get("accept-ranges").unwrap(), "bytes");
    assert_eq!(h.get("content-type").unwrap(), "audio/wav");

    // partial stream: 206
    let (st, h, body) = req_range(
        &state,
        "GET",
        &format!("/api/v1/stream/{track_id}"),
        Some("bytes=0-9"),
    )
    .await;
    assert_eq!(st, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        h.get("content-range").unwrap().to_str().unwrap(),
        format!("bytes 0-9/{}", wav.len()).as_str()
    );
    assert_eq!(body, wav[0..10].to_vec());

    // unsatisfiable range: 416
    let (st, _, _) = req_range(
        &state,
        "GET",
        &format!("/api/v1/stream/{track_id}"),
        Some("bytes=99999-"),
    )
    .await;
    assert_eq!(st, StatusCode::RANGE_NOT_SATISFIABLE);

    // library status + revision advanced by the scan
    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/library",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert!(v["revision"].as_u64().unwrap() >= 1);
    assert_eq!(v["counts"]["tracks"], 1);

    // artist CRUD: create, update, delete
    let body = br#"{"name": "Test Artist"}"#;
    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/artists",
        body.to_vec(),
        "application/json",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let artist_id = v["id"].as_str().unwrap().to_string();
    let (st, _) = req(
        &state,
        "PATCH",
        &format!("/api/v1/artists/{artist_id}"),
        br#"{"sort_name": "Test"}"#.to_vec(),
        "application/json",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, b) = req(
        &state,
        "DELETE",
        &format!("/api/v1/artists/{artist_id}"),
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&b).unwrap()["deleted"],
        true
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn upload_tracks_with_collision_and_rejection() {
    let (state, root) = test_env().await;
    let wav = make_wav(8000);

    let mut body = Vec::new();
    body.extend_from_slice(b"--tb\r\nContent-Disposition: form-data; name=\"artist\"\r\n\r\nTest Artist\r\n--tb\r\nContent-Disposition: form-data; name=\"files\"; filename=\"song.wav\"\r\nContent-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(&wav);
    body.extend_from_slice(b"\r\n--tb--\r\n");

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/upload",
        body,
        "multipart/form-data; boundary=tb",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["count"], 1);
    assert_eq!(v["uploaded"][0]["name"], "song.wav");

    // file landed in the music directory, not the cache
    assert!(root.join("music").join("Uploads").join("song.wav").exists());

    // same name again gets a distinct destination
    let mut body = Vec::new();
    body.extend_from_slice(b"--tb\r\nContent-Disposition: form-data; name=\"files\"; filename=\"song.wav\"\r\nContent-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(&wav);
    body.extend_from_slice(b"\r\n--tb--\r\n");
    let (_, b) = req(
        &state,
        "POST",
        "/api/v1/upload",
        body,
        "multipart/form-data; boundary=tb",
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["uploaded"][0]["name"], "song-1.wav");

    // both uploads are tracked
    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(tracks.len(), 2);

    // non-audio file is rejected
    let mut body = Vec::new();
    body.extend_from_slice(b"--tb\r\nContent-Disposition: form-data; name=\"files\"; filename=\"notes.txt\"\r\n\r\nhello\r\n--tb--\r\n");
    let (st, _) = req(
        &state,
        "POST",
        "/api/v1/upload",
        body,
        "multipart/form-data; boundary=tb",
    )
    .await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn sync_events_carry_type_and_revision() {
    let (state, root) = test_env().await;
    let mut rx = state.sync.subscribe();

    harmonia::storage::watcher::bump_and_publish(
        &state,
        "track.created",
        serde_json::json!({ "id": "x" }),
    )
    .await;

    let ev = rx.recv().await.unwrap();
    assert_eq!(ev.r#type, "track.created");
    assert_eq!(
        ev.revision,
        state.revision.load(std::sync::atomic::Ordering::SeqCst)
    );
    assert_eq!(ev.revision, 1);
    assert!(ev.data.is_object());

    let _ = std::fs::remove_dir_all(&root);
}

async fn hit(app: &axum::Router, uri: &str, hdr: Option<(&str, &str)>) -> StatusCode {
    let mut b = Request::builder().uri(uri);
    if let Some((k, v)) = hdr {
        b = b.header(k, v);
    }
    let res = app
        .clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap();
    res.status()
}

#[tokio::test]
async fn auth_enforced_when_tokens_configured() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    assert_eq!(
        hit(&app, "/api/v1/library", None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        hit(
            &app,
            "/api/v1/library",
            Some(("authorization", "Bearer t0k3n"))
        )
        .await,
        StatusCode::OK
    );
    // ?token= query fallback is gone; header auth is the only method
    assert_eq!(
        hit(&app, "/api/v1/library?token=t0k3n", None).await,
        StatusCode::UNAUTHORIZED
    );
    // health stays open so devices can probe connectivity without a token
    assert_eq!(hit(&app, "/api/v1/health", None).await, StatusCode::OK);

    let _ = std::fs::remove_dir_all(&root);
}

/// No `[auth]` tokens configured: everything outside the public allowlist is
/// rejected, even with a Bearer header (fail closed).
#[tokio::test]
async fn auth_fails_closed_when_no_tokens_configured() {
    let (state, root) = test_env().await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    assert_eq!(
        hit(
            &app,
            "/api/v1/library",
            Some(("authorization", "Bearer t0k3n"))
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    // public allowlist still works
    assert_eq!(hit(&app, "/api/v1/health", None).await, StatusCode::OK);

    let _ = std::fs::remove_dir_all(&root);
}

// --- v2 crypto helpers (mirror the server's construction) ---
struct AndroidKeypair {
    secret: x25519_dalek::ReusableSecret,
    public_hex: String,
}

impl AndroidKeypair {
    fn generate() -> Self {
        let secret = x25519_dalek::ReusableSecret::random();
        let public = x25519_dalek::PublicKey::from(&secret);
        Self {
            public_hex: hex::encode(public.to_bytes()),
            secret,
        }
    }

    fn decrypt(
        &self,
        delivery: &serde_json::Value,
        pairing_request_id: &str,
        pairing_session_id: &str,
        device_id: &str,
    ) -> String {
        let aad_bytes = aad_bytes(
            pairing_request_id,
            pairing_session_id,
            device_id,
            delivery["delivery_expires_at"].as_str().unwrap(),
        );
        let server_public = x25519_dalek::PublicKey::from(
            <[u8; 32]>::try_from(
                hex::decode(delivery["ephemeral_public_key"].as_str().unwrap())
                    .unwrap()
                    .as_slice(),
            )
            .unwrap(),
        );
        let shared = self.secret.diffie_hellman(&server_public);

        let mut info = Vec::new();
        info.extend_from_slice(b"harmonia-pairing-v2");
        info.push(0);
        info.extend_from_slice(pairing_request_id.as_bytes());
        info.push(0);
        info.extend_from_slice(device_id.as_bytes());

        let salt = hex::decode(delivery["payload_salt"].as_str().unwrap()).unwrap();
        let key = hkdf_sha256(shared.as_bytes(), &salt, &info);

        let nonce = hex::decode(delivery["payload_nonce"].as_str().unwrap()).unwrap();
        let ciphertext = hex::decode(delivery["encrypted_payload"].as_str().unwrap()).unwrap();

        let cipher = chacha20poly1305::XChaCha20Poly1305::new_from_slice(&key).unwrap();
        let plain = cipher
            .decrypt(
                chacha20poly1305::XNonce::from_slice(&nonce),
                chacha20poly1305::aead::Payload {
                    msg: &ciphertext,
                    aad: &aad_bytes,
                },
            )
            .unwrap();
        String::from_utf8(plain).unwrap()
    }
}

fn aad_bytes(
    pairing_request_id: &str,
    pairing_session_id: &str,
    device_id: &str,
    delivery_expires_at: &str,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"harmonia-pairing-v2");
    out.push(0);
    out.extend_from_slice(&2u32.to_le_bytes());
    out.push(0);
    out.extend_from_slice(pairing_request_id.as_bytes());
    out.push(0);
    out.extend_from_slice(pairing_session_id.as_bytes());
    out.push(0);
    out.extend_from_slice(device_id.as_bytes());
    out.push(0);
    out.extend_from_slice(delivery_expires_at.as_bytes());
    out
}

fn hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let hk = hkdf::Hkdf::<sha2::Sha256>::new(Some(salt), ikm);
    let mut okm = [0u8; 32];
    hk.expand(info, &mut okm).unwrap();
    okm
}

use chacha20poly1305::aead::{Aead, KeyInit};

/// Full v2 pairing lifecycle: session -> request (with public key) -> approve
/// (no token) -> one-time encrypted delivery -> decrypt -> device-token auth -> revoke.
#[tokio::test]
async fn pairing_lifecycle_and_device_token_auth() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    async fn req_auth(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Vec<u8>,
        hdr: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        let res = app
            .clone()
            .oneshot(b.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    // create a pairing session (authenticated)
    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/sessions",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let session: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let pairing_id = session["pairing_id"].as_str().unwrap().to_string();
    let pairing_code = session["pairing_code"].as_str().unwrap().to_string();
    assert!(!pairing_id.is_empty() && !pairing_code.is_empty());

    // Android generates an ephemeral keypair
    let android = AndroidKeypair::generate();

    // submit a pairing request with the public key (public, validated by code)
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"Test Phone\",\"device_type\":\"android\",\"public_key\":\"{}\"}}",
        pairing_id, pairing_code, android.public_hex
    );
    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let req: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let request_id = req["id"].as_str().unwrap().to_string();

    // wrong code is rejected
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"wrong\",\"device_name\":\"Bad\",\"public_key\":\"{}\"}}",
        pairing_id, android.public_hex
    );
    let (st, _) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // empty device name is rejected
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"  \",\"public_key\":\"{}\"}}",
        pairing_id, pairing_code, android.public_hex
    );
    let (st, _) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // invalid public key is rejected
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"Bad Key\",\"public_key\":\"zz\"}}",
        pairing_id, pairing_code
    );
    let (st, _) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // list pending (authenticated)
    let (st, b) = req_auth(
        &app,
        "GET",
        "/api/v1/pairing/requests/pending",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let pending: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["id"], request_id);

    // approve (authenticated) -> device_id + one-time delivery capability, NO token
    let (st, b) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/approve", request_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let approval: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let device_id = approval["device_id"].as_str().unwrap().to_string();
    assert!(!device_id.is_empty());
    assert_eq!(approval["status"], "approved_delivery_pending");
    let capability = approval["delivery_capability"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(capability.len(), 64, "capability must be 256-bit hex");
    assert!(approval["delivery_expires_at"].as_str().is_some());
    assert!(
        approval.get("token").is_none(),
        "approval must not contain a token"
    );
    assert!(
        approval.get("plaintext_token").is_none(),
        "approval must not contain a plaintext token"
    );

    // poll with the delivery capability (Authorization header, never in the URL)
    let cap = format!("Bearer {}", capability);
    let (st, b) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", request_id),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let delivery: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(delivery["status"], "approved_delivery_pending");
    assert!(
        delivery.get("encrypted_payload").is_some(),
        "poll must return the encrypted payload"
    );
    assert!(
        delivery.get("token").is_none(),
        "delivery must not contain a plaintext token"
    );

    // decrypt the payload with the Android private key
    let device_token = android.decrypt(&delivery, &request_id, &pairing_id, &device_id);
    assert!(!device_token.is_empty());

    // retryable: a repeated poll returns the identical encrypted fields
    let (st, b2) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", request_id),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        b, b2,
        "repeated polls must return identical encrypted fields"
    );

    // ACK ends the delivery; no payload is handed out afterwards
    let (st, b) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/ack", request_id),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ack: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(ack["status"], "delivery_acknowledged");
    assert!(ack["acknowledged_at"].as_str().is_some());

    let (st, b) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", request_id),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let status: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(status["status"], "delivery_acknowledged");
    assert!(
        status.get("encrypted_payload").is_none(),
        "ACKed delivery must not return the payload"
    );

    // device token works on an authenticated read-only route
    let (st, _) = req_auth(
        &app,
        "GET",
        "/api/v1/library",
        Vec::new(),
        Some(("authorization", &format!("Bearer {}", device_token))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // device token is allowed on GET /api/v1/devices (Android Devices UI)
    let (st, b) = req_auth(
        &app,
        "GET",
        "/api/v1/devices",
        Vec::new(),
        Some(("authorization", &format!("Bearer {}", device_token))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let devices: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(devices.len(), 1);

    // device token on a write route is recognized but forbidden (403, not 401)
    let (st, _) = req_auth(
        &app,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        Some(("authorization", &format!("Bearer {}", device_token))),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // list devices (authenticated) shows the new device
    let (st, b) = req_auth(
        &app,
        "GET",
        "/api/v1/devices",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let devices: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["id"], device_id);

    // revoke the device (authenticated)
    let (st, _) = req_auth(
        &app,
        "DELETE",
        &format!("/api/v1/devices/{}", device_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // revoked device token is now rejected
    let (st, _) = req_auth(
        &app,
        "GET",
        "/api/v1/library",
        Vec::new(),
        Some(("authorization", &format!("Bearer {}", device_token))),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&root);
}

/// Full v2 pairing lifecycle: session -> request -> reject -> approve after reject -> 404.
#[tokio::test]
async fn pairing_reject_and_approve_after_reject() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    async fn req_auth(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Vec<u8>,
        hdr: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        let res = app
            .clone()
            .oneshot(b.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/sessions",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let session: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let pairing_id = session["pairing_id"].as_str().unwrap().to_string();
    let pairing_code = session["pairing_code"].as_str().unwrap().to_string();

    let android = AndroidKeypair::generate();
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"Bad Device\",\"public_key\":\"{}\"}}",
        pairing_id, pairing_code, android.public_hex
    );
    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let req: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let request_id = req["id"].as_str().unwrap().to_string();

    // reject (authenticated)
    let (st, _) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/reject", request_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // approve after reject -> 404
    let (st, _) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/approve", request_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // reject again -> 404 (already rejected)
    let (st, _) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/reject", request_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&root);
}

/// Retryable delivery: concurrent and repeated polls all return the identical
/// encrypted payload; ACK ends delivery and duplicate ACKs are idempotent.
#[tokio::test]
async fn pairing_retryable_delivery_and_concurrent_polls() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    async fn req_auth(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Vec<u8>,
        hdr: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        let res = app
            .clone()
            .oneshot(b.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    // create session + request
    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/sessions",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let session: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let pairing_id = session["pairing_id"].as_str().unwrap().to_string();
    let pairing_code = session["pairing_code"].as_str().unwrap().to_string();

    let android = AndroidKeypair::generate();
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"Test Phone\",\"public_key\":\"{}\"}}",
        pairing_id, pairing_code, android.public_hex
    );
    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let req: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let request_id = req["id"].as_str().unwrap().to_string();

    // approve -> delivery capability
    let (st, b) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/approve", request_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let approval: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let capability = approval["delivery_capability"]
        .as_str()
        .unwrap()
        .to_string();
    let cap = format!("Bearer {}", capability);

    // two concurrent polls both get the identical payload (no single winner)
    let uri = format!("/api/v1/pairing/requests/{}", request_id);
    let (res1, res2) = tokio::join!(
        req_auth(
            &app,
            "GET",
            &uri,
            Vec::new(),
            Some(("authorization", cap.as_str()))
        ),
        req_auth(
            &app,
            "GET",
            &uri,
            Vec::new(),
            Some(("authorization", cap.as_str()))
        ),
    );

    let mut first: Option<Vec<u8>> = None;
    for (st, b) in [res1, res2] {
        assert_eq!(st, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert!(
            v.get("encrypted_payload").is_some(),
            "every poll while pending returns the payload"
        );
        match &first {
            Some(f) => assert_eq!(*f, b, "concurrent polls must return identical fields"),
            None => first = Some(b),
        }
    }

    // a third poll still returns the payload (retryable until ACK/expiry)
    let (st, b) = req_auth(
        &app,
        "GET",
        &uri,
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert!(v.get("encrypted_payload").is_some());

    // ACK, then duplicate ACKs stay idempotent
    for _ in 0..3 {
        let (st, b) = req_auth(
            &app,
            "POST",
            &format!("{}/ack", uri),
            Vec::new(),
            Some(("authorization", cap.as_str())),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let a: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(a["status"], "delivery_acknowledged");
        assert!(a["acknowledged_at"].as_str().is_some());
    }

    // after ACK the payload is gone
    let (st, b) = req_auth(
        &app,
        "GET",
        &uri,
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert!(v.get("encrypted_payload").is_none());

    let _ = std::fs::remove_dir_all(&root);
}

/// No plaintext token is stored in the database after approval.
#[tokio::test]
async fn pairing_no_plaintext_token_in_db() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    async fn req_auth(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Vec<u8>,
        hdr: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        let res = app
            .clone()
            .oneshot(b.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/sessions",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let session: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let pairing_id = session["pairing_id"].as_str().unwrap().to_string();
    let pairing_code = session["pairing_code"].as_str().unwrap().to_string();

    let android = AndroidKeypair::generate();
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"Test Phone\",\"public_key\":\"{}\"}}",
        pairing_id, pairing_code, android.public_hex
    );
    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let req: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let request_id = req["id"].as_str().unwrap().to_string();

    let (st, _) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/approve", request_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // inspect the DB directly
    let row: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT plaintext_token, token_hash FROM pairing_requests WHERE id = ?")
            .bind(&request_id)
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert!(row.0.is_none(), "plaintext_token must be NULL");
    assert!(row.1.is_some(), "token_hash must be stored");

    // devices table stores only the hash
    let device_row: (String,) = sqlx::query_as(
        "SELECT token_hash FROM devices WHERE id = (SELECT device_id FROM pairing_requests WHERE id = ?)"
    )
    .bind(&request_id)
    .fetch_one(&state.db)
    .await
    .unwrap();
    assert!(!device_row.0.is_empty());

    let _ = std::fs::remove_dir_all(&root);
}

/// 120s expiry window, and 'expired' deliveries are not handed out (410).
#[tokio::test]
async fn pairing_expired_delivery_not_handed_out() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    async fn req_auth(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Vec<u8>,
        hdr: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        let res = app
            .clone()
            .oneshot(b.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/sessions",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let session: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let pairing_id = session["pairing_id"].as_str().unwrap().to_string();
    let pairing_code = session["pairing_code"].as_str().unwrap().to_string();

    let android = AndroidKeypair::generate();
    let body = format!(
        "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"Test Phone\",\"public_key\":\"{}\"}}",
        pairing_id, pairing_code, android.public_hex
    );
    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/requests",
        body.into_bytes(),
        Some(("content-type", "application/json")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let req: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let request_id = req["id"].as_str().unwrap().to_string();

    let (st, b) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/approve", request_id),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let approval: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let capability = approval["delivery_capability"]
        .as_str()
        .unwrap()
        .to_string();

    // expiry is fixed ~120s after approval
    let exp =
        chrono::DateTime::parse_from_rfc3339(approval["delivery_expires_at"].as_str().unwrap())
            .unwrap();
    let secs = (exp.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    assert!(
        (110..=130).contains(&secs),
        "delivery_expires_at must be ~120s after approval, got {}s",
        secs
    );

    // force-expire the delivery
    sqlx::query("UPDATE pairing_requests SET delivery_expires_at = ? WHERE id = ?")
        .bind("2020-01-01T00:00:00Z")
        .bind(&request_id)
        .execute(&state.db)
        .await
        .unwrap();

    let cap = format!("Bearer {}", capability);

    // expired delivery: poll is 410, payload never handed out
    let (st, _) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", request_id),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::GONE);

    // ACK after expiry also fails
    let (st, _) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/ack", request_id),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::GONE);

    // expiry transition is atomic and clears the ciphertext
    let row: (String, Option<Vec<u8>>, Option<String>) = sqlx::query_as(
        "SELECT status, encrypted_payload, delivery_capability_hash FROM pairing_requests WHERE id = ?"
    )
    .bind(&request_id)
    .fetch_one(&state.db)
    .await
    .unwrap();
    assert_eq!(row.0, "expired");
    assert!(row.1.is_none(), "ciphertext must be cleared on expiry");
    assert!(row.2.is_some(), "capability hash is preserved on expiry");

    let _ = std::fs::remove_dir_all(&root);
}

/// Capability security: 256-bit, header-only, bound to the exact request id,
/// stored hash-only, and never echoed back in responses.
#[tokio::test]
async fn pairing_capability_security() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    async fn req_auth(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Vec<u8>,
        hdr: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        let res = app
            .clone()
            .oneshot(b.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    let (st, b) = req_auth(
        &app,
        "POST",
        "/api/v1/pairing/sessions",
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let session: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let pairing_id = session["pairing_id"].as_str().unwrap().to_string();
    let pairing_code = session["pairing_code"].as_str().unwrap().to_string();

    // two requests under one session, so the capability can be proven bound to one id
    let android = AndroidKeypair::generate();
    let mut request_ids = Vec::new();
    for name in ["Phone A", "Phone B"] {
        let body = format!(
            "{{\"pairing_id\":\"{}\",\"pairing_code\":\"{}\",\"device_name\":\"{}\",\"public_key\":\"{}\"}}",
            pairing_id, pairing_code, name, android.public_hex
        );
        let (st, b) = req_auth(
            &app,
            "POST",
            "/api/v1/pairing/requests",
            body.into_bytes(),
            Some(("content-type", "application/json")),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        request_ids.push(
            serde_json::from_slice::<serde_json::Value>(&b).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let (req_a, req_b) = (request_ids[0].clone(), request_ids[1].clone());

    // no capability, wrong capability, or capability in the query are all rejected
    let (st, _) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", req_a),
        Vec::new(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", req_a),
        Vec::new(),
        Some(("authorization", "Bearer deadbeef")),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _) = req_auth(
        &app,
        "GET",
        &format!(
            "/api/v1/pairing/requests/{}?delivery_capability=deadbeef",
            req_a
        ),
        Vec::new(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // approve A -> capability returned exactly once, 256-bit hex
    let (st, b) = req_auth(
        &app,
        "POST",
        &format!("/api/v1/pairing/requests/{}/approve", req_a),
        Vec::new(),
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let approval: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let capability = approval["delivery_capability"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(capability.len(), 64, "capability must be 256-bit hex");
    assert_eq!(approval["status"], "approved_delivery_pending");

    // stored hash-only: exact SHA-256 hex, and no column holds the plaintext
    use sqlx::Column as _;
    use sqlx::Row as _;
    let row = sqlx::query("SELECT * FROM pairing_requests WHERE id = ?")
        .bind(&req_a)
        .fetch_one(&state.db)
        .await
        .unwrap();
    let idx = row
        .columns()
        .iter()
        .position(|c| c.name() == "delivery_capability_hash")
        .unwrap();
    assert_eq!(
        row.get::<String, _>(idx),
        harmonia::crypto::hash_token(&capability)
    );
    let mut leaked = false;
    for i in 0..row.columns().len() {
        if let Ok(s) = row.try_get::<String, _>(i) {
            if s.contains(&capability) {
                leaked = true;
            }
        }
        if let Ok(blob) = row.try_get::<Vec<u8>, _>(i) {
            if blob.windows(64).any(|w| w == capability.as_bytes()) {
                leaked = true;
            }
        }
    }
    assert!(!leaked, "capability must never be stored in plaintext");

    // valid capability on the exact request -> 200, and it never appears in the response
    let cap = format!("Bearer {}", capability);
    let (st, b) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", req_a),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&b).contains(&capability));

    // the same capability on a different request id is rejected
    let (st, _) = req_auth(
        &app,
        "GET",
        &format!("/api/v1/pairing/requests/{}", req_b),
        Vec::new(),
        Some(("authorization", cap.as_str())),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&root);
}

/// Migration 0005 maps legacy v2 states additively: 'delivered' becomes
/// 'delivery_acknowledged', 'approved' becomes 'expired', ciphertext is
/// cleared for terminal rows, and device credentials are preserved.
#[tokio::test]
async fn pairing_migration_legacy_state_mapping() {
    let root =
        std::env::temp_dir().join(format!("harmonia-migration-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("data")).unwrap();
    let db = root.join("data").join("test.db");
    let pool = sqlx::SqlitePool::connect(&format!("sqlite:{}?mode=rwc", esc(&db)))
        .await
        .unwrap();

    async fn run_sql_file(pool: &sqlx::SqlitePool, file: &str) {
        let content = std::fs::read_to_string(file).unwrap();
        let sql: String = content
            .lines()
            .filter(|l| !l.trim_start().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        for stmt in sql.split(';') {
            let s = stmt.trim().to_string();
            if !s.is_empty() {
                sqlx::query(sqlx::AssertSqlSafe(s))
                    .execute(pool)
                    .await
                    .unwrap();
            }
        }
    }

    // legacy schema: migrations 0001..0004 only, then seed pre-v2.1 rows
    for f in [
        "0001_init.sql",
        "0002_genres.sql",
        "0003_pairing.sql",
        "0004_pairing_security_v2.sql",
    ] {
        run_sql_file(
            &pool,
            &format!("{}/migrations/{}", env!("CARGO_MANIFEST_DIR"), f),
        )
        .await;
    }

    let now = chrono::Utc::now().to_rfc3339();
    let later = (chrono::Utc::now() + chrono::Duration::seconds(120)).to_rfc3339();
    let cipher: Vec<u8> = b"legacy-ciphertext".to_vec();
    let nonce: Vec<u8> = b"nonce".to_vec();
    let salt: Vec<u8> = b"salt".to_vec();
    let epk = "aa".repeat(32);

    sqlx::query("INSERT INTO pairing_sessions (id, code_hash, expires_at, status, created_at) VALUES ('sess-legacy', 'hash', ?, 'pending', ?)")
        .bind(&later)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

    let insert_legacy = "INSERT INTO pairing_requests (id, pairing_id, device_name, device_type, status, device_id, token_hash, public_key, encrypted_payload, payload_nonce, payload_salt, ephemeral_public_key, delivery_expires_at, delivered_at, created_at, updated_at) VALUES (?, 'sess-legacy', 'Phone', 'android', ?, 'dev-1', 'th-1', 'pk', ?, ?, ?, ?, ?, ?, ?, ?)";
    // 'approved': no capability exists for this row, so it cannot be retried
    sqlx::query(insert_legacy)
        .bind("req-approved")
        .bind("approved")
        .bind(&cipher)
        .bind(&nonce)
        .bind(&salt)
        .bind(&epk)
        .bind(&later)
        .bind(None::<String>)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
    // 'delivered': the token was already handed out once
    sqlx::query(insert_legacy)
        .bind("req-delivered")
        .bind("delivered")
        .bind(&cipher)
        .bind(&nonce)
        .bind(&salt)
        .bind(&epk)
        .bind(&now)
        .bind(Some(now.clone()))
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
    // states that must stay unchanged
    for (id, status) in [
        ("req-pending", "pending"),
        ("req-rejected", "rejected"),
        ("req-expired", "expired"),
    ] {
        sqlx::query(insert_legacy)
            .bind(id)
            .bind(status)
            .bind(Vec::<u8>::new())
            .bind(Vec::<u8>::new())
            .bind(Vec::<u8>::new())
            .bind(String::new())
            .bind(None::<String>)
            .bind(None::<String>)
            .bind(&now)
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO devices (id, name, device_type, token_hash, created_at) VALUES ('dev-1', 'Phone A', 'android', 'th-1', ?)")
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

    // now apply 0005, exactly as the real startup would
    run_sql_file(
        &pool,
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/migrations/0005_pairing_delivery_ack.sql"
        ),
    )
    .await;

    async fn row_of(
        pool: &sqlx::SqlitePool,
        id: &str,
    ) -> (String, Option<Vec<u8>>, Option<String>) {
        sqlx::query_as(
            "SELECT status, encrypted_payload, token_hash FROM pairing_requests WHERE id = ?",
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    let (st, cipher, th) = row_of(&pool, "req-approved").await;
    assert_eq!(st, "expired");
    assert!(
        cipher.is_none(),
        "ciphertext must be cleared for legacy 'approved'"
    );
    assert_eq!(th.as_deref(), Some("th-1"), "token hash must be preserved");

    let (st, cipher, ack_at): (String, Option<Vec<u8>>, Option<String>) = sqlx::query_as(
        "SELECT status, encrypted_payload, acknowledged_at FROM pairing_requests WHERE id = ?",
    )
    .bind("req-delivered")
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(st, "delivery_acknowledged");
    assert!(
        cipher.is_none(),
        "ciphertext must be cleared for legacy 'delivered'"
    );
    assert!(
        ack_at.is_some(),
        "acknowledged_at must be set for legacy 'delivered'"
    );

    for (id, expected) in [
        ("req-pending", "pending"),
        ("req-rejected", "rejected"),
        ("req-expired", "expired"),
    ] {
        let (st, _, _) = row_of(&pool, id).await;
        assert_eq!(st, expected, "{} must stay {}", id, expected);
    }

    let dev: (String, String) =
        sqlx::query_as("SELECT name, token_hash FROM devices WHERE id = 'dev-1'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(dev.0, "Phone A");
    assert_eq!(dev.1, "th-1");

    drop(pool);
    let _ = std::fs::remove_dir_all(&root);
}

/// Regression: static Bearer auth still works alongside device tokens.
#[tokio::test]
async fn static_bearer_token_regression() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    async fn req_auth(
        app: &axum::Router,
        method: &str,
        uri: &str,
        hdr: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        let res = app
            .clone()
            .oneshot(b.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    // static Bearer token works
    let (st, _) = req_auth(
        &app,
        "GET",
        "/api/v1/library",
        Some(("authorization", "Bearer t0k3n")),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // no token is rejected
    let (st, _) = req_auth(&app, "GET", "/api/v1/library", None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&root);
}

/// Percent-encode a UTF-8 string for use in a request URI.
fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Regression: `Альбом` and `альбом` must return the same results, for
/// artist-name and title matching alike.
#[tokio::test]
async fn search_cyrillic_case_insensitive() {
    let (state, root) = test_env().await;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO albums (id, title, created_at, updated_at) VALUES ('11111111-1111-1111-1111-111111111111', 'Album', ?, ?)")
        .bind(&now)
        .bind(&now)
        .execute(&state.db)
        .await
        .unwrap();
    for (id, name) in [
        ("22222222-2222-2222-2222-222222222222", "альбом"),
        ("33333333-3333-3333-3333-333333333333", "Альбом"),
    ] {
        sqlx::query("INSERT INTO artists (id, name, sort_name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
            .bind(id)
            .bind(name)
            .bind(name)
            .bind(&now)
            .bind(&now)
            .execute(&state.db)
            .await
            .unwrap();
    }
    for (id, title, artist) in [
        (
            "44444444-4444-4444-4444-444444444444",
            "first",
            Some("22222222-2222-2222-2222-222222222222"),
        ),
        (
            "55555555-5555-5555-5555-555555555555",
            "second",
            Some("33333333-3333-3333-3333-333333333333"),
        ),
        // title branch, no artist relation
        ("66666666-6666-6666-6666-666666666666", "Альбомная", None),
    ] {
        sqlx::query("INSERT INTO tracks (id, title, album_id, file_path, file_format, created_at, updated_at) VALUES (?, ?, '11111111-1111-1111-1111-111111111111', '/tmp/x.wav', 'wav', ?, ?)")
            .bind(id)
            .bind(title)
            .bind(&now)
            .bind(&now)
            .execute(&state.db)
            .await
            .unwrap();
        if let Some(a) = artist {
            sqlx::query("INSERT INTO track_artists (track_id, artist_id) VALUES (?, ?)")
                .bind(id)
                .bind(a)
                .execute(&state.db)
                .await
                .unwrap();
        }
    }

    async fn search(state: &Arc<AppState>, q: &str) -> Vec<serde_json::Value> {
        let (st, b) = req(
            state,
            "GET",
            &format!("/api/v1/search?q={}", url_encode(q)),
            Vec::new(),
            "application/octet-stream",
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        serde_json::from_slice(&b).unwrap()
    }

    let titles_of = |rows: &[serde_json::Value]| -> Vec<String> {
        let mut v: Vec<String> = rows
            .iter()
            .map(|r| r["title"].as_str().unwrap().to_string())
            .collect();
        v.sort();
        v
    };

    // lowercase and uppercase Cyrillic queries must match identically
    assert_eq!(
        titles_of(&search(&state, "альбом").await),
        ["first", "second", "Альбомная"]
    );
    assert_eq!(
        titles_of(&search(&state, "Альбом").await),
        ["first", "second", "Альбомная"]
    );
    // no false positives
    assert!(search(&state, "zzz").await.is_empty());

    let _ = std::fs::remove_dir_all(&root);
}

/// Regression: `artist_ids` is present, deterministic (artist-name order),
/// and empty when a track has no `track_artists` rows.
#[tokio::test]
async fn track_artist_ids_deterministic_and_default_empty() {
    let (state, root) = test_env().await;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO albums (id, title, created_at, updated_at) VALUES ('11111111-1111-1111-1111-111111111111', 'Album', ?, ?)")
        .bind(&now)
        .bind(&now)
        .execute(&state.db)
        .await
        .unwrap();
    // ids deliberately out of name order: ordering must follow artist name
    for (id, name) in [
        ("22222222-2222-2222-2222-222222222222", "Alpha"),
        ("11111111-1111-1111-1111-111111111111", "Beta"),
    ] {
        sqlx::query("INSERT INTO artists (id, name, sort_name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
            .bind(id)
            .bind(name)
            .bind(name)
            .bind(&now)
            .bind(&now)
            .execute(&state.db)
            .await
            .unwrap();
    }
    let multi = "44444444-4444-4444-4444-444444444444";
    let solo = "55555555-5555-5555-5555-555555555555";
    for (id, title) in [(multi, "duet"), (solo, "solo")] {
        sqlx::query("INSERT INTO tracks (id, title, album_id, file_path, file_format, created_at, updated_at) VALUES (?, ?, '11111111-1111-1111-1111-111111111111', '/tmp/x.wav', 'wav', ?, ?)")
            .bind(id)
            .bind(title)
            .bind(&now)
            .bind(&now)
            .execute(&state.db)
            .await
            .unwrap();
    }
    // two artists on one track, inserted in reverse name order
    for a in [
        "11111111-1111-1111-1111-111111111111",
        "22222222-2222-2222-2222-222222222222",
    ] {
        sqlx::query("INSERT INTO track_artists (track_id, artist_id) VALUES (?, ?)")
            .bind(multi)
            .bind(a)
            .execute(&state.db)
            .await
            .unwrap();
    }

    // name order: Alpha (id 2222..) then Beta (id 1111..)
    let expected = [
        "22222222-2222-2222-2222-222222222222",
        "11111111-1111-1111-1111-111111111111",
    ];

    // list endpoint
    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    let ids_of = |id: &str| -> Vec<String> {
        tracks
            .iter()
            .find(|t| t["id"].as_str() == Some(id))
            .unwrap()["artist_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(ids_of(multi), expected);
    assert_eq!(ids_of(solo), Vec::<String>::new());

    // detail endpoint: artist_ids mirrors the artists array
    let (_, b) = req(
        &state,
        "GET",
        &format!("/api/v1/tracks/{multi}"),
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let from_detail: Vec<String> = v["artist_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    assert_eq!(from_detail, expected);
    let from_artists: Vec<String> = v["artists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(from_artists, expected);

    // detail for a track with no artist relations
    let (_, b) = req(
        &state,
        "GET",
        &format!("/api/v1/tracks/{solo}"),
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert!(v["artist_ids"].as_array().unwrap().is_empty());
    assert!(v["artists"].as_array().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&root);
}

/// Regression: `albums_added` must count only albums created by the scan,
/// not one per scanned track.
#[tokio::test]
async fn scan_albums_added_counts_new_albums_only() {
    let (state, root) = test_env().await;
    let wav = make_wav(8000);
    std::fs::write(root.join("music").join("one.wav"), &wav).unwrap();
    std::fs::write(root.join("music").join("two.wav"), &wav).unwrap();

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["tracks_added"], 2);
    assert_eq!(
        v["albums_added"], 1,
        "two tagless files share the Unknown Album"
    );

    // re-scan: nothing new
    let (_, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["tracks_added"], 0);
    assert_eq!(v["albums_added"], 0);

    let _ = std::fs::remove_dir_all(&root);
}

/// Regression: `safe_file_name` must keep Unicode characters (album
/// override becomes a directory name) and only strip path-unsafe ones.
#[tokio::test]
async fn upload_preserves_unicode_album_name() {
    let (state, root) = test_env().await;
    let wav = make_wav(8000);

    let mut body = Vec::new();
    body.extend_from_slice(b"--tb\r\nContent-Disposition: form-data; name=\"album\"\r\n\r\n");
    body.extend_from_slice("Моё Альбом".as_bytes());
    body.extend_from_slice(b"\r\n--tb\r\nContent-Disposition: form-data; name=\"files\"; filename=\"song.wav\"\r\nContent-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(&wav);
    body.extend_from_slice(b"\r\n--tb--\r\n");

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/upload",
        body,
        "multipart/form-data; boundary=tb",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["uploaded"][0]["name"], "song.wav");
    let dest = root
        .join("music")
        .join("Uploads")
        .join("Моё Альбом")
        .join("song.wav");
    assert!(
        dest.exists(),
        "file must land under the Unicode album directory: {}",
        dest.display()
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Regression: every format the scanner accepts must stream with a proper
/// audio Content-Type, not application/octet-stream.
#[tokio::test]
async fn stream_content_type_for_all_supported_formats() {
    let (state, root) = test_env().await;
    for name in [
        "aiff_song.aiff",
        "aif_song.aif",
        "alac_song.alac",
        "wma_song.wma",
        "ape_song.ape",
    ] {
        std::fs::write(root.join("music").join(name), vec![0u8; 100]).unwrap();
    }

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["tracks_added"], 5);

    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    let id_of = |title: &str| -> &str {
        tracks.iter().find(|t| t["title"] == title).unwrap()["id"]
            .as_str()
            .unwrap()
    };
    for (title, ct) in [
        ("aiff_song", "audio/x-aiff"),
        ("aif_song", "audio/x-aiff"),
        ("alac_song", "audio/mp4"),
        ("wma_song", "audio/x-ms-wma"),
        ("ape_song", "audio/ape"),
    ] {
        let (st, h, _) = req_range(
            &state,
            "GET",
            &format!("/api/v1/stream/{}", id_of(title)),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(h.get("content-type").unwrap(), ct);
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn pairing_v3_direct_discovery_idempotency_and_zero_manual_capability() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"t0k3n\"]\n").await;
    let (srv_id_initial, srv_name_initial) = state.server_identity().await;
    assert!(!srv_id_initial.is_empty());

    // Reopening the DB preserves the exact same server_id across restarts.
    let db_path = root.join("data").join("test.db");
    let cfg_reopen = harmonia::config::Config::load(&root.join("config.toml")).unwrap();
    let pool_reopen = sqlx::SqlitePool::connect(&format!("sqlite:{}?mode=ro", esc(&db_path)))
        .await
        .unwrap();
    let state_reopen = Arc::new(AppState::new(cfg_reopen, pool_reopen));
    let (srv_id_reopen, _) = state_reopen.server_identity().await;
    assert_eq!(srv_id_reopen, srv_id_initial);

    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    // Bind real HTTP listener + UDP discovery socket on ephemeral ports.
    let http_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = http_listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{}", http_port);
    let http_handle = tokio::spawn(async move {
        let _ = axum::serve(http_listener, app).await;
    });

    let udp_sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let udp_port = udp_sock.local_addr().unwrap().port();
    let disc_handle = tokio::spawn(harmonia::discovery::serve_discovery_socket(
        udp_sock,
        state.clone(),
        vec![base_url.clone()],
    ));

    // LAN UDP discovery probe -> DiscoveryBeacon -> /api/v1/health verification.
    let probe_sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    probe_sock
        .send_to(
            harmonia::discovery::DISCOVERY_PROBE_MAGIC,
            format!("127.0.0.1:{}", udp_port),
        )
        .await
        .unwrap();
    let mut beacon_buf = vec![0u8; 2048];
    let (beacon_len, _) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        probe_sock.recv_from(&mut beacon_buf),
    )
    .await
    .unwrap()
    .unwrap();
    let beacon: serde_json::Value = serde_json::from_slice(&beacon_buf[..beacon_len]).unwrap();
    assert_eq!(beacon["service"], "harmonia");
    assert_eq!(beacon["protocol_version"], 3);
    assert_eq!(beacon["server_id"], srv_id_initial);
    assert_eq!(beacon["server_name"], srv_name_initial);
    assert_eq!(beacon["http_port"], state.config.port);
    let urls: Vec<String> = beacon["urls"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    assert!(urls.contains(&base_url));

    let http_client = reqwest::Client::new();
    let health_json: serde_json::Value = http_client
        .get(format!("{}/api/v1/health", base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health_json["status"], "ok");
    assert_eq!(health_json["server_id"], srv_id_initial);
    assert_eq!(health_json["pairing_v3"], true);
    let mut events_rx = state.sync.subscribe();

    // Direct QR-free Pairing v3 request with client-owned capability & idempotency_key.
    let android = AndroidKeypair::generate();
    let client_cap = "4f".repeat(32);
    let idem_key = uuid::Uuid::new_v4().to_string();
    let req_body = serde_json::json!({
        "device_name": "OnePlus 13",
        "device_type": "android",
        "public_key": android.public_hex,
        "client_capability": client_cap,
        "idempotency_key": idem_key,
    });
    let res = http_client
        .post(format!("{}/api/v1/pairing/requests", base_url))
        .json(&req_body)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let created: serde_json::Value = res.json().await.unwrap();
    let req_id = created["id"].as_str().unwrap().to_string();
    let session_id = created["pairing_id"].as_str().unwrap().to_string();
    assert_eq!(created["status"], "pending");

    // Verify WebSocket broadcast event arrived immediately.
    let ev = events_rx.recv().await.unwrap();
    assert_eq!(ev.r#type, "pairing.requested");

    // Idempotent retry returns same request ID & creates zero duplicate pending requests.
    let retry_res = http_client
        .post(format!("{}/api/v1/pairing/requests", base_url))
        .json(&req_body)
        .send()
        .await
        .unwrap();
    assert_eq!(retry_res.status(), StatusCode::OK);
    let retried: serde_json::Value = retry_res.json().await.unwrap();
    assert_eq!(retried["id"], req_id);
    assert_eq!(retried["idempotent"], true);

    // Same idempotency_key with a different public key is rejected (409 CONFLICT).
    let other_android = AndroidKeypair::generate();
    let conflict_res = http_client
        .post(format!("{}/api/v1/pairing/requests", base_url))
        .json(&serde_json::json!({
            "device_name": "Attacker",
            "device_type": "android",
            "public_key": other_android.public_hex,
            "client_capability": client_cap,
            "idempotency_key": idem_key,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_res.status(), StatusCode::CONFLICT);

    // Client automatic poll while pending succeeds with client_capability Bearer (no 401!).
    let pending_poll = http_client
        .get(format!("{}/api/v1/pairing/requests/{}", base_url, req_id))
        .bearer_auth(&client_cap)
        .send()
        .await
        .unwrap();
    assert_eq!(pending_poll.status(), StatusCode::OK);
    let pending_json: serde_json::Value = pending_poll.json().await.unwrap();
    assert_eq!(pending_json["status"], "pending");

    // Wrong capability cannot poll pending request.
    let bad_poll = http_client
        .get(format!("{}/api/v1/pairing/requests/{}", base_url, req_id))
        .bearer_auth("ff".repeat(32))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_poll.status(), StatusCode::UNAUTHORIZED);

    // Owner approves twice (idempotent approve -> only 1 device created, no manual capability emitted).
    let approve1 = http_client
        .post(format!(
            "{}/api/v1/pairing/requests/{}/approve",
            base_url, req_id
        ))
        .bearer_auth("t0k3n")
        .send()
        .await
        .unwrap();
    assert_eq!(approve1.status(), StatusCode::OK);
    let app1_json: serde_json::Value = approve1.json().await.unwrap();
    let dev_id = app1_json["device_id"].as_str().unwrap().to_string();
    assert_eq!(app1_json["delivery_capability"], "");

    let approve2 = http_client
        .post(format!(
            "{}/api/v1/pairing/requests/{}/approve",
            base_url, req_id
        ))
        .bearer_auth("t0k3n")
        .send()
        .await
        .unwrap();
    assert_eq!(approve2.status(), StatusCode::OK);
    let app2_json: serde_json::Value = approve2.json().await.unwrap();
    assert_eq!(app2_json["device_id"], dev_id);

    // Only 1 row exists in `devices`.
    let dev_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices")
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(dev_count, 1);

    // Client poll automatically gets encrypted token and decrypts with X25519 + HKDF + XChaCha20.
    let del_res = http_client
        .get(format!("{}/api/v1/pairing/requests/{}", base_url, req_id))
        .bearer_auth(&client_cap)
        .send()
        .await
        .unwrap();
    assert_eq!(del_res.status(), StatusCode::OK);
    let delivery: serde_json::Value = del_res.json().await.unwrap();
    let device_token = android.decrypt(&delivery, &req_id, &session_id, &dev_id);

    // ACK completes delivery.
    let ack_res = http_client
        .post(format!(
            "{}/api/v1/pairing/requests/{}/ack",
            base_url, req_id
        ))
        .bearer_auth(&client_cap)
        .send()
        .await
        .unwrap();
    assert_eq!(ack_res.status(), StatusCode::OK);

    // Token authenticates protected library & device routes.
    let lib_res = http_client
        .get(format!("{}/api/v1/library", base_url))
        .bearer_auth(&device_token)
        .send()
        .await
        .unwrap();
    assert_eq!(lib_res.status(), StatusCode::OK);

    // Owner renames device, then revokes device -> immediate invalidation.
    let rename_res = http_client
        .patch(format!("{}/api/v1/devices/{}", base_url, dev_id))
        .bearer_auth("t0k3n")
        .json(&serde_json::json!({ "name": "Alex OnePlus" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rename_res.status(), StatusCode::OK);
    let renamed: serde_json::Value = rename_res.json().await.unwrap();
    assert_eq!(renamed["name"], "Alex OnePlus");

    let rev_res = http_client
        .delete(format!("{}/api/v1/devices/{}", base_url, dev_id))
        .bearer_auth("t0k3n")
        .send()
        .await
        .unwrap();
    assert_eq!(rev_res.status(), StatusCode::OK);

    // Revoked device token fails immediately with 401 and operator token still works.
    let after_rev = http_client
        .get(format!("{}/api/v1/library", base_url))
        .bearer_auth(&device_token)
        .send()
        .await
        .unwrap();
    assert_eq!(after_rev.status(), StatusCode::UNAUTHORIZED);
    let op_still_ok = http_client
        .get(format!("{}/api/v1/library", base_url))
        .bearer_auth("t0k3n")
        .send()
        .await
        .unwrap();
    assert_eq!(op_still_ok.status(), StatusCode::OK);

    // Connect a second device, open a live WebSocket, then revoke it and confirm immediate close.
    let android2 = AndroidKeypair::generate();
    let cap2 = "5e".repeat(32);
    let c2: serde_json::Value = http_client
        .post(format!("{}/api/v1/pairing/requests", base_url))
        .json(&serde_json::json!({
            "device_name": "Tablet V3",
            "device_type": "android",
            "public_key": android2.public_hex,
            "client_capability": cap2,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let r2 = c2["id"].as_str().unwrap().to_string();
    let s2 = c2["pairing_id"].as_str().unwrap().to_string();
    let ap2: serde_json::Value = http_client
        .post(format!(
            "{}/api/v1/pairing/requests/{}/approve",
            base_url, r2
        ))
        .bearer_auth("t0k3n")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let d2 = ap2["device_id"].as_str().unwrap().to_string();
    let del2: serde_json::Value = http_client
        .get(format!("{}/api/v1/pairing/requests/{}", base_url, r2))
        .bearer_auth(&cap2)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tok2 = android2.decrypt(&del2, &r2, &s2, &d2);

    // Open live WebSocket over raw TCP + HTTP Upgrade with Bearer tok2.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut ws_tcp = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", http_port))
        .await
        .unwrap();
    let upgrade_req = format!(
        "GET /api/v1/ws HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nAuthorization: Bearer {}\r\n\r\n",
        http_port, tok2
    );
    ws_tcp.write_all(upgrade_req.as_bytes()).await.unwrap();
    let mut handshake_buf = vec![0u8; 2048];
    let n = ws_tcp.read(&mut handshake_buf).await.unwrap();
    let handshake_resp = String::from_utf8_lossy(&handshake_buf[..n]);
    assert!(
        handshake_resp.starts_with("HTTP/1.1 101 "),
        "expected WS 101 Switching Protocols, got: {}",
        handshake_resp
    );

    // Revoke device #2 -> live WebSocket must receive Close/EOF immediately without timing out.
    let rev2 = http_client
        .delete(format!("{}/api/v1/devices/{}", base_url, d2))
        .bearer_auth("t0k3n")
        .send()
        .await
        .unwrap();
    assert_eq!(rev2.status(), StatusCode::OK);

    let close_res = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let mut tail = [0u8; 256];
        let mut got_close = false;
        for _ in 0..4 {
            match ws_tcp.read(&mut tail).await {
                Ok(0) => {
                    got_close = true;
                    break;
                }
                Ok(m) if tail[..m].windows(2).any(|w| w[0] == 0x88) => {
                    got_close = true;
                    break;
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
        got_close
    })
    .await
    .expect("live WebSocket did not close promptly after device revocation");
    assert!(
        close_res,
        "expected WebSocket Close frame (0x88) or EOF on revocation"
    );

    disc_handle.abort();
    http_handle.abort();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn pairing_v3_pending_expiry_and_identity_mismatch_protection() {
    let (state_a, root_a) = test_env_with("[auth]\ntokens = [\"tok-a\"]\n").await;
    let (state_b, root_b) = test_env_with("[auth]\ntokens = [\"tok-b\"]\n").await;
    let (sid_a, _) = state_a.server_identity().await;
    let (sid_b, _) = state_b.server_identity().await;
    assert_ne!(sid_a, sid_b);

    let app_a = harmonia::api::router().with_state(state_a.clone()).layer(
        axum::middleware::from_fn_with_state(state_a.clone(), harmonia::api::auth_check),
    );
    let app_b = harmonia::api::router().with_state(state_b.clone()).layer(
        axum::middleware::from_fn_with_state(state_b.clone(), harmonia::api::auth_check),
    );

    // Pending request expiration -> 410 GONE on poll & approve.
    let android = AndroidKeypair::generate();
    let client_cap = "7a".repeat(32);
    let listener_a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url_a = format!(
        "http://127.0.0.1:{}",
        listener_a.local_addr().unwrap().port()
    );
    let h_a = tokio::spawn(async move {
        let _ = axum::serve(listener_a, app_a).await;
    });

    let listener_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url_b = format!(
        "http://127.0.0.1:{}",
        listener_b.local_addr().unwrap().port()
    );
    let h_b = tokio::spawn(async move {
        let _ = axum::serve(listener_b, app_b).await;
    });

    let client = reqwest::Client::new();
    let created: serde_json::Value = client
        .post(format!("{}/api/v1/pairing/requests", url_a))
        .json(&serde_json::json!({
            "device_name": "Expiring Phone",
            "public_key": android.public_hex,
            "client_capability": client_cap,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let req_id = created["id"].as_str().unwrap();

    sqlx::query("UPDATE pairing_requests SET expires_at = '2020-01-01T00:00:00Z' WHERE id = ?")
        .bind(req_id)
        .execute(&state_a.db)
        .await
        .unwrap();

    let poll_exp = client
        .get(format!("{}/api/v1/pairing/requests/{}", url_a, req_id))
        .bearer_auth(&client_cap)
        .send()
        .await
        .unwrap();
    assert_eq!(poll_exp.status(), StatusCode::GONE);

    let approve_exp = client
        .post(format!(
            "{}/api/v1/pairing/requests/{}/approve",
            url_a, req_id
        ))
        .bearer_auth("tok-a")
        .send()
        .await
        .unwrap();
    assert_eq!(approve_exp.status(), StatusCode::GONE);

    // Server A and Server B expose distinct server_ids on /api/v1/health.
    let ha: serde_json::Value = client
        .get(format!("{}/api/v1/health", url_a))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let hb: serde_json::Value = client
        .get(format!("{}/api/v1/health", url_b))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ha["server_id"], sid_a);
    assert_eq!(hb["server_id"], sid_b);
    assert_ne!(ha["server_id"], hb["server_id"]);

    h_a.abort();
    h_b.abort();
    let _ = std::fs::remove_dir_all(&root_a);
    let _ = std::fs::remove_dir_all(&root_b);
}

#[tokio::test]
async fn pairing_request_schema_compatibility_with_and_without_pairing_id() {
    let (state, root) = test_env_with("[auth]\ntokens = [\"op-token\"]\n").await;
    let r = harmonia::api::router().with_state(state.clone());
    let app = r.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    // Legacy paired device already present in DB must remain active and usable.
    let legacy_tok = "legacy-pre-v3-device-token";
    let legacy_hash = harmonia::crypto::hash_token(legacy_tok);
    let ts = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO devices (id, name, device_type, token_hash, created_at, last_seen_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind("legacy-dev-1")
    .bind("Old Tablet")
    .bind("android")
    .bind(&legacy_hash)
    .bind(&ts)
    .bind(&ts)
    .execute(&state.db)
    .await
    .unwrap();

    // 1. Canonical Android direct pairing JSON (no pairing_id / no pairing_code).
    let android_key = AndroidKeypair::generate();
    let client_cap = "8a".repeat(32);
    let idem_key = uuid::Uuid::new_v4().to_string();
    let android_direct_json = serde_json::json!({
        "device_name": "OnePlus 13",
        "device_type": "android",
        "public_key": android_key.public_hex,
        "client_capability": client_cap,
        "idempotency_key": idem_key,
    })
    .to_string();

    // Deserialize directly into server's PairingRequestInput DTO.
    let decoded: harmonia::api::pairing::PairingRequestInput = serde_json::from_str(
        &android_direct_json,
    )
    .expect("server PairingRequestInput must accept direct Android JSON without pairing_id");
    assert_eq!(decoded.pairing_id, None);
    assert_eq!(decoded.pairing_code, None);
    assert_eq!(decoded.device_name, "OnePlus 13");
    assert_eq!(decoded.device_type.as_deref(), Some("android"));
    assert_eq!(
        decoded.client_capability.as_deref(),
        Some(client_cap.as_str())
    );
    assert_eq!(decoded.idempotency_key.as_deref(), Some(idem_key.as_str()));

    let res_direct = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/pairing/requests")
                .header("content-type", "application/json")
                .body(Body::from(android_direct_json))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_direct.status(), StatusCode::OK);
    let direct_body: serde_json::Value =
        serde_json::from_slice(&to_bytes(res_direct.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(direct_body["status"], "pending");
    assert!(!direct_body["pairing_id"].as_str().unwrap().is_empty());

    // 2. Explicit `"pairing_id": null, "pairing_code": null` must also deserialize and succeed.
    let key_nulls = AndroidKeypair::generate();
    let nulls_json = serde_json::json!({
        "pairing_id": null,
        "pairing_code": null,
        "device_name": "Nulls Phone",
        "public_key": key_nulls.public_hex,
        "client_capability": "9b".repeat(32),
    })
    .to_string();
    let res_nulls = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/pairing/requests")
                .header("content-type", "application/json")
                .body(Body::from(nulls_json))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_nulls.status(), StatusCode::OK);

    // 3. Explicit QR session (`pairing_id` + `pairing_code`) remains valid.
    let sess_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/pairing/sessions")
                .header("authorization", "Bearer op-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sess_res.status(), StatusCode::OK);
    let sess_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(sess_res.into_body(), usize::MAX).await.unwrap()).unwrap();
    let qr_key = AndroidKeypair::generate();
    let qr_json = serde_json::json!({
        "pairing_id": sess_json["pairing_id"].as_str().unwrap(),
        "pairing_code": sess_json["pairing_code"].as_str().unwrap(),
        "device_name": "QR Pixel",
        "device_type": "android",
        "public_key": qr_key.public_hex,
        "client_capability": "ac".repeat(32),
        "idempotency_key": uuid::Uuid::new_v4().to_string(),
    })
    .to_string();
    let decoded_qr: harmonia::api::pairing::PairingRequestInput =
        serde_json::from_str(&qr_json).unwrap();
    assert!(decoded_qr.pairing_id.is_some());
    assert!(decoded_qr.pairing_code.is_some());

    let res_qr = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/pairing/requests")
                .header("content-type", "application/json")
                .body(Body::from(qr_json))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_qr.status(), StatusCode::OK);

    // 4. Providing pairing_id without pairing_code fails with 400 (never 422 deserialization error).
    let half_json = serde_json::json!({
        "pairing_id": sess_json["pairing_id"].as_str().unwrap(),
        "device_name": "Half QR",
        "public_key": qr_key.public_hex,
    })
    .to_string();
    let res_half = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/pairing/requests")
                .header("content-type", "application/json")
                .body(Body::from(half_json))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_half.status(), StatusCode::BAD_REQUEST);

    // 5. Legacy device token still authenticates read routes after v3 requests.
    let res_lib = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/library")
                .header("authorization", format!("Bearer {}", legacy_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_lib.status(), StatusCode::OK);

    let res_devs = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/devices")
                .header("authorization", format!("Bearer {}", legacy_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_devs.status(), StatusCode::OK);

    let _ = std::fs::remove_dir_all(&root);
}

fn id3v2_text_frame(id: &[u8; 4], text: &str) -> Vec<u8> {
    let payload_len = 1 + text.len();
    let mut frame = Vec::with_capacity(10 + payload_len);
    frame.extend_from_slice(id);
    frame.extend_from_slice(&(payload_len as u32).to_be_bytes());
    frame.extend_from_slice(&[0x00, 0x00]); // flags
    frame.push(0x03); // UTF-8
    frame.extend_from_slice(text.as_bytes());
    frame
}

fn build_tagged_mp3(
    title: &str,
    artist: &str,
    album: &str,
    album_artist: Option<&str>,
    frame_bitrates_320_or_128: &[bool],
) -> Vec<u8> {
    let mut frames_data = Vec::new();
    frames_data.extend_from_slice(&id3v2_text_frame(b"TIT2", title));
    frames_data.extend_from_slice(&id3v2_text_frame(b"TPE1", artist));
    frames_data.extend_from_slice(&id3v2_text_frame(b"TALB", album));
    if let Some(aa) = album_artist {
        frames_data.extend_from_slice(&id3v2_text_frame(b"TPE2", aa));
    }

    let sz = frames_data.len();
    let synchsafe = [
        ((sz >> 21) & 0x7F) as u8,
        ((sz >> 14) & 0x7F) as u8,
        ((sz >> 7) & 0x7F) as u8,
        (sz & 0x7F) as u8,
    ];

    let mut out = Vec::new();
    out.extend_from_slice(b"ID3\x03\x00\x00");
    out.extend_from_slice(&synchsafe);
    out.extend_from_slice(&frames_data);

    for &is_320 in frame_bitrates_320_or_128 {
        // MPEG-1 Layer III, 44100 Hz, no CRC, no padding, Stereo
        let (byte2, frame_len) = if is_320 {
            (0xE0u8, 1044usize)
        } else {
            (0x90u8, 417usize)
        };
        out.extend_from_slice(&[0xFF, 0xFB, byte2, 0x00]);
        out.resize(out.len() + frame_len - 4, 0u8);
    }
    out
}

#[tokio::test]
async fn artist_and_album_normalization_prevents_duplicates_across_imports() {
    let (state, root) = test_env().await;

    // Three tracks with different whitespace/casing for MEGADETH + one multi-artist collaboration
    let mp3_a = build_tagged_mp3(
        "Tipping Point",
        "MEGADETH",
        "Megadeth - Test",
        Some("MEGADETH"),
        &vec![true; 20],
    );
    let mp3_b = build_tagged_mp3(
        "I Don't Care",
        "Megadeth",
        "  megadeth - test  ",
        Some("  megadeth "),
        &vec![true; 20],
    );
    let mp3_c = build_tagged_mp3(
        "Collab Song",
        "Alice feat. Bob / Charlie",
        "Split Album",
        None,
        &vec![true; 20],
    );

    std::fs::write(root.join("music").join("01_tipping.mp3"), &mp3_a).unwrap();
    std::fs::write(root.join("music").join("02_care.mp3"), &mp3_b).unwrap();
    std::fs::write(root.join("music").join("03_collab.mp3"), &mp3_c).unwrap();

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let scan_v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(scan_v["tracks_added"], 3);
    assert_eq!(scan_v["albums_added"], 2);
    // Expected unique artists: MEGADETH, Alice, Bob, Charlie => 4 total (not 6!)
    assert_eq!(scan_v["artists_added"], 4);

    // Re-scanning must be completely idempotent
    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let rescan_v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(rescan_v["tracks_added"], 0);
    assert_eq!(rescan_v["tracks_updated"], 0);
    assert_eq!(rescan_v["albums_added"], 0);
    assert_eq!(rescan_v["artists_added"], 0);

    // Sequential upload with differently cased artist/album reuses canonical artist & album rows
    let mut upload_body = Vec::new();
    upload_body.extend_from_slice(
        b"--upb\r\nContent-Disposition: form-data; name=\"artist\"\r\n\r\n  MeGaDeTh \r\n\
          --upb\r\nContent-Disposition: form-data; name=\"album\"\r\n\r\nMEGADETH - TEST\r\n\
          --upb\r\nContent-Disposition: form-data; name=\"files\"; filename=\"04_hey.mp3\"\r\n\
          Content-Type: audio/mpeg\r\n\r\n",
    );
    let mp3_d = build_tagged_mp3(
        "Hey God!",
        "Megadeth",
        "Megadeth - Test",
        Some("MEGADETH"),
        &vec![true; 20],
    );
    upload_body.extend_from_slice(&mp3_d);
    upload_body.extend_from_slice(b"\r\n--upb--\r\n");

    let (st, _) = req(
        &state,
        "POST",
        "/api/v1/upload",
        upload_body,
        "multipart/form-data; boundary=upb",
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Only one MEGADETH row exists in /api/v1/artists, and diagnostic reports zero duplicates
    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/artists",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let artists: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    let megadeth_rows: Vec<_> = artists
        .iter()
        .filter(|a| a["name"].as_str().unwrap().eq_ignore_ascii_case("megadeth"))
        .collect();
    assert_eq!(megadeth_rows.len(), 1);
    let megadeth_id = megadeth_rows[0]["id"].as_str().unwrap().to_string();

    let bob_row = artists
        .iter()
        .find(|a| a["name"].as_str() == Some("Bob"))
        .expect("secondary artist Bob must exist");
    let bob_id = bob_row["id"].as_str().unwrap();

    // Featured/credited artist Bob can query albums they appear on too
    let (_, b) = req(
        &state,
        "GET",
        &format!("/api/v1/artists/{bob_id}/albums"),
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let bob_albums: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(bob_albums.len(), 1);
    assert_eq!(bob_albums[0]["title"], "Split Album");

    // All 3 MEGADETH tracks point to the same canonical album & artist_ids
    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(tracks.len(), 4);
    let mega_tracks: Vec<_> = tracks
        .iter()
        .filter(|t| {
            t["artist_ids"]
                .as_array()
                .unwrap()
                .iter()
                .any(|aid| aid.as_str() == Some(megadeth_id.as_str()))
        })
        .collect();
    assert_eq!(mega_tracks.len(), 3);

    let dups = harmonia::database::find_duplicate_artists(&state.db)
        .await
        .unwrap();
    assert!(
        dups.is_empty(),
        "expected zero duplicate artists, got {dups:?}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn legacy_duplicate_artists_detected_non_destructively_and_canonical_row_preferred() {
    let (state, root) = test_env().await;
    let now = chrono::Utc::now().to_rfc3339();
    let orphan_1 = uuid::Uuid::new_v4().hyphenated().to_string();
    let canonical = uuid::Uuid::new_v4().hyphenated().to_string();
    let orphan_2 = uuid::Uuid::new_v4().hyphenated().to_string();
    let album_id = uuid::Uuid::new_v4().hyphenated().to_string();

    for id in [&orphan_1, &canonical, &orphan_2] {
        sqlx::query("INSERT INTO artists (id, name, sort_name, created_at, updated_at) VALUES (?, 'MEGADETH', 'MEGADETH', ?, ?)")
            .bind(id)
            .bind(&now)
            .bind(&now)
            .execute(&state.db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO albums (id, title, album_artist_id, created_at, updated_at) VALUES (?, 'Existing Album', ?, ?, ?)")
        .bind(&album_id)
        .bind(&canonical)
        .bind(&now)
        .bind(&now)
        .execute(&state.db)
        .await
        .unwrap();

    // Non-destructive diagnostic must find all 3 rows and select the populated row as canonical
    let groups = harmonia::database::find_duplicate_artists(&state.db)
        .await
        .unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].duplicates.len(), 3);
    assert_eq!(groups[0].canonical_id.to_string(), canonical);

    // Lookup with different case/whitespace reuses the populated canonical row without mutating or adding
    let (picked, created) = harmonia::database::find_or_create_artist(&state.db, "  Megadeth ")
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(picked.id.to_string(), canonical);

    let count_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artists")
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(count_after, 3, "existing DB rows preserved untouched");

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn duration_extraction_handles_headerless_vbr_and_rescan_heals_partial_file() {
    let (state, root) = test_env().await;

    // 1. Headerless VBR MP3: alternating 320kbps and 128kbps MPEG-1 Layer III frames (100 frames = ~2612 ms)
    let mut vbr_pattern = Vec::with_capacity(100);
    for i in 0..100 {
        vbr_pattern.push(i % 2 == 0);
    }
    let full_vbr = build_tagged_mp3("VBR Track", "Artist VBR", "Album VBR", None, &vbr_pattern);
    let partial_vbr = build_tagged_mp3(
        "Partial Track",
        "Artist Partial",
        "Album Partial",
        None,
        &vec![true; 10], // 10 frames ~= 261 ms
    );
    let full_cbr = build_tagged_mp3(
        "Partial Track",
        "Artist Partial",
        "Album Partial",
        None,
        &vec![true; 100], // 100 frames ~= 2612 ms
    );

    let vbr_path = root.join("music").join("vbr.mp3");
    let partial_path = root.join("music").join("partial.mp3");
    std::fs::write(&vbr_path, &full_vbr).unwrap();
    std::fs::write(&partial_path, &partial_vbr).unwrap();

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v1: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v1["tracks_added"], 2);

    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks_before: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    let vbr_row = tracks_before
        .iter()
        .find(|t| t["title"] == "VBR Track")
        .unwrap();
    let vbr_dur = vbr_row["duration_ms"].as_i64().unwrap();
    assert!(
        (2580..=2640).contains(&vbr_dur),
        "headerless VBR duration should be ~2612ms, got {vbr_dur}"
    );
    let partial_row = tracks_before
        .iter()
        .find(|t| t["title"] == "Partial Track")
        .unwrap();
    let partial_id = partial_row["id"].as_str().unwrap().to_string();
    let partial_dur = partial_row["duration_ms"].as_i64().unwrap();
    assert!(
        (240..=290).contains(&partial_dur),
        "initial truncated partial duration should be ~261ms, got {partial_dur}"
    );

    // Finish writing the complete file on disk, then trigger rescan
    std::fs::write(&partial_path, &full_cbr).unwrap();
    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let v2: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v2["tracks_added"], 0);
    assert_eq!(v2["tracks_updated"], 1);

    let (_, b) = req(
        &state,
        "GET",
        &format!("/api/v1/tracks/{partial_id}"),
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let healed: serde_json::Value = serde_json::from_slice(&b).unwrap();
    let healed_dur = healed["duration_ms"].as_i64().unwrap();
    assert!(
        (2580..=2640).contains(&healed_dur),
        "rescan must heal duration to ~2612ms while preserving track id, got {healed_dur}"
    );
    assert_eq!(healed["file_size"].as_i64().unwrap(), full_cbr.len() as i64);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn watcher_sliding_debounce_waits_for_quiet_period() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let _keep_open = tx.clone();
    let debounce = std::time::Duration::from_millis(80);
    let started = std::time::Instant::now();

    tokio::spawn(async move {
        tx.send(()).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(45)).await;
        tx.send(()).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(45)).await;
        tx.send(()).unwrap();
    });

    let settled = harmonia::storage::watcher::wait_quiet_period(&mut rx, debounce).await;
    assert!(settled);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= std::time::Duration::from_millis(160),
        "sliding debounce must reset on each write event (expected >=160ms, got {elapsed:?})"
    );
}

#[tokio::test]
async fn rescan_replaces_stale_unknown_artist_and_album_links_after_partial_corruption() {
    let (state, root) = test_env().await;

    // 1. Write an initially corrupt/tagless file (simulating a truncated file caught mid-transfer)
    let corrupt_path = root.join("music").join("8_obey_sim.mp3");
    std::fs::write(&corrupt_path, b"corrupt_partial_header_only").unwrap();

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let scan_1: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(scan_1["tracks_added"], 1);

    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let initial_tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    let track_id = initial_tracks[0]["id"].as_str().unwrap().to_string();
    assert_eq!(initial_tracks[0]["duration_ms"], 0);

    // 2. Replace file on disk with a complete tagged MP3 (100 frames ~= 2612ms, MEGADETH)
    let full_mp3 = build_tagged_mp3(
        "08 Obey The Call",
        "MEGADETH",
        "Megadeth - FULL STREAMING",
        Some("MEGADETH"),
        &vec![true; 100],
    );
    std::fs::write(&corrupt_path, &full_mp3).unwrap();

    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let scan_2: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(scan_2["tracks_added"], 0);
    assert_eq!(scan_2["tracks_updated"], 1);
    assert_eq!(scan_2["albums_added"], 1);
    assert_eq!(scan_2["artists_added"], 1);

    // Track ID must remain preserved, duration healed, and stale "Unknown Artist" removed from track_artists
    let (_, b) = req(
        &state,
        "GET",
        &format!("/api/v1/tracks/{track_id}"),
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let detail: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(detail["id"], track_id);
    assert_eq!(detail["title"], "08 Obey The Call");
    assert_eq!(detail["file_size"], full_mp3.len() as i64);
    let dur = detail["duration_ms"].as_i64().unwrap();
    assert!((2580..=2640).contains(&dur), "expected ~2612ms, got {dur}");
    let artist_names: Vec<&str> = detail["artists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(artist_names, vec!["MEGADETH"]);

    // Repeated scans stay completely idempotent with zero new tracks/albums/artists
    let (st, b) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let scan_3: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(scan_3["tracks_added"], 0);
    assert_eq!(scan_3["tracks_updated"], 0);
    assert_eq!(scan_3["albums_added"], 0);
    assert_eq!(scan_3["artists_added"], 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn stream_large_chunked_range_zero_byte_missing_and_early_disconnect() {
    use harmonia::audio::streaming::stream_file_with_range;

    let (state, root) = test_env().await;
    let large_wav = make_wav(450_000); // ~900,044 bytes (> 3 * 256 KiB stream chunks)
    let large_len = large_wav.len();
    let wav_path = root.join("music").join("large_stream.wav");
    std::fs::write(&wav_path, &large_wav).unwrap();

    let (st, _) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    let track_id = tracks[0]["id"].as_str().unwrap().to_string();

    // 1. Multi-chunk full stream (200 OK)
    let (st, h, body) = req_range(&state, "GET", &format!("/api/v1/stream/{track_id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(h.get("accept-ranges").unwrap(), "bytes");
    assert_eq!(h.get("content-type").unwrap(), "audio/wav");
    assert_eq!(
        h.get("content-length").unwrap().to_str().unwrap(),
        large_len.to_string()
    );
    assert_eq!(body, large_wav);

    // 2. Multi-chunk partial range spanning chunk boundaries + suffix range (206)
    let (st, h, body) = req_range(
        &state,
        "GET",
        &format!("/api/v1/stream/{track_id}"),
        Some("bytes=300000-699999"),
    )
    .await;
    assert_eq!(st, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        h.get("content-range").unwrap().to_str().unwrap(),
        format!("bytes 300000-699999/{large_len}")
    );
    assert_eq!(body, large_wav[300_000..700_000].to_vec());

    let (st, h, body) = req_range(
        &state,
        "GET",
        &format!("/api/v1/stream/{track_id}"),
        Some("bytes=-1024"),
    )
    .await;
    assert_eq!(st, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        h.get("content-range").unwrap().to_str().unwrap(),
        format!("bytes {}-{}/{large_len}", large_len - 1024, large_len - 1)
    );
    assert_eq!(body, large_wav[large_len - 1024..].to_vec());

    // 3. Unsatisfiable range returns 416 with RFC 9110 Content-Range: bytes */<size>
    let (st, h, _) = req_range(
        &state,
        "GET",
        &format!("/api/v1/stream/{track_id}"),
        Some(&format!("bytes={large_len}-")),
    )
    .await;
    assert_eq!(st, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        h.get("content-range").unwrap().to_str().unwrap(),
        format!("bytes */{large_len}")
    );

    // 4. Zero-byte & missing-file edge cases
    let zero_path = root.join("music").join("empty.flac");
    std::fs::write(&zero_path, &[]).unwrap();
    let res_zero_full = stream_file_with_range(&zero_path, None).await.unwrap();
    assert_eq!(res_zero_full.status(), StatusCode::OK);
    assert_eq!(res_zero_full.headers().get("content-length").unwrap(), "0");

    let res_zero_range = stream_file_with_range(&zero_path, Some("bytes=0-10"))
        .await
        .unwrap();
    assert_eq!(res_zero_range.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        res_zero_range.headers().get("content-range").unwrap(),
        "bytes */0"
    );

    let err_missing = stream_file_with_range(&root.join("music").join("nonexistent.flac"), None)
        .await
        .unwrap_err();
    assert_eq!(err_missing.0, StatusCode::NOT_FOUND);

    // 5. Early disconnect cancellation: read first chunk only and drop stream immediately
    let r = Request::builder()
        .method("GET")
        .uri(format!("/api/v1/stream/{track_id}"))
        .body(Body::empty())
        .unwrap();
    let res = app(&state).oneshot(r).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut data_stream = res.into_body().into_data_stream();
    let first_chunk = futures::StreamExt::next(&mut data_stream)
        .await
        .unwrap()
        .unwrap();
    assert!(!first_chunk.is_empty());
    drop(data_stream);

    // 6. Concurrent chunked streams keep REST library endpoint responsive
    let stream_uri = format!("/api/v1/stream/{track_id}");
    let mut futs = Vec::new();
    for _ in 0..4 {
        futs.push(req_range(
            &state,
            "GET",
            &stream_uri,
            Some("bytes=0-600000"),
        ));
    }
    let (api_res, s0, s1, s2, s3) = tokio::join!(
        req(
            &state,
            "GET",
            "/api/v1/library",
            Vec::new(),
            "application/octet-stream"
        ),
        futs.remove(0),
        futs.remove(0),
        futs.remove(0),
        futs.remove(0),
    );
    assert_eq!(api_res.0, StatusCode::OK);
    for (st_i, _, body_i) in [s0, s1, s2, s3] {
        assert_eq!(st_i, StatusCode::PARTIAL_CONTENT);
        assert_eq!(body_i.len(), 600_001);
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn revoked_device_deletion_single_bulk_guards_and_auth() {
    let operator_tok = "op-secret-token";
    let device_tok = "dev-secret-token";
    let (state, root) =
        test_env_with(&format!("\n[auth]\ntokens = [\"{}\"]\n", operator_tok)).await;

    // Seed 1 active device (with device token hash) and 3 revoked devices
    let active_hash = harmonia::crypto::hash_token(device_tok);
    for (id, name, hash, revoked_at) in [
        ("dev-active", "Active Phone", active_hash.as_str(), None),
        (
            "dev-rev-1",
            "Old Phone",
            "hash-r1",
            Some("2026-12-01T00:00:00Z"),
        ),
        (
            "dev-rev-2",
            "Old Tablet",
            "hash-r2",
            Some("2026-12-02T00:00:00Z"),
        ),
        (
            "dev-rev-3",
            "Old Laptop",
            "hash-r3",
            Some("2026-12-03T00:00:00Z"),
        ),
    ] {
        sqlx::query(
            "INSERT INTO devices (id, name, device_type, token_hash, created_at, revoked_at) \
             VALUES (?, ?, 'android', ?, '2026-12-01T00:00:00Z', ?)",
        )
        .bind(id)
        .bind(name)
        .bind(hash)
        .bind(revoked_at)
        .execute(&state.db)
        .await
        .unwrap();
    }

    let auth_app = app(&state).layer(axum::middleware::from_fn_with_state(
        state.clone(),
        harmonia::api::auth_check,
    ));

    // Case 6a: Unauthenticated request rejected (401)
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/devices/revoked/dev-rev-1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Case 6b: Device-token (non-operator) request rejected (403)
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/devices/revoked/dev-rev-1")
                .header("authorization", format!("Bearer {}", device_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Case 2: Deleting an active device fails (409 CONFLICT) and active device remains
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/devices/revoked/dev-active")
                .header("authorization", format!("Bearer {}", operator_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // Case 3: Deleting unknown device ID fails (404 NOT_FOUND)
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/devices/revoked/does-not-exist")
                .header("authorization", format!("Bearer {}", operator_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // Case 1: Delete one revoked device succeeds and leaves others untouched
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/devices/revoked/dev-rev-1")
                .header("authorization", format!("Bearer {}", operator_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let remaining: Vec<(String,)> = sqlx::query_as("SELECT id FROM devices ORDER BY id ASC")
        .fetch_all(&state.db)
        .await
        .unwrap();
    let ids: Vec<String> = remaining.into_iter().map(|(id,)| id).collect();
    assert_eq!(ids, vec!["dev-active", "dev-rev-2", "dev-rev-3"]);

    // Case 4: Delete all revoked devices deletes dev-rev-2 & dev-rev-3, keeps dev-active
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/devices/revoked")
                .header("authorization", format!("Bearer {}", operator_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body_bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let val: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(val["deleted_count"], 2);

    let remaining_after_bulk: Vec<(String,)> =
        sqlx::query_as("SELECT id FROM devices ORDER BY id ASC")
            .fetch_all(&state.db)
            .await
            .unwrap();
    assert_eq!(remaining_after_bulk, vec![("dev-active".to_string(),)]);

    // Case 5: Delete all revoked when zero revoked exist succeeds gracefully (deleted_count == 0)
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/devices/revoked")
                .header("authorization", format!("Bearer {}", operator_tok))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body_bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let val: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(val["deleted_count"], 0);

    // Case 7: Active device still present & valid after all operations
    let active_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM devices WHERE revoked_at IS NULL")
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(active_count, 1);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn stream_track_emits_etag_on_200_and_206_and_updates_on_source_change() {
    let (state, root) = test_env().await;
    let wav_v1 = make_wav(2_000);
    let wav_path = root.join("music").join("etag_stream.wav");
    std::fs::write(&wav_path, &wav_v1).unwrap();

    let (st, _) = req(
        &state,
        "POST",
        "/api/v1/library/scan",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (_, b) = req(
        &state,
        "GET",
        "/api/v1/tracks",
        Vec::new(),
        "application/octet-stream",
    )
    .await;
    let tracks: Vec<serde_json::Value> = serde_json::from_slice(&b).unwrap();
    let track_id = tracks[0]["id"].as_str().unwrap().to_string();

    // 200 OK emits ETag + Accept-Ranges + Content-Length
    let (st, h200, body200) =
        req_range(&state, "GET", &format!("/api/v1/stream/{track_id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body200.len(), wav_v1.len());
    assert_eq!(h200.get("accept-ranges").unwrap(), "bytes");
    let etag_200 = h200
        .get("etag")
        .expect("200 /api/v1/stream/{track_id} must emit ETag")
        .to_str()
        .unwrap()
        .to_string();
    assert!(!etag_200.is_empty());

    // 206 Partial Content emits identical ETag + Content-Range + Content-Length
    let (st, h206, body206) = req_range(
        &state,
        "GET",
        &format!("/api/v1/stream/{track_id}"),
        Some("bytes=0-127"),
    )
    .await;
    assert_eq!(st, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body206, wav_v1[0..128].to_vec());
    assert_eq!(
        h206.get("content-range").unwrap().to_str().unwrap(),
        format!("bytes 0-127/{}", wav_v1.len())
    );
    assert_eq!(
        h206.get("etag")
            .expect("206 /api/v1/stream/{track_id} must emit ETag")
            .to_str()
            .unwrap(),
        etag_200
    );

    // Modifying the underlying source file changes ETag on subsequent stream requests
    let wav_v2 = make_wav(2_500);
    std::fs::write(&wav_path, &wav_v2).unwrap();
    let (st, h_changed, body_changed) = req_range(
        &state,
        "GET",
        &format!("/api/v1/stream/{track_id}"),
        Some("bytes=0-127"),
    )
    .await;
    assert_eq!(st, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body_changed, wav_v2[0..128].to_vec());
    let etag_changed = h_changed
        .get("etag")
        .expect("changed source must emit updated ETag")
        .to_str()
        .unwrap();
    assert_ne!(etag_changed, etag_200);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn network_endpoints_requires_auth_and_allows_operator_and_device_tokens() {
    let operator_token = "op-token-network-endpoints";
    let device_token = "dev-token-network-endpoints-123456";
    let (state, root) =
        test_env_with(&format!("\n[auth]\ntokens = [\"{}\"]\n", operator_token)).await;

    let (server_id, server_name) = state.server_identity().await;
    state.set_bound_network(
        8085,
        vec![
            "http://uwupc.tail738802.ts.net:8085".to_string(),
            "http://100.78.60.25:8085".to_string(),
        ],
    );

    // Insert a valid unrevoked paired device token hash
    let token_hash = harmonia::crypto::hash_token(device_token);
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO devices (id, name, device_type, token_hash, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind("Test Phone")
    .bind("android")
    .bind(&token_hash)
    .bind(&now)
    .execute(&state.db)
    .await
    .unwrap();

    let auth_app = harmonia::api::router()
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            harmonia::api::auth_check,
        ))
        .with_state(state.clone());

    // 1. Unauthenticated -> 401
    let res_unauth = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/network/endpoints")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Operator token -> 200 with valid NetworkEndpointsResponse payload
    let res_op = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/network/endpoints")
                .header("authorization", format!("Bearer {}", operator_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_op.status(), StatusCode::OK);
    let body_op = to_bytes(res_op.into_body(), usize::MAX).await.unwrap();
    let payload_op: harmonia::netdiag::NetworkEndpointsResponse =
        serde_json::from_slice(&body_op).unwrap();
    assert_eq!(payload_op.server_id, server_id);
    assert_eq!(payload_op.server_name, server_name);
    assert!(payload_op
        .endpoints
        .iter()
        .any(|e| e.url == "http://uwupc.tail738802.ts.net:8085"
            && e.kind == harmonia::netdiag::EndpointKind::TailscaleDns));
    assert!(payload_op
        .endpoints
        .iter()
        .any(|e| e.url == "http://100.78.60.25:8085"
            && e.kind == harmonia::netdiag::EndpointKind::TailscaleIp));

    // 3. Paired device token -> 200 with matching payload
    let res_dev = auth_app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/network/endpoints")
                .header("authorization", format!("Bearer {}", device_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_dev.status(), StatusCode::OK);
    let body_dev = to_bytes(res_dev.into_body(), usize::MAX).await.unwrap();
    let payload_dev: harmonia::netdiag::NetworkEndpointsResponse =
        serde_json::from_slice(&body_dev).unwrap();
    assert_eq!(payload_dev.server_id, server_id);
    assert_eq!(payload_dev.server_name, server_name);
    assert!(!payload_dev.endpoints.is_empty());

    let _ = std::fs::remove_dir_all(&root);
}
