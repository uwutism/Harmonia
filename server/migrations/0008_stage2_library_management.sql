-- Stage 2: Library management, reliable track identity, ordered track artist credits,
-- and deletion-safe user playlists.

ALTER TABLE tracks ADD COLUMN is_available INTEGER NOT NULL DEFAULT 1;
ALTER TABLE tracks ADD COLUMN content_fingerprint TEXT;
ALTER TABLE track_artists ADD COLUMN position INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_tracks_available ON tracks(is_available);
CREATE INDEX IF NOT EXISTS idx_tracks_fingerprint ON tracks(content_fingerprint);
CREATE INDEX IF NOT EXISTS idx_track_artists_position ON track_artists(track_id, position);

CREATE TABLE IF NOT EXISTS playlists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT,
    artwork_path TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS playlist_tracks (
    id TEXT PRIMARY KEY,
    playlist_id TEXT NOT NULL,
    track_id TEXT,
    position INTEGER NOT NULL,
    fallback_title TEXT,
    fallback_artist TEXT,
    fallback_album TEXT,
    is_available INTEGER NOT NULL DEFAULT 1,
    added_at TEXT NOT NULL,
    FOREIGN KEY (playlist_id) REFERENCES playlists(id) ON DELETE CASCADE,
    FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_playlist_tracks_playlist ON playlist_tracks(playlist_id, position);
CREATE INDEX IF NOT EXISTS idx_playlist_tracks_track ON playlist_tracks(track_id);
