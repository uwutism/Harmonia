-- Pairing Security v2: encrypted one-time delivery, no plaintext tokens.

ALTER TABLE pairing_requests ADD COLUMN public_key TEXT;
ALTER TABLE pairing_requests ADD COLUMN encrypted_payload BLOB;
ALTER TABLE pairing_requests ADD COLUMN payload_nonce BLOB;
ALTER TABLE pairing_requests ADD COLUMN payload_salt BLOB;
ALTER TABLE pairing_requests ADD COLUMN ephemeral_public_key TEXT;
ALTER TABLE pairing_requests ADD COLUMN delivery_expires_at TEXT;
ALTER TABLE pairing_requests ADD COLUMN delivered_at TEXT;

-- Never keep plaintext tokens in the database. Any row that still holds one
-- (e.g. an interrupted pre-v2 approval) is invalidated; the affected device
-- must pair again. Do not print or export these values.
UPDATE pairing_requests
SET plaintext_token = NULL, status = 'expired', updated_at = datetime('now')
WHERE plaintext_token IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_pairing_requests_status ON pairing_requests(status);
