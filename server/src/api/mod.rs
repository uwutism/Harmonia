use crate::audio::streaming::{self, StreamOptions};
use crate::audio::transcode::{self, DownloadCapabilities, DownloadProbeOverride, DownloadQuality};
use crate::database;
use crate::models::events::LibraryStatus;
use crate::playlist_artwork;
use crate::state::AppState;
use crate::storage::{scanner, watcher};
use crate::uploads;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, Extension, Multipart, Path, Query, Request, State,
    },
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use uuid::Uuid;
pub mod pairing;

#[path = "../../../shared/src/search_core.rs"]
mod search_core;

type ApiError = (StatusCode, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthIdentity {
    Operator,
    Device { device_id: String },
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/network/endpoints", get(network_endpoints))
        .route("/api/v1/library", get(library))
        .route("/api/v1/library/revision", get(revision))
        .route("/api/v1/library/status", get(status))
        .route("/api/v1/library/scan", post(scan))
        .route("/api/v1/library/scan/start", post(scan_start))
        .route("/api/v1/library/scan/status", get(scan_status))
        .route("/api/v1/library/scan/cancel", post(scan_cancel))
        .route(
            "/api/v1/library/folder",
            get(get_library_folder).put(set_library_folder),
        )
        .route("/api/v1/artists", get(list_artists).post(create_artist))
        .route(
            "/api/v1/artists/{id}",
            get(get_artist).patch(update_artist).delete(delete_artist),
        )
        .route("/api/v1/artists/{id}/albums", get(artist_albums))
        .route("/api/v1/albums", get(list_albums).post(create_album))
        .route(
            "/api/v1/albums/{id}",
            get(get_album).patch(update_album).delete(delete_album),
        )
        .route("/api/v1/albums/{id}/tracks", get(album_tracks))
        .route("/api/v1/tracks", get(list_tracks))
        .route(
            "/api/v1/tracks/{id}",
            get(get_track).patch(update_track).delete(delete_track),
        )
        .route("/api/v1/tracks/{id}/metadata", put(update_track_metadata))
        .route("/api/v1/search", get(search))
        .route("/api/v1/search/catalog", get(search_catalog))
        .route(
            "/api/v1/playlists",
            get(list_playlists).post(create_playlist),
        )
        .route(
            "/api/v1/playlists/{id}",
            get(get_playlist_detail)
                .put(update_playlist)
                .patch(update_playlist)
                .delete(delete_playlist),
        )
        .route(
            "/api/v1/playlists/{id}/tracks",
            get(list_playlist_tracks).post(add_playlist_track),
        )
        .route(
            "/api/v1/playlists/{id}/tracks/order",
            put(reorder_playlist_tracks),
        )
        .route(
            "/api/v1/playlists/{id}/tracks/{entry_id}",
            delete(remove_playlist_track),
        )
        .route(
            "/api/v1/playlists/{id}/artwork",
            get(get_playlist_artwork).post(upload_playlist_artwork),
        )
        .route("/api/v1/stream/capabilities", get(download_capabilities))
        .route("/api/v1/stream/{track_id}", get(stream_track))
        .route("/api/v1/downloads/capabilities", get(download_capabilities))
        .route("/api/v1/tracks/{id}/download", get(download_track))
        .route("/api/v1/artwork/{id}", get(artwork))
        .route("/api/v1/upload", post(uploads::upload_tracks))
        .route("/api/v1/ws", get(ws_upgrade))
        .route("/api/v1/pairing/sessions", post(pairing::create_session))
        .route("/api/v1/pairing/sessions/{id}", get(pairing::get_session))
        .route("/api/v1/pairing/requests", post(pairing::submit_request))
        .route(
            "/api/v1/pairing/requests/pending",
            get(pairing::list_pending),
        )
        .route(
            "/api/v1/pairing/requests/{id}",
            get(pairing::get_request_status),
        )
        .route(
            "/api/v1/pairing/requests/{id}/approve",
            post(pairing::approve_request),
        )
        .route(
            "/api/v1/pairing/requests/{id}/reject",
            post(pairing::reject_request),
        )
        .route(
            "/api/v1/pairing/requests/{id}/ack",
            post(pairing::ack_request),
        )
        .route("/api/v1/devices", get(pairing::list_devices))
        .route(
            "/api/v1/devices/revoked",
            delete(pairing::delete_all_revoked_devices),
        )
        .route(
            "/api/v1/devices/revoked/{id}",
            delete(pairing::delete_revoked_device),
        )
        .route(
            "/api/v1/devices/{id}",
            patch(pairing::rename_device).delete(pairing::revoke_device),
        )
        .layer(DefaultBodyLimit::max(500 * 1024 * 1024))
}

/// Rejects requests to /api/v1 (except the public allowlist) unless the
/// presented `Authorization: Bearer <token>` is an operator token from
/// `[auth].tokens` or a valid, unrevoked paired-device token.
///
/// - Operator tokens: full API access.
/// - Device tokens: read-only, i.e. GET/HEAD routes only. This includes the
///   explicitly required `GET /api/v1/devices`.
/// - Empty `[auth].tokens` fails closed: no operator access is granted.
/// - Header auth is the only method; `?token=` query parameters are ignored.
///
/// Applied in main via `from_fn_with_state(state, auth_check)`.
pub async fn auth_check(
    State(state): State<Arc<AppState>>,
    mut req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let path = req.uri().path().to_string();
    // Public routes: health, plus the pairing request submission, status poll,
    // and ACK endpoints (poll/ACK require the per-request capability hash).
    // Approve, reject, pending list, device management, and session creation
    // stay token-protected.
    if path == "/api/v1/health"
        || (path == "/api/v1/pairing/requests" && req.method() == axum::http::Method::POST)
        || (path.starts_with("/api/v1/pairing/requests/")
            && !path.ends_with("/pending")
            && (req.method() == axum::http::Method::GET
                || (path.ends_with("/ack") && req.method() == axum::http::Method::POST)))
    {
        return Ok(next.run(req).await);
    }
    let token = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").map(str::to_string));
    let Some(token) = token else {
        return Err((StatusCode::UNAUTHORIZED, "missing API token".into()));
    };
    if state.config.api_tokens.iter().any(|x| *x == token) {
        req.extensions_mut().insert(AuthIdentity::Operator);
        return Ok(next.run(req).await);
    }
    if let Some(device_id) = pairing::validate_device_token(&state, &token).await {
        let m = req.method();
        let is_playlist_route =
            path == "/api/v1/playlists" || path.starts_with("/api/v1/playlists/");
        if m == axum::http::Method::GET || m == axum::http::Method::HEAD || is_playlist_route {
            req.extensions_mut()
                .insert(AuthIdentity::Device { device_id });
            return Ok(next.run(req).await);
        }
        return Err((
            StatusCode::FORBIDDEN,
            "device token may only use read-only or playlist routes".into(),
        ));
    }
    Err((
        StatusCode::UNAUTHORIZED,
        "missing or invalid API token".into(),
    ))
}

fn db_err(e: sqlx::Error) -> ApiError {
    match e {
        sqlx::Error::RowNotFound => (StatusCode::NOT_FOUND, "not found".into()),
        other => (StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
    }
}

async fn health(State(state): State<Arc<AppState>>) -> Json<Value> {
    let (server_id, server_name) = state.server_identity().await;
    Json(json!({
        "status": "ok",
        "server_id": server_id,
        "server_name": server_name,
        "version": env!("CARGO_PKG_VERSION"),
        "pairing_v3": true,
    }))
}

async fn network_endpoints(
    State(state): State<Arc<AppState>>,
) -> Result<Json<crate::netdiag::NetworkEndpointsResponse>, ApiError> {
    let (server_id, server_name) = state.server_identity().await;
    let host = state.config.bind_host().to_string();
    let port = state.effective_port();
    let extra_remote = state.remote_urls();
    let (endpoints, snapshot) = tokio::task::spawn_blocking(move || {
        crate::netdiag::network_endpoints_for_server(&host, port, &extra_remote)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(crate::netdiag::NetworkEndpointsResponse {
        server_id,
        server_name,
        endpoints,
        tailscale_connected: snapshot.connected,
        tailscale_ip: snapshot.ipv4,
        magic_dns: snapshot.magic_dns,
    }))
}

async fn library(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let (rev, last_scan, last_update) = database::get_library_status(&state.db)
        .await
        .map_err(db_err)?;
    let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&state.db)
        .await
        .map_err(db_err)?;
    let albums: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&state.db)
        .await
        .map_err(db_err)?;
    let artists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artists")
        .fetch_one(&state.db)
        .await
        .map_err(db_err)?;
    Ok(Json(json!({
        "revision": rev, "last_scan": last_scan, "last_update": last_update,
        "counts": { "tracks": tracks, "albums": albums, "artists": artists },
    })))
}

async fn revision(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let (rev, _, _) = database::get_library_status(&state.db)
        .await
        .map_err(db_err)?;
    Ok(Json(json!({ "revision": rev })))
}

async fn status(State(state): State<Arc<AppState>>) -> Result<Json<LibraryStatus>, ApiError> {
    let (rev, last_scan, last_update) = database::get_library_status(&state.db)
        .await
        .map_err(db_err)?;
    Ok(Json(LibraryStatus {
        revision: rev,
        last_scan,
        last_update,
    }))
}

async fn scan(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let result = scanner::scan_directory(&state)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let data = json!({
        "tracks_added": result.tracks_added,
        "tracks_updated": result.tracks_updated,
        "tracks_removed": result.tracks_removed,
        "albums_added": result.albums_added,
        "artists_added": result.artists_added,
    });
    if result.has_changes() {
        watcher::bump_and_publish(&state, "library.updated", data.clone()).await;
    } else {
        let _ = database::record_scan_timestamp(&state.db).await;
    }
    Ok(Json(data))
}

async fn scan_start(
    State(state): State<Arc<AppState>>,
) -> Result<(StatusCode, Json<crate::state::ScanProgressState>), ApiError> {
    let cancel_flag = {
        let mut st = state.scan_status.write().map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "scan state lock poisoned".into(),
            )
        })?;
        if st.active || state.scan_lock.try_lock().is_err() {
            let mut snap = st.clone();
            snap.already_running = true;
            return Ok((StatusCode::OK, Json(snap)));
        }

        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Ok(mut cg) = state.scan_cancel_flag.lock() {
            *cg = Some(flag.clone());
        }

        st.active = true;
        st.already_running = false;
        st.stage = "discovering".to_string();
        st.cancel_requested = false;
        st.files_discovered = 0;
        st.files_processed = 0;
        st.tracks_added = 0;
        st.tracks_updated = 0;
        st.tracks_removed = 0;
        st.skipped_files = 0;
        st.errors.clear();
        st.started_at = Some(chrono::Utc::now().to_rfc3339());
        st.finished_at = None;
        st.message = None;
        flag
    };

    let initial = state.scan_progress_snapshot();
    let state_bg = state.clone();
    tokio::spawn(async move {
        let res = scanner::scan_directory_with_cancel(&state_bg, cancel_flag).await;
        let finished_ts = chrono::Utc::now().to_rfc3339();
        match res {
            Ok(outcome) => {
                if outcome.result.has_changes() {
                    let data = json!({
                        "tracks_added": outcome.result.tracks_added,
                        "tracks_updated": outcome.result.tracks_updated,
                        "tracks_removed": outcome.result.tracks_removed,
                        "albums_added": outcome.result.albums_added,
                        "artists_added": outcome.result.artists_added,
                    });
                    watcher::bump_and_publish(&state_bg, "library.updated", data).await;
                } else {
                    let _ = database::record_scan_timestamp(&state_bg.db).await;
                }
                if let Ok(mut st) = state_bg.scan_status.write() {
                    st.active = false;
                    st.already_running = false;
                    st.stage = if outcome.cancelled {
                        "cancelled".to_string()
                    } else {
                        "completed".to_string()
                    };
                    st.files_discovered = outcome.files_discovered;
                    st.files_processed = outcome.files_processed;
                    st.tracks_added = outcome.result.tracks_added;
                    st.tracks_updated = outcome.result.tracks_updated;
                    st.tracks_removed = outcome.result.tracks_removed;
                    st.skipped_files = outcome.skipped_files;
                    st.errors = outcome.errors;
                    st.finished_at = Some(finished_ts);
                    st.message = None;
                }
            }
            Err(err) => {
                tracing::error!("background library scan failed: {}", err);
                if let Ok(mut st) = state_bg.scan_status.write() {
                    st.active = false;
                    st.already_running = false;
                    st.stage = "error".to_string();
                    st.finished_at = Some(finished_ts);
                    st.message = Some(err);
                }
            }
        }
        if let Ok(mut cg) = state_bg.scan_cancel_flag.lock() {
            *cg = None;
        }
    });

    Ok((StatusCode::ACCEPTED, Json(initial)))
}

