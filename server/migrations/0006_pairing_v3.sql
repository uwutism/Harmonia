-- Pairing v3: persistent server identity, idempotent open/QR requests, pending TTL.

CREATE TABLE IF NOT EXISTS server_metadata (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

ALTER TABLE pairing_requests ADD COLUMN idempotency_key TEXT;
ALTER TABLE pairing_requests ADD COLUMN expires_at TEXT;
ALTER TABLE pairing_requests ADD COLUMN client_owned_capability INTEGER NOT NULL DEFAULT 0;

CREATE UNIQUE INDEX IF NOT EXISTS idx_pairing_requests_idempotency
    ON pairing_requests(idempotency_key)
    WHERE idempotency_key IS NOT NULL;
