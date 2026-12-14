# Harmonia Pairing Security v2 вЂ” Design

Date: 2026-11-25. Security-sensitive redesign of the device-pairing protocol.

## 1. Threat model

### Assets
- Permanent device tokens (bearer credentials).
- Android private keys (ephemeral, per pairing request).
- Pairing session secrets (high-entropy pairing codes).
- The server database (contains token hashes, public keys, encrypted payloads).

### Actors
- **Android client**: untrusted, holds the only copy of the ephemeral private key.
- **Desktop client**: trusted (authenticated), but must never see the permanent token.
- **Server**: trusted with the database; must never persist plaintext tokens.
- **Network**: untrusted (Tailscale, but still treat as adversarial).
- **Database attacker**: reads SQLite; must not recover plaintext tokens.

### Attacks considered
- Plaintext token in SQLite (current defect).
- Desktop receiving the permanent token (current defect).
- Replay of a pairing code or delivery payload.
- Double-delivery of a token (concurrent polling).
- Double-approval (concurrent approval creating two devices).
- Expired session/request reuse.
- Modified ciphertext or wrong key (AEAD rejection).
- Log/response leakage of credentials.
- Revocation not taking effect immediately.

### Out of scope
- Android UI, offline caching, WebSocket sync, server manager.
- Production server restart (migration applies on next startup).

## 2. Current lifecycle (audited)

1. Desktop `POST /api/v1/pairing/sessions` (authed) в†’ server generates `pairing_id` (UUID) + `pairing_code` (32 random bytes hex), stores `code_hash` (SHA-256), returns `{pairing_id, pairing_code, expires_at, status}`.
2. Desktop generates QR payload `{version, server_url, pairing_id, pairing_code, expires_at}` вЂ” contains the pairing code (a high-entropy capability).
3. Android scans QR, `POST /api/v1/pairing/requests` (public) with `{pairing_id, pairing_code, device_name, device_type}` в†’ server validates code hash + session pending + not expired, inserts `pairing_requests` row (status `pending`).
4. Desktop `GET /api/v1/pairing/requests/pending` (authed) в†’ lists requests.
5. Desktop `POST /api/v1/pairing/requests/{id}/approve` (authed) в†’ server generates random token (32 bytes hex), hashes it (SHA-256), inserts `devices` row, updates request with status `approved`, `token_hash`, `plaintext_token` (plaintext!), returns `{device_id, token}` to the desktop.
6. Android `GET /api/v1/pairing/requests/{id}?pairing_id=...&pairing_code=...` (public) в†’ server validates session, returns status; if approved and `plaintext_token` present, hands out the token once and clears it.
7. Android authenticates with the token: middleware validates via `validate_device_token` (SHA-256 hash lookup).
8. Desktop `DELETE /api/v1/devices/{id}` (authed) в†’ sets `revoked_at`.

### Defects found
- **Plaintext token in SQLite**: `pairing_requests.plaintext_token` holds the permanent token between approval and one-time delivery.
- **Desktop receives the permanent token**: `PairingApproval { device_id, token }` is returned to the desktop, which never needs it.
- **Non-atomic one-time delivery**: `get_request_status` reads `plaintext_token`, hands it out, then clears it in a separate query. Two concurrent polls can both read the token before either clears it в†’ both get the token.
- **No public key binding**: the request does not bind to any key; delivery is not cryptographically bound to the Android device.
- **No associated data**: no binding of the encrypted payload to the request/session/device.
- **No delivery expiration**: the token is handed out whenever polled, even long after approval.
- **Non-atomic approval**: two concurrent approves can both pass the `status = 'pending'` check в†’ two devices.
- **Expired session/request reuse**: `submit_request` checks expiry, but `get_request_status` does not check expiry of the request/session.
- **Tokens in API responses**: `PairingApproval` returns the token to the desktop; `get_request_status` returns the token to Android (the delivery mechanism, but plaintext).
- **Revocation**: `validate_device_token` checks `revoked_at IS NULL`, so revocation is immediate. Good.

## 3. Cryptographic construction

### Selected construction
- **Key agreement**: X25519 (ephemeral, per pairing request).
- **Key derivation**: HKDF-SHA256.
- **Authenticated encryption**: XChaCha20-Poly1305 (192-bit random nonces).
- **Randomness**: OS CSPRNG via `rand` (thread-local RNG, `getrandom`-backed).
- **Token generation**: 32 random bytes (256 bits), hex-encoded.
- **Token storage**: SHA-256 hash only.

