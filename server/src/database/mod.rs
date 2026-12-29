use chrono::Utc;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};
use std::path::Path;
use std::time::Duration;
use uuid::{fmt::Hyphenated, Uuid};

/// Open a WAL-mode SQLite connection pool tuned for concurrent API reads and HDD-safe writes.
pub async fn connect_pool(db_path: &Path) -> Result<SqlitePool, sqlx::Error> {
    let opts = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(10))
        .pragma("foreign_keys", "ON")
        .pragma("temp_store", "MEMORY")
        .pragma("cache_size", "-32768")
        .pragma("mmap_size", "134217728");
    SqlitePoolOptions::new()
        .max_connections(16)
        .connect_with(opts)
        .await
}

/// Run embedded SQLite migrations against the connection pool.
pub async fn run_migrations(pool: &SqlitePool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

// Schema stores ids as hyphenated TEXT; sqlx maps `Uuid` to BLOB, so rows use `Hyphenated`.

#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct ArtistRow {
    pub id: Hyphenated,
    pub name: String,
    pub sort_name: Option<String>,
    pub biography: Option<String>,
    pub image_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct AlbumRow {
    pub id: Hyphenated,
    pub title: String,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub album_artist_id: Option<Hyphenated>,
    pub cover_path: Option<String>,
    pub description: Option<String>,
    pub album_type: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TrackRow {
    pub id: Hyphenated,
    pub title: String,
    pub duration_ms: i64,
    pub track_number: i32,
    pub disc_number: i32,
    pub album_id: Hyphenated,
    pub file_path: String,
    pub file_format: String,
    pub file_size: i64,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub created_at: String,
    pub updated_at: String,
    pub is_available: bool,
    /// Artist ids from `track_artists`, ordered by credit position then name. Populated by
    /// `fill_track_artist_ids`; plain SELECTs leave it empty.
    pub artist_ids: Vec<Hyphenated>,
}

impl<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow> for TrackRow {
    fn from_row(row: &'r sqlx::sqlite::SqliteRow) -> Result<Self, sqlx::Error> {
        let avail = row
            .try_get::<i64, _>("is_available")
            .map(|v| v != 0)
            .unwrap_or(true);
        Ok(Self {
            id: row.try_get("id")?,
            title: row.try_get("title")?,
            duration_ms: row.try_get("duration_ms")?,
            track_number: row.try_get("track_number")?,
            disc_number: row.try_get("disc_number")?,
            album_id: row.try_get("album_id")?,
            file_path: row.try_get("file_path")?,
            file_format: row.try_get("file_format")?,
            file_size: row.try_get("file_size")?,
            bitrate: row.try_get("bitrate")?,
            sample_rate: row.try_get("sample_rate")?,
            channels: row.try_get("channels")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            is_available: avail,
            artist_ids: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct GenreRow {
    pub id: Hyphenated,
    pub name: String,
}

fn now() -> String {
    Utc::now().to_rfc3339()
}

const ARTIST_COLS: &str = "id, name, sort_name, biography, image_path, created_at, updated_at";
const ALBUM_COLS: &str = "id, title, release_date, year, album_artist_id, cover_path, description, album_type, created_at, updated_at";
const TRACK_COLS: &str = "id, title, duration_ms, track_number, disc_number, album_id, file_path, file_format, file_size, bitrate, sample_rate, channels, is_available, created_at, updated_at";

fn by_id(table: &str, cols: &str) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(format!("SELECT {} FROM {} WHERE id = ?", cols, table))
}

// ---------- artists ----------

pub async fn list_artists(pool: &SqlitePool) -> Result<Vec<ArtistRow>, sqlx::Error> {
    sqlx::query_as::<_, ArtistRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM artists ORDER BY name",
        ARTIST_COLS
    )))
    .fetch_all(pool)
    .await
}

pub async fn get_artist(pool: &SqlitePool, id: &Uuid) -> Result<Option<ArtistRow>, sqlx::Error> {
    let row = sqlx::query_as::<_, ArtistRow>(by_id("artists", ARTIST_COLS))
        .bind(id.hyphenated())
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

static ENTITY_LOOKUP_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();

fn entity_lock() -> &'static tokio::sync::Mutex<()> {
    ENTITY_LOOKUP_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn normalized_name_key(name: &str) -> String {
    crate::metadata::normalizer::normalize_lookup_key(name)
}

fn has_non_cyrillic_non_ascii(s: &str) -> bool {
    s.chars()
        .any(|c| !c.is_ascii() && !('\u{0400}'..='\u{04FF}').contains(&c))
}

/// Deterministically find an existing artist matching `name` (trimmed, case-insensitive) or insert once.
/// When legacy databases contain duplicate artist rows for the same normalized name, prefer rows that
/// already own albums or track credits, then oldest creation timestamp.
pub async fn find_or_create_artist(
    pool: &SqlitePool,
    name: &str,
) -> Result<(ArtistRow, bool), sqlx::Error> {
    let cleaned = crate::metadata::normalizer::normalize_display_text(name);
    let display_name = if cleaned.is_empty() {
        "Unknown Artist"
    } else {
        cleaned.as_str()
    };
    let norm = normalized_name_key(display_name);
    let _guard = entity_lock().lock().await;

    let sql_match = sqlx::query_as::<_, ArtistRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ARTIST_COLS} FROM artists WHERE {} = ? \
         ORDER BY (SELECT COUNT(*) FROM albums a WHERE a.album_artist_id = artists.id) DESC, \
                  (SELECT COUNT(*) FROM track_artists ta WHERE ta.artist_id = artists.id) DESC, \
                  created_at ASC, id ASC LIMIT 1",
        sql_fold("LOWER(TRIM(name))")
    )))
    .bind(&norm)
    .fetch_optional(pool)
    .await?;
    if let Some(row) = sql_match {
        return Ok((row, false));
    }

    if has_non_cyrillic_non_ascii(display_name) || display_name != name.trim() {
        let all = sqlx::query_as::<_, ArtistRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {ARTIST_COLS} FROM artists \
             ORDER BY (SELECT COUNT(*) FROM albums a WHERE a.album_artist_id = artists.id) DESC, \
                      (SELECT COUNT(*) FROM track_artists ta WHERE ta.artist_id = artists.id) DESC, \
                      created_at ASC, id ASC"
        )))
        .fetch_all(pool)
        .await?;
        if let Some(row) = all
            .into_iter()
            .find(|r| normalized_name_key(&r.name) == norm)
        {
            return Ok((row, false));
        }
    }

    let ts = now();
    let id = Uuid::new_v4().hyphenated().to_string();
    sqlx::query(
        "INSERT INTO artists (id, name, sort_name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(display_name)
    .bind(display_name)
    .bind(&ts)
    .bind(&ts)
    .execute(pool)
    .await?;
    let row = sqlx::query_as::<_, ArtistRow>(by_id("artists", ARTIST_COLS))
        .bind(&id)
        .fetch_one(pool)
        .await?;
    Ok((row, true))
}

pub async fn update_artist(
    pool: &SqlitePool,
    id: &Uuid,
    name: Option<&str>,
    sort_name: Option<&str>,
    biography: Option<&str>,
    image_path: Option<&str>,
) -> Result<ArtistRow, sqlx::Error> {
    let ts = now();
    let res = sqlx::query(
        "UPDATE artists SET name = COALESCE(?, name), sort_name = COALESCE(?, sort_name), \
         biography = COALESCE(?, biography), image_path = COALESCE(?, image_path), updated_at = ? WHERE id = ?")
        .bind(name).bind(sort_name).bind(biography).bind(image_path).bind(&ts).bind(id.hyphenated())
        .execute(pool).await?;
    if res.rows_affected() == 0 {
        return Err(sqlx::Error::RowNotFound);
    }
    get_artist(pool, id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn delete_artist(pool: &SqlitePool, id: &Uuid) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM track_artists WHERE artist_id = ?")
        .bind(id.hyphenated())
        .execute(&mut *tx)
        .await?;
    let res = sqlx::query("DELETE FROM artists WHERE id = ?")
        .bind(id.hyphenated())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(res.rows_affected() > 0)
}

pub async fn count_albums_by_artist(pool: &SqlitePool, id: &Uuid) -> Result<i64, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums WHERE album_artist_id = ?")
        .bind(id.hyphenated())
        .fetch_one(pool)
        .await?;
    Ok(n)
}

// ---------- albums ----------

pub async fn list_albums(pool: &SqlitePool) -> Result<Vec<AlbumRow>, sqlx::Error> {
    sqlx::query_as::<_, AlbumRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM albums ORDER BY title",
        ALBUM_COLS
    )))
    .fetch_all(pool)
    .await
}

