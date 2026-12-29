#![cfg(feature = "lite")]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use harmonia_shared::{
    Album, Artist, ArtistCredit, Playlist, PlaylistDetail, PlaylistTrackEntry, Track, Uuid,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

const LITE_DIR_NAME: &str = "lite";
const CATALOG_FILE: &str = "catalog.json";
const PLAYLISTS_FILE: &str = "playlists.json";
const RECENTLY_PLAYED_FILE: &str = "recently_played.json";
const FOLDER_FILE: &str = "folder.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SafTrackInput {
    pub uri: String,
    #[serde(default, alias = "displayName")]
    pub display_name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default, alias = "albumArtist")]
    pub album_artist: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default, alias = "trackNumber")]
    pub track_number: Option<i32>,
    #[serde(default, alias = "discNumber")]
    pub disc_number: Option<i32>,
    #[serde(default, alias = "durationMs")]
    pub duration_ms: i64,
    #[serde(default, alias = "size")]
    pub file_size: i64,
    #[serde(default, alias = "mimeType")]
    pub file_format: Option<String>,
    #[serde(default, alias = "artworkPath")]
    pub artwork_cache_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LiteCatalog {
    pub tree_uri: String,
    pub folder_name: String,
    pub scanned_at: String,
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiteFolderState {
    pub tree_uri: String,
    pub folder_name: String,
    pub last_scanned_at: Option<String>,
    pub track_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LitePlaylistEntryRecord {
    pub id: Uuid,
    pub track_id: Uuid,
    #[serde(default)]
    pub fallback_title: Option<String>,
    #[serde(default)]
    pub fallback_artist: Option<String>,
    #[serde(default)]
    pub fallback_album: Option<String>,
    pub added_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LitePlaylistRecord {
    pub playlist: Playlist,
    #[serde(default)]
    pub entries: Vec<LitePlaylistEntryRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LitePlaylistStore {
    #[serde(default)]
    pub playlists: Vec<LitePlaylistRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct RecentlyPlayedFile {
    #[serde(default)]
    track_ids: Vec<Uuid>,
}

/// Returns the isolated `<app_data_dir>/lite` directory path.
pub fn lite_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(LITE_DIR_NAME)
}

/// Generates a deterministic RFC-4122 UUID from a namespace and key using SHA-256.
pub fn deterministic_uuid(namespace: &str, key: &str) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(b"harmonia-lite:");
    hasher.update(namespace.as_bytes());
    hasher.update(b":");
    hasher.update(key.as_bytes());
    let digest = hasher.finalize();

    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Splits a multi-artist tag string into ordered, deduplicated artist names.
pub fn split_artists(raw: &str) -> Vec<String> {
    let mut normalized = raw.trim().to_string();
    if normalized.is_empty() {
        return Vec::new();
    }

    for token in [
        " feat. ",
        " Feat. ",
        " FEAT. ",
        " feat ",
        " ft. ",
        " Ft. ",
        " FT. ",
        " ft ",
        " featuring ",
        " Featuring ",
        " FEATURING ",
    ] {
        normalized = normalized.replace(token, ";");
    }
    normalized = normalized.replace(" / ", ";").replace(", ", ";");

    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for part in normalized.split(';') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !seen.iter().any(|s| s.eq_ignore_ascii_case(trimmed)) {
            seen.push(trimmed.to_string());
            out.push(trimmed.to_string());
        }
    }
    out
}

fn stem_from_display_name(display_name: &str) -> Option<String> {
    let trimmed = display_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stem = Path::new(trimmed)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    Some(stem.to_string())
}

fn normalize_format(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "audio/mpeg" | "audio/mp3" => "mp3".to_string(),
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a".to_string(),
        "audio/x-wav" => "wav".to_string(),
        "audio/x-flac" => "flac".to_string(),
        _ => lower.strip_prefix("audio/").unwrap_or(&lower).to_string(),
    }
}

fn format_from_input(input: &SafTrackInput) -> String {
    if let Some(fmt) = input
        .file_format
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return normalize_format(fmt);
    }
    Path::new(input.display_name.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_format)
        .unwrap_or_else(|| "audio".to_string())
}

/// Builds a deterministic, sorted [`LiteCatalog`] from SAF-scanned track metadata.
pub fn build_catalog_from_saf(
    tree_uri: &str,
    folder_name: &str,
    inputs: Vec<SafTrackInput>,
) -> LiteCatalog {
    let now = Utc::now().to_rfc3339();
    let mut artist_map: HashMap<Uuid, Artist> = HashMap::new();
    let mut album_map: HashMap<Uuid, Album> = HashMap::new();
    let mut tracks: Vec<Track> = Vec::new();
    let mut seen_track_ids: HashSet<Uuid> = HashSet::new();

    for input in inputs {
        let uri = input.uri.trim();
        if uri.is_empty() {
            continue;
        }

        let track_id = deterministic_uuid("track", uri);
        if !seen_track_ids.insert(track_id) {
            continue;
        }

        let title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| stem_from_display_name(&input.display_name))
            .unwrap_or_else(|| "Unknown Track".to_string());

        let mut track_artist_names = input
            .artist
            .as_deref()
            .map(split_artists)
            .unwrap_or_default();
        if track_artist_names.is_empty() {
            if let Some(aa) = input.album_artist.as_deref() {
                track_artist_names = split_artists(aa);
            }
        }
        if track_artist_names.is_empty() {
            track_artist_names.push("Unknown Artist".to_string());
        }

        let album_artist_name = input
            .album_artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                split_artists(s)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| s.to_string())
            })
            .unwrap_or_else(|| track_artist_names[0].clone());

        let album_title = input
            .album
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Unknown Album")
            .to_string();

        let mut artist_ids = Vec::with_capacity(track_artist_names.len());
        let mut artist_credits = Vec::with_capacity(track_artist_names.len());

        for (idx, name) in track_artist_names.iter().enumerate() {
            let aid = deterministic_uuid("artist", &name.to_lowercase());
            artist_map.entry(aid).or_insert_with(|| Artist {
                id: aid,
                name: name.clone(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            });
            artist_ids.push(aid);
            artist_credits.push(ArtistCredit {
                id: aid,
                name: name.clone(),
                role: if idx == 0 {
                    "primary".to_string()
                } else {
                    "featured".to_string()
                },
            });
        }

        let album_artist_id = deterministic_uuid("artist", &album_artist_name.to_lowercase());
        artist_map.entry(album_artist_id).or_insert_with(|| Artist {
            id: album_artist_id,
            name: album_artist_name.clone(),
            sort_name: None,
            biography: None,
            image_path: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        });

        let album_key = format!(
            "{}::{}",
            album_title.to_lowercase(),
            album_artist_name.to_lowercase()
        );
        let album_id = deterministic_uuid("album", &album_key);
        let artwork_path = input
            .artwork_cache_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        album_map
            .entry(album_id)
            .and_modify(|existing| {
                if existing.cover_path.is_none() && artwork_path.is_some() {
                    existing.cover_path = artwork_path.clone();
                }
                if existing.year.is_none() && input.year.is_some() {
                    existing.year = input.year;
                    existing.release_date = input.year.map(|y| y.to_string());
                }
            })
            .or_insert_with(|| Album {
                id: album_id,
                title: album_title,
                release_date: input.year.map(|y| y.to_string()),
                year: input.year,
                album_artist_id: Some(album_artist_id),
                cover_path: artwork_path,
                description: None,
                album_type: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            });

        tracks.push(Track {
            id: track_id,
            title,
            duration_ms: input.duration_ms.max(0),
            track_number: input.track_number.unwrap_or(1).max(0),
            disc_number: input.disc_number.unwrap_or(1).max(1),
            album_id,
            file_path: uri.to_string(),
            file_format: format_from_input(&input),
            file_size: input.file_size.max(0),
            bitrate: None,
            sample_rate: None,
            channels: None,
            created_at: now.clone(),
            updated_at: now.clone(),
            artist_ids,
            artist_credits,
            is_available: true,
        });
    }

    let mut artists: Vec<Artist> = artist_map.into_values().collect();
    artists.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut albums: Vec<Album> = album_map.into_values().collect();
    albums.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    tracks.sort_by(|a, b| {
        a.album_id
            .cmp(&b.album_id)
            .then_with(|| a.disc_number.cmp(&b.disc_number))
            .then_with(|| a.track_number.cmp(&b.track_number))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    LiteCatalog {
        tree_uri: tree_uri.to_string(),
        folder_name: folder_name.to_string(),
        scanned_at: now,
        artists,
        albums,
        tracks,
    }
}

fn read_json_opt<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {}", path.display(), e))?;
    let parsed = serde_json::from_slice::<T>(&bytes)
        .map_err(|e| format!("failed to parse {}: {}", path.display(), e))?;
    Ok(Some(parsed))
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {}", parent.display(), e))?;
    }
    let payload = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("failed to serialize {}: {}", path.display(), e))?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, payload)
        .map_err(|e| format!("failed to write {}: {}", tmp_path.display(), e))?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!(
            "failed to rename {} to {}: {}",
            tmp_path.display(),
            path.display(),
            e
        )
    })
}

