use serde::{Deserialize, Serialize};
pub use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Artist {
    pub id: Uuid,
    pub name: String,
    pub sort_name: Option<String>,
    pub biography: Option<String>,
    pub image_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Album {
    pub id: Uuid,
    pub title: String,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub album_artist_id: Option<Uuid>,
    pub cover_path: Option<String>,
    pub description: Option<String>,
    pub album_type: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtistCredit {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub role: String, // "primary" | "featured" | "credited"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Track {
    pub id: Uuid,
    pub title: String,
    pub duration_ms: i64,
    pub track_number: i32,
    pub disc_number: i32,
    pub album_id: Uuid,
    pub file_path: String,
    pub file_format: String,
    pub file_size: i64,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub created_at: String,
    pub updated_at: String,
    /// Artist ids from `track_artists`, ordered by credit position then artist name.
    #[serde(default)]
    pub artist_ids: Vec<Uuid>,
    /// Structured artist credits (`id`, `name`, `role`) in display order.
    #[serde(default)]
    pub artist_credits: Vec<ArtistCredit>,
    /// Whether the underlying source audio file is currently available on disk.
    #[serde(default = "default_true")]
    pub is_available: bool,
}

/// Resolves ordered `(artist_id, artist_name)` pairs for a track using
/// `track.artist_credits` and `track.artist_ids`, falling back to
/// `album_artist_id` only when track-level credits are empty.
pub fn resolve_track_credit_pairs<'a, F>(
    track: &Track,
    lookup_artist: F,
    album_artist_id: Option<Uuid>,
) -> Vec<(String, String)>
where
    F: Fn(&Uuid) -> Option<&'a str>,
{
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_names: Vec<String> = Vec::new();

    {
        let mut push_credit = |aid: Uuid, raw_name: &str| {
            let trimmed = raw_name.trim();
            if trimmed.is_empty() {
                return;
            }
            if seen_ids.insert(aid)
                && !seen_names
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(trimmed))
            {
                seen_names.push(trimmed.to_string());
                out.push((aid.to_string(), trimmed.to_string()));
            }
        };

        for credit in &track.artist_credits {
            if !credit.name.trim().is_empty() {
                push_credit(credit.id, &credit.name);
            } else if let Some(name) = lookup_artist(&credit.id) {
                push_credit(credit.id, name);
            }
        }
        for aid in &track.artist_ids {
            if let Some(name) = lookup_artist(aid) {
                push_credit(*aid, name);
            }
        }
    }

    if out.is_empty() {
        if let Some(aid) = album_artist_id {
            if let Some(name) = lookup_artist(&aid) {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    out.push((aid.to_string(), trimmed.to_string()));
                }
            }
        }
    }
    out
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibraryFolderConfig {
    pub selected_dir: String,
    #[serde(default)]
    pub indexed_dir: Option<String>,
    pub dir_exists: bool,
    pub dir_readable: bool,
    #[serde(default)]
    pub validation_error: Option<String>,
    #[serde(default)]
    pub pending_scan: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetLibraryFolderRequest {
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanProgressStatus {
    pub active: bool,
    #[serde(default)]
    pub already_running: bool,
    pub stage: String,
    pub cancel_requested: bool,
    pub files_discovered: usize,
    pub files_processed: usize,
    pub tracks_added: usize,
    pub tracks_updated: usize,
    pub tracks_removed: usize,
    pub skipped_files: usize,
    #[serde(default)]
    pub errors: Vec<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackMetadataEditRequest {
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub write_source_file: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackMetadataUpdateResult {
    pub track: TrackWithArtists,
    pub db_updated: bool,
    pub file_written: bool,
    #[serde(default)]
    pub backup_path: Option<String>,
    #[serde(default)]
    pub file_error: Option<String>,
    #[serde(default)]
    pub changed_fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchResultKind {
    Artist,
    Album,
    Track,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "item", rename_all = "snake_case")]
pub enum BestSearchResult {
    Artist(Artist),
    Album(Album),
    Track(Track),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SearchResponse {
    pub query: String,
    #[serde(default)]
    pub best: Option<BestSearchResult>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(default)]
    pub tracks: Vec<Track>,
}

fn default_playlist_revision() -> i64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Playlist {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub artwork_path: Option<String>,
    #[serde(default = "default_playlist_revision")]
    pub revision: i64,
    #[serde(default)]
    pub track_count: i64,
    #[serde(default)]
    pub has_artwork: bool,
    #[serde(default)]
    pub artwork_updated_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlaylistDetail {
    #[serde(flatten)]
    pub playlist: Playlist,
    #[serde(default)]
    pub tracks: Vec<PlaylistTrackEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenamePlaylistRequest {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AddPlaylistTrackRequest {
    pub track_id: Uuid,
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReorderPlaylistTracksRequest {
    pub entry_ids: Vec<Uuid>,
    #[serde(default)]
    pub expected_revision: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlaylistTrackEntry {
    pub id: Uuid,
    pub playlist_id: Uuid,
    #[serde(default)]
    pub track_id: Option<Uuid>,
    pub position: i32,
    #[serde(default)]
    pub fallback_title: Option<String>,
    #[serde(default)]
    pub fallback_artist: Option<String>,
    #[serde(default)]
    pub fallback_album: Option<String>,
    pub is_available: bool,
    pub added_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibraryStatus {
    pub revision: i64,
    pub last_scan: Option<String>,
    pub last_update: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibraryInfo {
    pub revision: i64,
    pub last_scan: Option<String>,
    pub last_update: Option<String>,
    pub counts: LibraryCounts,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibraryCounts {
    pub tracks: i64,
    pub albums: i64,
    pub artists: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub r#type: String,
    pub revision: i64,
    pub timestamp: String,
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackWithArtists {
    #[serde(flatten)]
    pub track: Track,
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub genres: Vec<String>,
}

pub const DISCOVERY_DEFAULT_PORT: u16 = 8084;
pub const DISCOVERY_PROBE_MAGIC: &[u8] = b"HARMONIA_DISCOVER_V3";

/// Public health & server-identity response returned by `GET /api/v1/health`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServerHealth {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub server_id: String,
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub pairing_v3: bool,
}

/// UDP LAN discovery beacon advertised by a Harmonia server instance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveryBeacon {
    pub service: String,
    pub protocol_version: u32,
    pub server_id: String,
    pub server_name: String,
    pub http_port: u16,
    #[serde(default)]
    pub urls: Vec<String>,
}

/// Server discovered via LAN probe and verified against `/api/v1/health`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredServer {
    pub server_id: String,
    pub server_name: String,
    pub primary_url: String,
    pub endpoints: Vec<String>,
    pub pairing_v3: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndpointKind {
    Lan,
    TailscaleDns,
    TailscaleIp,
    Loopback,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkEndpoint {
    pub url: String,
    pub kind: EndpointKind,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkEndpointsResponse {
    #[serde(default)]
    pub server_id: String,
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub endpoints: Vec<NetworkEndpoint>,
    #[serde(default)]
    pub tailscale_connected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic_dns: Option<String>,
}