pub async fn get_album(pool: &SqlitePool, id: &Uuid) -> Result<Option<AlbumRow>, sqlx::Error> {
    let row = sqlx::query_as::<_, AlbumRow>(by_id("albums", ALBUM_COLS))
        .bind(id.hyphenated())
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

pub async fn create_album(
    pool: &SqlitePool,
    title: &str,
    artist_id: Option<&Uuid>,
) -> Result<AlbumRow, sqlx::Error> {
    let ts = now();
    let id = Uuid::new_v4().hyphenated();
    let aid: Option<Hyphenated> = artist_id.map(|a| a.hyphenated());
    sqlx::query("INSERT INTO albums (id, title, album_artist_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
        .bind(id).bind(title).bind(&aid).bind(&ts).bind(&ts)
        .execute(pool).await?;
    let row = sqlx::query_as::<_, AlbumRow>(by_id("albums", ALBUM_COLS))
        .bind(id)
        .fetch_one(pool)
        .await?;
    Ok(row)
}

/// Returns the album matching `(normalized trimmed title, album_artist_id)` and whether a new row was created.
pub async fn find_or_create_album(
    pool: &SqlitePool,
    title: &str,
    artist_id: Option<&Uuid>,
) -> Result<(AlbumRow, bool), sqlx::Error> {
    let cleaned = crate::metadata::normalizer::normalize_display_text(title);
    let display_title = if cleaned.is_empty() {
        "Unknown Album"
    } else {
        cleaned.as_str()
    };
    let norm = normalized_name_key(display_title);
    let aid: Option<Hyphenated> = artist_id.map(|a| a.hyphenated());
    let _guard = entity_lock().lock().await;

    let sql_match = sqlx::query_as::<_, AlbumRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ALBUM_COLS} FROM albums WHERE {} = ? AND album_artist_id IS ? \
         ORDER BY (SELECT COUNT(*) FROM tracks t WHERE t.album_id = albums.id) DESC, \
                  created_at ASC, id ASC LIMIT 1",
        sql_fold("LOWER(TRIM(title))")
    )))
    .bind(&norm)
    .bind(&aid)
    .fetch_optional(pool)
    .await?;
    if let Some(row) = sql_match {
        return Ok((row, false));
    }

    if has_non_cyrillic_non_ascii(display_title) || display_title != title.trim() {
        let candidates = sqlx::query_as::<_, AlbumRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {ALBUM_COLS} FROM albums WHERE album_artist_id IS ? \
             ORDER BY (SELECT COUNT(*) FROM tracks t WHERE t.album_id = albums.id) DESC, \
                      created_at ASC, id ASC"
        )))
        .bind(&aid)
        .fetch_all(pool)
        .await?;
        if let Some(row) = candidates
            .into_iter()
            .find(|r| normalized_name_key(&r.title) == norm)
        {
            return Ok((row, false));
        }
    }

    Ok((create_album(pool, display_title, artist_id).await?, true))
}

pub async fn update_album(
    pool: &SqlitePool,
    id: &Uuid,
    title: Option<&str>,
    release_date: Option<&str>,
    year: Option<i32>,
    description: Option<&str>,
    album_type: Option<&str>,
) -> Result<AlbumRow, sqlx::Error> {
    let ts = now();
    let res = sqlx::query(
        "UPDATE albums SET title = COALESCE(?, title), release_date = COALESCE(?, release_date), \
         year = COALESCE(?, year), description = COALESCE(?, description), \
         album_type = COALESCE(?, album_type), updated_at = ? WHERE id = ?",
    )
    .bind(title)
    .bind(release_date)
    .bind(year)
    .bind(description)
    .bind(album_type)
    .bind(&ts)
    .bind(id.hyphenated())
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(sqlx::Error::RowNotFound);
    }
    get_album(pool, id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn delete_album_with_tracks(pool: &SqlitePool, id: &Uuid) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    for q in [
        "DELETE FROM track_artists WHERE track_id IN (SELECT id FROM tracks WHERE album_id = ?)",
        "DELETE FROM track_genres WHERE track_id IN (SELECT id FROM tracks WHERE album_id = ?)",
    ] {
        sqlx::query(q)
            .bind(id.hyphenated())
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM tracks WHERE album_id = ?")
        .bind(id.hyphenated())
        .execute(&mut *tx)
        .await?;
    let res = sqlx::query("DELETE FROM albums WHERE id = ?")
        .bind(id.hyphenated())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(res.rows_affected() > 0)
}

pub async fn set_album_cover(
    pool: &SqlitePool,
    id: &Uuid,
    cover_path: &str,
) -> Result<AlbumRow, sqlx::Error> {
    let ts = now();
    let res = sqlx::query("UPDATE albums SET cover_path = ?, updated_at = ? WHERE id = ?")
        .bind(cover_path)
        .bind(&ts)
        .bind(id.hyphenated())
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(sqlx::Error::RowNotFound);
    }
    get_album(pool, id).await?.ok_or(sqlx::Error::RowNotFound)
}

pub async fn list_albums_by_artist(
    pool: &SqlitePool,
    id: &Uuid,
) -> Result<Vec<AlbumRow>, sqlx::Error> {
    let rows = sqlx::query_as::<_, AlbumRow>(sqlx::AssertSqlSafe(format!(
        "SELECT DISTINCT {ALBUM_COLS} FROM albums \
         WHERE album_artist_id = ? \
            OR id IN (SELECT t.album_id FROM tracks t JOIN track_artists ta ON ta.track_id = t.id WHERE ta.artist_id = ?) \
         ORDER BY title"
    )))
    .bind(id.hyphenated())
    .bind(id.hyphenated())
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn count_album_tracks(pool: &SqlitePool, id: &Uuid) -> Result<i64, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = ?")
        .bind(id.hyphenated())
        .fetch_one(pool)
        .await?;
    Ok(n)
}

// ---------- tracks ----------

pub struct TrackNew {
    pub album_id: Uuid,
    pub title: String,
    pub duration_ms: i64,
    pub track_number: i32,
    pub disc_number: i32,
    pub file_path: String,
    pub file_format: String,
    pub file_size: i64,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
}

pub async fn list_tracks(pool: &SqlitePool) -> Result<Vec<TrackRow>, sqlx::Error> {
    let rows = sqlx::query_as::<_, TrackRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM tracks ORDER BY album_id, disc_number, track_number",
        TRACK_COLS
    )))
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn get_track(pool: &SqlitePool, id: &Uuid) -> Result<Option<TrackRow>, sqlx::Error> {
    let row = sqlx::query_as::<_, TrackRow>(by_id("tracks", TRACK_COLS))
        .bind(id.hyphenated())
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

pub async fn get_track_by_path(
    pool: &SqlitePool,
    file_path: &str,
) -> Result<Option<TrackRow>, sqlx::Error> {
    let row = sqlx::query_as::<_, TrackRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM tracks WHERE file_path = ? LIMIT 1",
        TRACK_COLS
    )))
    .bind(file_path)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn create_track(pool: &SqlitePool, t: &TrackNew) -> Result<TrackRow, sqlx::Error> {
    let ts = now();
    let id = Uuid::new_v4().hyphenated();
    sqlx::query(
        "INSERT INTO tracks (id, title, duration_ms, track_number, disc_number, album_id, \
         file_path, file_format, file_size, bitrate, sample_rate, channels, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(id.to_string()).bind(&t.title).bind(t.duration_ms)
        .bind(t.track_number).bind(t.disc_number)
        .bind(t.album_id.hyphenated().to_string())
        .bind(&t.file_path).bind(&t.file_format).bind(t.file_size)
        .bind(t.bitrate).bind(t.sample_rate).bind(t.channels)
        .bind(&ts).bind(&ts)
        .execute(pool).await?;
    let row = sqlx::query_as::<_, TrackRow>(by_id("tracks", TRACK_COLS))
        .bind(id)
        .fetch_one(pool)
        .await?;
    Ok(row)
}

pub async fn update_track(
    pool: &SqlitePool,
    id: &Uuid,
    title: Option<&str>,
    duration_ms: Option<i64>,
    track_number: Option<i32>,
    disc_number: Option<i32>,
    file_path: Option<&str>,
) -> Result<TrackRow, sqlx::Error> {
    let ts = now();
    let res = sqlx::query(
        "UPDATE tracks SET title = COALESCE(?, title), duration_ms = COALESCE(?, duration_ms), \
         track_number = COALESCE(?, track_number), disc_number = COALESCE(?, disc_number), \
         file_path = COALESCE(?, file_path), updated_at = ? WHERE id = ?",
    )
    .bind(title)
    .bind(duration_ms)
    .bind(track_number)
    .bind(disc_number)
    .bind(file_path)
    .bind(&ts)
    .bind(id.hyphenated())
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(sqlx::Error::RowNotFound);
    }
    get_track(pool, id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// Non-destructively refresh full metadata & file properties for an existing track row
/// (e.g. when a previously scanned/uploaded partial file finished writing or had 0ms duration).
pub async fn refresh_track_metadata(
    pool: &SqlitePool,
    id: &Uuid,
    t: &TrackNew,
) -> Result<TrackRow, sqlx::Error> {
    let ts = now();
    let res = sqlx::query(
        "UPDATE tracks SET title = ?, duration_ms = ?, track_number = ?, disc_number = ?, \
         album_id = ?, file_format = ?, file_size = ?, bitrate = ?, sample_rate = ?, \
         channels = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&t.title)
    .bind(t.duration_ms)
    .bind(t.track_number)
    .bind(t.disc_number)
    .bind(t.album_id.hyphenated().to_string())
    .bind(&t.file_format)
    .bind(t.file_size)
    .bind(t.bitrate)
    .bind(t.sample_rate)
    .bind(t.channels)
    .bind(&ts)
    .bind(id.hyphenated())
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(sqlx::Error::RowNotFound);
    }
    get_track(pool, id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// Non-destructive diagnostic summary of an existing artist row and its linked catalog items.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateArtistMember {
    pub id: Hyphenated,
    pub name: String,
    pub album_count: i64,
    pub track_link_count: i64,
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateArtistGroup {
    pub normalized_name: String,
    pub canonical_id: Hyphenated,
    pub duplicates: Vec<DuplicateArtistMember>,
}

/// Inspect existing `artists` rows for duplicate normalized names without modifying database state.
#[allow(dead_code)]
pub async fn find_duplicate_artists(
    pool: &SqlitePool,
) -> Result<Vec<DuplicateArtistGroup>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, String, i64, i64)>(
        "SELECT a.id, a.name, \
                (SELECT COUNT(*) FROM albums al WHERE al.album_artist_id = a.id) AS album_count, \
                (SELECT COUNT(*) FROM track_artists ta WHERE ta.artist_id = a.id) AS track_link_count \
         FROM artists a \
         ORDER BY album_count DESC, track_link_count DESC, a.created_at ASC, a.id ASC",
    )
    .fetch_all(pool)
    .await?;

    let mut grouped: std::collections::BTreeMap<String, Vec<DuplicateArtistMember>> =
        std::collections::BTreeMap::new();
    for (id_str, name, album_count, track_link_count) in rows {
        if let Ok(id) = id_str.parse::<Hyphenated>() {
            let key = normalized_name_key(&name);
            grouped.entry(key).or_default().push(DuplicateArtistMember {
                id,
                name,
                album_count,
                track_link_count,
            });
        }
    }

    Ok(grouped
        .into_iter()
        .filter_map(|(normalized_name, duplicates)| {
            if duplicates.len() > 1 {
                let canonical_id = duplicates[0].id;
                Some(DuplicateArtistGroup {
                    normalized_name,
                    canonical_id,
                    duplicates,
                })
            } else {
                None
            }
        })
        .collect())
}

pub async fn delete_track(pool: &SqlitePool, id: &Uuid) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM track_artists WHERE track_id = ?")
        .bind(id.hyphenated())
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM track_genres WHERE track_id = ?")
        .bind(id.hyphenated())
        .execute(&mut *tx)
        .await?;
    let res = sqlx::query("DELETE FROM tracks WHERE id = ?")
        .bind(id.hyphenated())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(res.rows_affected() > 0)
}

// ---------- track-artist links ----------

pub async fn add_track_artist(
    pool: &SqlitePool,
    track_id: &Uuid,
    artist_id: &Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT OR IGNORE INTO track_artists (track_id, artist_id) VALUES (?, ?)")
        .bind(track_id.hyphenated())
        .bind(artist_id.hyphenated())
        .execute(pool)
        .await?;
    Ok(())
}

/// Replace all credited artist links for a refreshed track inside a single transaction.
pub async fn replace_track_artists(
    pool: &SqlitePool,
    track_id: &Uuid,
    artist_ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM track_artists WHERE track_id = ?")
        .bind(track_id.hyphenated())
        .execute(&mut *tx)
        .await?;
    for (pos, artist_id) in artist_ids.iter().enumerate() {
        sqlx::query(
            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, position) VALUES (?, ?, ?)",
        )
        .bind(track_id.hyphenated())
        .bind(artist_id.hyphenated())
        .bind(pos as i32)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn list_track_artists(
    pool: &SqlitePool,
    track_id: &Uuid,
) -> Result<Vec<ArtistRow>, sqlx::Error> {
    let cols_prefixed =
        "a.id, a.name, a.sort_name, a.biography, a.image_path, a.created_at, a.updated_at";
    let rows = sqlx::query_as::<_, ArtistRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {cols_prefixed} FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = ? ORDER BY ta.position ASC, a.name ASC"
    )))
    .bind(track_id.hyphenated())
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