pub fn load_catalog(app_data_dir: &Path) -> Result<Option<LiteCatalog>, String> {
    read_json_opt(&lite_dir(app_data_dir).join(CATALOG_FILE))
}

pub fn save_catalog(app_data_dir: &Path, catalog: &LiteCatalog) -> Result<(), String> {
    write_json_atomic(&lite_dir(app_data_dir).join(CATALOG_FILE), catalog)
}

pub fn load_folder_state(app_data_dir: &Path) -> Result<Option<LiteFolderState>, String> {
    read_json_opt(&lite_dir(app_data_dir).join(FOLDER_FILE))
}

pub fn save_folder_state(app_data_dir: &Path, state: &LiteFolderState) -> Result<(), String> {
    write_json_atomic(&lite_dir(app_data_dir).join(FOLDER_FILE), state)
}

impl LitePlaylistStore {
    pub fn load_playlists(app_data_dir: &Path) -> Result<Self, String> {
        Ok(read_json_opt(&lite_dir(app_data_dir).join(PLAYLISTS_FILE))?.unwrap_or_default())
    }

    pub fn save_playlists(&self, app_data_dir: &Path) -> Result<(), String> {
        write_json_atomic(&lite_dir(app_data_dir).join(PLAYLISTS_FILE), self)
    }

