# Server Compatibility Remediation Report

Date: 2026-11-26
Scope: remediation of the Harmonia server/shared API contract issues listed in
`docs/FULL_SYSTEM_COMPATIBILITY_AUDIT.md`, following the verification-only v2.1 work
(`docs/PAIRING_V2_1_FINAL_VERIFICATION.md`).

Work performed in `server/` and `shared/` only, plus server integration tests.
`desktop/`, `android/`, Gradle/Kotlin, and the Desktop Slint UI were not modified.
No production deployment, restart, migration, config, database, firewall, or
Tailscale change was made. `Cargo.lock` untouched; no dependencies added or
downloaded.

---

## 1. Changes by phase

### Phase 1 — Auth privilege separation (`server/src/api/mod.rs`)

- `auth_check` is the only auth gate, applied in `main.rs` via
  `from_fn_with_state(state, auth_check)`.
- Public allowlist (no credential required):
  - `GET /api/v1/health`
  - `POST /api/v1/pairing/requests`
  - `GET /api/v1/pairing/requests/{id}` (excluding `/pending`)
  - `POST /api/v1/pairing/requests/{id}/ack`
- Operator tokens from `[auth].tokens`: full access to all API routes.
- Paired device tokens (validated via hashed `devices.token_hash`,
  unrevoked, `last_seen_at` updated): **read-only** — `GET`/`HEAD` routes only,
  including the explicitly required `GET /api/v1/devices`. Any other method
  with a device token → `403 FORBIDDEN`.
- Missing or invalid token → `401 UNAUTHORIZED`.
- **Fail closed**: if `[auth].tokens` is empty, no operator access is granted;
  everything outside the public allowlist returns 401 (device tokens still work
  for read routes).
- The `?token=` query fallback (`query_token`) was **removed**. Header
  `Authorization: Bearer` is the only method; query tokens are ignored.

### Phase 2 — Unicode/case-insensitive search (`server/src/database/mod.rs`)

- New `sql_fold(expr)`: appends `REPLACE(expr, 'А', 'а') … REPLACE(expr, 'Я', 'я')`
  (all 32 uppercase Cyrillic letters) so SQL `LIKE` folding matches SQLite's
  Latin-only built-in behavior for Cyrillic.
- `search_tracks` lowercases the query (`q.to_lowercase()`) and matches against
  the folded artist name (`a.name`) and folded track `title`.
- No whole-library loading; same indexed query shape as before.
- Response type of `GET /api/v1/search` unchanged: `Vec<Track>`.
- `Альбом` and `альбом` now return identical results.
- Album-title matching remains **out of contract** (unchanged; documented in
  the API section below).

### Phase 3 — `Track.artist_ids` (`server/src/database/mod.rs`, `server/src/api/mod.rs`, `shared/src/models.rs`)

- `TrackRow` gains `artist_ids: Vec<Uuid>` (manual `FromRow` impl).
- New `fill_track_artist_ids(pool, rows)`: batched 1000 tracks per query against
  `track_artists`, ordered by `a.name, ta.track_id` → deterministic ordering.
- Shared `Track` gains `pub artist_ids: Vec<Uuid>` with `#[serde(default)]`
  (missing field deserializes to an empty array; serializes as an array of
  hyphenated UUID strings).
- Populated in: `GET /api/v1/tracks`, `GET /api/v1/tracks/{id}` (derived from
  the already-fetched artist list), `GET /api/v1/albums/{id}/tracks`,
  `GET /api/v1/search`, and `PATCH /api/v1/tracks/{id}` response.

### Phase 4 — Server correctness fixes

- `server/src/database/mod.rs`: `find_or_create_album` now returns
  `(AlbumRow, bool)` — `true` only when a new album row was inserted.
- `server/src/storage/scanner.rs`: `result.albums_added` increments only when
  the album was newly created (previously counted on every scan pass).
- `server/src/uploads.rs`: `safe_file_name` preserves Unicode; only control
  characters and path-unsafe characters (`/ \ : * ? " < > |`) are replaced
  with `_`. Unicode album names (e.g. `Моё Альбом`) now survive to disk.
- `server/src/audio/streaming.rs`: missing streaming MIME mappings added —
  `alac → audio/mp4`, `wma → audio/x-ms-wma`, `ape → audio/ape`,
  `aiff|aif → audio/x-aiff`.
- `server/src/uploads.rs`: `find_or_create_album` tuple call site updated.

### Phase 5 — Shared API safety (`shared/src/client.rs`)