// ---------- genres ----------

pub async fn list_genres(pool: &SqlitePool) -> Result<Vec<GenreRow>, sqlx::Error> {
    let rows = sqlx::query_as::<_, GenreRow>("SELECT id, name FROM genres ORDER BY name")
        .fetch_all(pool)
        .await?;
    Ok(rows)
}

pub async fn find_or_create_genre(pool: &SqlitePool, name: &str) -> Result<GenreRow, sqlx::Error> {
    let cleaned = crate::metadata::normalizer::normalize_display_text(name);
    let display_name = if cleaned.is_empty() {
        name.trim()
    } else {
        cleaned.as_str()
    };
    let key = normalized_name_key(display_name);
    if let Some(existing) = list_genres(pool)
        .await?
        .into_iter()
        .find(|g| normalized_name_key(&g.name) == key)
    {
        return Ok(existing);
    }
    let id = Uuid::new_v4().hyphenated().to_string();
    sqlx::query("INSERT OR IGNORE INTO genres (id, name) VALUES (?, ?)")
        .bind(&id)
        .bind(display_name)
        .execute(pool)
        .await?;
    let row = sqlx::query_as::<_, GenreRow>(
        "SELECT id, name FROM genres WHERE id = ? OR name = ? LIMIT 1",
    )
    .bind(&id)
    .bind(display_name)
    .fetch_one(pool)
    .await?;
    Ok(row)
}

pub async fn add_track_genre(
    pool: &SqlitePool,
    track_id: &Uuid,
    genre_id: &Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT OR IGNORE INTO track_genres (track_id, genre_id) VALUES (?, ?)")
        .bind(track_id.hyphenated())
        .bind(genre_id.hyphenated())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_track_genres(
    pool: &SqlitePool,
    track_id: &Uuid,
) -> Result<Vec<GenreRow>, sqlx::Error> {
    let rows = sqlx::query_as::<_, GenreRow>(
        "SELECT g.id, g.name FROM genres g JOIN track_genres tg ON tg.genre_id = g.id \
         WHERE tg.track_id = ? ORDER BY g.name",
    )
    .bind(track_id.hyphenated())
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

// ---------- revision ----------

pub async fn get_revision(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
    let r: i64 = sqlx::query_scalar("SELECT revision FROM library_revision WHERE id = 1")
        .fetch_one(pool)
        .await?;
    Ok(r)
}

pub async fn bump_revision(pool: &SqlitePool, last_scan: Option<&str>) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let ts = now();
    sqlx::query(
        "UPDATE library_revision SET revision = revision + 1, \
         last_scan = COALESCE(?, last_scan), last_update = ? WHERE id = 1",
    )
    .bind(last_scan)
    .bind(&ts)
    .execute(&mut *tx)
    .await?;
    let r: i64 = sqlx::query_scalar("SELECT revision FROM library_revision WHERE id = 1")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(r)
}

/// Update `last_scan` without advancing `revision` when a scan completes with zero catalog changes.
pub async fn record_scan_timestamp(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let ts = now();
    sqlx::query("UPDATE library_revision SET last_scan = ? WHERE id = 1")
        .bind(&ts)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------- scanner bulk snapshot & batched commits ----------

#[derive(Debug, Clone)]
pub struct ExistingTrackSummary {
    pub id: Hyphenated,
    pub album_id: Hyphenated,
    pub file_path: String,
    pub file_format: String,
    pub file_size: i64,
    pub file_mtime: i64,
    pub duration_ms: i64,
    pub content_fingerprint: Option<String>,
    pub is_available: bool,
}

#[derive(Debug, Clone)]
pub struct CatalogSnapshot {
    pub artists: Vec<ArtistRow>,
    pub albums: Vec<AlbumRow>,
    pub genres: Vec<GenreRow>,
}

pub async fn set_track_file_mtime(
    pool: &SqlitePool,
    id: &Uuid,
    file_mtime: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE tracks SET file_mtime = ? WHERE id = ?")
        .bind(file_mtime)
        .bind(id.hyphenated())
        .execute(pool)
        .await?;
    Ok(())
}

/// Ensure per-connection busy timeout when running scans on pools opened outside `connect_pool`.
pub async fn prepare_scan_connection(pool: &SqlitePool) {
    let _ = sqlx::query("PRAGMA busy_timeout = 10000")
        .execute(pool)
        .await;
}

/// Preload minimal track metadata keyed for fast in-memory delta, move, and deletion detection during scans.
pub async fn load_existing_tracks_summary(
    pool: &SqlitePool,
) -> Result<Vec<ExistingTrackSummary>, sqlx::Error> {
    let rows = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            String,
            i64,
            i64,
            i64,
            Option<String>,
            i64,
        ),
    >(
        "SELECT id, album_id, file_path, file_format, file_size, file_mtime, duration_ms, \
         content_fingerprint, is_available FROM tracks",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (
        id_str,
        album_id_str,
        file_path,
        file_format,
        file_size,
        file_mtime,
        duration_ms,
        content_fingerprint,
        is_avail_num,
    ) in rows
    {
        if let (Ok(id), Ok(album_id)) = (
            id_str.parse::<Hyphenated>(),
            album_id_str.parse::<Hyphenated>(),
        ) {
            out.push(ExistingTrackSummary {
                id,
                album_id,
                file_path,
                file_format,
                file_size,
                file_mtime,
                duration_ms,
                content_fingerprint,
                is_available: is_avail_num != 0,
            });
        }
    }
    Ok(out)
}

/// Preload artists (ordered so canonical populated rows win), albums, and genres once per non-empty scan.
pub async fn load_catalog_snapshot(pool: &SqlitePool) -> Result<CatalogSnapshot, sqlx::Error> {
    let artists = sqlx::query_as::<_, ArtistRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ARTIST_COLS} FROM artists a \
         ORDER BY (SELECT COUNT(*) FROM albums al WHERE al.album_artist_id = a.id) DESC, \
                  (SELECT COUNT(*) FROM track_artists ta WHERE ta.artist_id = a.id) DESC, \
                  a.created_at ASC, a.id ASC"
    )))
    .fetch_all(pool)
    .await?;
    let albums = sqlx::query_as::<_, AlbumRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ALBUM_COLS} FROM albums al \
         ORDER BY (SELECT COUNT(*) FROM tracks t WHERE t.album_id = al.id) DESC, \
                  al.created_at ASC, al.id ASC"
    )))
    .fetch_all(pool)
    .await?;
    let genres = sqlx::query_as::<_, GenreRow>("SELECT id, name FROM genres ORDER BY name")
        .fetch_all(pool)
        .await?;
    Ok(CatalogSnapshot {
        artists,
        albums,
        genres,
    })
}

#[derive(Debug, Clone)]
pub struct PreparedArtistInsert {
    pub id: Hyphenated,
    pub name: String,
    pub sort_name: String,
}