async fn scan_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<crate::state::ScanProgressState>, ApiError> {
    Ok(Json(state.scan_progress_snapshot()))
}

async fn scan_cancel(
    State(state): State<Arc<AppState>>,
) -> Result<Json<crate::state::ScanProgressState>, ApiError> {
    if let Ok(cg) = state.scan_cancel_flag.lock() {
        if let Some(flag) = cg.as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
    }
    if let Ok(mut st) = state.scan_status.write() {
        if st.active {
            st.cancel_requested = true;
        }
    }
    Ok(Json(state.scan_progress_snapshot()))
}

#[derive(serde::Serialize)]
struct LibraryFolderResponse {
    selected_dir: String,
    indexed_dir: Option<String>,
    dir_exists: bool,
    dir_readable: bool,
    validation_error: Option<String>,
    pending_scan: bool,
}

#[derive(serde::Deserialize)]
struct SetLibraryFolderInput {
    path: String,
}

async fn build_folder_response(state: &AppState) -> LibraryFolderResponse {
    let selected_path = state.music_dir();
    let selected_dir = crate::config::normalize_display_path(&selected_path)
        .to_string_lossy()
        .to_string();
    let indexed_dir =
        database::get_server_metadata(&state.db, database::SERVER_META_INDEXED_MUSIC_DIR)
            .await
            .ok()
            .flatten();

    let dir_exists = std::fs::metadata(&selected_path)
        .map(|m| m.is_dir())
        .unwrap_or(false);
    let reserved = [
        state.config.data_dir.as_path(),
        state.config.cache_dir.as_path(),
        state.config.logs_dir.as_path(),
    ];
    let validation = crate::config::validate_music_folder_candidate(&selected_dir, &reserved);
    let (dir_readable, validation_error) = match validation {
        Ok(_) => (true, None),
        Err(err) => (false, Some(err)),
    };
    let pending_scan = indexed_dir
        .as_deref()
        .map(|idx| !idx.eq_ignore_ascii_case(&selected_dir) && idx != selected_dir)
        .unwrap_or(true);

    LibraryFolderResponse {
        selected_dir,
        indexed_dir,
        dir_exists,
        dir_readable,
        validation_error,
        pending_scan,
    }
}

