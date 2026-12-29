//! Safe source audio tag editor using Lofty with out-of-library backups,
//! sibling temp writes, artwork preservation, re-parse verification, and atomic replace.

use crate::metadata::normalizer::normalize_display_text;
use crate::storage::filesystem::{compute_partial_fingerprint, modified_ns_from_meta};
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::AudioFile;
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AudioTagWriteRequest {
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub year: Option<i32>,
    pub genre: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AudioTagWriteResult {
    pub backup_path: PathBuf,
    pub new_size: i64,
    pub new_mtime: i64,
    pub new_fingerprint: Option<String>,
}

/// Returns whether Harmonia supports safe metadata tag writing for this audio file extension.
pub fn is_metadata_write_supported(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "mp3" | "flac" | "ogg" | "opus" | "m4a" | "alac" | "aiff" | "aif" | "wav"
    )
}

struct TempSwapGuard(Option<PathBuf>);
impl Drop for TempSwapGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Safely edits tags on `source_path`:
/// 1. Validates format support and exclusive/write permissions BEFORE any modification.
/// 2. Parses full file including embedded artwork and unrelated tags.
/// 3. Writes modified tags into a sibling temp file (preserving artwork and container chunks).
/// 4. Re-parses & verifies the written temp file before touching the source file.
/// 5. Saves a pre-edit backup into `backup_root/<track_id>/` (outside music library).
/// 6. Atomically replaces `source_path` with the verified temp file.
pub fn write_audio_tags_atomic(
    source_path: &Path,
    backup_root: &Path,
    track_id: &Uuid,
    req: &AudioTagWriteRequest,
) -> Result<AudioTagWriteResult, String> {
    if !is_metadata_write_supported(source_path) {
        let ext = source_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("unknown");
        return Err(format!(
            "Tag writing is unsupported for '.{ext}' container format"
        ));
    }

    let meta = std::fs::metadata(source_path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("Source audio file not found: {}", source_path.display())
        } else {
            format!(
                "Cannot inspect source file {}: {}",
                source_path.display(),
                e
            )
        }
    })?;
    if !meta.is_file() {
        return Err(format!(
            "Source path is not a regular file: {}",
            source_path.display()
        ));
    }

    // Fail fast on read-only, permission-denied, or locked files BEFORE creating backups/temp files
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(source_path)
        .map_err(|e| {
            format!(
                "Cannot open audio file for writing ({}): {}",
                source_path.display(),
                e
            )
        })?;

    // Parse full original file (including pictures & non-edited tags)
    let mut tagged = Probe::open(source_path)
        .map_err(|e| format!("Cannot open audio container: {e}"))?
        .options(ParseOptions::new().read_cover_art(true))
        .read()
        .map_err(|e| format!("Corrupt or unreadable audio tags: {e}"))?;

    let orig_pic_count: usize = tagged
        .tags()
        .iter()
        .map(|t| t.picture_count() as usize)
        .sum();
    let tag_type = tagged.primary_tag_type();

    let title_clean = normalize_display_text(&req.title);
    let album_clean = normalize_display_text(&req.album);
    let joined_artists = req
        .artists
        .iter()
        .map(|a| normalize_display_text(a))
        .filter(|a| !a.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if title_clean.is_empty() || album_clean.is_empty() || joined_artists.is_empty() {
        return Err("Title, album, and at least one artist are required".to_string());
    }
    let genre_clean = req
        .genre
        .as_deref()
        .map(normalize_display_text)
        .filter(|g| !g.is_empty());

    if tagged.primary_tag_mut().is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged
        .primary_tag_mut()
        .ok_or_else(|| "Format does not provide a writable tag".to_string())?;

    tag.set_title(title_clean.clone());
    tag.set_artist(joined_artists);
    tag.set_album(album_clean.clone());

    tag.remove_key(ItemKey::Year);
    tag.remove_key(ItemKey::RecordingDate);
    if let Some(y) = req.year {
        tag.insert_text(ItemKey::RecordingDate, y.to_string());
    }

    tag.remove_genre();
    if let Some(ref g) = genre_clean {
        tag.set_genre(g.clone());
    }

    // Prepare sibling temp file in the same directory so final rename is atomic on the same volume
    let parent = source_path
        .parent()
        .ok_or_else(|| "Source audio file has no parent directory".to_string())?;
    let ext_suffix = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let temp_path = parent.join(format!(".harmonia_tagtmp_{}{}", Uuid::new_v4(), ext_suffix));
    std::fs::copy(source_path, &temp_path)
        .map_err(|e| format!("Failed to stage temporary tag file: {e}"))?;
    let mut temp_guard = TempSwapGuard(Some(temp_path.clone()));

    {
        let mut temp_file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&temp_path)
            .map_err(|e| format!("Failed to open staged temp file: {e}"))?;
        tagged
            .save_to(&mut temp_file, WriteOptions::default())
            .map_err(|e| format!("Failed to serialize updated metadata tags: {e}"))?;
        temp_file
            .flush()
            .map_err(|e| format!("Failed to flush updated audio file: {e}"))?;
        temp_file
            .sync_all()
            .map_err(|e| format!("Failed to sync temp file to storage: {e}"))?;
    }

    // Re-parse and verify staged output before creating backup / overwriting original
    let verified = Probe::open(&temp_path)
        .map_err(|e| format!("Post-write verification open failed: {e}"))?
        .options(ParseOptions::new().read_cover_art(true))
        .read()
        .map_err(|e| format!("Post-write verification parse failed (original preserved): {e}"))?;
    let ver_pic_count: usize = verified
        .tags()
        .iter()
        .map(|t| t.picture_count() as usize)
        .sum();
    if ver_pic_count < orig_pic_count {
        return Err("Verification detected lost embedded artwork; source file unchanged".into());
    }
    let vtag = verified.primary_tag().ok_or_else(|| {
        "Verification found no tag after write; source file unchanged".to_string()
    })?;
    if vtag
        .title()
        .as_deref()
        .map(normalize_display_text)
        .as_deref()
        != Some(title_clean.as_str())
        || vtag
            .album()
            .as_deref()
            .map(normalize_display_text)
            .as_deref()
            != Some(album_clean.as_str())
    {
        return Err(
            "Verification detected written tag mismatch; original file left unchanged".into(),
        );
    }

    // Save pre-edit backup strictly under data_dir/metadata_backups/<track_id>/
    let backup_dir = backup_root
        .join("metadata_backups")
        .join(track_id.to_string());
    std::fs::create_dir_all(&backup_dir)
        .map_err(|e| format!("Failed to create metadata backup folder: {e}"))?;
    let orig_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("audio");
    let ts_ms = chrono::Utc::now().timestamp_millis();
    let backup_path = backup_dir.join(format!("{ts_ms}_{orig_name}"));
    std::fs::copy(source_path, &backup_path)
        .map_err(|e| format!("Failed to write pre-edit metadata backup: {e}"))?;

    // Atomic swap temp -> original
    std::fs::rename(&temp_path, source_path).map_err(|e| {
        format!(
            "Failed to atomically replace source file ({}): {}",
            source_path.display(),
            e
        )
    })?;
    temp_guard.0 = None;

    let new_meta = std::fs::metadata(source_path)
        .map_err(|e| format!("Failed to stat updated audio file: {e}"))?;
    let new_size = new_meta.len() as i64;
    let new_mtime = modified_ns_from_meta(&new_meta);
    let new_fingerprint = compute_partial_fingerprint(source_path);

    Ok(AudioTagWriteResult {
        backup_path,
        new_size,
        new_mtime,
        new_fingerprint,
    })
}
