#![cfg(feature = "lite")]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Utc;
use harmonia_shared::{
    Album, Artist, ArtistCredit, Playlist, PlaylistDetail, PlaylistTrackEntry, Track, Uuid,
};
use lofty::config::ParseOptions;
use lofty::picture::PictureType;
use lofty::prelude::*;
use lofty::probe::Probe;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

const ART_CACHE_DIR: &str = "art_cache";
const PLAYLIST_ART_DIR: &str = "playlist_art";
const CATALOG_FILE: &str = "catalog.json";
const PLAYLISTS_FILE: &str = "playlists.json";
const RECENTLY_PLAYED_FILE: &str = "recently_played.json";
const MAX_FOLDER_COVER_BYTES: u64 = 16 * 1024 * 1024;

/// Returns the isolated data directory for Harmonia Desktop Lite.
///
/// Precedence:
/// 1. `HARMONIA_LITE_DATA_DIR` environment variable (if set and non-empty)
/// 2. Windows: `%LOCALAPPDATA%\Harmonia\DesktopLite` (fallback `%APPDATA%\Harmonia\DesktopLite`)
/// 3. Unix: `$XDG_DATA_HOME/harmonia-desktop-lite` (fallback `$HOME/.local/share/harmonia-desktop-lite`)
pub fn lite_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("HARMONIA_LITE_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            if !local_app_data.trim().is_empty() {
                return PathBuf::from(local_app_data)
                    .join("Harmonia")
                    .join("DesktopLite");
            }
        }
        if let Ok(app_data) = std::env::var("APPDATA") {
            if !app_data.trim().is_empty() {
                return PathBuf::from(app_data).join("Harmonia").join("DesktopLite");
            }
        }
        PathBuf::from(".harmonia-desktop-lite")
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("harmonia-desktop-lite");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("harmonia-desktop-lite");
            }
        }
        PathBuf::from(".harmonia-desktop-lite")
    }
}

pub fn art_cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(ART_CACHE_DIR)
}

pub fn playlist_art_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(PLAYLIST_ART_DIR)
}

/// Deterministic UUID (v5-formatted FNV-1a 128-bit hash) from a namespace and key.
/// Ensures stable IDs across rescans without modifying user files.
pub fn deterministic_uuid(namespace: &str, key: &str) -> Uuid {
    const FNV_OFFSET_128: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const FNV_PRIME_128: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

    let mut hash = FNV_OFFSET_128;
    for byte in namespace
        .as_bytes()
        .iter()
        .chain(std::iter::once(&0u8))
        .chain(key.as_bytes().iter())
    {
        hash ^= u128::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME_128);
    }

    let mut bytes = hash.to_be_bytes();
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn normalize_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    #[cfg(target_os = "windows")]
    {
        raw.to_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        raw
    }
}

pub fn deterministic_track_id(path: &Path) -> Uuid {
    deterministic_uuid("harmonia-lite:track", &normalize_path_key(path))
}

pub fn deterministic_artist_id(name: &str) -> Uuid {
    deterministic_uuid("harmonia-lite:artist", &name.trim().to_lowercase())
}

pub fn deterministic_album_id(album_title: &str, album_artist_or_dir: &str) -> Uuid {
    let key = format!(
        "{}\0{}",
        album_title.trim().to_lowercase(),
        album_artist_or_dir.trim().to_lowercase()
    );
    deterministic_uuid("harmonia-lite:album", &key)
}

/// Checks whether an audio file has a supported extension and is not hidden/temp.
pub fn is_audio_file(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if file_name.starts_with('.') {
        return false;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "flac" | "mp3" | "m4a" | "mp4" | "aac" | "ogg" | "oga" | "wav"
    )
}

/// Checks whether a directory name should be skipped during recursive scans.
pub fn is_ignored_dir_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    low.starts_with('.')
        || matches!(
            low.as_str(),
            "$recycle.bin"
                | "system volume information"
                | "backups"
                | "backup"
                | "logs"
                | "cache"
                | ".git"
                | "temp"
                | "tmp"
                | "__macosx"
                | "@eadir"
        )
}