#[derive(Debug, Clone)]
pub struct PreparedAlbumInsert {
    pub id: Hyphenated,
    pub title: String,
    pub album_artist_id: Hyphenated,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub cover_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PreparedAlbumMetaUpdate {
    pub id: Hyphenated,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub cover_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PreparedGenreInsert {
    pub id: Hyphenated,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct PreparedTrackWrite {
    pub existing_id: Option<Hyphenated>,
    pub id: Hyphenated,
    pub album_id: Hyphenated,
    pub title: String,
    pub duration_ms: i64,
    pub track_number: i32,
    pub disc_number: i32,
    pub file_path: String,
    pub file_format: String,
    pub file_size: i64,
    pub file_mtime: i64,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub content_fingerprint: Option<String>,
    pub artist_ids: Vec<Hyphenated>,
    pub genre_ids: Vec<Hyphenated>,
}

#[derive(Debug, Clone)]
pub struct PreparedTrackMove {
    pub id: Hyphenated,
    pub new_path: String,
    pub new_format: String,
    pub file_size: i64,
    pub file_mtime: i64,
    pub content_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DeletedReconcileStats {
    pub tracks_removed: usize,
    pub albums_removed: usize,
    pub artists_removed: usize,
    pub playlists_updated: usize,
}

#[derive(Debug, Default)]
pub struct ScanBatch {
    pub new_artists: Vec<PreparedArtistInsert>,
    pub new_albums: Vec<PreparedAlbumInsert>,
    pub album_updates: Vec<PreparedAlbumMetaUpdate>,
    pub new_genres: Vec<PreparedGenreInsert>,
    pub tracks: Vec<PreparedTrackWrite>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BatchWriteStats {
    pub queries: usize,
    pub transactions: usize,
}

/// Commit an entire scan batch in a single SQLite transaction using chunked multi-row statements.
pub async fn apply_scan_batch(
    pool: &SqlitePool,
    batch: &ScanBatch,
) -> Result<BatchWriteStats, sqlx::Error> {
    if batch.new_artists.is_empty()
        && batch.new_albums.is_empty()
        && batch.album_updates.is_empty()
        && batch.new_genres.is_empty()
        && batch.tracks.is_empty()
    {
        return Ok(BatchWriteStats::default());
    }

    let ts = now();
    let mut queries = 0usize;
    let mut tx = pool.begin().await?;

    for chunk in batch.new_artists.chunks(200) {
        let mut qb: QueryBuilder<Sqlite> =
            QueryBuilder::new("INSERT INTO artists (id, name, sort_name, created_at, updated_at) ");
        qb.push_values(chunk, |mut b, a| {
            b.push_bind(a.id.to_string())
                .push_bind(&a.name)
                .push_bind(&a.sort_name)
                .push_bind(&ts)
                .push_bind(&ts);
        });
        qb.build().execute(&mut *tx).await?;
        queries += 1;
    }

    for chunk in batch.new_albums.chunks(150) {
        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
            "INSERT INTO albums (id, title, album_artist_id, release_date, year, cover_path, created_at, updated_at) ",
        );
        qb.push_values(chunk, |mut b, al| {
            b.push_bind(al.id.to_string())
                .push_bind(&al.title)
                .push_bind(al.album_artist_id.to_string())
                .push_bind(&al.release_date)
                .push_bind(al.year)
                .push_bind(&al.cover_path)
                .push_bind(&ts)
                .push_bind(&ts);
        });
        qb.build().execute(&mut *tx).await?;
        queries += 1;
    }

    for upd in &batch.album_updates {
        sqlx::query(
            "UPDATE albums SET \
             release_date = COALESCE(?, release_date), \
             year = COALESCE(?, year), \
             cover_path = COALESCE(?, cover_path), \
             updated_at = ? WHERE id = ?",
        )
        .bind(&upd.release_date)
        .bind(upd.year)
        .bind(&upd.cover_path)
        .bind(&ts)
        .bind(upd.id.to_string())
        .execute(&mut *tx)
        .await?;
        queries += 1;
    }

    for chunk in batch.new_genres.chunks(400) {
        let mut qb: QueryBuilder<Sqlite> =
            QueryBuilder::new("INSERT OR IGNORE INTO genres (id, name) ");
        qb.push_values(chunk, |mut b, g| {
            b.push_bind(g.id.to_string()).push_bind(&g.name);
        });
        qb.build().execute(&mut *tx).await?;
        queries += 1;
    }

    let new_tracks: Vec<&PreparedTrackWrite> = batch
        .tracks
        .iter()
        .filter(|t| t.existing_id.is_none())
        .collect();
    for chunk in new_tracks.chunks(120) {
        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
            "INSERT INTO tracks (id, title, duration_ms, track_number, disc_number, album_id, \
             file_path, file_format, file_size, file_mtime, bitrate, sample_rate, channels, \
             content_fingerprint, is_available, created_at, updated_at) ",
        );
        qb.push_values(chunk, |mut b, t| {
            b.push_bind(t.id.to_string())
                .push_bind(&t.title)
                .push_bind(t.duration_ms)
                .push_bind(t.track_number)
                .push_bind(t.disc_number)
                .push_bind(t.album_id.to_string())
                .push_bind(&t.file_path)
                .push_bind(&t.file_format)
                .push_bind(t.file_size)
                .push_bind(t.file_mtime)
                .push_bind(t.bitrate)
                .push_bind(t.sample_rate)
                .push_bind(t.channels)
                .push_bind(&t.content_fingerprint)
                .push_bind(1i64)
                .push_bind(&ts)
                .push_bind(&ts);
        });
        qb.build().execute(&mut *tx).await?;
    }

    let updated_ids: Vec<String> = batch
        .tracks
        .iter()
        .filter_map(|t| t.existing_id.map(|id| id.to_string()))
        .collect();
    for t in batch.tracks.iter().filter(|t| t.existing_id.is_some()) {
        sqlx::query(
            "UPDATE tracks SET title = ?, duration_ms = ?, track_number = ?, disc_number = ?, \
             album_id = ?, file_format = ?, file_size = ?, file_mtime = ?, bitrate = ?, \
             sample_rate = ?, channels = ?, content_fingerprint = COALESCE(?, content_fingerprint), \
             is_available = 1, updated_at = ? WHERE id = ?",
        )
        .bind(&t.title)
        .bind(t.duration_ms)
        .bind(t.track_number)
        .bind(t.disc_number)
        .bind(t.album_id.to_string())
        .bind(&t.file_format)
        .bind(t.file_size)
        .bind(t.file_mtime)
        .bind(t.bitrate)
        .bind(t.sample_rate)
        .bind(t.channels)
        .bind(&t.content_fingerprint)
        .bind(&ts)
        .bind(t.id.to_string())
        .execute(&mut *tx)
        .await?;
    }

    for chunk in updated_ids.chunks(500) {
        let mut qb_a: QueryBuilder<Sqlite> =
            QueryBuilder::new("DELETE FROM track_artists WHERE track_id IN (");
        {
            let mut sep = qb_a.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
        }
        qb_a.push(")");
        qb_a.build().execute(&mut *tx).await?;

        let mut qb_g: QueryBuilder<Sqlite> =
            QueryBuilder::new("DELETE FROM track_genres WHERE track_id IN (");
        {
            let mut sep = qb_g.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
        }
        qb_g.push(")");
        qb_g.build().execute(&mut *tx).await?;
    }

    let mut artist_links: Vec<(String, String, i32)> = Vec::new();
    let mut genre_links: Vec<(String, String)> = Vec::new();
    for t in &batch.tracks {
        let tid = t.id.to_string();
        for (pos, aid) in t.artist_ids.iter().enumerate() {
            artist_links.push((tid.clone(), aid.to_string(), pos as i32));
        }
        for gid in &t.genre_ids {
            genre_links.push((tid.clone(), gid.to_string()));
        }
    }

    for chunk in artist_links.chunks(400) {
        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, position) ",
        );
        qb.push_values(chunk, |mut b, (tid, aid, pos)| {
            b.push_bind(tid).push_bind(aid).push_bind(*pos);
        });
        qb.build().execute(&mut *tx).await?;
        queries += 1;
    }

    for chunk in genre_links.chunks(500) {
        let mut qb: QueryBuilder<Sqlite> =
            QueryBuilder::new("INSERT OR IGNORE INTO track_genres (track_id, genre_id) ");
        qb.push_values(chunk, |mut b, (tid, gid)| {
            b.push_bind(tid).push_bind(gid);
        });
        qb.build().execute(&mut *tx).await?;
        queries += 1;
    }

    // Count track inserts/updates and delete cleanup queries accurately
    queries += new_tracks.chunks(120).len();
    queries += batch
        .tracks
        .iter()
        .filter(|t| t.existing_id.is_some())
        .count();
    queries += updated_ids.chunks(500).len() * 2;

    tx.commit().await?;
    Ok(BatchWriteStats {
        queries,
        transactions: 1,
    })
}

/// Updates file path and metadata stat attributes for moved/renamed tracks while preserving track IDs and playlist links.
pub async fn apply_track_moves(
    pool: &SqlitePool,
    moves: &[PreparedTrackMove],
) -> Result<usize, sqlx::Error> {
    if moves.is_empty() {
        return Ok(0);
    }
    let ts = now();
    let mut tx = pool.begin().await?;
    let mut updated = 0usize;
    for mv in moves {
        let res = sqlx::query(
            "UPDATE tracks SET file_path = ?, file_format = ?, file_size = ?, file_mtime = ?, \
             content_fingerprint = COALESCE(?, content_fingerprint), is_available = 1, updated_at = ? \
             WHERE id = ?",
        )
        .bind(&mv.new_path)
        .bind(&mv.new_format)
        .bind(mv.file_size)
        .bind(mv.file_mtime)
        .bind(&mv.content_fingerprint)
        .bind(&ts)
        .bind(mv.id.to_string())
        .execute(&mut *tx)
        .await?;
        updated += res.rows_affected() as usize;
    }
    tx.commit().await?;
    Ok(updated)
}

/// Safely snapshots metadata into any referencing `playlist_tracks` rows (marking them unavailable
/// without deleting user playlists or device settings), removes missing tracks, and prunes orphaned
/// empty albums and artists.
pub async fn reconcile_deleted_tracks(
    pool: &SqlitePool,
    track_ids: &[Hyphenated],
) -> Result<DeletedReconcileStats, sqlx::Error> {
    if track_ids.is_empty() {
        return Ok(DeletedReconcileStats::default());
    }

    let mut tx = pool.begin().await?;
    let mut stats = DeletedReconcileStats::default();
    let mut affected_album_ids: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut affected_artist_ids: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    for tid in track_ids {
        let tid_str = tid.to_string();
        let meta = sqlx::query_as::<_, (String, String, Option<String>, Option<String>)>(
            "SELECT t.title, t.album_id, al.title, al.album_artist_id \
             FROM tracks t LEFT JOIN albums al ON al.id = t.album_id WHERE t.id = ?",
        )
        .bind(&tid_str)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some((title, album_id, album_title, album_artist_id)) = meta {
            affected_album_ids.insert(album_id);
            if let Some(aa_id) = album_artist_id {
                affected_artist_ids.insert(aa_id);
            }
            let artist_pairs = sqlx::query_as::<_, (String, String)>(
                "SELECT a.id, a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
                 WHERE ta.track_id = ? ORDER BY ta.position ASC, a.name ASC",
            )
            .bind(&tid_str)
            .fetch_all(&mut *tx)
            .await?;
            for (aid, _) in &artist_pairs {
                affected_artist_ids.insert(aid.clone());
            }
            let joined_artist = if artist_pairs.is_empty() {
                None
            } else {
                Some(
                    artist_pairs
                        .into_iter()
                        .map(|(_, n)| n)
                        .collect::<Vec<_>>()
                        .join(", "),
                )
            };

            let ts = now();
            let _ = sqlx::query(
                "UPDATE playlists SET revision = revision + 1, updated_at = ? \
                 WHERE id IN (SELECT DISTINCT playlist_id FROM playlist_tracks WHERE track_id = ?)",
            )
            .bind(&ts)
            .bind(&tid_str)
            .execute(&mut *tx)
            .await?;

            let res_pl = sqlx::query(
                "UPDATE playlist_tracks \
                 SET fallback_title = COALESCE(fallback_title, ?), \
                     fallback_artist = COALESCE(fallback_artist, ?), \
                     fallback_album = COALESCE(fallback_album, ?), \
                     is_available = 0, \
                     track_id = NULL \
                 WHERE track_id = ?",
            )
            .bind(&title)
            .bind(joined_artist)
            .bind(album_title)
            .bind(&tid_str)
            .execute(&mut *tx)
            .await?;
            stats.playlists_updated += res_pl.rows_affected() as usize;
        }
    }

    let id_strings: Vec<String> = track_ids.iter().map(|id| id.to_string()).collect();
    for chunk in id_strings.chunks(400) {
        let placeholders = vec!["?"; chunk.len()].join(", ");

        let del_ta = sqlx::AssertSqlSafe(format!(
            "DELETE FROM track_artists WHERE track_id IN ({placeholders})"
        ));
        let mut q_ta = sqlx::query(del_ta);
        for id in chunk {
            q_ta = q_ta.bind(id);
        }
        q_ta.execute(&mut *tx).await?;

        let del_tg = sqlx::AssertSqlSafe(format!(
            "DELETE FROM track_genres WHERE track_id IN ({placeholders})"
        ));
        let mut q_tg = sqlx::query(del_tg);
        for id in chunk {
            q_tg = q_tg.bind(id);
        }
        q_tg.execute(&mut *tx).await?;

        let del_tr =
            sqlx::AssertSqlSafe(format!("DELETE FROM tracks WHERE id IN ({placeholders})"));
        let mut q_tr = sqlx::query(del_tr);
        for id in chunk {
            q_tr = q_tr.bind(id);
        }
        stats.tracks_removed += q_tr.execute(&mut *tx).await?.rows_affected() as usize;
    }

    let (albums_removed, artists_removed) =
        prune_orphaned_scoped_entities(&mut tx, &affected_album_ids, &affected_artist_ids).await?;
    stats.albums_removed = albums_removed;
    stats.artists_removed = artists_removed;

    tx.commit().await?;
    Ok(stats)
}

/// Removes only those albums and artists in the affected scope that now have zero remaining tracks or credits.
pub async fn prune_orphaned_scoped_entities(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    album_ids: &std::collections::HashSet<String>,
    artist_ids: &std::collections::HashSet<String>,
) -> Result<(usize, usize), sqlx::Error> {
    let mut albums_removed = 0usize;
    if !album_ids.is_empty() {
        let al_list: Vec<&String> = album_ids.iter().collect();
        for chunk in al_list.chunks(400) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = sqlx::AssertSqlSafe(format!(
                "DELETE FROM albums WHERE id IN ({placeholders}) \
                 AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = albums.id)"
            ));
            let mut q = sqlx::query(sql);
            for id in chunk {
                q = q.bind(*id);
            }
            albums_removed += q.execute(&mut **tx).await?.rows_affected() as usize;
        }
    }

