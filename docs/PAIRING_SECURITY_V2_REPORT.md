# Harmonia Pairing Security v2 вЂ” Report

Date: 2026-11-25. Security redesign of device-pairing protocol.

## 1. Current schema (audited)

### `pairing_sessions`
| Column | Type | Notes |
|--------|------|-------|
| id | TEXT PK | UUID |
| code_hash | TEXT | SHA-256 of pairing code |
| expires_at | TEXT | RFC3339 |
| status | TEXT | pending |
| created_at | TEXT | RFC3339 |

### `pairing_requests`
| Column | Type | Notes |
|--------|------|-------|
| id | TEXT PK | UUID |
| pairing_id | TEXT FK | references pairing_sessions |
| device_name | TEXT | |
| device_type | TEXT | |
| status | TEXT | pending/rejected/approved/delivered/expired |
| device_id | TEXT | set on approval |
| token_hash | TEXT | SHA-256 of device token |
| plaintext_token | TEXT | **DEFECT** вЂ” plaintext token stored |
| created_at | TEXT | RFC3339 |
| updated_at | TEXT | RFC3339 |

### `devices`
| Column | Type | Notes |
|--------|------|-------|
| id | TEXT PK | UUID |
| name | TEXT | |
| device_type | TEXT | |
| token_hash | TEXT | SHA-256 of device token |
| created_at | TEXT | RFC3339 |
| last_seen_at | TEXT | updated on each auth |
| revoked_at | TEXT | NULL = active |

### Migration 0004 (v2, additive)
Adds: `public_key TEXT`, `encrypted_payload BLOB`, `payload_nonce BLOB`, `payload_salt BLOB`, `ephemeral_public_key TEXT`, `delivery_expires_at TEXT`, `delivered_at TEXT`.

Invalidates any row with `plaintext_token IS NOT NULL`: sets `plaintext_token = NULL`, `status = 'expired'`. Affected devices must re-pair.

## 2. Current token-generation/delivery logic (audited)

**Before (defective):**
- `approve_request`: generates 32-byte token, SHA-256 hash, inserts `devices` row, updates request with `token_hash` + `plaintext_token` (plaintext!), returns `{device_id, token}` to Desktop.
- `get_request_status`: reads `plaintext_token`, hands it out, then clears it in a separate query (non-atomic вЂ” concurrent polls can both receive the token).

**After (v2):**
- `approve_request`: generates 32-byte token, SHA-256 hash, inserts `devices` row, encrypts token for Android public key, stores only ciphertext + nonce + salt + ephemeral_public_key + delivery_expires_at, sets status='approved'. Returns `{device_id, status}` вЂ” NO token.
- `get_request_status`: atomically transitions `status='approved'` в†’ `status='delivered'` in a single UPDATE, returns the encrypted payload exactly once. If the delivery is expired, returns status only (no payload).

## 3. Cryptographic construction (selected)

- **Key agreement**: X25519 (ephemeral, per pairing request)
- **Key derivation**: HKDF-SHA256
- **Authenticated encryption**: XChaCha20-Poly1305 (192-bit random nonces)
- **Randomness**: OS CSPRNG via `rand` (getrandom-backed)
- **Token generation**: 32 random bytes (256 bits), hex-encoded
- **Token storage**: SHA-256 hash only

### Construction
1. Android generates ephemeral X25519 key pair per request. Private key stays on Android.
2. Android sends public key (32 bytes, hex) with the pairing request.
3. Server stores the public key with the pending request.
4. Desktop sees device metadata + public key (metadata only, no token).
5. After approval, server generates random device token (on approval).
6. Server generates ephemeral X25519 key pair.
7. Shared secret = X25519(server_ephemeral_private, android_public).
8. Key = HKDF-SHA256(shared_secret, salt=random_16_bytes, info=`b"harmonia-pairing-v2" || 0x00 || pairing_request_id || 0x00 || device_id`, length=32).
9. Nonce = random 192-bit (24 bytes).
10. AAD = canonical byte format: `b"harmonia-pairing-v2" || 0x00 || version(u32 LE) || 0x00 || pairing_request_id || 0x00 || pairing_session_id || 0x00 || device_id || 0x00 || delivery_expires_at` (UTF-8).
11. Ciphertext = XChaCha20-Poly1305(key, nonce, plaintext_token, aad).
12. Server stores only: ciphertext, nonce, salt, ephemeral_public_key, delivery_expires_at, status='approved'. Never the plaintext token.
13. Android retrieves the encrypted payload through the public pairing status endpoint.
14. Android decrypts: shared_secret = X25519(android_private, ephemeral_public_key), key = HKDF-SHA256(shared_secret, salt, info=same), decrypt with nonce + aad.
15. Android securely stores the resulting device token.
16. Server makes the encrypted delivery payload available only once (atomic state transition).

### Why XChaCha20-Poly1305
- 192-bit random nonces are safe to generate randomly (no nonce-reuse risk at reasonable scale).
- AEAD with associated data binds the ciphertext to the request/session/device/expiration.
- Well-established, audited primitive.

### Why X25519 (not RSA)
- Ephemeral, forward-secret key agreement.
- No private key on the server (server ephemeral keypair is discarded after encryption).
- Small keys, fast.

## 4. Dependencies (exact)

### Server (`harmonia`)
- `x25519-dalek 3.0.0` (`serde`, `getrandom`)
- `chacha20poly1305 0.11.0`
- `hkdf 0.13.0`
- `rand 0.10.4`
- `sha2 0.11` (already present)
- `hex 0.4.3` (already present)
- `thiserror 2.0.21`