fn normalize_display_text(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Splits delimited multi-artist strings (`feat.`, `ft.`, `&`, `/`, `;`, `,`) into deduplicated names.
pub fn split_artists(s: &str) -> Vec<String> {
    let normalized = normalize_display_text(s);
    let spaced = normalized
        .replace(" feat. ", "\0")
        .replace(" Feat. ", "\0")
        .replace(" FEAT. ", "\0")
        .replace(" ft. ", "\0")
        .replace(" Ft. ", "\0")
        .replace(" featuring ", "\0")
        .replace(" & ", "\0")
        .replace(" / ", "\0")
        .replace(" ; ", "\0")
        .replace(';', "\0")
        .replace(", ", "\0");

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in spaced.split('\0') {
        let clean = normalize_display_text(part);
        if clean.is_empty() {
            continue;
        }
        let key = clean.to_lowercase();
        if seen.insert(key) {
            out.push(clean);
        }
    }
    out
}

fn clean_opt_text(value: Option<&str>) -> Option<String> {
    value.map(normalize_display_text).filter(|s| !s.is_empty())
}

fn parse_year_opt(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.trim().get(..4).and_then(|y| y.parse::<i32>().ok()))
        .filter(|&y| (1000..=3000).contains(&y))
}

fn find_folder_cover(dir: &Path) -> Option<(Vec<u8>, &'static str)> {
    const NAMES: [&str; 9] = [
        "cover.jpg",
        "folder.jpg",
        "front.jpg",
        "cover.jpeg",
        "folder.jpeg",
        "front.jpeg",
        "cover.png",
        "folder.png",
        "front.png",
    ];
    for name in NAMES {
        let p = dir.join(name);
        if let Ok(meta) = std::fs::metadata(&p) {
            if meta.is_file() && meta.len() > 0 && meta.len() <= MAX_FOLDER_COVER_BYTES {
                if let Ok(bytes) = std::fs::read(&p) {
                    let mime = if name.ends_with(".png") {
                        "image/png"
                    } else {
                        "image/jpeg"
                    };
                    return Some((bytes, mime));
                }
            }
        }
    }
    None
}

fn extension_for_mime(mime: &str) -> &'static str {
    let low = mime.to_ascii_lowercase();
    if low.contains("png") {
        "png"
    } else if low.contains("webp") {
        "webp"
    } else {
        "jpg"
    }
}

fn write_art_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("empty artwork bytes".to_string());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create art dir {}: {}", parent.display(), e))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("write art {}: {}", path.display(), e))
}

