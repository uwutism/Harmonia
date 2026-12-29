//! Safe, bounded storage and validation for user-uploaded playlist cover artwork.
//! Never trusts client filenames or exposes server host filesystem paths in API responses.

#[path = "../../shared/src/artwork.rs"]
pub mod artwork_core;

use artwork_core::{inspect_image_bytes, ArtworkFormat, ArtworkValidationError};
use axum::http::StatusCode;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const PLAYLIST_ARTWORK_SUBDIR: &str = "playlist_artwork";

pub fn artwork_root(cache_dir: &Path) -> PathBuf {
    cache_dir.join(PLAYLIST_ARTWORK_SUBDIR)
}

fn validate_mime_hint(
    hint: Option<&str>,
    actual: ArtworkFormat,
) -> Result<(), (StatusCode, String)> {
    let Some(raw) = hint else {
        return Ok(());
    };
    let normalized = raw
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if normalized.is_empty() || normalized == "application/octet-stream" {
        return Ok(());
    }
    let valid = match (normalized.as_str(), actual) {
        ("image/png", ArtworkFormat::Png) => true,
        ("image/jpeg" | "image/jpg", ArtworkFormat::Jpeg) => true,
        ("image/webp", ArtworkFormat::Webp) => true,
        _ => false,
    };
    if !valid {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "content type '{}' does not match image payload format ({})",
                normalized,
                actual.mime_type()
            ),
        ));
    }
    Ok(())
}

pub fn map_artwork_err(err: ArtworkValidationError) -> (StatusCode, String) {
    match err {
        ArtworkValidationError::FileTooLarge { .. } => {
            (StatusCode::PAYLOAD_TOO_LARGE, err.to_string())
        }
        other => (StatusCode::BAD_REQUEST, other.to_string()),
    }
}

/// Validates uploaded image bytes strictly by header/structure/dimensions and atomically
/// persists them inside `<cache_dir>/playlist_artwork/<playlist_id>.<ext>`.
/// Returns the safe relative storage key (`playlist_artwork/<uuid>.<ext>`).
pub async fn validate_and_store_artwork(
    cache_dir: &Path,
    playlist_id: &Uuid,
    content_type_hint: Option<&str>,
    bytes: Vec<u8>,
) -> Result<(String, ArtworkFormat), (StatusCode, String)> {
    let info = inspect_image_bytes(&bytes).map_err(map_artwork_err)?;
    validate_mime_hint(content_type_hint, info.format)?;

    let pid_hyphen = playlist_id.hyphenated().to_string();
    let filename = format!("{}.{}", pid_hyphen, info.format.extension());
    let relative_key = format!("{}/{}", PLAYLIST_ARTWORK_SUBDIR, filename);

    let root = artwork_root(cache_dir);
    let target = root.join(&filename);
    let tmp = root.join(format!("{}.{}.tmp", pid_hyphen, Uuid::new_v4().simple()));

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&root)
            .map_err(|e| format!("failed to prepare artwork dir: {}", e))?;
        std::fs::write(&tmp, &bytes)
            .map_err(|e| format!("failed to write staged artwork: {}", e))?;
        if target.exists() {
            let _ = std::fs::remove_file(&target);
        }
        if let Err(err) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("failed to commit playlist artwork: {}", err));
        }
        Ok(())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok((relative_key, info.format))
}

fn resolve_safe_relative_path(cache_dir: &Path, relative_key: &str) -> Option<PathBuf> {
    let stripped = relative_key
        .strip_prefix(PLAYLIST_ARTWORK_SUBDIR)?
        .trim_start_matches(['/', '\\']);
    if stripped.is_empty()
        || stripped.contains("..")
        || stripped.contains('/')
        || stripped.contains('\\')
    {
        return None;
    }
    Some(artwork_root(cache_dir).join(stripped))
}

pub async fn remove_artwork_by_key(cache_dir: &Path, relative_key: &str) {
    let Some(path) = resolve_safe_relative_path(cache_dir, relative_key) else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_file(path);
    })
    .await;
}

pub async fn read_artwork_by_key(
    cache_dir: &Path,
    relative_key: &str,
) -> Result<(&'static str, Vec<u8>), (StatusCode, String)> {
    let path = resolve_safe_relative_path(cache_dir, relative_key)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "playlist artwork not found".into()))?;
    let content_type = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    };
    let data = tokio::task::spawn_blocking(move || std::fs::read(&path))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|_| {
            (
                StatusCode::NOT_FOUND,
                "playlist artwork file not found".into(),
            )
        })?;
    Ok((content_type, data))
}