async fn get_library_folder(
    State(state): State<Arc<AppState>>,
) -> Result<Json<LibraryFolderResponse>, ApiError> {
    Ok(Json(build_folder_response(&state).await))
}

async fn set_library_folder(
    State(state): State<Arc<AppState>>,
    Json(input): Json<SetLibraryFolderInput>,
) -> Result<Json<LibraryFolderResponse>, ApiError> {
    let reserved = [
        state.config.data_dir.as_path(),
        state.config.cache_dir.as_path(),
        state.config.logs_dir.as_path(),
    ];
    let validated = crate::config::validate_music_folder_candidate(&input.path, &reserved)
        .map_err(|err| (StatusCode::BAD_REQUEST, err))?;
    let validated_str = validated.to_string_lossy().to_string();

    database::set_server_metadata(
        &state.db,
        database::SERVER_META_CONFIGURED_MUSIC_DIR,
        &validated_str,
    )
    .await
    .map_err(db_err)?;
    state.set_music_dir(validated);
    // Keep catalog intact until the user confirms/triggers a scan!
    Ok(Json(build_folder_response(&state).await))
}

#[derive(serde::Deserialize)]
struct ArtistInput {
    name: String,
    sort_name: Option<String>,
    biography: Option<String>,
}

#[derive(serde::Deserialize)]
struct ArtistUpdate {
    name: Option<String>,
    sort_name: Option<String>,
    biography: Option<String>,
}

async fn list_artists(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<database::ArtistRow>>, ApiError> {
    Ok(Json(
        database::list_artists(&state.db).await.map_err(db_err)?,
    ))
}

async fn create_artist(
    State(state): State<Arc<AppState>>,
    Json(input): Json<ArtistInput>,
) -> Result<Json<database::ArtistRow>, ApiError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "name is required".into()));
    }
    let (row, created) = database::find_or_create_artist(&state.db, name)
        .await
        .map_err(db_err)?;
    if created {
        watcher::bump_and_publish(
            &state,
            "artist.created",
            json!({ "id": row.id.to_string(), "name": row.name }),
        )
        .await;
    }
    Ok(Json(row))
}

async fn get_artist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<database::ArtistRow>, ApiError> {
    match database::get_artist(&state.db, &id).await {
        Ok(Some(row)) => Ok(Json(row)),
        Ok(None) => Err((StatusCode::NOT_FOUND, "artist not found".into())),
        Err(e) => Err(db_err(e)),
    }
}

async fn update_artist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(input): Json<ArtistUpdate>,
) -> Result<Json<database::ArtistRow>, ApiError> {
    let row = database::update_artist(
        &state.db,
        &id,
        input.name.as_deref(),
        input.sort_name.as_deref(),
        input.biography.as_deref(),
        None,
    )
    .await
    .map_err(db_err)?;
    watcher::bump_and_publish(
        &state,
        "artist.updated",
        json!({ "id": row.id.to_string() }),
    )
    .await;
    Ok(Json(row))
}

async fn delete_artist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    if database::count_albums_by_artist(&state.db, &id)
        .await
        .map_err(db_err)?
        > 0
    {
        return Err((StatusCode::CONFLICT, "artist has albums".into()));
    }
    database::delete_artist(&state.db, &id)
        .await
        .map_err(db_err)?;
    watcher::bump_and_publish(&state, "artist.deleted", json!({ "id": id.to_string() })).await;
    Ok(Json(json!({ "deleted": true })))
}