    pub fn list_playlists(&self) -> Vec<Playlist> {
        self.playlists.iter().map(|r| r.playlist.clone()).collect()
    }

    pub fn create_playlist(
        &mut self,
        name: &str,
        description: Option<String>,
    ) -> Result<Playlist, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("playlist name cannot be empty".to_string());
        }
        let now = Utc::now().to_rfc3339();
        let desc = description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let playlist = Playlist {
            id: Uuid::new_v4(),
            name: trimmed.to_string(),
            description: desc,
            artwork_path: None,
            revision: 1,
            track_count: 0,
            has_artwork: false,
            artwork_updated_at: None,
            created_at: now.clone(),
            updated_at: now,
        };
        self.playlists.push(LitePlaylistRecord {
            playlist: playlist.clone(),
            entries: Vec::new(),
        });
        Ok(playlist)
    }

    pub fn rename_playlist(
        &mut self,
        playlist_id: Uuid,
        name: &str,
        description: Option<String>,
    ) -> Result<Playlist, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("playlist name cannot be empty".to_string());
        }
        let record = self
            .playlists
            .iter_mut()
            .find(|r| r.playlist.id == playlist_id)
            .ok_or_else(|| format!("playlist {} not found", playlist_id))?;

        record.playlist.name = trimmed.to_string();
        if let Some(d) = description {
            let trimmed_desc = d.trim();
            record.playlist.description =
                (!trimmed_desc.is_empty()).then(|| trimmed_desc.to_string());
        }
        record.playlist.revision += 1;
        record.playlist.updated_at = Utc::now().to_rfc3339();
        Ok(record.playlist.clone())
    }

    pub fn delete_playlist(&mut self, playlist_id: Uuid) -> Result<(), String> {
        let before = self.playlists.len();
        self.playlists.retain(|r| r.playlist.id != playlist_id);
        if self.playlists.len() == before {
            return Err(format!("playlist {} not found", playlist_id));
        }
        Ok(())
    }

    pub fn add_track(
        &mut self,
        playlist_id: Uuid,
        track_id: Uuid,
        fallback_title: Option<String>,
        fallback_artist: Option<String>,
        fallback_album: Option<String>,
    ) -> Result<PlaylistTrackEntry, String> {
        let record = self
            .playlists
            .iter_mut()
            .find(|r| r.playlist.id == playlist_id)
            .ok_or_else(|| format!("playlist {} not found", playlist_id))?;

        let now = Utc::now().to_rfc3339();
        let entry_id = Uuid::new_v4();
        let position = record.entries.len() as i32;

        record.entries.push(LitePlaylistEntryRecord {
            id: entry_id,
            track_id,
            fallback_title: fallback_title.clone(),
            fallback_artist: fallback_artist.clone(),
            fallback_album: fallback_album.clone(),
            added_at: now.clone(),
        });
        record.playlist.track_count = record.entries.len() as i64;
        record.playlist.revision += 1;
        record.playlist.updated_at = now.clone();

        Ok(PlaylistTrackEntry {
            id: entry_id,
            playlist_id,
            track_id: Some(track_id),
            position,
            fallback_title,
            fallback_artist,
            fallback_album,
            is_available: true,
            added_at: now,
        })
    }

    pub fn remove_track(&mut self, playlist_id: Uuid, entry_id: Uuid) -> Result<(), String> {
        let record = self
            .playlists
            .iter_mut()
            .find(|r| r.playlist.id == playlist_id)
            .ok_or_else(|| format!("playlist {} not found", playlist_id))?;

        let before = record.entries.len();
        record.entries.retain(|e| e.id != entry_id);
        if record.entries.len() == before {
            return Err(format!("playlist entry {} not found", entry_id));
        }
        record.playlist.track_count = record.entries.len() as i64;
        record.playlist.revision += 1;
        record.playlist.updated_at = Utc::now().to_rfc3339();
        Ok(())
    }

    pub fn reorder_tracks(&mut self, playlist_id: Uuid, entry_ids: &[Uuid]) -> Result<(), String> {
        let record = self
            .playlists
            .iter_mut()
            .find(|r| r.playlist.id == playlist_id)
            .ok_or_else(|| format!("playlist {} not found", playlist_id))?;

        if entry_ids.len() != record.entries.len() {
            return Err("entry_ids length does not match playlist track count".to_string());
        }

        let mut by_id: HashMap<Uuid, LitePlaylistEntryRecord> =
            record.entries.drain(..).map(|e| (e.id, e)).collect();

        let mut reordered = Vec::with_capacity(entry_ids.len());
        for eid in entry_ids {
            match by_id.remove(eid) {
                Some(entry) => reordered.push(entry),
                None => {
                    // Restore original entries on invalid input before returning error
                    record.entries = reordered;
                    record.entries.extend(by_id.into_values());
                    return Err(format!("unknown or duplicate entry_id {}", eid));
                }
            }
        }

        record.entries = reordered;
        record.playlist.revision += 1;
        record.playlist.updated_at = Utc::now().to_rfc3339();
        Ok(())
    }

    pub fn resolve_playlist_detail(
        &self,
        playlist_id: Uuid,
        catalog: &LiteCatalog,
    ) -> Option<PlaylistDetail> {
        self.resolve_playlist_detail_slices(playlist_id, &catalog.tracks, &catalog.albums)
    }

    pub fn resolve_playlist_detail_slices(
        &self,
        playlist_id: Uuid,
        catalog_tracks: &[Track],
        catalog_albums: &[Album],
    ) -> Option<PlaylistDetail> {
        let record = self
            .playlists
            .iter()
            .find(|r| r.playlist.id == playlist_id)?;
        let track_map: HashMap<Uuid, &Track> = catalog_tracks.iter().map(|t| (t.id, t)).collect();
        let album_map: HashMap<Uuid, &Album> = catalog_albums.iter().map(|a| (a.id, a)).collect();

        let tracks = record
            .entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                if let Some(track) = track_map.get(&entry.track_id) {
                    let artist_str = track
                        .artist_credits
                        .iter()
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let album_str = album_map.get(&track.album_id).map(|a| a.title.clone());
                    PlaylistTrackEntry {
                        id: entry.id,
                        playlist_id,
                        track_id: Some(entry.track_id),
                        position: idx as i32,
                        fallback_title: Some(track.title.clone()),
                        fallback_artist: (!artist_str.is_empty()).then_some(artist_str),
                        fallback_album: album_str,
                        is_available: true,
                        added_at: entry.added_at.clone(),
                    }
                } else {
                    PlaylistTrackEntry {
                        id: entry.id,
                        playlist_id,
                        track_id: Some(entry.track_id),
                        position: idx as i32,
                        fallback_title: entry.fallback_title.clone(),
                        fallback_artist: entry.fallback_artist.clone(),
                        fallback_album: entry.fallback_album.clone(),
                        is_available: false,
                        added_at: entry.added_at.clone(),
                    }
                }
            })
            .collect();

        let mut playlist = record.playlist.clone();
        playlist.track_count = record.entries.len() as i64;
        Some(PlaylistDetail { playlist, tracks })
    }
}

