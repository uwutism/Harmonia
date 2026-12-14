# Pairing Delivery Reliability (v2.1)

Status: code complete, verified by tests, **not yet deployed to the production
server** (no restart, no migration applied to the production DB, no token
changes). No real secrets or database contents appear in this document.

## Problem

The v2.0 pairing flow handed the device token to the phone in a one-shot
encrypted payload fetched through a URL with a secret in the query string, and
had no way to confirm the phone actually received it. If the fetch was missed
or interrupted, there was no reliable retry path and no acknowledgement on the
server side.

## What v2.1 changes

1. **Approval issues a delivery capability.** `approve_request` generates one
   256-bit random capability (hex), encrypts the token as before
   (X25519 / HKDF / XChaCha20-Poly1305), stores only the SHA-256 hash of the
   capability, and returns the capability **exactly once** in the approve
   response. Status becomes `approved_delivery_pending`.
2. **Retryable, capability-authenticated polling.**
   `GET /api/v1/pairing/requests/{id}` is authenticated with
   `Authorization: Bearer <capability>` — the capability never appears in the
   URL, query string, or any response. While the delivery is pending and
   unexpired, every poll returns the **identical** encrypted fields and
   mutates nothing.
3. **Explicit ACK.** New route `POST /api/v1/pairing/requests/{id}/ack`, same
   Bearer capability. It transitions the row atomically to
   `delivery_acknowledged`, sets `acknowledged_at`, clears only the encrypted
   columns, and preserves `device_id`, `token_hash`, and the capability hash.
   A duplicate ACK succeeds (idempotent). Expired delivery → `410`; other
   non-pending states → `409`.
4. **Fixed 120-second delivery window.** `delivery_expires_at` is set to
   approval time + 120 s and is never extended. The first poll or ACK after
   expiry atomically transitions the row to `expired` and clears the
   ciphertext (single-writer `UPDATE` guarded on status and expiry, so only
   one concurrent caller performs the transition). Polling or ACKing an
   expired delivery returns `410`.
5. **Additive migration 0005** (`server/migrations/0005_pairing_delivery_ack.sql`):
   adds `acknowledged_at TEXT` and `delivery_capability_hash TEXT`. No table
   recreation, no device rows touched, no token hashes changed. Legacy state
   mapping: `delivered` → `delivery_acknowledged`; `approved` → `expired`
   (a legacy approved row has no delivery capability, so it cannot be safely
   retried and is terminal); ciphertext is cleared for terminal rows.
   `pending`, `rejected`, and `expired` rows are unchanged.
6. **Narrowed public allowlist.** Only these routes bypass static Bearer auth:
   `POST /api/v1/pairing/requests`, `GET /api/v1/pairing/requests/{id}`,
   `POST /api/v1/pairing/requests/{id}/ack` (plus `/api/v1/health`).
   Approve, reject, the pending list, device management, session creation, and
   all other endpoints still require a static token. The capability does not
   replace static auth anywhere.
7. **Shared crate updates** (`harmonia-shared`): `PairingApproval` gains
   `delivery_capability` and `delivery_expires_at` (both redacted from
   `Debug`); new `DeliveryAck` model; `pairing_status(id, capability)` and
   `ack_pairing_request(id, capability)` send the capability only in the
   `Authorization` header.

## Status lifecycle

```
pending ──approve──▶ approved_delivery_pending ──ack──▶ delivery_acknowledged
   │                          │
   ├──reject──▶ rejected     └──(120 s, atomic)──▶ expired
```

`rejected` and `expired` are terminal. No ciphertext is returned for
`pending`, `rejected`, `expired`, or `delivery_acknowledged`.

## Security properties (each covered by a test)

- The plaintext token never leaves the server; it exists only inside the
  encrypted payload, which is keyed to the phone's X25519 public key.
- The capability is stored hash-only. A test scans **every column** of the
  request row and asserts the capability plaintext (and no 64-byte window of
  it) appears nowhere.
- The capability is bound to its exact request id: the same capability on a
  different request id is rejected with `401`.
- Capability comparison is constant-time (`crypto::constant_time_eq`).
- The capability is redacted from `PairingApproval`'s `Debug` output and
  never appears in any polling/ACK response body.
- Polls of a live delivery are byte-identical and mutate nothing; concurrent
  polls are safe.
- Expiry is race-free: the transition `UPDATE` includes `status =
  'approved_delivery_pending' AND delivery_expires_at < now` in its guard, so
  concurrent polls/ACKs cannot double-transition or resurrect the payload.
- ACK is idempotent: the second ACK returns the same `acknowledged_at`.

## Verification (executed 2026-11-25, from `D:\harmonia`)

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | exit 0, clean |
| `cargo test -p harmonia pairing` | 7 passed, 0 failed, exit 0 |
| `cargo test -p harmonia-shared` | 3 passed, 0 failed, exit 0 |
| `cargo test -p harmonia` | 25 passed (6 + 6 + 13), 0 failed, exit 0 |
| `cargo check --workspace` | exit 0 (pre-existing warnings only) |
| `cargo test --workspace` | 31 passed, 0 failed, exit 0 |

Pairing-specific server tests:

- `pairing_lifecycle_and_device_token_auth` — approve → poll → decrypt →
  repeat poll (identical) → ACK → post-ACK poll has no payload; issued device
  token authenticates on a protected route.
- `pairing_retryable_delivery_and_concurrent_polls` — repeated and concurrent
  polls all succeed and agree; ACK is idempotent.
- `pairing_expired_delivery_not_handed_out` — expiry is approval + 120 s
  (asserted within a 110–130 s window); forced expiry → poll `410`, ACK `410`,
  ciphertext cleared, capability hash preserved.
- `pairing_capability_security` — 256-bit hex capability, hash-only storage,
  cross-request id reuse rejected, capability absent from responses.
- `pairing_migration_legacy_state_mapping` — seeds legacy (pre-0005) rows,
  applies only 0001–0004 then 0005, asserts the state mapping, ciphertext
  clearing, and that devices/token hashes survive.
- `pairing_no_plaintext_token_in_db`, `pairing_reject_and_approve_after_reject` —
  pre-existing regression coverage, still green.

Shared-crate tests:

- `approval_debug_redacts_capability`, `delivery_ack_roundtrip`
  (serialization), `pairing_poll_and_ack_use_bearer_header_not_url`
  (raw-socket mock asserting the request URL carries no secret and the
  `Authorization: Bearer` header carries the capability).

## Scope and limitations

- **Not deployed.** The production server (bound to the Tailscale IP, port
  8083) is still running the pre-v2.1 binary. Applying 0005 happens on the
  next production startup; any legacy `approved` rows in the production DB
  would map to `expired` at that point. No production data was read, modified,
  or deleted by this work.
- **Desktop app unchanged.** It currently only creates pairing sessions and
  approves requests; a polling/ACK consumer in the desktop UI is out of scope
  for v2.1.
- **No real 120-second wait in tests.** The window is asserted arithmetically
  and expiry is forced via a DB update, so no test sleeps two minutes.
- **Peer-to-peer delivery not verified end-to-end.** No second Tailscale
  device was available; the local tests exercise the full HTTP path but not a
  cross-tailnet round trip.
- No new dependencies were added; root `Cargo.toml`/`Cargo.lock` unchanged.