### Construction
1. Android generates an ephemeral X25519 key pair per pairing request. Private key stays on Android (never transmitted).
2. Android sends the public key (32 bytes, hex-encoded) with the pairing request.
3. Server stores the public key with the pending request.
4. Desktop sees device metadata + public key (metadata only, no token) and approves/rejects.
5. After approval, the server generates a random device token (32 bytes, 256 bits).
6. The server generates an ephemeral X25519 key pair.
7. Shared secret = X25519(server_ephemeral_private, android_public).
8. Key = HKDF-SHA256(shared_secret, salt=random_16_bytes, info=`b"harmonia-pairing-v2" || 0x00 || pairing_request_id || 0x00 || device_id`, length=32).
9. Nonce = random 192-bit (24 bytes).
10. AAD = canonical byte format: `b"harmonia-pairing-v2" || 0x00 || version(u32 LE) || 0x00 || pairing_request_id || 0x00 || pairing_session_id || 0x00 || device_id || 0x00 || delivery_expires_at` (UTF-8, no JSON key-ordering ambiguity).
11. Ciphertext = XChaCha20-Poly1305(key, nonce, plaintext_token, aad).
12. Server stores only: ciphertext, nonce, salt, ephemeral_public_key, delivery_expires_at, status='approved'. Never the plaintext token.
13. Android retrieves the encrypted payload through the public pairing status endpoint.
14. Android decrypts: shared_secret = X25519(android_private, ephemeral_public_key), key = HKDF-SHA256(shared_secret, salt, info=same), decrypt with nonce + aad.
15. Android securely stores the resulting device token.
16. The server makes the encrypted delivery payload available only once (atomic state transition).

### Why XChaCha20-Poly1305
- 192-bit random nonces are safe to generate randomly (no nonce-reuse risk at reasonable scale).
- AEAD with associated data binds the ciphertext to the request/session/device/expiration.
- Well-established, audited primitive.

### Why X25519 (not RSA)
- Ephemeral, forward-secret key agreement.
- No private key on the server (server ephemeral keypair is discarded after encryption).
- Small keys, fast.

## 4. Key lifecycle

### Android
- Per pairing request: generate ephemeral X25519 key pair.
- Private key: stored locally (Android Keystore / secure storage). Never transmitted. Deleted after successful delivery.
- Public key: sent with the pairing request.

### Server
- Per delivery: generate ephemeral X25519 key pair.
- Private key: discarded after encryption (never stored).
- Public key: stored alongside the ciphertext (needed for decryption).

### Token
- 32 random bytes (256 bits), hex-encoded.
- Generated with OS CSPRNG.
- Never stored in plaintext. SHA-256 hash stored for auth.
- Never returned in plaintext by the server.

## 5. Protocol state machine

States: `pending`, `rejected`, `approved`, `delivered`, `expired`.

```
pending --approve--> approved --deliver--> delivered
pending --reject--> rejected
pending --expire--> expired
approved --expire--> expired
```

### Approval
- Only authenticated Desktop can approve.
- Approval is valid only for a pending request.
- Approval is atomic: `UPDATE pairing_requests SET status='approved', ... WHERE id=? AND status='pending'` вЂ” check rows_affected.
- Concurrent approval attempts cannot generate multiple devices or credentials.
- The public key must be the exact key registered by the Android request.

### Delivery
- Only the Android client holding the corresponding private key can decrypt the payload.
- The public status endpoint requires the correct high-entropy pairing secret (pairing_code) or equivalent capability.
- The permanent token is never returned in plaintext by the server.
- Encrypted delivery is one-time: `UPDATE pairing_requests SET status='delivered', delivered_at=? WHERE id=? AND status='approved' AND delivery_expires_at > now` вЂ” check rows_affected.
- Repeated polling does not issue a second device token.
- Network retries have well-defined behavior: if the response is lost, the Android client retries; the server returns the same encrypted payload only on the first successful atomic transition. If the transition succeeded but the response was lost, the Android client will see `status='delivered'` on retry and must not retry delivery вЂ” the token is lost and a new pairing request is required.
- Delivery expiration is enforced: `delivery_expires_at` must be in the future.