async fn artist_albums(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<database::AlbumRow>>, ApiError> {
    Ok(Json(
        database::list_albums_by_artist(&state.db, &id)
            .await
            .map_err(db_err)?,
    ))
}

#[derive(serde::Deserialize)]
struct AlbumInput {
    title: String,
    artist_id: Option<Uuid>,
    release_date: Option<String>,
    year: Option<i32>,
    description: Option<String>,
    album_type: Option<String>,
}

#[derive(serde::Deserialize)]
struct AlbumUpdate {
    title: Option<String>,
    release_date: Option<String>,
    year: Option<i32>,
    description: Option<String>,
    album_type: Option<String>,
}

async fn list_albums(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<database::AlbumRow>>, ApiError> {
    Ok(Json(
        database::list_albums(&state.db).await.map_err(db_err)?,
    ))
}

async fn create_album(
    State(state): State<Arc<AppState>>,
    Json(input): Json<AlbumInput>,
) -> Result<Json<database::AlbumRow>, ApiError> {
    let title = input.title.trim();
    if title.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "title is required".into()));
    }
    let row = database::create_album(&state.db, title, input.artist_id.as_ref())
        .await
        .map_err(db_err)?;
    watcher::bump_and_publish(
        &state,
        "album.created",
        json!({ "id": row.id.to_string(), "title": row.title }),
    )
    .await;
    Ok(Json(row))
}

async fn get_album(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<database::AlbumRow>, ApiError> {
    match database::get_album(&state.db, &id).await {
        Ok(Some(row)) => Ok(Json(row)),
        Ok(None) => Err((StatusCode::NOT_FOUND, "album not found".into())),
        Err(e) => Err(db_err(e)),
    }
}

async fn update_album(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(input): Json<AlbumUpdate>,
) -> Result<Json<database::AlbumRow>, ApiError> {
    let row = database::update_album(
        &state.db,
        &id,
        input.title.as_deref(),
        input.release_date.as_deref(),
        input.year,
        input.description.as_deref(),
        input.album_type.as_deref(),
    )
    .await
    .map_err(db_err)?;
    watcher::bump_and_publish(&state, "album.updated", json!({ "id": row.id.to_string() })).await;
    Ok(Json(row))
}

async fn delete_album(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    database::delete_album_with_tracks(&state.db, &id)
        .await
        .map_err(db_err)?;
    watcher::bump_and_publish(&state, "album.deleted", json!({ "id": id.to_string() })).await;
    Ok(Json(json!({ "deleted": true })))
}

async fn album_tracks(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<database::TrackRow>>, ApiError> {
    let mut rows = database::list_tracks_by_album(&state.db, &id)
        .await
        .map_err(db_err)?;
    database::fill_track_artist_ids(&state.db, &mut rows)
        .await
        .map_err(db_err)?;
    Ok(Json(rows))
}

#[derive(serde::Deserialize)]
struct TrackUpdate {
    title: Option<String>,
    duration_ms: Option<i64>,
    track_number: Option<i32>,
    disc_number: Option<i32>,
    file_path: Option<String>,
}

async fn list_tracks(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<database::TrackRow>>, ApiError> {
    let mut rows = database::list_tracks(&state.db).await.map_err(db_err)?;
    database::fill_track_artist_ids(&state.db, &mut rows)
        .await
        .map_err(db_err)?;
    Ok(Json(rows))
}

#[derive(serde::Serialize)]
struct TrackDetail {
    #[serde(flatten)]
    track: database::TrackRow,
    artists: Vec<database::ArtistRow>,
    genres: Vec<String>,
}

async fn get_track(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<TrackDetail>, ApiError> {
    match database::get_track(&state.db, &id).await {
        Ok(Some(mut row)) => {
            let artists = database::list_track_artists(&state.db, &id)
                .await
                .map_err(db_err)?;
            let genres = database::list_track_genres(&state.db, &id)
                .await
                .map_err(db_err)?
                .into_iter()
                .map(|g| g.name)
                .collect();
            row.artist_ids = artists.iter().map(|a| a.id).collect();
            Ok(Json(TrackDetail {
                track: row,
                artists,
                genres,
            }))
        }
        Ok(None) => Err((StatusCode::NOT_FOUND, "track not found".into())),
        Err(e) => Err(db_err(e)),
    }
}

#[derive(serde::Deserialize)]
struct TrackMetadataEditInput {
    title: String,
    artists: Vec<String>,
    album: String,
    #[serde(default)]
    year: Option<i32>,
    #[serde(default)]
    genre: Option<String>,
    #[serde(default)]
    write_source_file: bool,
}

#[derive(serde::Serialize)]
struct TrackMetadataUpdateResponse {
    track: TrackDetail,
    db_updated: bool,
    file_written: bool,
    backup_path: Option<String>,
    file_error: Option<String>,
    changed_fields: Vec<String>,
}

async fn update_track_metadata(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(input): Json<TrackMetadataEditInput>,
) -> Result<Json<TrackMetadataUpdateResponse>, ApiError> {
    if let Some(y) = input.year {
        if !(1800..=2100).contains(&y) {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("Invalid release year {y}; expected 1800..=2100"),
            ));
        }
    }

    let artists_clean = crate::metadata::normalizer::dedupe_artist_names(input.artists.clone());
    let title_clean = crate::metadata::normalizer::normalize_display_text(&input.title);
    let album_clean = crate::metadata::normalizer::normalize_display_text(&input.album);
    if title_clean.is_empty() || album_clean.is_empty() || artists_clean.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "title, album, and at least one artist are required".into(),
        ));
    }

    let existing = database::get_track(&state.db, &id)
        .await
        .map_err(db_err)?
        .ok_or((StatusCode::NOT_FOUND, "track not found".to_string()))?;
    if !existing.is_available {
        return Err((
            StatusCode::CONFLICT,
            "Cannot edit metadata for an unavailable track".into(),
        ));
    }

    let mut file_written = false;
    let mut backup_path: Option<String> = None;
    let mut updated_file_size = None;
    let mut updated_file_mtime = None;
    let mut updated_fingerprint = None;

    if input.write_source_file {
        let source_path = std::path::PathBuf::from(&existing.file_path);
        let backup_root = state.config.data_dir.clone();
        let write_req = crate::metadata::editor::AudioTagWriteRequest {
            title: title_clean.clone(),
            artists: artists_clean.clone(),
            album: album_clean.clone(),
            year: input.year,
            genre: input.genre.clone(),
        };
        let res = tokio::task::spawn_blocking(move || {
            crate::metadata::editor::write_audio_tags_atomic(
                &source_path,
                &backup_root,
                &id,
                &write_req,
            )
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|err| (StatusCode::UNPROCESSABLE_ENTITY, err))?;

        file_written = true;
        backup_path = Some(res.backup_path.to_string_lossy().to_string());
        updated_file_size = Some(res.new_size);
        updated_file_mtime = Some(res.new_mtime);
        updated_fingerprint = res.new_fingerprint;
    }

    let db_res = database::update_track_metadata_full(
        &state.db,
        &id,
        &database::TrackMetadataUpdateParams {
            title: title_clean,
            artists: artists_clean,
            album: album_clean,
            year: input.year,
            genre: input.genre,
            updated_file_size,
            updated_file_mtime,
            updated_fingerprint,
        },
    )
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => (StatusCode::NOT_FOUND, "track not found".into()),
        sqlx::Error::Protocol(msg) => (StatusCode::BAD_REQUEST, msg.to_string()),
        other => db_err(other),
    })?;

    watcher::bump_and_publish(
        &state,
        "track.updated",
        json!({
            "id": db_res.track.id.to_string(),
            "db_updated": true,
            "file_written": file_written,
            "changed_fields": db_res.changed_fields,
        }),
    )
    .await;

    Ok(Json(TrackMetadataUpdateResponse {
        track: TrackDetail {
            track: db_res.track,
            artists: db_res.artists,
            genres: db_res.genres,
        },
        db_updated: true,
        file_written,
        backup_path,
        file_error: None,
        changed_fields: db_res.changed_fields,
    }))
}

