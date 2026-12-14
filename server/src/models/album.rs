use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlbumResponse {
    pub id: Uuid,
    pub title: String,
    pub artist_id: Option<Uuid>,
    pub artist_name: Option<String>,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub cover_url: Option<String>,
    pub track_count: i64,
}
