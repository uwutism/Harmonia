-- Stage 3: Optimistic concurrency revision numbers and cover artwork update timestamps for playlists.
ALTER TABLE playlists ADD COLUMN revision INTEGER NOT NULL DEFAULT 1;
ALTER TABLE playlists ADD COLUMN artwork_updated_at TEXT;