async fn update_track(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(input): Json<TrackUpdate>,
) -> Result<Json<database::TrackRow>, ApiError> {
    let mut rows = vec![database::update_track(
        &state.db,
        &id,
        input.title.as_deref(),
        input.duration_ms,
        input.track_number,
        input.disc_number,
        input.file_path.as_deref(),
    )
    .await
    .map_err(db_err)?];
    database::fill_track_artist_ids(&state.db, &mut rows)
        .await
        .map_err(db_err)?;
    let row = rows.pop().unwrap();
    watcher::bump_and_publish(&state, "track.updated", json!({ "id": row.id.to_string() })).await;
    Ok(Json(row))
}

async fn delete_track(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    database::delete_track(&state.db, &id)
        .await
        .map_err(db_err)?;
    watcher::bump_and_publish(&state, "track.deleted", json!({ "id": id.to_string() })).await;
    Ok(Json(json!({ "deleted": true })))
}

#[derive(serde::Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(
    State(state): State<Arc<AppState>>,
    Query(p): Query<SearchQuery>,
) -> Result<Json<Vec<database::TrackRow>>, ApiError> {
    let q = p.q.trim();
    if q.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "q is required".into()));
    }
    let mut rows = database::search_tracks(&state.db, q)
        .await
        .map_err(db_err)?;
    database::fill_track_artist_ids(&state.db, &mut rows)
        .await
        .map_err(db_err)?;
    Ok(Json(rows))
}

#[derive(serde::Deserialize)]
struct CatalogSearchQuery {
    #[serde(default)]
    q: String,
}

#[derive(serde::Serialize)]
#[serde(tag = "kind", content = "item", rename_all = "snake_case")]
enum BestCatalogResult {
    Artist(database::ArtistRow),
    Album(database::AlbumRow),
    Track(database::TrackRow),
}

#[derive(serde::Serialize)]
struct CatalogSearchResponse {
    query: String,
    best: Option<BestCatalogResult>,
    artists: Vec<database::ArtistRow>,
    albums: Vec<database::AlbumRow>,
    tracks: Vec<database::TrackRow>,
}

async fn search_catalog(
    State(state): State<Arc<AppState>>,
    Query(p): Query<CatalogSearchQuery>,
) -> Result<Json<CatalogSearchResponse>, ApiError> {
    let q = p.q.trim().to_string();
    if q.is_empty() {
        return Ok(Json(CatalogSearchResponse {
            query: String::new(),
            best: None,
            artists: Vec::new(),
            albums: Vec::new(),
            tracks: Vec::new(),
        }));
    }

    let artists = database::list_artists(&state.db).await.map_err(db_err)?;
    let albums = database::list_albums(&state.db).await.map_err(db_err)?;
    let mut tracks = database::list_tracks(&state.db).await.map_err(db_err)?;
    database::fill_track_artist_ids(&state.db, &mut tracks)
        .await
        .map_err(db_err)?;

    let ar_views: Vec<search_core::SearchArtistView<'_>> = artists
        .iter()
        .map(|a| search_core::SearchArtistView {
            id: a.id.into_uuid(),
            name: &a.name,
            sort_name: a.sort_name.as_deref(),
        })
        .collect();
    let al_views: Vec<search_core::SearchAlbumView<'_>> = albums
        .iter()
        .map(|a| search_core::SearchAlbumView {
            id: a.id.into_uuid(),
            title: &a.title,
            album_artist_id: a.album_artist_id.map(|u| u.into_uuid()),
            year: a.year,
        })
        .collect();
    let tr_artist_uuids: Vec<Vec<Uuid>> = tracks
        .iter()
        .map(|t| t.artist_ids.iter().map(|h| h.into_uuid()).collect())
        .collect();
    let tr_views: Vec<search_core::SearchTrackView<'_>> = tracks
        .iter()
        .zip(tr_artist_uuids.iter())
        .map(|(t, aids)| search_core::SearchTrackView {
            id: t.id.into_uuid(),
            title: &t.title,
            album_id: t.album_id.into_uuid(),
            artist_ids: aids.as_slice(),
            track_number: t.track_number,
            disc_number: t.disc_number,
        })
        .collect();

    let ranked = search_core::search_catalog_views(&ar_views, &al_views, &tr_views, &q);

    let artist_map: std::collections::HashMap<Uuid, &database::ArtistRow> =
        artists.iter().map(|a| (a.id.into_uuid(), a)).collect();
    let album_map: std::collections::HashMap<Uuid, &database::AlbumRow> =
        albums.iter().map(|a| (a.id.into_uuid(), a)).collect();
    let track_map: std::collections::HashMap<Uuid, &database::TrackRow> =
        tracks.iter().map(|t| (t.id.into_uuid(), t)).collect();

    let best = ranked.best.and_then(|b| match b {
        search_core::BestMatchRef::Artist(id) => artist_map
            .get(&id)
            .map(|a| BestCatalogResult::Artist((*a).clone())),
        search_core::BestMatchRef::Album(id) => album_map
            .get(&id)
            .map(|a| BestCatalogResult::Album((*a).clone())),
        search_core::BestMatchRef::Track(id) => track_map
            .get(&id)
            .map(|t| BestCatalogResult::Track((*t).clone())),
    });

    Ok(Json(CatalogSearchResponse {
        query: q,
        best,
        artists: ranked
            .artist_ids
            .iter()
            .filter_map(|id| artist_map.get(id).map(|a| (*a).clone()))
            .collect(),
        albums: ranked
            .album_ids
            .iter()
            .filter_map(|id| album_map.get(id).map(|a| (*a).clone()))
            .collect(),
        tracks: ranked
            .track_ids
            .iter()
            .filter_map(|id| track_map.get(id).map(|t| (*t).clone()))
            .collect(),
    }))
}

