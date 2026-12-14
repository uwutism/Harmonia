-- Pairing Delivery Reliability v2.1: explicit acknowledgement + delivery capability.
--
-- Additive only: two new columns, no table rebuild, no device rows touched,
-- no token hashes changed or replaced.
--
-- State migration to the v2.1 machine:
--   pending            -> pending (unchanged)
--   approved           -> expired (legacy v2 rows carry no delivery
--                          capability, so retry authorization cannot be
--                          established; the device must re-pair)
--   delivered          -> delivery_acknowledged (delivery already completed)
--   expired            -> expired (unchanged)
--   rejected           -> rejected (unchanged)
--
-- Existing device credentials (devices.token_hash, pairing_requests.token_hash)
-- are preserved as-is. Ciphertext is dropped for rows whose delivery is
-- already complete or expired so it can never be disclosed later.

ALTER TABLE pairing_requests ADD COLUMN acknowledged_at TEXT;
ALTER TABLE pairing_requests ADD COLUMN delivery_capability_hash TEXT;

-- Legacy v2 'delivered': the token was already handed out once; treat the
-- delivery as acknowledged and drop the ciphertext.
UPDATE pairing_requests
SET status = 'delivery_acknowledged',
    acknowledged_at = COALESCE(delivered_at, datetime('now')),
    updated_at = datetime('now')
WHERE status = 'delivered';

-- Legacy v2 'approved': no delivery capability exists for these rows, so
-- they cannot be safely retried. Expire them and drop the ciphertext; the
-- device must re-pair.
UPDATE pairing_requests
SET status = 'expired',
    updated_at = datetime('now')
WHERE status = 'approved';

-- drop delivery material for rows that are no longer retryable
UPDATE pairing_requests
SET encrypted_payload = NULL, payload_nonce = NULL, payload_salt = NULL,
    ephemeral_public_key = NULL
WHERE status IN ('delivery_acknowledged', 'expired');