    let mut artists_removed = 0usize;
    if !artist_ids.is_empty() {
        let ar_list: Vec<&String> = artist_ids.iter().collect();
        for chunk in ar_list.chunks(400) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = sqlx::AssertSqlSafe(format!(
                "DELETE FROM artists WHERE id IN ({placeholders}) \
                 AND NOT EXISTS (SELECT 1 FROM albums al WHERE al.album_artist_id = artists.id) \
                 AND NOT EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = artists.id)"
            ));
            let mut q = sqlx::query(sql);
            for id in chunk {
                q = q.bind(*id);
            }
            artists_removed += q.execute(&mut **tx).await?.rows_affected() as usize;
        }
    }
    Ok((albums_removed, artists_removed))
}

pub async fn backfill_track_fingerprint(
    pool: &SqlitePool,
    track_id: &Hyphenated,
    fingerprint: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE tracks SET content_fingerprint = ? WHERE id = ? AND content_fingerprint IS NULL",
    )
    .bind(fingerprint)
    .bind(track_id.to_string())
    .execute(pool)
    .await?;
    Ok(())
}

// ---------- playlists (preserved across catalog reconciliation) ----------

#[derive(Debug, Clone, serde::Serialize)]
pub struct PlaylistRow {
    pub id: Hyphenated,
    pub name: String,
    pub description: Option<String>,
    pub artwork_path: Option<String>,
    pub revision: i64,
    pub track_count: i64,
    pub has_artwork: bool,
    pub artwork_updated_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow> for PlaylistRow {
    fn from_row(row: &'r sqlx::sqlite::SqliteRow) -> Result<Self, sqlx::Error> {
        let id: Hyphenated = row.try_get("id")?;
        let raw_art: Option<String> = row.try_get("artwork_path")?;
        let has_artwork = raw_art.as_deref().is_some_and(|s| !s.trim().is_empty());
        let artwork_path = has_artwork.then(|| format!("/api/v1/playlists/{}/artwork", id));
        Ok(Self {
            id,
            name: row.try_get("name")?,
            description: row.try_get("description")?,
            artwork_path,
            revision: row.try_get::<i64, _>("revision").unwrap_or(1),
            track_count: row.try_get::<i64, _>("track_count").unwrap_or(0),
            has_artwork,
            artwork_updated_at: row
                .try_get::<Option<String>, _>("artwork_updated_at")
                .unwrap_or(None),
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PlaylistDetailRow {
    #[serde(flatten)]
    pub playlist: PlaylistRow,
    pub tracks: Vec<PlaylistTrackRow>,
}

#[derive(Debug)]
pub enum PlaylistMutationError {
    NotFound(&'static str),
    Validation(String),
    DuplicateTrack { current_revision: i64 },
    Conflict { current_revision: i64 },
    Database(sqlx::Error),
}

impl From<sqlx::Error> for PlaylistMutationError {
    fn from(err: sqlx::Error) -> Self {
        match err {
            sqlx::Error::RowNotFound => Self::NotFound("record not found"),
            other => Self::Database(other),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PlaylistTrackRow {
    pub id: Hyphenated,
    pub playlist_id: Hyphenated,
    pub track_id: Option<Hyphenated>,
    pub position: i32,
    pub fallback_title: Option<String>,
    pub fallback_artist: Option<String>,
    pub fallback_album: Option<String>,
    pub is_available: bool,
    pub added_at: String,
}

impl<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow> for PlaylistTrackRow {
    fn from_row(row: &'r sqlx::sqlite::SqliteRow) -> Result<Self, sqlx::Error> {
        let avail = row.try_get::<i64, _>("is_available").map(|v| v != 0)?;
        Ok(Self {
            id: row.try_get("id")?,
            playlist_id: row.try_get("playlist_id")?,
            track_id: row.try_get("track_id")?,
            position: row.try_get("position")?,
            fallback_title: row.try_get("fallback_title")?,
            fallback_artist: row.try_get("fallback_artist")?,
            fallback_album: row.try_get("fallback_album")?,
            is_available: avail,
            added_at: row.try_get("added_at")?,
        })
    }
}

pub async fn list_playlists(pool: &SqlitePool) -> Result<Vec<PlaylistRow>, sqlx::Error> {
    sqlx::query_as::<_, PlaylistRow>(
        "SELECT p.id, p.name, p.description, p.artwork_path, p.revision, p.artwork_updated_at, \
         p.created_at, p.updated_at, COUNT(pt.id) AS track_count \
         FROM playlists p \
         LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id \
         GROUP BY p.id \
         ORDER BY p.updated_at DESC, p.created_at DESC",
    )
    .fetch_all(pool)
    .await
}

pub async fn get_playlist(
    pool: &SqlitePool,
    playlist_id: &Uuid,
) -> Result<Option<PlaylistRow>, sqlx::Error> {
    sqlx::query_as::<_, PlaylistRow>(
        "SELECT p.id, p.name, p.description, p.artwork_path, p.revision, p.artwork_updated_at, \
         p.created_at, p.updated_at, COUNT(pt.id) AS track_count \
         FROM playlists p \
         LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id \
         WHERE p.id = ? \
         GROUP BY p.id",
    )
    .bind(playlist_id.hyphenated().to_string())
    .fetch_optional(pool)
    .await
}

pub async fn get_playlist_artwork_key(
    pool: &SqlitePool,
    playlist_id: &Uuid,
) -> Result<Option<String>, sqlx::Error> {
    let exists: Option<(Option<String>,)> =
        sqlx::query_as("SELECT artwork_path FROM playlists WHERE id = ?")
            .bind(playlist_id.hyphenated().to_string())
            .fetch_optional(pool)
            .await?;
    Ok(exists.and_then(|(p,)| p).filter(|s| !s.trim().is_empty()))
}

pub async fn get_playlist_detail(
    pool: &SqlitePool,
    playlist_id: &Uuid,
) -> Result<Option<PlaylistDetailRow>, sqlx::Error> {
    let Some(playlist) = get_playlist(pool, playlist_id).await? else {
        return Ok(None);
    };
    let tracks = list_playlist_tracks(pool, playlist_id).await?;
    Ok(Some(PlaylistDetailRow { playlist, tracks }))
}

async fn check_playlist_revision_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    playlist_id: &str,
    expected_revision: Option<i64>,
) -> Result<i64, PlaylistMutationError> {
    let cur_rev: Option<i64> = sqlx::query_scalar("SELECT revision FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_optional(&mut **tx)
        .await?;
    let cur_rev = cur_rev.ok_or(PlaylistMutationError::NotFound("playlist not found"))?;
    if let Some(exp) = expected_revision {
        if exp != cur_rev {
            return Err(PlaylistMutationError::Conflict {
                current_revision: cur_rev,
            });
        }
    }
    Ok(cur_rev)
}

pub async fn create_playlist(
    pool: &SqlitePool,
    name: &str,
    description: Option<&str>,
) -> Result<PlaylistRow, sqlx::Error> {
    let id = Uuid::new_v4().hyphenated();
    let ts = now();
    sqlx::query(
        "INSERT INTO playlists (id, name, description, revision, created_at, updated_at) \
         VALUES (?, ?, ?, 1, ?, ?)",
    )
    .bind(id.to_string())
    .bind(name.trim())
    .bind(description)
    .bind(&ts)
    .bind(&ts)
    .execute(pool)
    .await?;
    get_playlist(pool, &id.into_uuid())
        .await?
        .ok_or(sqlx::Error::RowNotFound)
}

pub async fn rename_playlist(
    pool: &SqlitePool,
    playlist_id: &Uuid,
    name: &str,
    description: Option<&str>,
    expected_revision: Option<i64>,
) -> Result<PlaylistRow, PlaylistMutationError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 {
        return Err(PlaylistMutationError::Validation(
            "playlist name must be between 1 and 120 characters".into(),
        ));
    }
    let pid = playlist_id.hyphenated().to_string();
    let ts = now();
    let mut tx = pool.begin().await?;
    let _ = check_playlist_revision_tx(&mut tx, &pid, expected_revision).await?;
    sqlx::query(
        "UPDATE playlists SET name = ?, description = COALESCE(?, description), \
         revision = revision + 1, updated_at = ? WHERE id = ?",
    )
    .bind(trimmed)
    .bind(description)
    .bind(&ts)
    .bind(&pid)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_playlist(pool, playlist_id)
        .await?
        .ok_or(PlaylistMutationError::NotFound("playlist not found"))
}

/// Deletes a playlist and its tracks, returning `Some(old_artwork_key)` if it existed.
pub async fn delete_playlist(
    pool: &SqlitePool,
    playlist_id: &Uuid,
) -> Result<Option<Option<String>>, sqlx::Error> {
    let pid = playlist_id.hyphenated().to_string();
    let mut tx = pool.begin().await?;
    let existing: Option<(Option<String>,)> =
        sqlx::query_as("SELECT artwork_path FROM playlists WHERE id = ?")
            .bind(&pid)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((art_key,)) = existing else {
        return Ok(None);
    };
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(&pid)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM playlists WHERE id = ?")
        .bind(&pid)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(art_key))
}

pub async fn set_playlist_artwork(
    pool: &SqlitePool,
    playlist_id: &Uuid,
    relative_key: &str,
    expected_revision: Option<i64>,
) -> Result<(PlaylistRow, Option<String>), PlaylistMutationError> {
    let pid = playlist_id.hyphenated().to_string();
    let ts = now();
    let mut tx = pool.begin().await?;
    let _ = check_playlist_revision_tx(&mut tx, &pid, expected_revision).await?;
    let prev: Option<String> =
        sqlx::query_scalar("SELECT artwork_path FROM playlists WHERE id = ?")
            .bind(&pid)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
    sqlx::query(
        "UPDATE playlists SET artwork_path = ?, artwork_updated_at = ?, \
         revision = revision + 1, updated_at = ? WHERE id = ?",
    )
    .bind(relative_key)
    .bind(&ts)
    .bind(&ts)
    .bind(&pid)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let updated = get_playlist(pool, playlist_id)
        .await?
        .ok_or(PlaylistMutationError::NotFound("playlist not found"))?;
    Ok((updated, prev))
}

pub async fn list_playlist_tracks(
    pool: &SqlitePool,
    playlist_id: &Uuid,
) -> Result<Vec<PlaylistTrackRow>, sqlx::Error> {
    sqlx::query_as::<_, PlaylistTrackRow>(
        "SELECT id, playlist_id, track_id, position, fallback_title, fallback_artist, fallback_album, \
         is_available, added_at FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, added_at ASC",
    )
    .bind(playlist_id.hyphenated().to_string())
    .fetch_all(pool)
    .await
}

pub async fn add_track_to_playlist(
    pool: &SqlitePool,
    playlist_id: &Uuid,
    track_id: &Uuid,
) -> Result<PlaylistTrackRow, sqlx::Error> {
    add_track_to_playlist_checked(pool, playlist_id, track_id, None)
        .await
        .map_err(|e| match e {
            PlaylistMutationError::Database(db) => db,
            PlaylistMutationError::NotFound(_) => sqlx::Error::RowNotFound,
            other => sqlx::Error::Protocol(format!("{:?}", other)),
        })
}

pub async fn add_track_to_playlist_checked(
    pool: &SqlitePool,
    playlist_id: &Uuid,
    track_id: &Uuid,
    expected_revision: Option<i64>,
) -> Result<PlaylistTrackRow, PlaylistMutationError> {
    let pid = playlist_id.hyphenated().to_string();
    let tid = track_id.hyphenated().to_string();
    let entry_id = Uuid::new_v4().hyphenated();
    let ts = now();

    let mut tx = pool.begin().await?;
    let cur_rev = check_playlist_revision_tx(&mut tx, &pid, expected_revision).await?;

    let dup_exists: Option<String> = sqlx::query_scalar(
        "SELECT id FROM playlist_tracks WHERE playlist_id = ? AND track_id = ? LIMIT 1",
    )
    .bind(&pid)
    .bind(&tid)
    .fetch_optional(&mut *tx)
    .await?;
    if dup_exists.is_some() {
        return Err(PlaylistMutationError::DuplicateTrack {
            current_revision: cur_rev,
        });
    }

    let meta = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT t.title, al.title FROM tracks t LEFT JOIN albums al ON al.id = t.album_id WHERE t.id = ?",
    )
    .bind(&tid)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(PlaylistMutationError::NotFound("track not found"))?;

    let artist_names = sqlx::query_scalar::<_, String>(
        "SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = ? ORDER BY ta.position ASC, a.name ASC",
    )
    .bind(&tid)
    .fetch_all(&mut *tx)
    .await?;
    let joined_artist = (!artist_names.is_empty()).then(|| artist_names.join(", "));

    let next_pos: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_tracks WHERE playlist_id = ?",
    )
    .bind(&pid)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO playlist_tracks \
         (id, playlist_id, track_id, position, fallback_title, fallback_artist, fallback_album, is_available, added_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?)",
    )
    .bind(entry_id.to_string())
    .bind(&pid)
    .bind(&tid)
    .bind(next_pos as i32)
    .bind(&meta.0)
    .bind(joined_artist)
    .bind(&meta.1)
    .bind(&ts)
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE playlists SET revision = revision + 1, updated_at = ? WHERE id = ?")
        .bind(&ts)
        .bind(&pid)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;

    Ok(sqlx::query_as::<_, PlaylistTrackRow>(
        "SELECT id, playlist_id, track_id, position, fallback_title, fallback_artist, fallback_album, \
         is_available, added_at FROM playlist_tracks WHERE id = ?",
    )
    .bind(entry_id.to_string())
    .fetch_one(pool)
    .await?)
}

pub async fn remove_playlist_track(
    pool: &SqlitePool,
    playlist_id: &Uuid,
    entry_id: &Uuid,
    expected_revision: Option<i64>,
) -> Result<PlaylistDetailRow, PlaylistMutationError> {
    let pid = playlist_id.hyphenated().to_string();
    let eid = entry_id.hyphenated().to_string();
    let ts = now();

    let mut tx = pool.begin().await?;
    let _ = check_playlist_revision_tx(&mut tx, &pid, expected_revision).await?;
    let res = sqlx::query("DELETE FROM playlist_tracks WHERE id = ? AND playlist_id = ?")
        .bind(&eid)
        .bind(&pid)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() == 0 {
        return Err(PlaylistMutationError::NotFound(
            "playlist track entry not found",
        ));
    }

    let remaining_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC, added_at ASC",
    )
    .bind(&pid)
    .fetch_all(&mut *tx)
    .await?;
    for (idx, row_id) in remaining_ids.into_iter().enumerate() {
        sqlx::query("UPDATE playlist_tracks SET position = ? WHERE id = ?")
            .bind(idx as i32)
            .bind(&row_id)
            .execute(&mut *tx)
            .await?;
    }

    sqlx::query("UPDATE playlists SET revision = revision + 1, updated_at = ? WHERE id = ?")
        .bind(&ts)
        .bind(&pid)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    get_playlist_detail(pool, playlist_id)
        .await?
        .ok_or(PlaylistMutationError::NotFound("playlist not found"))
}

pub async fn reorder_playlist_tracks(
    pool: &SqlitePool,
    playlist_id: &Uuid,
    ordered_entry_ids: &[Uuid],
    expected_revision: Option<i64>,
) -> Result<PlaylistDetailRow, PlaylistMutationError> {
    let pid = playlist_id.hyphenated().to_string();
    let ts = now();

    let mut tx = pool.begin().await?;
    let _ = check_playlist_revision_tx(&mut tx, &pid, expected_revision).await?;

    let existing_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(&pid)
    .fetch_all(&mut *tx)
    .await?;
    let existing_set: std::collections::HashSet<String> = existing_ids.into_iter().collect();
    if ordered_entry_ids.len() != existing_set.len() {
        return Err(PlaylistMutationError::Validation(
            "ordered_entry_ids must include every track entry in the playlist".into(),
        ));
    }
    let mut seen = std::collections::HashSet::with_capacity(ordered_entry_ids.len());
    for eid in ordered_entry_ids {
        let s = eid.hyphenated().to_string();
        if !existing_set.contains(&s) || !seen.insert(s) {
            return Err(PlaylistMutationError::Validation(
                "ordered_entry_ids contains duplicate or invalid entry id".into(),
            ));
        }
    }

    for (idx, eid) in ordered_entry_ids.iter().enumerate() {
        sqlx::query("UPDATE playlist_tracks SET position = ? WHERE id = ? AND playlist_id = ?")
            .bind(idx as i32)
            .bind(eid.hyphenated().to_string())
            .bind(&pid)
            .execute(&mut *tx)
            .await?;
    }

    sqlx::query("UPDATE playlists SET revision = revision + 1, updated_at = ? WHERE id = ?")
        .bind(&ts)
        .bind(&pid)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    get_playlist_detail(pool, playlist_id)
        .await?
        .ok_or(PlaylistMutationError::NotFound("playlist not found"))
}

pub async fn get_library_status(
    pool: &SqlitePool,
) -> Result<(i64, Option<String>, Option<String>), sqlx::Error> {
    let (rev, last_scan, last_update): (i64, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT revision, last_scan, last_update FROM library_revision WHERE id = 1",
    )
    .fetch_one(pool)
    .await?;
    Ok((rev, last_scan, last_update))
}

// ---------- lookups ----------

pub async fn list_tracks_by_album(
    pool: &SqlitePool,
    album_id: &Uuid,
) -> Result<Vec<TrackRow>, sqlx::Error> {
    let rows = sqlx::query_as::<_, TrackRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM tracks WHERE album_id = ? ORDER BY disc_number, track_number",
        TRACK_COLS
    )))
    .bind(album_id.hyphenated())
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Folds uppercase Cyrillic letters in `expr` to lowercase inside the SQL,
/// so `LIKE` matching is case-insensitive for Cyrillic as well (SQLite's
/// built-in LIKE only folds Latin).
fn sql_fold(expr: &str) -> String {
    const CYRILLIC_CASE: [(char, char); 32] = [
        ('А', 'а'),
        ('Б', 'б'),
        ('В', 'в'),
        ('Г', 'г'),
        ('Д', 'д'),
        ('Е', 'е'),
        ('Ж', 'ж'),
        ('З', 'з'),
        ('И', 'и'),
        ('Й', 'й'),
        ('К', 'к'),
        ('Л', 'л'),
        ('М', 'м'),
        ('Н', 'н'),
        ('О', 'о'),
        ('П', 'п'),
        ('Р', 'р'),
        ('С', 'с'),
        ('Т', 'т'),
        ('У', 'у'),
        ('Ф', 'ф'),
        ('Х', 'х'),
        ('Ц', 'ц'),
        ('Ч', 'ч'),
        ('Ш', 'ш'),
        ('Щ', 'щ'),
        ('Ъ', 'ъ'),
        ('Ы', 'ы'),
        ('Ь', 'ь'),
        ('Э', 'э'),
        ('Ю', 'ю'),
        ('Я', 'я'),
    ];
    let mut out = expr.to_string();
    for (upper, lower) in CYRILLIC_CASE {
        out = format!("REPLACE({}, '{}', '{}')", out, upper, lower);
    }
    out
}

pub const SERVER_META_CONFIGURED_MUSIC_DIR: &str = "configured_music_dir";
pub const SERVER_META_INDEXED_MUSIC_DIR: &str = "indexed_music_dir";

pub async fn get_server_metadata(
    pool: &SqlitePool,
    key: &str,
) -> Result<Option<String>, sqlx::Error> {
    let val =
        sqlx::query_scalar::<_, String>("SELECT value FROM server_metadata WHERE key = ? LIMIT 1")
            .bind(key)
            .fetch_optional(pool)
            .await?;
    Ok(val.filter(|s| !s.trim().is_empty()))
}

pub async fn set_server_metadata(
    pool: &SqlitePool,
    key: &str,
    value: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO server_metadata (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------- transactional track metadata editor (Task 8) ----------

#[derive(Debug, Clone)]
pub struct TrackMetadataUpdateParams {
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub year: Option<i32>,
    pub genre: Option<String>,
    pub updated_file_size: Option<i64>,
    pub updated_file_mtime: Option<i64>,
    pub updated_fingerprint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TrackMetadataDbResult {
    pub track: TrackRow,
    pub artists: Vec<ArtistRow>,
    pub genres: Vec<String>,
    pub changed_fields: Vec<String>,
}

async fn find_or_create_artist_in_tx(
    conn: &mut sqlx::SqliteConnection,
    name: &str,
    ts: &str,
) -> Result<ArtistRow, sqlx::Error> {
    let cleaned = crate::metadata::normalizer::normalize_display_text(name);
    let display_name = if cleaned.is_empty() {
        name.trim()
    } else {
        cleaned.as_str()
    };
    let norm = normalized_name_key(display_name);

    let sql_match = sqlx::query_as::<_, ArtistRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ARTIST_COLS} FROM artists WHERE {} = ? \
         ORDER BY (SELECT COUNT(*) FROM albums a WHERE a.album_artist_id = artists.id) DESC, \
                  (SELECT COUNT(*) FROM track_artists ta WHERE ta.artist_id = artists.id) DESC, \
                  created_at ASC, id ASC LIMIT 1",
        sql_fold("LOWER(TRIM(name))")
    )))
    .bind(&norm)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(row) = sql_match {
        return Ok(row);
    }