#[derive(serde::Deserialize)]
struct CreatePlaylistInput {
    name: String,
    description: Option<String>,
}

#[derive(serde::Deserialize)]
struct UpdatePlaylistInput {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    expected_revision: Option<i64>,
}

#[derive(serde::Deserialize)]
struct AddPlaylistTrackInput {
    track_id: Uuid,
    #[serde(default)]
    expected_revision: Option<i64>,
}

#[derive(serde::Deserialize)]
struct ReorderPlaylistTracksInput {
    entry_ids: Vec<Uuid>,
    #[serde(default)]
    expected_revision: Option<i64>,
}

#[derive(serde::Deserialize, Default)]
struct RevisionQuery {
    expected_revision: Option<i64>,
}

fn playlist_mutation_err_response(err: database::PlaylistMutationError) -> Response {
    match err {
        database::PlaylistMutationError::NotFound(msg) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": msg }))).into_response()
        }
        database::PlaylistMutationError::Validation(msg) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
        }
        database::PlaylistMutationError::DuplicateTrack { current_revision } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "track already exists in playlist",
                "duplicate": true,
                "current_revision": current_revision,
            })),
        )
            .into_response(),
        database::PlaylistMutationError::Conflict { current_revision } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "playlist revision conflict",
                "duplicate": false,
                "current_revision": current_revision,
            })),
        )
            .into_response(),
        database::PlaylistMutationError::Database(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn list_playlists(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<database::PlaylistRow>>, ApiError> {
    Ok(Json(
        database::list_playlists(&state.db).await.map_err(db_err)?,
    ))
}

async fn get_playlist_detail(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<database::PlaylistDetailRow>, ApiError> {
    let detail = database::get_playlist_detail(&state.db, &id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "playlist not found".into()))?;
    Ok(Json(detail))
}

async fn create_playlist(
    State(state): State<Arc<AppState>>,
    Json(input): Json<CreatePlaylistInput>,
) -> Result<Json<database::PlaylistRow>, ApiError> {
    let trimmed = input.name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 {
        return Err((
            StatusCode::BAD_REQUEST,
            "playlist name must be between 1 and 120 characters".into(),
        ));
    }
    let row = database::create_playlist(&state.db, trimmed, input.description.as_deref())
        .await
        .map_err(db_err)?;
    watcher::bump_and_publish(
        &state,
        "playlist.created",
        json!({ "playlist_id": row.id.to_string(), "revision": row.revision }),
    )
    .await;
    Ok(Json(row))
}

async fn update_playlist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdatePlaylistInput>,
) -> Result<Response, Response> {
    let row = database::rename_playlist(
        &state.db,
        &id,
        &input.name,
        input.description.as_deref(),
        input.expected_revision,
    )
    .await
    .map_err(playlist_mutation_err_response)?;
    watcher::bump_and_publish(
        &state,
        "playlist.updated",
        json!({ "playlist_id": row.id.to_string(), "revision": row.revision }),
    )
    .await;
    Ok((StatusCode::OK, Json(row)).into_response())
}

async fn delete_playlist(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let old_art = database::delete_playlist(&state.db, &id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "playlist not found".into()))?;
    if let Some(rel) = old_art {
        playlist_artwork::remove_artwork_by_key(&state.config.cache_dir, &rel).await;
    }
    watcher::bump_and_publish(
        &state,
        "playlist.deleted",
        json!({ "playlist_id": id.hyphenated().to_string() }),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_playlist_tracks(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<database::PlaylistTrackRow>>, ApiError> {
    if database::get_playlist(&state.db, &id)
        .await
        .map_err(db_err)?
        .is_none()
    {
        return Err((StatusCode::NOT_FOUND, "playlist not found".into()));
    }
    Ok(Json(
        database::list_playlist_tracks(&state.db, &id)
            .await
            .map_err(db_err)?,
    ))
}

async fn add_playlist_track(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(input): Json<AddPlaylistTrackInput>,
) -> Result<Response, Response> {
    let row = database::add_track_to_playlist_checked(
        &state.db,
        &id,
        &input.track_id,
        input.expected_revision,
    )
    .await
    .map_err(playlist_mutation_err_response)?;
    let rev = database::get_playlist(&state.db, &id)
        .await
        .ok()
        .flatten()
        .map(|p| p.revision)
        .unwrap_or(1);
    watcher::bump_and_publish(
        &state,
        "playlist.tracks_updated",
        json!({ "playlist_id": id.hyphenated().to_string(), "revision": rev }),
    )
    .await;
    Ok((StatusCode::OK, Json(row)).into_response())
}

async fn remove_playlist_track(
    State(state): State<Arc<AppState>>,
    Path((id, entry_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<RevisionQuery>,
) -> Result<Response, Response> {
    let detail =
        database::remove_playlist_track(&state.db, &id, &entry_id, query.expected_revision)
            .await
            .map_err(playlist_mutation_err_response)?;
    watcher::bump_and_publish(
        &state,
        "playlist.tracks_updated",
        json!({ "playlist_id": id.hyphenated().to_string(), "revision": detail.playlist.revision }),
    )
    .await;
    Ok((StatusCode::OK, Json(detail)).into_response())
}

async fn reorder_playlist_tracks(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Json(input): Json<ReorderPlaylistTracksInput>,
) -> Result<Response, Response> {
    let detail = database::reorder_playlist_tracks(
        &state.db,
        &id,
        &input.entry_ids,
        input.expected_revision,
    )
    .await
    .map_err(playlist_mutation_err_response)?;
    watcher::bump_and_publish(
        &state,
        "playlist.tracks_updated",
        json!({ "playlist_id": id.hyphenated().to_string(), "revision": detail.playlist.revision }),
    )
    .await;
    Ok((StatusCode::OK, Json(detail)).into_response())
}

async fn upload_playlist_artwork(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
    Query(query): Query<RevisionQuery>,
    mut multipart: Multipart,
) -> Result<Response, Response> {
    let existing = database::get_playlist(&state.db, &id)
        .await
        .map_err(|e| playlist_mutation_err_response(database::PlaylistMutationError::Database(e)))?
        .ok_or_else(|| {
            playlist_mutation_err_response(database::PlaylistMutationError::NotFound(
                "playlist not found",
            ))
        })?;
    if let Some(exp) = query.expected_revision {
        if exp != existing.revision {
            return Err(playlist_mutation_err_response(
                database::PlaylistMutationError::Conflict {
                    current_revision: existing.revision,
                },
            ));
        }
    }

    let mut uploaded: Option<(Option<String>, Vec<u8>)> = None;
    while let Some(field) = multipart.next_field().await.map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response()
    })? {
        let is_art_field = matches!(field.name(), Some("artwork" | "file"));
        if !is_art_field && uploaded.is_some() {
            continue;
        }
        let ct = field.content_type().map(str::to_string);
        let bytes = field.bytes().await.map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response()
        })?;
        if bytes.len() > playlist_artwork::artwork_core::MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": "Image exceeds 10 MiB limit" })),
            )
                .into_response());
        }
        if is_art_field {
            uploaded = Some((ct, bytes.to_vec()));
            break;
        }
        uploaded = Some((ct, bytes.to_vec()));
    }

    let (ct_hint, raw_bytes) = uploaded.ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing artwork multipart field" })),
        )
            .into_response()
    })?;

    let (new_rel_key, _fmt) = playlist_artwork::validate_and_store_artwork(
        &state.config.cache_dir,
        &id,
        ct_hint.as_deref(),
        raw_bytes,
    )
    .await
    .map_err(|(st, msg)| (st, Json(json!({ "error": msg }))).into_response())?;

    let (updated, prev_key) =
        match database::set_playlist_artwork(&state.db, &id, &new_rel_key, query.expected_revision)
            .await
        {
            Ok(pair) => pair,
            Err(err) => {
                playlist_artwork::remove_artwork_by_key(&state.config.cache_dir, &new_rel_key)
                    .await;
                return Err(playlist_mutation_err_response(err));
            }
        };

    if let Some(old_rel) = prev_key {
        if old_rel != new_rel_key {
            playlist_artwork::remove_artwork_by_key(&state.config.cache_dir, &old_rel).await;
        }
    }

    watcher::bump_and_publish(
        &state,
        "playlist.artwork_updated",
        json!({
            "playlist_id": updated.id.to_string(),
            "revision": updated.revision,
            "artwork_updated_at": updated.artwork_updated_at,
        }),
    )
    .await;

    Ok((StatusCode::OK, Json(updated)).into_response())
}

