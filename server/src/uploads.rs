use crate::database;
use crate::metadata::extractor::extract;
use crate::metadata::normalizer;
use crate::state::AppState;
use crate::storage::filesystem::{file_format, file_modified_ns, file_size, is_audio_file};
use crate::storage::scanner::artwork_ext;
use crate::storage::watcher;
use axum::{
    extract::{multipart::Multipart, State},
    http::StatusCode,
    Json,
};
use futures::StreamExt;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

type UploadError = (StatusCode, String);

/// Replace only path-unsafe characters; the file name must stay inside the
/// music directory, but Unicode (e.g. Cyrillic) names are preserved.
fn safe_file_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let out: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let out = out.trim().to_string();
    if out.is_empty() || out.starts_with('.') {
        "upload".to_string()
    } else {
        out
    }
}

fn unique_dest(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !e.is_empty() => (s, e),
        _ => (name, ""),
    };
    for i in 1u32.. {
        let p = dir.join(format!("{}-{}.{}", stem, i, ext));
        if !p.exists() {
            return p;
        }
    }
    unreachable!("could not find a free file name")
}

/// Multipart form fields: `files` (one or more audio files), optional
/// `artist` and `album` text overrides.
pub async fn upload_tracks(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> Result<Json<Value>, UploadError> {
    let music_dir = state.music_dir();
    let staging_dir = state.config.cache_dir.join("staging");
    tokio::fs::create_dir_all(&staging_dir)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut artist_override: Option<String> = None;
    let mut album_override: Option<String> = None;
    let mut staged: Vec<(PathBuf, String)> = Vec::new();

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
    {
        let field_name = field.name().unwrap_or("").to_string();
        match field_name.as_str() {
            "artist" | "album" => {
                let value = field
                    .text()
                    .await
                    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
                    .trim()
                    .to_string();
                if value.is_empty() {
                    continue;
                }
                if field_name == "artist" {
                    artist_override = Some(value);
                } else {
                    album_override = Some(value);
                }
            }
            _ => {
                // File field: stage under a random name so the client-supplied
                // name can never affect the destination path.
                let name = safe_file_name(field.file_name().unwrap_or("upload"));
                if !is_audio_file(Path::new(&name)) {
                    return Err((
                        StatusCode::UNSUPPORTED_MEDIA_TYPE,
                        format!("unsupported audio file: {name}"),
                    ));
                }
                let staged_path = staging_dir.join(format!("{}.{}", Uuid::new_v4(), name));
                let mut out = tokio::fs::File::create(&staged_path)
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                while let Some(chunk) = field.next().await {
                    let chunk = chunk.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
                    if out.write_all(&chunk).await.is_err() {
                        let _ = tokio::fs::remove_file(&staged_path).await;
                        return Err((
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "failed to write staged file".into(),
                        ));
                    }
                }
                if out.flush().await.is_err() {
                    let _ = tokio::fs::remove_file(&staged_path).await;
                    return Err((
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "failed to flush staged file".into(),
                    ));
                }
                drop(out);
                staged.push((staged_path, name));
            }
        }
    }

    if staged.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "no files provided".into()));
    }

    let dest_dir = match &album_override {
        Some(a) => music_dir.join("Uploads").join(safe_file_name(a)),
        None => music_dir.join("Uploads"),
    };
    tokio::fs::create_dir_all(&dest_dir)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut uploaded: Vec<Value> = Vec::new();
    let _scan_guard = state.scan_lock.lock().await;
    for (staged_path, name) in staged {
        let dest = unique_dest(&dest_dir, &name);
        if let Err(e) = tokio::fs::rename(&staged_path, &dest).await {
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string()));
        }

        let path_str = dest.to_string_lossy().to_string();
        let dest_for_extract = dest.clone();
        let meta = tokio::task::spawn_blocking(move || extract(&dest_for_extract))
            .await
            .map_err(|e| {
                let _ = std::fs::remove_file(&dest);
                (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
            })?;
        // remove the moved file if the catalog insert fails, so no orphan file is left
        let fail = |e: sqlx::Error| -> UploadError {
            let _ = std::fs::remove_file(&dest);
            (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
        };

        let resolved = normalizer::resolve_track_metadata(
            &meta,
            &state.music_dir(),
            &dest,
            artist_override.as_deref(),
            album_override.as_deref(),
        );
        let (artist, _) = database::find_or_create_artist(&state.db, &resolved.album_artist)
            .await
            .map_err(fail)?;

        let (album, _album_new) = database::find_or_create_album(
            &state.db,
            &resolved.album_title,
            Some(&artist.id.into()),
        )
        .await
        .map_err(fail)?;

        let dest_for_stat = dest.clone();
        let (fsize, fmtime) = tokio::task::spawn_blocking(move || {
            (
                file_size(&dest_for_stat) as i64,
                file_modified_ns(&dest_for_stat),
            )
        })
        .await
        .unwrap_or((0, 0));

        let track = database::create_track(
            &state.db,
            &database::TrackNew {
                album_id: album.id.into(),
                title: resolved.title.clone(),
                duration_ms: meta.duration_ms,
                track_number: resolved.track_number,
                disc_number: resolved.disc_number,
                file_path: path_str,
                file_format: file_format(&dest),
                file_size: fsize,
                bitrate: meta.bitrate,
                sample_rate: meta.sample_rate,
                channels: meta.channels,
            },
        )
        .await
        .map_err(fail)?;
        let _ = database::set_track_file_mtime(&state.db, &track.id.into(), fmtime).await;

        // secondary links: log failures instead of failing the whole upload
        for a in resolved.credited_artists {
            if let Err(e) = async {
                let (a2, _) = database::find_or_create_artist(&state.db, &a).await?;
                database::add_track_artist(&state.db, &track.id.into(), &a2.id.into()).await
            }
            .await
            {
                tracing::error!("failed to link artist {a} to track {}: {e}", track.id);
            }
        }
        if let Some(g) = resolved.genre.as_deref() {
            if let Err(e) = async {
                let gr = database::find_or_create_genre(&state.db, g).await?;
                database::add_track_genre(&state.db, &track.id.into(), &gr.id.into()).await
            }
            .await
            {
                tracing::error!("failed to link genre {g} to track {}: {e}", track.id);
            }
        }

        // cache embedded cover art for the album off the async runtime
        if let Some(art) = meta.artwork.clone() {
            if album.cover_path.is_none() {
                let art_dir = state.config.cache_dir.join("artwork");
                let name = format!("{}.{}", album.id, artwork_ext(&art.mime_type));
                let art_dest = art_dir.join(name);
                let art_dest_ret = art_dest.clone();
                if tokio::task::spawn_blocking(move || {
                    std::fs::create_dir_all(&art_dir)?;
                    std::fs::write(&art_dest, &art.data)
                })
                .await
                .is_ok_and(|r| r.is_ok())
                {
                    let _ = database::set_album_cover(
                        &state.db,
                        &album.id.into(),
                        &art_dest_ret.to_string_lossy(),
                    )
                    .await;
                }
            }
        }

        uploaded.push(json!({
            "name": dest.file_name().map(|s| s.to_string_lossy().to_string()),
            "id": track.id.to_string(),
        }));
    }

    watcher::bump_and_publish(&state, "library.updated", json!({ "uploaded": uploaded })).await;
    Ok(Json(
        json!({ "uploaded": uploaded, "count": uploaded.len() }),
    ))
}