### Shared (`harmonia-shared`)
- `serde`, `serde_json`, `uuid`, `tokio`, `futures-util`, `reqwest`, `thiserror`, `url` (already present)
- No crypto deps (Android does its own crypto)

### Dev-dependencies (server tests)
- `x25519-dalek 3.0.0` (`serde`, `getrandom`, `reusable_secrets`)
- `chacha20poly1305 0.11.0`
- `hkdf 0.13.0`
- `sha2 0.11`
- `hex 0.4.3`

### Desktop (`harmonia-desktop`)
- No changes to dependencies (UI unchanged)

## 5. Migration strategy

Additive migration `0004_pairing_security_v2.sql`:
- Adds columns: `public_key`, `encrypted_payload`, `payload_nonce`, `payload_salt`, `ephemeral_public_key`, `delivery_expires_at`, `delivered_at`.
- Invalidates any row with `plaintext_token IS NOT NULL`: sets `plaintext_token = NULL`, `status = 'expired'`. Affected devices must re-pair.
- Creates index on `pairing_requests(status)`.
- **No destructive changes**: existing columns are preserved; no data is deleted.

## 6. API compatibility impact

### Changed
- `POST /api/v1/pairing/requests` вЂ” now requires `public_key` (hex-encoded 32-byte X25519 public key). Returns `{id, status}` (unchanged shape).
- `POST /api/v1/pairing/requests/{id}/approve` вЂ” returns `{device_id, status}` (NO token). Desktop must not expect a token.
- `GET /api/v1/pairing/requests/{id}` вЂ” returns `{id, status, device_name, created_at, device_id?}` for non-delivery states; returns `{id, status: "delivered", device_name, created_at, device_id, encrypted_payload, payload_nonce, payload_salt, ephemeral_public_key, delivery_expires_at}` for the one-time delivery.

### Unchanged
- `POST /api/v1/pairing/sessions` вЂ” same request/response shape.
- `GET /api/v1/pairing/sessions/{id}` вЂ” same.
- `GET /api/v1/pairing/requests/pending` вЂ” same shape (now includes `public_key`).
- `POST /api/v1/pairing/requests/{id}/reject` вЂ” same.
- `GET /api/v1/devices` вЂ” same.
- `PATCH /api/v1/devices/{id}` вЂ” same.
- `DELETE /api/v1/devices/{id}` вЂ” same.
- Static Bearer token auth вЂ” unchanged.
- Device token auth вЂ” unchanged (SHA-256 hash lookup).

### QR payload
- Version bumped from 1 to 2. нЋмќґoad: `{version: 2, server_url, pairing_id, pairing_code, expires_at}`. No token, no private key.

## 7. Failure recovery cases

1. **Android loses private key**: Cannot decrypt the encrypted payload. The device must re-pair (new ephemeral key pair, new request, new approval). The old device token remains valid until revoked вЂ” Desktop should revoke the old device.
2. **Server crashes after approval, before delivery**: The encrypted payload is stored in the database. Android can poll and receive it on the next attempt. The delivery is one-time; if Android never polls, the payload expires (120s) and the device must re-pair.
3. **Delivery expires before Android polls**: The payload is not handed out (status returned only). Android must re-pair.
4. **Concurrent polls**: Exactly one poll wins the atomic `UPDATE ... WHERE status='approved'` transition. The other polls return status only.
5. **Approval fails after device creation**: The transaction is rolled back (device insert + request update in one transaction). No orphan device is created.
6. **Revocation**: `validate_device_token` checks `revoked_at IS NULL`. Revocation is immediate вЂ” the next authenticated request with the revoked token is rejected.
7. **Session expires**: `submit_request` rejects with 410 Gone. `get_request_status` does not check session expiry (the request is already validated at submission time).
8. **Request expires**: `submit_request` rejects with 410 Gone. Approval of an expired request is not possible (the request must be pending).

## 8. Test results (actual output)

```
$ cargo test -p harmonia

running 6 tests
test crypto::tests::hash_token_is_deterministic ... ok
test crypto::tests::token_generation_is_256_bit_hex ... ok
test crypto::tests::encrypt_and_decrypt_roundtrip ... ok
test crypto::tests::aad_mismatch_fails_decryption ... ok
test crypto::tests::wrong_key_fails_decryption ... ok
test crypto::tests::nonce_uniqueness_across_encryptions ... ok
test result: ok. 6 passed; 0 failed

running 11 tests
test parse_range_behavior ... ok
test static_bearer_token_regression ... ok
test auth_enforced_when_tokens_configured ... ok
test sync_events_carry_type_and_revision ... ok
test pairing_reject_and_approve_after_reject ... ok
test pairing_no_plaintext_token_in_db ... ok
test pairing_expired_delivery_not_handed_out ... ok
test pairing_one_time_and_concurrent_delivery ... ok
test pairing_lifecycle_and_device_token_auth ... ok
test upload_tracks_with_collision_and_rejection ... ok
test scan_idempotent_crud_and_stream ... ok
test result: ok. 11 passed; 0 failed
```

## 9. What was NOT done

- Android client: not implemented (no Android project, no SDK). Protocol is documented in the design doc.
- Desktop UI: unchanged (no UI changes).
- Production server: not restarted or modified. Migration applies on next startup.
- Desktop app: compiled but not run (no display).
- Android: not built or tested (no SDK).

## 10. Remaining work

- Android client implementation (ephemeral keypair, QR scan, encrypted delivery, secure token storage).
- Desktop UI: no changes needed (pairing flow is unchanged from Desktop's perspective вЂ” it approves/rejects and never sees the token).
- Production deployment: apply migration on next server startup.