async fn get_playlist_artwork(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let rel_key = database::get_playlist_artwork_key(&state.db, &id)
        .await
        .map_err(db_err)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "playlist has no artwork".into()))?;
    let (ct, data) =
        playlist_artwork::read_artwork_by_key(&state.config.cache_dir, &rel_key).await?;
    let mut res = Response::new(axum::body::Body::from(data));
    res.headers_mut()
        .insert("Content-Type", HeaderValue::from_static(ct));
    res.headers_mut().insert(
        "Cache-Control",
        HeaderValue::from_static("private, must-revalidate"),
    );
    Ok(res)
}

fn should_skip_redundant_mp3(
    track: &database::TrackRow,
    source_path: &std::path::Path,
    source_size: u64,
    requested_quality: DownloadQuality,
) -> bool {
    let source_is_mp3 = track.file_format.eq_ignore_ascii_case("mp3")
        || source_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("mp3"))
            .unwrap_or(false);
    if !source_is_mp3 {
        return false;
    }
    let source_kbps = track
        .bitrate
        .filter(|&b| b > 0)
        .map(|b| {
            if b > 1000 {
                (b / 1000) as u32
            } else {
                b as u32
            }
        })
        .or_else(|| {
            if track.duration_ms > 0 {
                let kbps = (source_size.saturating_mul(8)) / (track.duration_ms as u64);
                Some(kbps as u32)
            } else {
                None
            }
        });

    requested_quality
        .mp3_bitrate_kbps()
        .zip(source_kbps)
        .map(|(target, src)| src > 0 && src <= target)
        .unwrap_or(false)
}

async fn stream_track(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<Uuid>,
    Query(query): Query<DownloadQuery>,
    probe_override: Option<Extension<DownloadProbeOverride>>,
    req: Request,
) -> Response {
    let requested_quality = match DownloadQuality::parse(query.quality.as_deref()) {
        Ok(q) => q,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };

    let track = match database::get_track(&state.db, &track_id).await {
        Ok(Some(t)) => t,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "track not found"),
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let source_path = std::path::PathBuf::from(&track.file_path);
    let (mtime_secs, source_size) = match transcode::source_stamp(&source_path) {
        Ok(stamp) => stamp,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return json_error(StatusCode::NOT_FOUND, e.to_string());
        }
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    // Avoid unnecessary transcoding when the source is already MP3 at or below the requested bitrate.
    let skip_redundant_mp3 =
        should_skip_redundant_mp3(&track, &source_path, source_size, requested_quality);

    let (target_path, actual_quality, actual_format) = if requested_quality.is_transcoded()
        && !skip_redundant_mp3
    {
        if let Some(cached_path) = transcode::cached_mp3_transcode(
            &state.config.cache_dir,
            track_id,
            requested_quality,
            mtime_secs,
            source_size,
        )
        .await
        {
            (cached_path, requested_quality, "mp3".to_string())
        } else {
            let caps = transcode::resolve_capabilities(probe_override.map(|e| e.0)).await;
            if !caps.ffmpeg_available {
                return json_error(
                        StatusCode::NOT_IMPLEMENTED,
                        format!(
                            "streaming profile '{}' is unavailable on this server because FFmpeg with libmp3lame is not installed",
                            requested_quality.id()
                        ),
                    );
            }
            match transcode::ensure_mp3_transcode(
                &state.config.cache_dir,
                track_id,
                &source_path,
                requested_quality,
                mtime_secs,
                source_size,
            )
            .await
            {
                Ok(path) => (path, requested_quality, "mp3".to_string()),
                Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err),
            }
        }
    } else {
        let fmt = if track.file_format.trim().is_empty() {
            source_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("audio")
                .to_ascii_lowercase()
        } else {
            track.file_format.to_ascii_lowercase()
        };
        (source_path, DownloadQuality::Original, fmt)
    };

    let options = StreamOptions {
        content_disposition: None,
        etag: Some(transcode::build_etag(
            track_id,
            actual_quality,
            mtime_secs,
            source_size,
        )),
    };
    let range_header = req.headers().get("Range").and_then(|v| v.to_str().ok());
    let mut res =
        match streaming::stream_file_with_options(&target_path, range_header, options).await {
            Ok(res) => res,
            Err((status, msg)) => return json_error(status, msg),
        };
    if let Ok(val) = HeaderValue::from_str(actual_quality.id()) {
        res.headers_mut().insert("X-Harmonia-Stream-Quality", val);
    }
    if let Ok(val) = HeaderValue::from_str(&actual_format) {
        res.headers_mut().insert("X-Harmonia-Stream-Format", val);
    }
    res
}