- Removed `ApiClient::stream_url`, `ApiClient::artwork_url`, and
  `ApiClient::ws_url` — the three helpers that embedded `?token=` in URLs.
  They are dead (no caller in `desktop/`, `server/`, or `android/`) and broken
  (the server no longer accepts query tokens).
- All Bearer-based methods (`auth()`, `get_json`, `post_json`,
  `pairing_status`, `ack_pairing_request`, …) are unchanged.
- Consumers that stream/artwork/WS must send `Authorization: Bearer`
  themselves; the Desktop client already does
  (`desktop/src/streaming.rs` sets the header, no URL token).

---

## 2. Files changed

| File | Change |
|---|---|
| `server/src/api/mod.rs` | `auth_check` (Bearer-only, operator vs device, fail-closed, 401/403); `?token=` removed; `artist_ids` wired into track/album/search/update handlers |
| `server/src/main.rs` | Router layered with `auth_check`; `api_tokens` wiring |
| `server/src/database/mod.rs` | `TrackRow.artist_ids` + `FromRow`; `sql_fold`; folded `search_tracks`; `fill_track_artist_ids`; `find_or_create_album` returns `(AlbumRow, bool)` |
| `server/src/storage/scanner.rs` | `albums_added` counts only newly created albums |
| `server/src/uploads.rs` | Unicode-preserving `safe_file_name`; album tuple call site |
| `server/src/audio/streaming.rs` | MIME map: alac, wma, ape, aiff/aif |
| `shared/src/models.rs` | `Track.artist_ids: Vec<Uuid>` with `#[serde(default)]` |
| `shared/src/client.rs` | Removed `?token=` URL helpers (`stream_url`, `artwork_url`, `ws_url`) |
| `server/tests/integration_tests.rs` | New/extended regression tests (see §5) |
| `docs/PAIRING_V2_1_FINAL_VERIFICATION.md` | Created during prior verification-only phase |
| `docs/SERVER_COMPATIBILITY_REMEDIATION_REPORT.md` | This report |

---

## 3. Auth matrix

