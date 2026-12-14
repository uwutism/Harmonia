-- Add index on tracks(file_path) to eliminate O(N^2) full table scans during rescans
-- and persist file_mtime (Unix nanoseconds) for instant unchanged-file skip across restarts.
CREATE INDEX IF NOT EXISTS idx_tracks_file_path ON tracks(file_path);
ALTER TABLE tracks ADD COLUMN file_mtime INTEGER NOT NULL DEFAULT 0;