    let id = Uuid::new_v4().hyphenated().to_string();
    sqlx::query(
        "INSERT INTO artists (id, name, sort_name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(display_name)
    .bind(display_name)
    .bind(ts)
    .bind(ts)
    .execute(&mut *conn)
    .await?;
    sqlx::query_as::<_, ArtistRow>(by_id("artists", ARTIST_COLS))
        .bind(&id)
        .fetch_one(&mut *conn)
        .await
}

async fn find_or_create_album_in_tx(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    album_artist_id: &Hyphenated,
    year: Option<i32>,
    cover_path: Option<&str>,
    ts: &str,
) -> Result<AlbumRow, sqlx::Error> {
    let cleaned = crate::metadata::normalizer::normalize_display_text(title);
    let display_title = if cleaned.is_empty() {
        "Unknown Album"
    } else {
        cleaned.as_str()
    };
    let norm = normalized_name_key(display_title);

    let existing = sqlx::query_as::<_, AlbumRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ALBUM_COLS} FROM albums WHERE {} = ? AND album_artist_id = ? \
         ORDER BY (SELECT COUNT(*) FROM tracks t WHERE t.album_id = albums.id) DESC, \
                  created_at ASC, id ASC LIMIT 1",
        sql_fold("LOWER(TRIM(title))")
    )))
    .bind(&norm)
    .bind(album_artist_id.to_string())
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(row) = existing {
        if row.year != year {
            let rel = year.map(|y| y.to_string());
            sqlx::query(
                "UPDATE albums SET year = ?, release_date = ?, updated_at = ? WHERE id = ?",
            )
            .bind(year)
            .bind(rel)
            .bind(ts)
            .bind(row.id.to_string())
            .execute(&mut *conn)
            .await?;
        }
        return sqlx::query_as::<_, AlbumRow>(by_id("albums", ALBUM_COLS))
            .bind(row.id)
            .fetch_one(&mut *conn)
            .await;
    }

    let id = Uuid::new_v4().hyphenated().to_string();
    let rel = year.map(|y| y.to_string());
    sqlx::query(
        "INSERT INTO albums (id, title, release_date, year, album_artist_id, cover_path, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(display_title)
    .bind(rel)
    .bind(year)
    .bind(album_artist_id.to_string())
    .bind(cover_path)
    .bind(ts)
    .bind(ts)
    .execute(&mut *conn)
    .await?;
    sqlx::query_as::<_, AlbumRow>(by_id("albums", ALBUM_COLS))
        .bind(&id)
        .fetch_one(&mut *conn)
        .await
}