| Credential | Public allowlist | All other API routes |
|---|---|---|
| None | 200 (health, pairing submit/status/ack) | 401 |
| `Bearer <operator token from [auth].tokens>` | 200 | 200 (full access, all methods) |
| `Bearer <valid paired device token>` | 200 | GET/HEAD → 200 (incl. `GET /api/v1/devices`); any other method → 403 |
| `Bearer <unknown / revoked token>` | 200 (public routes don't check) | 401 |
| `[auth].tokens` empty | 200 | 401 for operator access (fail closed); device tokens still read-only as above |
| `?token=` query (any value) | ignored | 401 (no header) — query fallback removed |

Pairing security properties (unchanged, re-verified): device tokens stored
hashed only; no plaintext token in DB, responses, or logs; delivery capability
is a one-time Bearer capability; lifecycle
`pending → approved_delivery_pending → delivery_acknowledged`, terminal
`rejected` / `expired`.

---

## 4. API contract changes

1. **Auth**: `Authorization: Bearer` only. `?token=` query parameters no longer
   authenticate anything (previously accepted by the server on some routes).
2. **`Track` payload**: new field `artist_ids` — array of hyphenated UUID
   strings, deterministic (ordered by artist name, then `track_artists.track_id`),
   `#[serde(default)]` so a missing field deserializes to `[]`. Present in
   `GET /api/v1/tracks`, `GET /api/v1/tracks/{id}`,
   `GET /api/v1/albums/{id}/tracks`, `GET /api/v1/search`, and
   `PATCH /api/v1/tracks/{id}` responses. **Clients must use exactly this
   representation; no alternative serialization is permitted.**
3. **Search**: `GET /api/v1/search?q=` is now case-insensitive including
   Cyrillic (`Альбом` ≡ `альбом`), matching track titles and artist names.
   Matching against **album titles is out of contract** and intentionally not
   provided.
4. **`POST /api/v1/library/scan` response**: `albums_added` now counts only
   newly created albums (was inflated by repeated scans). `artists_added` is
   unchanged and **still increments unconditionally** — known limitation,
   out of scope for this remediation.
5. **Streaming**: `Content-Type` now correct for alac, wma, ape, aiff/aif
   (previously unset/incorrect for these extensions).
6. **Upload**: album directory names keep Unicode; only control and
   path-unsafe characters are replaced with `_`.
7. **Shared client**: `stream_url`/`artwork_url`/`ws_url` removed; streaming,
   artwork, and WebSocket URLs must be built without tokens and authenticated
   via the `Authorization: Bearer` header.

---

## 5. Tests and results

All in `server/tests/integration_tests.rs` (19 tests total), plus
`shared` unit tests (3). New or extended by this remediation:

| Test | Covers |
|---|---|
| `auth_enforced_when_tokens_configured` | Bearer OK; missing → 401; **`?token=t0k3n` → 401** (fallback gone); `GET /api/v1/health` public |
| `auth_fails_closed_when_no_tokens_configured` | empty `[auth].tokens` → 401 even with a Bearer header; allowlist still open |
| `static_bearer_token_regression` | static Bearer token works; absent token → 401 |
| `pairing_lifecycle_and_device_token_auth` | v2.1 lifecycle; device token: `GET /api/v1/devices` → 200, `POST /api/v1/library/scan` → **403** |
| `search_cyrillic_case_insensitive` | `Альбом` ≡ `альбом` for artist-name and title branches |
| `track_artist_ids_deterministic_and_default_empty` | `artist_ids` populated, deterministic order, `#[serde(default)]` behavior |
| `scan_albums_added_counts_new_albums_only` | second scan adds 0 albums (previously inflated) |
| `upload_preserves_unicode_album_name` | file lands under `Uploads/Моё Альбом/` |
| `stream_content_type_for_all_supported_formats` | Content-Type for all supported formats incl. alac/wma/ape/aiff |
| `shared` `pairing_poll_and_ack_use_bearer_header_not_url` | pairing poll/ACK carry the capability in the header only, never in the URL or query |

Existing tests also re-passed unmodified: `parse_range_behavior`,
`scan_idempotent_crud_and_stream`, `upload_tracks_with_collision_and_rejection`,
`sync_events_carry_type_and_revision`, `pairing_reject_and_approve_after_reject`,
`pairing_retryable_delivery_and_concurrent_polls`,
`pairing_no_plaintext_token_in_db`, `pairing_expired_delivery_not_handed_out`,
`pairing_capability_security`, `pairing_migration_legacy_state_mapping`.

### Focused runs (during development)

- `cargo test -p harmonia --test integration_tests --offline --locked -- search_cyrillic track_artist_ids`
  → `2 passed; 0 failed`, exit 0
- `cargo test -p harmonia --test integration_tests --offline --locked -- scan_albums_added upload_preserves_unicode stream_content_type`
  → `3 passed; 0 failed`, exit 0

---

## 6. Final validation (from `D:\harmonia`, after all edits)

| Command | Output (summary) | Exit code |
|---|---|---|
| `cargo fmt --all -- --check` | no diff (one `cargo fmt --all` pass was applied first to normalize formatting of the new code) | 0 |
| `cargo check --workspace --all-targets --offline --locked` | `Finished dev profile … in 51.50s`; warnings only, all pre-existing (dead code in `server/src/models/track.rs`, `filesystem.rs`, `XNonce::from_slice` deprecation) | 0 |
| `cargo test --workspace --offline --locked` | server lib unit tests: 6 passed; server bin unit tests: 6 passed; **integration tests: 19 passed; 0 failed**; desktop: 14 passed; shared: 3 passed; doc-tests: 0 | 0 |

---

## 7. Limitations and outstanding coordination

- **Gemini confirmation of `artist_ids` (UNRESOLVED)**: the field name
  `artist_ids`, the `#[serde(default)]` default, and serialization as an array
  of hyphenated UUID strings were implemented per the documented assumption.
  Gemini-side confirmation of the exact representation has **not** been
  received; the shared `Track` definition is the single source of truth and
  clients must not invent another representation.
- `artists_added` still increments unconditionally on every scan (known
  limitation; only `albums_added` was fixed, per scope).
- Album-title search is out of contract (title/artist only).
- `shared/src/client.rs` no longer exposes any URL helper for stream/artwork/WS;
  any future shared consumer must send the Bearer header itself.
- All changes are uncommitted (no Git repository metadata available in this
  environment).

---

## 8. Production-unchanged confirmation

- No deployment, restart, stop, or configuration change of the running
  server (PID 11744, `D:\harmonia\server\target\debug\harmonia.exe`).
- No migration applied: `0005` and later remain unapplied in production;
  production is still pre-v2.1.
- Database, firewall rules, and Tailscale configuration untouched.
- Health endpoint re-verified: `http://100.78.60.25:8083/api/v1/health`
  → `200 {"status":"ok"}` (verified as part of the earlier isolated run;
  the running process was not touched by any change in this remediation).
- `Cargo.lock` unchanged; no dependencies added or downloaded.