### Failure recovery
1. Android submits the request but loses network access: the request stays `pending`. Desktop can still approve; the encrypted payload is stored. Android retries later.
2. Desktop approves while Android is offline: same as above. Android retries later.
3. Android polls but the response is lost: the atomic transition may have succeeded. On retry, Android sees `status='delivered'` and must not retry вЂ” the token is lost; a new pairing request is required.
4. Android receives the encrypted response but crashes before saving the token: same as above вЂ” the delivery is consumed; a new pairing request is required.
5. Android loses its private key: cannot decrypt the payload. The delivery is consumed. A new pairing request is required.
6. The pairing session expires before approval: the request cannot be approved (checked in approve handler).
7. Desktop rejects the request: the request is `rejected`; no device is created; no token is issued.
8. The device is revoked after successful pairing: `revoked_at` is set; the token is rejected immediately.

## 6. Database migration

New additive migration `0004_pairing_security_v2.sql`:
- Add `public_key TEXT` to `pairing_requests` (nullable for legacy rows).
- Add `encrypted_payload BLOB`, `payload_nonce BLOB`, `payload_salt BLOB`, `ephemeral_public_key TEXT`, `delivery_expires_at TEXT`, `delivered_at TEXT` to `pairing_requests`.
- Reuse `status` for the state machine (`pending`, `rejected`, `approved`, `delivered`, `expired`).
- Existing plaintext tokens: for any `pairing_requests` row with `plaintext_token IS NOT NULL`, set `plaintext_token = NULL` and `status = 'expired'`. This invalidates incomplete pending deliveries. The affected devices must pair again. Do not print or export these tokens.
- Do not destroy existing tables or recreate the database.
- Do not delete existing devices or pairing sessions.

## 7. Device-token storage and authentication

- Generate tokens using OS-backed CSPRNG (`rand::fill`).
- Use at least 256 bits of entropy (32 bytes).
- Store SHA-256 hash of the token.
- Compare credentials safely (constant-time comparison via `subtle` or SHA-256 hash equality).
- Preserve existing static Bearer-token authentication.
- Preserve existing authorization behavior.
- Device revocation must immediately invalidate the corresponding token (existing `validate_device_token` checks `revoked_at IS NULL`).
- Never return token hashes through API responses.
- Never log credentials.
- Never expose credentials through Debug formatting.

## 8. API changes

### New/changed endpoints
- `POST /api/v1/pairing/sessions` вЂ” unchanged (authed).
- `POST /api/v1/pairing/requests` вЂ” now requires `public_key` (hex-encoded 32 bytes). Returns `{id, status}`.
- `GET /api/v1/pairing/requests/pending` вЂ” unchanged (authed). Returns device metadata + public key (not token).
- `POST /api/v1/pairing/requests/{id}/approve` вЂ” authed. Returns `{device_id, status}` вЂ” NO token.
- `GET /api/v1/pairing/requests/{id}` вЂ” public (validated by pairing code). Returns `{id, status, device_name, created_at}` + if approved and not yet delivered: `{encrypted_payload, payload_nonce, payload_salt, ephemeral_public_key, delivery_expires_at, device_id}`. One-time: first retrieval marks it delivered.
- `DELETE /api/v1/devices/{id}` вЂ” unchanged.
- `PATCH /api/v1/devices/{id}` вЂ” unchanged.
- `GET /api/v1/devices` вЂ” unchanged.

### Protocol versioning
- `PairingPayload.version` = 2 (was 1).
- `PairingRequest.version` = 2.

### Errors
- Invalid pairing code в†’ 401.
- Invalid public key в†’ 400.
- Expired request в†’ 410 (Gone).
- Rejected request в†’ 400.
- Already consumed delivery в†’ 410 (Gone).
- Invalid delivery capability в†’ 401.
- Revoked device в†’ 401.
- Invalid encrypted payload state в†’ 400.

## 9. Compatibility

- Static Bearer-token authentication: unchanged.
- Existing devices (with `token_hash`): unchanged.
- Existing pairing sessions: unchanged.
- Existing pairing requests with plaintext tokens: invalidated (status='expired', plaintext_token=NULL). Affected devices must pair again.
- Desktop client: `PairingApproval` no longer contains a token. Desktop does not use `PairingApproval` today; no UI changes.

## 10. Known limitations

- Android private key loss в†’ delivery consumed в†’ new pairing request required.
- Lost response after successful atomic transition в†’ delivery consumed в†’ new pairing request required.
- No recovery mechanism for lost private keys (by design).
- Migration applies on next server startup (not applied to the running server).