async fn find_or_create_genre_in_tx(
    conn: &mut sqlx::SqliteConnection,
    name: &str,
) -> Result<GenreRow, sqlx::Error> {
    let cleaned = crate::metadata::normalizer::normalize_display_text(name);
    let display = if cleaned.is_empty() {
        name.trim()
    } else {
        cleaned.as_str()
    };
    let norm = normalized_name_key(display);
    let existing = sqlx::query_as::<_, GenreRow>("SELECT id, name FROM genres ORDER BY name")
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .find(|g| normalized_name_key(&g.name) == norm);
    if let Some(row) = existing {
        return Ok(row);
    }
    let id = Uuid::new_v4().hyphenated().to_string();
    sqlx::query("INSERT OR IGNORE INTO genres (id, name) VALUES (?, ?)")
        .bind(&id)
        .bind(display)
        .execute(&mut *conn)
        .await?;
    sqlx::query_as::<_, GenreRow>("SELECT id, name FROM genres WHERE id = ? OR name = ? LIMIT 1")
        .bind(&id)
        .bind(display)
        .fetch_one(&mut *conn)
        .await
}

/// Atomically updates track metadata (`title`, ordered `artists`, `album`, `year`, `genre`)
/// and optionally refreshes file size/mtime/fingerprint when tags were persisted to disk.
pub async fn update_track_metadata_full(
    pool: &SqlitePool,
    track_id: &Uuid,
    params: &TrackMetadataUpdateParams,
) -> Result<TrackMetadataDbResult, sqlx::Error> {
    let title_clean = crate::metadata::normalizer::normalize_display_text(&params.title);
    let album_clean = crate::metadata::normalizer::normalize_display_text(&params.album);
    let artists_clean = crate::metadata::normalizer::dedupe_artist_names(params.artists.clone());
    if title_clean.is_empty() || album_clean.is_empty() || artists_clean.is_empty() {
        return Err(sqlx::Error::Protocol(
            "title, album, and at least one artist are required".into(),
        ));
    }
    let genre_clean = params
        .genre
        .as_deref()
        .map(crate::metadata::normalizer::normalize_display_text)
        .filter(|s| !s.is_empty());

    let _guard = entity_lock().lock().await;
    let mut tx = pool.begin().await?;
    let ts = now();
    let tid_str = track_id.hyphenated().to_string();

    let cur_track = sqlx::query_as::<_, TrackRow>(by_id("tracks", TRACK_COLS))
        .bind(track_id.hyphenated())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;

    let cur_album = sqlx::query_as::<_, AlbumRow>(by_id("albums", ALBUM_COLS))
        .bind(cur_track.album_id)
        .fetch_one(&mut *tx)
        .await?;

    let cols_prefixed =
        "a.id, a.name, a.sort_name, a.biography, a.image_path, a.created_at, a.updated_at";
    let old_artists = sqlx::query_as::<_, ArtistRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {cols_prefixed} FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = ? ORDER BY ta.position ASC, a.name ASC"
    )))
    .bind(track_id.hyphenated())
    .fetch_all(&mut *tx)
    .await?;

    let old_genres = sqlx::query_as::<_, GenreRow>(
        "SELECT g.id, g.name FROM genres g JOIN track_genres tg ON tg.genre_id = g.id \
         WHERE tg.track_id = ? ORDER BY g.name",
    )
    .bind(track_id.hyphenated())
    .fetch_all(&mut *tx)
    .await?;

    let mut changed_fields = Vec::new();
    if cur_track.title != title_clean {
        changed_fields.push("title".to_string());
    }
    let old_artist_names: Vec<String> = old_artists.iter().map(|a| a.name.clone()).collect();
    if old_artist_names != artists_clean {
        changed_fields.push("artists".to_string());
    }
    if cur_album.title != album_clean {
        changed_fields.push("album".to_string());
    }
    if cur_album.year != params.year {
        changed_fields.push("year".to_string());
    }
    let old_genre_opt = old_genres.first().map(|g| g.name.as_str());
    if old_genre_opt != genre_clean.as_deref() {
        changed_fields.push("genre".to_string());
    }

    let mut resolved_artists: Vec<ArtistRow> = Vec::with_capacity(artists_clean.len());
    for name in &artists_clean {
        let a = find_or_create_artist_in_tx(&mut *tx, name, &ts).await?;
        resolved_artists.push(a);
    }
    let primary_artist_id = resolved_artists[0].id;

    let same_album_title =
        normalized_name_key(&cur_album.title) == normalized_name_key(&album_clean);
    let target_album_id = if same_album_title {
        let album_track_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = ?")
                .bind(cur_album.id.to_string())
                .fetch_one(&mut *tx)
                .await?;
        let next_album_artist = if album_track_count <= 1 {
            primary_artist_id
        } else {
            cur_album.album_artist_id.unwrap_or(primary_artist_id)
        };
        let next_rel = if cur_album.year != params.year {
            params.year.map(|y| y.to_string())
        } else {
            cur_album.release_date.clone()
        };
        sqlx::query(
            "UPDATE albums SET title = ?, year = ?, release_date = ?, album_artist_id = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&album_clean)
        .bind(params.year)
        .bind(next_rel)
        .bind(next_album_artist.to_string())
        .bind(&ts)
        .bind(cur_album.id.to_string())
        .execute(&mut *tx)
        .await?;
        cur_album.id
    } else {
        let target_alb = find_or_create_album_in_tx(
            &mut *tx,
            &album_clean,
            &primary_artist_id,
            params.year,
            cur_album.cover_path.as_deref(),
            &ts,
        )
        .await?;
        target_alb.id
    };

    sqlx::query("DELETE FROM track_artists WHERE track_id = ?")
        .bind(&tid_str)
        .execute(&mut *tx)
        .await?;
    for (pos, a) in resolved_artists.iter().enumerate() {
        sqlx::query("INSERT INTO track_artists (track_id, artist_id, position) VALUES (?, ?, ?)")
            .bind(&tid_str)
            .bind(a.id.to_string())
            .bind(pos as i32)
            .execute(&mut *tx)
            .await?;
    }

    sqlx::query("DELETE FROM track_genres WHERE track_id = ?")
        .bind(&tid_str)
        .execute(&mut *tx)
        .await?;
    let mut final_genres = Vec::new();
    if let Some(ref gname) = genre_clean {
        let g = find_or_create_genre_in_tx(&mut *tx, gname).await?;
        sqlx::query("INSERT OR IGNORE INTO track_genres (track_id, genre_id) VALUES (?, ?)")
            .bind(&tid_str)
            .bind(g.id.to_string())
            .execute(&mut *tx)
            .await?;
        final_genres.push(g.name);
    }

    sqlx::query(
        "UPDATE tracks SET title = ?, album_id = ?, \
         file_size = COALESCE(?, file_size), \
         file_mtime = COALESCE(?, file_mtime), \
         content_fingerprint = COALESCE(?, content_fingerprint), \
         updated_at = ? WHERE id = ?",
    )
    .bind(&title_clean)
    .bind(target_album_id.to_string())
    .bind(params.updated_file_size)
    .bind(params.updated_file_mtime)
    .bind(&params.updated_fingerprint)
    .bind(&ts)
    .bind(&tid_str)
    .execute(&mut *tx)
    .await?;

    let mut prune_albums = std::collections::HashSet::new();
    if target_album_id != cur_album.id {
        prune_albums.insert(cur_album.id.to_string());
    }
    let mut prune_artists: std::collections::HashSet<String> =
        old_artists.iter().map(|a| a.id.to_string()).collect();
    if let Some(aa) = cur_album.album_artist_id {
        prune_artists.insert(aa.to_string());
    }
    let _ = prune_orphaned_scoped_entities(&mut tx, &prune_albums, &prune_artists).await?;

    tx.commit().await?;

    let mut updated_row = get_track(pool, track_id)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    updated_row.artist_ids = resolved_artists.iter().map(|a| a.id).collect();
    Ok(TrackMetadataDbResult {
        track: updated_row,
        artists: resolved_artists,
        genres: final_genres,
        changed_fields,
    })
}

