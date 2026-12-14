use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackResponse {
    pub id: Uuid,
    pub title: String,
    pub album_id: Uuid,
    pub artist_ids: Vec<Uuid>,
    pub duration_ms: i64,
    pub track_number: i32,
    pub file_format: String,
    pub stream_url: String,
}