pub fn load_recently_played(app_data_dir: &Path) -> Result<Vec<Uuid>, String> {
    Ok(
        read_json_opt::<RecentlyPlayedFile>(&lite_dir(app_data_dir).join(RECENTLY_PLAYED_FILE))?
            .map(|f| f.track_ids)
            .unwrap_or_default(),
    )
}

pub fn save_recently_played(app_data_dir: &Path, track_ids: &[Uuid]) -> Result<(), String> {
    write_json_atomic(
        &lite_dir(app_data_dir).join(RECENTLY_PLAYED_FILE),
        &RecentlyPlayedFile {
            track_ids: track_ids.to_vec(),
        },
    )
}

pub fn record_recently_played(
    app_data_dir: &Path,
    track_id: Uuid,
    max_items: usize,
) -> Result<Vec<Uuid>, String> {
    let mut ids = load_recently_played(app_data_dir)?;
    ids.retain(|id| *id != track_id);
    ids.insert(0, track_id);
    if max_items > 0 {
        ids.truncate(max_items);
    }
    save_recently_played(app_data_dir, &ids)?;
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("harmonia_lite_test_{}_{}", label, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn deterministic_uuids_and_split_artists() {
        let a = deterministic_uuid("track", "content://tree/1/song.flac");
        let b = deterministic_uuid("track", "content://tree/1/song.flac");
        let c = deterministic_uuid("track", "content://tree/1/other.flac");
        assert_eq!(a, b);
        assert_ne!(a, c);

        assert_eq!(
            split_artists("Daft Punk feat. Pharrell Williams / Nile Rodgers; Daft Punk"),
            vec!["Daft Punk", "Pharrell Williams", "Nile Rodgers"]
        );
        assert!(split_artists("   ").is_empty());
    }

    #[test]
    fn build_catalog_and_persist_roundtrip() {
        let dir = temp_dir("catalog");
        let inputs = vec![
            SafTrackInput {
                uri: "content://com.android.externalstorage.documents/tree/primary%3AMusic/document/2".into(),
                display_name: "02 Track Two.flac".into(),
                title: Some("Track Two".into()),
                artist: Some("Artist A feat. Artist B".into()),
                album: Some("Album One".into()),
                album_artist: Some("Artist A".into()),
                genre: Some("Electronic".into()),
                year: Some(2024),
                track_number: Some(2),
                disc_number: Some(1),
                duration_ms: 210_000,
                file_size: 20_000_000,
                file_format: Some("flac".into()),
                artwork_cache_path: Some("/cache/art1.jpg".into()),
            },
            SafTrackInput {
                uri: "content://com.android.externalstorage.documents/tree/primary%3AMusic/document/1".into(),
                display_name: "01 Track One.mp3".into(),
                title: None,
                artist: Some("Artist A".into()),
                album: Some("Album One".into()),
                album_artist: None,
                genre: None,
                year: None,
                track_number: Some(1),
                disc_number: Some(1),
                duration_ms: 180_000,
                file_size: 5_000_000,
                file_format: None,
                artwork_cache_path: None,
            },
        ];

        let catalog = build_catalog_from_saf("content://tree/music", "Music", inputs.clone());
        assert_eq!(catalog.artists.len(), 2);
        assert_eq!(catalog.albums.len(), 1);
        assert_eq!(catalog.tracks.len(), 2);
        // Sorted by track_number: Track 1 then Track 2
        assert_eq!(catalog.tracks[0].title, "01 Track One");
        assert_eq!(catalog.tracks[0].file_format, "mp3");
        assert_eq!(catalog.tracks[1].title, "Track Two");
        assert_eq!(catalog.tracks[1].artist_ids.len(), 2);
        assert_eq!(
            catalog.albums[0].cover_path.as_deref(),
            Some("/cache/art1.jpg")
        );

        // Deterministic IDs across rebuild
        let rebuilt = build_catalog_from_saf("content://tree/music", "Music", inputs);
        assert_eq!(catalog.tracks[0].id, rebuilt.tracks[0].id);
        assert_eq!(catalog.albums[0].id, rebuilt.albums[0].id);

        save_catalog(&dir, &catalog).unwrap();
        let loaded = load_catalog(&dir).unwrap().unwrap();
        assert_eq!(loaded, catalog);

        let folder_state = LiteFolderState {
            tree_uri: "content://tree/music".into(),
            folder_name: "Music".into(),
            last_scanned_at: Some(catalog.scanned_at.clone()),
            track_count: catalog.tracks.len(),
        };
        save_folder_state(&dir, &folder_state).unwrap();
        assert_eq!(load_folder_state(&dir).unwrap().unwrap(), folder_state);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn playlist_crud_reorder_and_reload() {
        let dir = temp_dir("playlists");
        let catalog = build_catalog_from_saf(
            "content://tree/music",
            "Music",
            vec![
                SafTrackInput {
                    uri: "content://t1".into(),
                    display_name: "t1.flac".into(),
                    title: Some("Alpha".into()),
                    artist: Some("Singer".into()),
                    album: Some("LP".into()),
                    album_artist: None,
                    genre: None,
                    year: None,
                    track_number: Some(1),
                    disc_number: Some(1),
                    duration_ms: 1000,
                    file_size: 100,
                    file_format: Some("flac".into()),
                    artwork_cache_path: None,
                },
                SafTrackInput {
                    uri: "content://t2".into(),
                    display_name: "t2.flac".into(),
                    title: Some("Beta".into()),
                    artist: Some("Singer".into()),
                    album: Some("LP".into()),
                    album_artist: None,
                    genre: None,
                    year: None,
                    track_number: Some(2),
                    disc_number: Some(1),
                    duration_ms: 2000,
                    file_size: 200,
                    file_format: Some("flac".into()),
                    artwork_cache_path: None,
                },
            ],
        );

        let mut store = LitePlaylistStore::load_playlists(&dir).unwrap();
        let pl = store
            .create_playlist("Road Trip", Some("Chill".into()))
            .unwrap();
        let e1 = store
            .add_track(
                pl.id,
                catalog.tracks[0].id,
                Some("Alpha".into()),
                None,
                None,
            )
            .unwrap();
        let e2 = store
            .add_track(pl.id, catalog.tracks[1].id, Some("Beta".into()), None, None)
            .unwrap();

        store.reorder_tracks(pl.id, &[e2.id, e1.id]).unwrap();
        store.rename_playlist(pl.id, "Night Drive", None).unwrap();
        store.save_playlists(&dir).unwrap();

        let mut reloaded = LitePlaylistStore::load_playlists(&dir).unwrap();
        let detail = reloaded.resolve_playlist_detail(pl.id, &catalog).unwrap();
        assert_eq!(detail.playlist.name, "Night Drive");
        assert_eq!(detail.tracks.len(), 2);
        assert_eq!(detail.tracks[0].track_id, Some(catalog.tracks[1].id));
        assert_eq!(detail.tracks[1].track_id, Some(catalog.tracks[0].id));
        assert!(detail.tracks[0].is_available);

        reloaded.remove_track(pl.id, e2.id).unwrap();
        assert_eq!(
            reloaded
                .resolve_playlist_detail(pl.id, &catalog)
                .unwrap()
                .tracks
                .len(),
            1
        );

        reloaded.delete_playlist(pl.id).unwrap();
        assert!(reloaded.list_playlists().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recently_played_persistence_and_dedup() {
        let dir = temp_dir("recents");
        let id1 = deterministic_uuid("track", "u1");
        let id2 = deterministic_uuid("track", "u2");
        let id3 = deterministic_uuid("track", "u3");

        record_recently_played(&dir, id1, 2).unwrap();
        record_recently_played(&dir, id2, 2).unwrap();
        record_recently_played(&dir, id3, 2).unwrap();
        let list = record_recently_played(&dir, id2, 2).unwrap();
        assert_eq!(list, vec![id2, id3]);

        let reloaded = load_recently_played(&dir).unwrap();
        assert_eq!(reloaded, vec![id2, id3]);

        let _ = fs::remove_dir_all(&dir);
    }
}