/// Populates `artist_ids` on the given track rows in batched queries.
/// Artist ids are ordered by artist name (same order as
/// `list_track_artists`), so the result is deterministic.
pub async fn fill_track_artist_ids(
    pool: &SqlitePool,
    rows: &mut [TrackRow],
) -> Result<(), sqlx::Error> {
    for chunk in rows.chunks_mut(1000) {
        let ids: Vec<String> = chunk.iter().map(|t| t.id.to_string()).collect();
        let placeholders = vec!["?"; ids.len()].join(", ");
        let q = sqlx::AssertSqlSafe(format!(
            "SELECT ta.track_id, a.id \
             FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
             WHERE ta.track_id IN ({placeholders}) \
             ORDER BY ta.position ASC, a.name ASC, ta.track_id ASC"
        ));
        let mut query = sqlx::query_as::<_, (String, String)>(q);
        for id in &ids {
            query = query.bind(id);
        }
        let mut by_track: std::collections::HashMap<String, Vec<Hyphenated>> =
            std::collections::HashMap::new();
        for (track_id, artist_id) in query.fetch_all(pool).await? {
            by_track
                .entry(track_id)
                .or_default()
                .push(artist_id.parse().unwrap());
        }
        for row in chunk.iter_mut() {
            row.artist_ids = by_track.remove(&row.id.to_string()).unwrap_or_default();
        }
    }
    Ok(())
}

/// Case-insensitive (Latin + Cyrillic) substring search over track titles
/// and artist names. Matching stays in SQL, so the whole library is never
/// loaded. Album-title search is not part of the /api/v1/search contract.
pub async fn search_tracks(pool: &SqlitePool, q: &str) -> Result<Vec<TrackRow>, sqlx::Error> {
    let like = format!("%{}%", q.to_lowercase());
    let rows = sqlx::query_as::<_, TrackRow>(sqlx::AssertSqlSafe(format!(
        "SELECT DISTINCT t.id, t.title, t.duration_ms, t.track_number, t.disc_number, t.album_id, \
         t.file_path, t.file_format, t.file_size, t.bitrate, t.sample_rate, t.channels, t.is_available, t.created_at, t.updated_at \
         FROM tracks t JOIN track_artists ta ON ta.track_id = t.id JOIN artists a ON a.id = ta.artist_id \
         WHERE {} LIKE ? \
         UNION \
         SELECT {} FROM tracks WHERE {} LIKE ?",
        sql_fold("a.name"),
        TRACK_COLS,
        sql_fold("title")
    )))
    .bind(&like)
    .bind(&like)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}