#[derive(serde::Deserialize)]
struct DownloadQuery {
    quality: Option<String>,
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

async fn download_capabilities(
    probe_override: Option<Extension<DownloadProbeOverride>>,
) -> Json<DownloadCapabilities> {
    Json(transcode::resolve_capabilities(probe_override.map(|e| e.0)).await)
}

async fn download_track(
    State(state): State<Arc<AppState>>,
    Path(track_id): Path<Uuid>,
    Query(query): Query<DownloadQuery>,
    probe_override: Option<Extension<DownloadProbeOverride>>,
    req: Request,
) -> Response {
    let quality = match DownloadQuality::parse(query.quality.as_deref()) {
        Ok(q) => q,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };

    let track = match database::get_track(&state.db, &track_id).await {
        Ok(Some(t)) => t,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "track not found"),
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    let source_path = std::path::PathBuf::from(&track.file_path);
    let (mtime_secs, source_size) = match transcode::source_stamp(&source_path) {
        Ok(stamp) => stamp,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return json_error(StatusCode::NOT_FOUND, "track audio file not found");
        }
        Err(e) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to inspect track file: {}", e),
            );
        }
    };

    let skip_redundant_mp3 = should_skip_redundant_mp3(&track, &source_path, source_size, quality);

    let (target_path, actual_quality, ext) = if quality.is_transcoded() && !skip_redundant_mp3 {
        if let Some(cached_path) = transcode::cached_mp3_transcode(
            &state.config.cache_dir,
            track_id,
            quality,
            mtime_secs,
            source_size,
        )
        .await
        {
            (cached_path, quality, "mp3".to_string())
        } else {
            let caps = transcode::resolve_capabilities(probe_override.map(|e| e.0)).await;
            if !caps.ffmpeg_available {
                return json_error(
                    StatusCode::NOT_IMPLEMENTED,
                    "MP3 transcoding is unavailable on this server because FFmpeg with libmp3lame is not installed",
                );
            }
            match transcode::ensure_mp3_transcode(
                &state.config.cache_dir,
                track_id,
                &source_path,
                quality,
                mtime_secs,
                source_size,
            )
            .await
            {
                Ok(path) => (path, quality, "mp3".to_string()),
                Err(err) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, err),
            }
        }
    } else {
        let ext = source_path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(track.file_format.as_str())
            .to_string();
        (source_path, DownloadQuality::Original, ext)
    };

    let filename = transcode::sanitize_download_filename(&track.title, &ext);
    let options = StreamOptions {
        content_disposition: Some(transcode::content_disposition_attachment(&filename)),
        etag: Some(transcode::build_etag(
            track_id,
            actual_quality,
            mtime_secs,
            source_size,
        )),
    };
    let range_header = req.headers().get("Range").and_then(|v| v.to_str().ok());
    match streaming::stream_file_with_options(&target_path, range_header, options).await {
        Ok(res) => res,
        Err((status, msg)) => json_error(status, msg),
    }
}

async fn artwork(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let album = database::get_album(&state.db, &id)
        .await
        .map_err(db_err)?
        .ok_or((StatusCode::NOT_FOUND, "album not found".into()))?;
    let Some(cover) = album.cover_path else {
        return Err((StatusCode::NOT_FOUND, "no cover art".into()));
    };
    let ct = match std::path::Path::new(&cover)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        _ => "image/jpeg",
    };
    let cover_path = std::path::PathBuf::from(cover);
    let data = tokio::task::spawn_blocking(move || std::fs::read(&cover_path))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|_| (StatusCode::NOT_FOUND, "cover file not found".into()))?;
    let mut res = Response::new(axum::body::Body::from(data));
    res.headers_mut()
        .insert("Content-Type", HeaderValue::from_static(ct));
    res.headers_mut().insert(
        "Cache-Control",
        HeaderValue::from_static("public, max-age=3600"),
    );
    Ok(res)
}

async fn ws_upgrade(
    State(state): State<Arc<AppState>>,
    identity: Option<Extension<AuthIdentity>>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let device_id = match identity {
        Some(Extension(AuthIdentity::Device { device_id })) => Some(device_id),
        _ => None,
    };
    ws.on_upgrade(move |socket| handle_ws(socket, state, device_id))
}

async fn handle_ws(socket: WebSocket, state: Arc<AppState>, device_id: Option<String>) {
    let (mut sender, mut receiver) = socket.split();
    let mut events = state.sync.subscribe();
    let rev = state.revision.load(Ordering::SeqCst);
    let (server_id, _) = state.server_identity().await;
    if sender
        .send(Message::Text(
            json!({ "type": "hello", "revision": rev, "server_id": server_id })
                .to_string()
                .into(),
        ))
        .await
        .is_err()
    {
        return;
    }
    loop {
        tokio::select! {
            incoming = receiver.next() => {
                // client messages are not needed; break when the peer disconnects
                let Some(Ok(_)) = incoming else { break };
            }
            msg = events.recv() => {
                let Ok(event) = msg else { break };
                if let Some(ref dev_id) = device_id {
                    if event.r#type == "device.revoked"
                        && event.data.get("id").and_then(|v| v.as_str()) == Some(dev_id.as_str())
                    {
                        let _ = sender.send(Message::Close(None)).await;
                        break;
                    }
                }
                let Ok(text) = serde_json::to_string(&event) else { continue };
                if sender.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(15)), if device_id.is_some() => {
                if let Some(ref dev_id) = device_id {
                    if !pairing::is_device_active(&state, dev_id).await {
                        let _ = sender.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
        }
    }
}