/// Finds a cached artwork file for an `"album"` or `"track"` ID in `data_dir/art_cache`.
pub fn find_cached_artwork(data_dir: &Path, kind: &str, id: Uuid) -> Option<PathBuf> {
    let dir = art_cache_dir(data_dir);
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let candidate = dir.join(format!("{kind}_{id}.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiteCatalog {
    #[serde(default)]
    pub music_dir: Option<String>,
    #[serde(default)]
    pub last_scanned_at: Option<String>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub track_genres: HashMap<Uuid, String>,
}

#[derive(Debug, Clone, Default)]
pub struct LiteScanResult {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub track_genres: HashMap<Uuid, String>,
    pub scanned_files: usize,
    pub error_count: usize,
    pub errors: Vec<String>,
}

impl LiteScanResult {
    pub fn into_catalog(self, music_dir: &Path) -> LiteCatalog {
        LiteCatalog {
            music_dir: Some(music_dir.to_string_lossy().to_string()),
            last_scanned_at: Some(Utc::now().to_rfc3339()),
            artists: self.artists,
            albums: self.albums,
            tracks: self.tracks,
            track_genres: self.track_genres,
        }
    }
}

/// Scans `folder` recursively (read-only) for audio files, extracts metadata and artwork
/// into `cache_dir/art_cache`, and builds `Artist`, `Album`, and `Track` models.
pub fn scan_music_folder(folder: &Path, cache_dir: &Path, prev_tracks: &[Track]) -> LiteScanResult {
    let mut result = LiteScanResult::default();
    if !folder.exists() || !folder.is_dir() {
        let msg = format!(
            "Music folder does not exist or is not a directory: {}",
            folder.display()
        );
        eprintln!("[lite_library] {msg}");
        result.error_count += 1;
        result.errors.push(msg);
        return result;
    }

    let art_dir = art_cache_dir(cache_dir);
    if let Err(e) = std::fs::create_dir_all(&art_dir) {
        let msg = format!("Failed to create art cache dir {}: {e}", art_dir.display());
        eprintln!("[lite_library] {msg}");
        result.error_count += 1;
        result.errors.push(msg);
    }

    let prev_created_at: HashMap<Uuid, String> = prev_tracks
        .iter()
        .map(|t| (t.id, t.created_at.clone()))
        .collect();

    let now = Utc::now().to_rfc3339();
    let mut artists_by_id: HashMap<Uuid, Artist> = HashMap::new();
    let mut albums_by_id: HashMap<Uuid, Album> = HashMap::new();
    let mut folder_cover_cache: HashMap<PathBuf, Option<(Vec<u8>, &'static str)>> = HashMap::new();
    let mut written_album_art: HashSet<Uuid> = HashSet::new();

    let walker = WalkDir::new(folder)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_type().is_symlink() {
                return false;
            }
            if entry.file_type().is_dir() {
                return !is_ignored_dir_name(&entry.file_name().to_string_lossy());
            }
            true
        });

    struct ExtractedLiteFile {
        path: PathBuf,
        file_size: i64,
        file_format: String,
        track_id: Uuid,
        title_opt: Option<String>,
        artist_raw_opt: Option<String>,
        album_artist_raw_opt: Option<String>,
        album_opt: Option<String>,
        track_number: i32,
        disc_number: i32,
        release_date: Option<String>,
        year: Option<i32>,
        genre_opt: Option<String>,
        duration_ms: i64,
        bitrate: Option<i32>,
        sample_rate: Option<i32>,
        channels: Option<i32>,
        embedded_art: Option<(Vec<u8>, String)>,
        error: Option<String>,
    }

    let mut discovered: Vec<(PathBuf, i64)> = Vec::new();
    for entry_res in walker {
        let entry = match entry_res {
            Ok(e) => e,
            Err(e) => {
                let msg = format!("Directory walk error: {e}");
                eprintln!("[lite_library] {msg}");
                result.error_count += 1;
                result.errors.push(msg);
                continue;
            }
        };

        if !entry.file_type().is_file() || !is_audio_file(entry.path()) {
            continue;
        }

        let file_size = entry.metadata().map(|m| m.len() as i64).unwrap_or(0);
        discovered.push((entry.into_path(), file_size));
    }

    result.scanned_files = discovered.len();

    let extract_one = |(path, file_size): (PathBuf, i64)| -> ExtractedLiteFile {
        let file_format = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let track_id = deterministic_track_id(&path);
        let parse_opts = ParseOptions::new().read_cover_art(true);

        let mut error = None;
        let tagged = match Probe::open(&path)
            .map(|p| p.options(parse_opts))
            .and_then(|p| p.read())
        {
            Ok(t) => Some(t),
            Err(e) => {
                let msg = format!("Metadata read error for {}: {e}", path.display());
                eprintln!("[lite_library] {msg}");
                error = Some(msg);
                None
            }
        };

        let mut title_opt: Option<String> = None;
        let mut artist_raw_opt: Option<String> = None;
        let mut album_artist_raw_opt: Option<String> = None;
        let mut album_opt: Option<String> = None;
        let mut track_number: i32 = 0;
        let mut disc_number: i32 = 1;
        let mut release_date: Option<String> = None;
        let mut year: Option<i32> = None;
        let mut genre_opt: Option<String> = None;
        let mut duration_ms: i64 = 0;
        let mut bitrate: Option<i32> = None;
        let mut sample_rate: Option<i32> = None;
        let mut channels: Option<i32> = None;
        let mut embedded_art: Option<(Vec<u8>, String)> = None;

        if let Some(ref tagged_file) = tagged {
            if let Some(tag) = tagged_file
                .primary_tag()
                .or_else(|| tagged_file.first_tag())
            {
                title_opt = clean_opt_text(tag.title().as_deref());
                artist_raw_opt = clean_opt_text(tag.artist().as_deref());
                album_artist_raw_opt = clean_opt_text(tag.get_string(ItemKey::AlbumArtist));
                album_opt = clean_opt_text(tag.album().as_deref());
                track_number = tag.track().map(|n| n as i32).unwrap_or(0);
                disc_number = tag.disk().map(|n| n as i32).filter(|&d| d > 0).unwrap_or(1);
                release_date = clean_opt_text(tag.date().map(|d| d.to_string()).as_deref());
                year = parse_year_opt(release_date.as_deref())
                    .or_else(|| parse_year_opt(tag.get_string(ItemKey::Year)));
                genre_opt = clean_opt_text(tag.genre().as_deref());

                if let Some(pic) = tag
                    .get_picture_type(PictureType::CoverFront)
                    .or_else(|| tag.pictures().first())
                {
                    let mime = pic
                        .mime_type()
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "image/jpeg".to_string());
                    embedded_art = Some((pic.data().to_vec(), mime));
                }
            }

            let props = tagged_file.properties();
            duration_ms = props.duration().as_millis() as i64;
            bitrate = props
                .audio_bitrate()
                .or_else(|| props.overall_bitrate())
                .map(|b| b as i32);
            sample_rate = props.sample_rate().map(|r| r as i32);
            channels = props.channels().map(|c| c as i32);
        }

        ExtractedLiteFile {
            path,
            file_size,
            file_format,
            track_id,
            title_opt,
            artist_raw_opt,
            album_artist_raw_opt,
            album_opt,
            track_number,
            disc_number,
            release_date,
            year,
            genre_opt,
            duration_ms,
            bitrate,
            sample_rate,
            channels,
            embedded_art,
            error,
        }
    };

    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);

    let extracted_files: Vec<ExtractedLiteFile> = if discovered.len() < 4 || worker_count <= 1 {
        discovered.into_iter().map(extract_one).collect()
    } else {
        let chunk_size = (discovered.len() + worker_count - 1) / worker_count;
        let mut chunks: Vec<Vec<(PathBuf, i64)>> = Vec::with_capacity(worker_count);
        let mut iter = discovered.into_iter();
        loop {
            let chunk: Vec<(PathBuf, i64)> = iter.by_ref().take(chunk_size).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(chunk);
        }
        let mut out = Vec::with_capacity(result.scanned_files);
        std::thread::scope(|scope| {
            let handles: Vec<_> = chunks
                .into_iter()
                .map(|chunk| {
                    scope.spawn(move || chunk.into_iter().map(&extract_one).collect::<Vec<_>>())
                })
                .collect();
            for handle in handles {
                if let Ok(mut part) = handle.join() {
                    out.append(&mut part);
                }
            }
        });
        out
    };

    for item in extracted_files {
        if let Some(msg) = item.error {
            result.error_count += 1;
            result.errors.push(msg);
        }
        let path = item.path.as_path();
        let file_size = item.file_size;
        let file_format = item.file_format;
        let track_id = item.track_id;
        let title_opt = item.title_opt;
        let artist_raw_opt = item.artist_raw_opt;
        let album_artist_raw_opt = item.album_artist_raw_opt;
        let album_opt = item.album_opt;
        let track_number = item.track_number;
        let disc_number = item.disc_number;
        let release_date = item.release_date;
        let year = item.year;
        let genre_opt = item.genre_opt;
        let duration_ms = item.duration_ms;
        let bitrate = item.bitrate;
        let sample_rate = item.sample_rate;
        let channels = item.channels;
        let embedded_art = item.embedded_art;

        let title = title_opt.unwrap_or_else(|| {
            path.file_stem()
                .map(|s| normalize_display_text(&s.to_string_lossy()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Untitled".to_string())
        });

        let artist_names = artist_raw_opt
            .as_deref()
            .map(split_artists)
            .filter(|v| !v.is_empty())
            .or_else(|| {
                album_artist_raw_opt
                    .as_deref()
                    .map(split_artists)
                    .filter(|v| !v.is_empty())
            })
            .unwrap_or_else(|| vec!["Unknown Artist".to_string()]);

        let mut artist_ids = Vec::with_capacity(artist_names.len());
        let mut artist_credits = Vec::with_capacity(artist_names.len());
        for (idx, name) in artist_names.iter().enumerate() {
            let aid = deterministic_artist_id(name);
            artists_by_id.entry(aid).or_insert_with(|| Artist {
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

        let album_artist_name = album_artist_raw_opt
            .as_deref()
            .and_then(|s| split_artists(s).into_iter().next())
            .unwrap_or_else(|| artist_names[0].clone());
        let album_artist_id = deterministic_artist_id(&album_artist_name);
        artists_by_id
            .entry(album_artist_id)
            .or_insert_with(|| Artist {
                id: album_artist_id,
                name: album_artist_name.clone(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            });

        let parent_dir = path.parent().unwrap_or(folder);
        let album_title = album_opt.unwrap_or_else(|| {
            parent_dir
                .file_name()
                .map(|n| normalize_display_text(&n.to_string_lossy()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Unknown Album".to_string())
        });

        let album_id = deterministic_album_id(&album_title, &album_artist_name);

        // Cache artwork into <cache_dir>/art_cache/ without modifying user files.
        let mut album_cover_path: Option<String> =
            find_cached_artwork(cache_dir, "album", album_id)
                .map(|p| p.to_string_lossy().to_string());
        if album_cover_path.is_some() {
            written_album_art.insert(album_id);
        }
        let art_payload: Option<(Vec<u8>, String)> =
            if album_cover_path.is_some() && embedded_art.is_none() {
                None
            } else {
                embedded_art.or_else(|| {
                    folder_cover_cache
                        .entry(parent_dir.to_path_buf())
                        .or_insert_with(|| find_folder_cover(parent_dir))
                        .as_ref()
                        .map(|(bytes, mime)| (bytes.clone(), (*mime).to_string()))
                })
            };

        if let Some((bytes, mime)) = art_payload {
            let ext = extension_for_mime(&mime);
            let album_art_path = art_dir.join(format!("album_{album_id}.{ext}"));
            if !written_album_art.contains(&album_id) {
                if album_art_path.is_file() || write_art_file(&album_art_path, &bytes).is_ok() {
                    written_album_art.insert(album_id);
                    album_cover_path = Some(album_art_path.to_string_lossy().to_string());
                }
            } else if album_art_path.is_file() {
                album_cover_path = Some(album_art_path.to_string_lossy().to_string());
            }
        }

        let album_entry = albums_by_id.entry(album_id).or_insert_with(|| Album {
            id: album_id,
            title: album_title,
            release_date: release_date.clone(),
            year,
            album_artist_id: Some(album_artist_id),
            cover_path: album_cover_path.clone(),
            description: None,
            album_type: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        });
        if album_entry.cover_path.is_none() && album_cover_path.is_some() {
            album_entry.cover_path = album_cover_path;
        }
        if album_entry.year.is_none() && year.is_some() {
            album_entry.year = year;
        }
        if album_entry.release_date.is_none() && release_date.is_some() {
            album_entry.release_date = release_date;
        }

        if let Some(genre) = genre_opt {
            result.track_genres.insert(track_id, genre);
        }

        let created_at = prev_created_at
            .get(&track_id)
            .cloned()
            .unwrap_or_else(|| now.clone());

        result.tracks.push(Track {
            id: track_id,
            title,
            duration_ms,
            track_number,
            disc_number,
            album_id,
            file_path: path.to_string_lossy().to_string(),
            file_format,
            file_size,
            bitrate,
            sample_rate,
            channels,
            created_at,
            updated_at: now.clone(),
            artist_ids,
            artist_credits,
            is_available: true,
        });
    }

    result.artists = artists_by_id.into_values().collect();
    result
        .artists
        .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    result.albums = albums_by_id.into_values().collect();
    result
        .albums
        .sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));

    result.tracks.sort_by(|a, b| {
        a.album_id
            .cmp(&b.album_id)
            .then_with(|| a.disc_number.cmp(&b.disc_number))
            .then_with(|| a.track_number.cmp(&b.track_number))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });

    result
}

fn read_json_or_default<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = std::fs::read(path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {}: {}", parent.display(), e))?;
    }
    let data = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("serialize {}: {e}", path.display()))?;
    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, data).map_err(|e| format!("write {}: {e}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, path)
        .map_err(|e| format!("rename {} -> {}: {e}", tmp_path.display(), path.display()))
}

pub fn load_catalog(data_dir: &Path) -> LiteCatalog {
    read_json_or_default(&data_dir.join(CATALOG_FILE))
}

pub fn save_catalog(data_dir: &Path, catalog: &LiteCatalog) -> Result<(), String> {
    write_json_atomic(&data_dir.join(CATALOG_FILE), catalog)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LitePlaylistRecord {
    pub playlist: Playlist,
    #[serde(default)]
    pub entries: Vec<PlaylistTrackEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LitePlaylistStore {
    #[serde(default)]
    pub playlists: Vec<LitePlaylistRecord>,
}

pub fn load_playlists(data_dir: &Path) -> LitePlaylistStore {
    read_json_or_default(&data_dir.join(PLAYLISTS_FILE))
}

pub fn save_playlists(data_dir: &Path, store: &LitePlaylistStore) -> Result<(), String> {
    write_json_atomic(&data_dir.join(PLAYLISTS_FILE), store)
}

pub fn list_playlists(store: &LitePlaylistStore, catalog: &LiteCatalog) -> Vec<Playlist> {
    let available: HashSet<Uuid> = catalog
        .tracks
        .iter()
        .filter(|t| t.is_available)
        .map(|t| t.id)
        .collect();
    store
        .playlists
        .iter()
        .map(|rec| {
            let mut pl = rec.playlist.clone();
            pl.track_count = rec
                .entries
                .iter()
                .filter(|e| e.track_id.is_some_and(|id| available.contains(&id)))
                .count() as i64;
            pl
        })
        .collect()
}

pub fn create_playlist(
    store: &mut LitePlaylistStore,
    name: &str,
    description: Option<String>,
) -> Playlist {
    let now = Utc::now().to_rfc3339();
    let trimmed_name = normalize_display_text(name);
    let playlist = Playlist {
        id: Uuid::new_v4(),
        name: if trimmed_name.is_empty() {
            "New Playlist".to_string()
        } else {
            trimmed_name
        },
        description: description.and_then(|d| clean_opt_text(Some(&d))),
        artwork_path: None,
        revision: 1,
        track_count: 0,
        has_artwork: false,
        artwork_updated_at: None,
        created_at: now.clone(),
        updated_at: now,
    };
    store.playlists.push(LitePlaylistRecord {
        playlist: playlist.clone(),
        entries: Vec::new(),
    });
    playlist
}

pub fn rename_playlist(
    store: &mut LitePlaylistStore,
    playlist_id: Uuid,
    name: &str,
    description: Option<String>,
) -> Result<Playlist, String> {
    let rec = store
        .playlists
        .iter_mut()
        .find(|r| r.playlist.id == playlist_id)
        .ok_or_else(|| format!("Playlist {playlist_id} not found"))?;
    let trimmed = normalize_display_text(name);
    if trimmed.is_empty() {
        return Err("Playlist name cannot be empty".to_string());
    }
    rec.playlist.name = trimmed;
    if let Some(desc) = description {
        rec.playlist.description = clean_opt_text(Some(&desc));
    }
    rec.playlist.revision += 1;
    rec.playlist.updated_at = Utc::now().to_rfc3339();
    Ok(rec.playlist.clone())
}

pub fn delete_playlist(
    store: &mut LitePlaylistStore,
    data_dir: &Path,
    playlist_id: Uuid,
) -> Result<(), String> {
    let before = store.playlists.len();
    store.playlists.retain(|r| r.playlist.id != playlist_id);
    if store.playlists.len() == before {
        return Err(format!("Playlist {playlist_id} not found"));
    }
    let art_dir = playlist_art_dir(data_dir);
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let p = art_dir.join(format!("{playlist_id}.{ext}"));
        if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
    Ok(())
}

pub fn add_track(
    store: &mut LitePlaylistStore,
    playlist_id: Uuid,
    track_id: Uuid,
    catalog: &LiteCatalog,
) -> Result<PlaylistTrackEntry, String> {
    let rec = store
        .playlists
        .iter_mut()
        .find(|r| r.playlist.id == playlist_id)
        .ok_or_else(|| format!("Playlist {playlist_id} not found"))?;

    let track_opt = catalog.tracks.iter().find(|t| t.id == track_id);
    let fallback_title = track_opt.map(|t| t.title.clone());
    let fallback_artist = track_opt.and_then(|t| {
        let joined = t
            .artist_credits
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if joined.is_empty() {
            None
        } else {
            Some(joined)
        }
    });
    let fallback_album = track_opt.and_then(|t| {
        catalog
            .albums
            .iter()
            .find(|a| a.id == t.album_id)
            .map(|a| a.title.clone())
    });

    let now = Utc::now().to_rfc3339();
    let position = rec.entries.len() as i32;
    let entry = PlaylistTrackEntry {
        id: Uuid::new_v4(),
        playlist_id,
        track_id: Some(track_id),
        position,
        fallback_title,
        fallback_artist,
        fallback_album,
        is_available: track_opt.map(|t| t.is_available).unwrap_or(false),
        added_at: now.clone(),
    };
    rec.entries.push(entry.clone());
    rec.playlist.track_count = rec.entries.len() as i64;
    rec.playlist.revision += 1;
    rec.playlist.updated_at = now;
    Ok(entry)
}

pub fn remove_track(
    store: &mut LitePlaylistStore,
    playlist_id: Uuid,
    entry_id: Uuid,
) -> Result<(), String> {
    let rec = store
        .playlists
        .iter_mut()
        .find(|r| r.playlist.id == playlist_id)
        .ok_or_else(|| format!("Playlist {playlist_id} not found"))?;
    let before = rec.entries.len();
    rec.entries.retain(|e| e.id != entry_id);
    if rec.entries.len() == before {
        return Err(format!("Playlist entry {entry_id} not found"));
    }
    for (idx, entry) in rec.entries.iter_mut().enumerate() {
        entry.position = idx as i32;
    }
    rec.playlist.track_count = rec.entries.len() as i64;
    rec.playlist.revision += 1;
    rec.playlist.updated_at = Utc::now().to_rfc3339();
    Ok(())
}

pub fn reorder_tracks(
    store: &mut LitePlaylistStore,
    playlist_id: Uuid,
    entry_ids: &[Uuid],
) -> Result<(), String> {
    let rec = store
        .playlists
        .iter_mut()
        .find(|r| r.playlist.id == playlist_id)
        .ok_or_else(|| format!("Playlist {playlist_id} not found"))?;

    let mut by_id: HashMap<Uuid, PlaylistTrackEntry> =
        rec.entries.drain(..).map(|e| (e.id, e)).collect();
    let mut reordered = Vec::with_capacity(by_id.len());
    for id in entry_ids {
        if let Some(mut entry) = by_id.remove(id) {
            entry.position = reordered.len() as i32;
            reordered.push(entry);
        }
    }
    // Preserve any remaining entries at the end in deterministic position order.
    let mut leftover: Vec<PlaylistTrackEntry> = by_id.into_values().collect();
    leftover.sort_by_key(|e| e.position);
    for mut entry in leftover {
        entry.position = reordered.len() as i32;
        reordered.push(entry);
    }

    rec.entries = reordered;
    rec.playlist.revision += 1;
    rec.playlist.updated_at = Utc::now().to_rfc3339();
    Ok(())
}

pub fn set_artwork(
    store: &mut LitePlaylistStore,
    data_dir: &Path,
    playlist_id: Uuid,
    bytes: &[u8],
    mime_or_ext: &str,
) -> Result<Playlist, String> {
    let rec = store
        .playlists
        .iter_mut()
        .find(|r| r.playlist.id == playlist_id)
        .ok_or_else(|| format!("Playlist {playlist_id} not found"))?;

    let ext = extension_for_mime(mime_or_ext);
    let art_dir = playlist_art_dir(data_dir);
    for old_ext in ["jpg", "jpeg", "png", "webp"] {
        let old = art_dir.join(format!("{playlist_id}.{old_ext}"));
        if old.is_file() {
            let _ = std::fs::remove_file(old);
        }
    }
    let target = art_dir.join(format!("{playlist_id}.{ext}"));
    write_art_file(&target, bytes)?;

    let now = Utc::now().to_rfc3339();
    rec.playlist.artwork_path = Some(target.to_string_lossy().to_string());
    rec.playlist.has_artwork = true;
    rec.playlist.artwork_updated_at = Some(now.clone());
    rec.playlist.revision += 1;
    rec.playlist.updated_at = now;
    Ok(rec.playlist.clone())
}

pub fn resolve_playlist_detail(
    store: &LitePlaylistStore,
    playlist_id: Uuid,
    catalog: &LiteCatalog,
) -> Option<PlaylistDetail> {
    let rec = store
        .playlists
        .iter()
        .find(|r| r.playlist.id == playlist_id)?;
    let available: HashSet<Uuid> = catalog
        .tracks
        .iter()
        .filter(|t| t.is_available)
        .map(|t| t.id)
        .collect();

    let tracks: Vec<PlaylistTrackEntry> = rec
        .entries
        .iter()
        .cloned()
        .map(|mut e| {
            e.is_available = e.track_id.is_some_and(|id| available.contains(&id));
            e
        })
        .collect();

    let mut playlist = rec.playlist.clone();
    playlist.track_count = tracks.len() as i64;
    Some(PlaylistDetail { playlist, tracks })
}

pub fn load_recently_played(data_dir: &Path) -> Vec<Uuid> {
    read_json_or_default(&data_dir.join(RECENTLY_PLAYED_FILE))
}

pub fn save_recently_played(data_dir: &Path, ids: &[Uuid]) -> Result<(), String> {
    write_json_atomic(&data_dir.join(RECENTLY_PLAYED_FILE), &ids)
}

pub fn record_recently_played(
    data_dir: &Path,
    track_id: Uuid,
    max_items: usize,
) -> Result<Vec<Uuid>, String> {
    let mut ids = load_recently_played(data_dir);
    ids.retain(|&id| id != track_id);
    ids.insert(0, track_id);
    if max_items > 0 && ids.len() > max_items {
        ids.truncate(max_items);
    }
    save_recently_played(data_dir, &ids)?;
    Ok(ids)
}
