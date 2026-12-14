use crate::crypto::{self, DeliveryAad};
use crate::state::AppState;
use crate::sync::events::make_event;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use uuid::Uuid;

type ApiError = (StatusCode, String);

const MAX_PENDING_PAIRING_REQUESTS: i64 = 25;
const PENDING_REQUEST_TTL_SECS: i64 = 300;
const DELIVERY_TTL_SECS: i64 = 120;

fn db_err(e: sqlx::Error) -> ApiError {
    match e {
        sqlx::Error::RowNotFound => (StatusCode::NOT_FOUND, "not found".into()),
        other => (StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn pending_request_expiry() -> String {
    (chrono::Utc::now() + chrono::Duration::seconds(PENDING_REQUEST_TTL_SECS)).to_rfc3339()
}

fn delivery_expiry() -> String {
    (chrono::Utc::now() + chrono::Duration::seconds(DELIVERY_TTL_SECS)).to_rfc3339()
}

fn publish_pairing_event(state: &AppState, event_type: &str, data: Value) {
    let rev = state.revision.load(Ordering::SeqCst);
    state.sync.publish(make_event(event_type, rev, data));
}

async fn expire_stale_pending_requests(state: &AppState) -> Result<(), ApiError> {
    let ts = now();
    sqlx::query(
        "UPDATE pairing_requests SET status = 'expired', updated_at = ? \
         WHERE status = 'pending' AND expires_at IS NOT NULL AND expires_at < ?",
    )
    .bind(&ts)
    .bind(&ts)
    .execute(&state.db)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Extract the delivery capability from the Authorization header.
/// It is never logged or returned.
fn capability_from_header(headers: &HeaderMap) -> Result<String, ApiError> {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let code = auth.strip_prefix("Bearer ").unwrap_or("").trim();
    if code.is_empty() {
        return Err((
            StatusCode::UNAUTHORIZED,
            "pairing capability required".into(),
        ));
    }
    Ok(code.to_string())
}

fn is_expired(expires_at: Option<&str>) -> bool {
    expires_at
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t < chrono::Utc::now())
        .unwrap_or(true)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingSession {
    pub pairing_id: String,
    pub pairing_code: String,
    pub expires_at: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairingRequestInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_code: Option<String>,
    pub device_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_type: Option<String>,
    pub public_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_capability: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingPairingRequest {
    pub id: String,
    pub pairing_id: String,
    pub device_name: String,
    pub device_type: String,
    pub public_key: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub device_type: String,
    pub created_at: String,
    pub last_seen_at: Option<String>,
    pub revoked_at: Option<String>,
}

/// Approval response for the desktop. When a client submits without
/// `client_capability` (legacy v2.1), `delivery_capability` is issued once;
/// when a v3 client owns its capability (`client_owned_capability`),
/// `delivery_capability` is empty and no manual copy is needed.
#[derive(Clone, Serialize, Deserialize)]
pub struct PairingApproval {
    pub device_id: String,
    pub status: String,
    pub delivery_capability: String,
    pub delivery_expires_at: String,
}

/// Never prints the capability.
impl std::fmt::Debug for PairingApproval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingApproval")
            .field("device_id", &self.device_id)
            .field("status", &self.status)
            .field("delivery_capability", &"<redacted>")
            .field("delivery_expires_at", &self.delivery_expires_at)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedDelivery {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_id: Option<String>,
    pub status: String,
    pub device_name: String,
    pub created_at: String,
    pub device_id: String,
    pub encrypted_payload: String,    // hex-encoded ciphertext
    pub payload_nonce: String,        // hex-encoded nonce
    pub payload_salt: String,         // hex-encoded salt
    pub ephemeral_public_key: String, // hex-encoded 32 bytes
    pub delivery_expires_at: String,
}

/// POST /api/v1/pairing/sessions — create a short-lived QR pairing session.
pub async fn create_session(
    State(state): State<Arc<AppState>>,
) -> Result<Json<PairingSession>, ApiError> {
    let pairing_id = Uuid::new_v4().to_string();
    let pairing_code = crypto::generate_pairing_code();
    let expires_at = (chrono::Utc::now() + chrono::Duration::seconds(90)).to_rfc3339();
    let ts = now();

    sqlx::query(
        "INSERT INTO pairing_sessions (id, code_hash, expires_at, status, created_at) VALUES (?, ?, ?, 'pending', ?)",
    )
    .bind(&pairing_id)
    .bind(crypto::hash_token(&pairing_code))
    .bind(&expires_at)
    .bind(&ts)
    .execute(&state.db)
    .await
    .map_err(db_err)?;

    Ok(Json(PairingSession {
        pairing_id,
        pairing_code,
        expires_at,
        status: "pending".into(),
    }))
}

/// GET /api/v1/pairing/sessions/{id} — check session status.
pub async fn get_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT id, expires_at, status FROM pairing_sessions WHERE id = ?")
            .bind(&id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_err)?;

    let Some((id, expires_at, status)) = row else {
        return Err((StatusCode::NOT_FOUND, "pairing session not found".into()));
    };

    Ok(Json(json!({
        "pairing_id": id,
        "expires_at": expires_at,
        "status": status,
    })))
}

fn validate_client_capability(raw: Option<&str>) -> Result<Option<(String, String)>, ApiError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let decoded = hex::decode(trimmed).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "client_capability must be hex-encoded".into(),
        )
    })?;
    if decoded.len() != 32 {
        return Err((
            StatusCode::BAD_REQUEST,
            "client_capability must be 32 bytes".into(),
        ));
    }
    let hash = crypto::hash_token(trimmed);
    Ok(Some((trimmed.to_string(), hash)))
}

/// POST /api/v1/pairing/requests — submit a pairing request.
/// Supports both QR session binding (`pairing_id` + `pairing_code`) and direct
/// discovery / manual address pairing (session fields omitted). Idempotent when
/// `idempotency_key` matches.
pub async fn submit_request(
    State(state): State<Arc<AppState>>,
    Json(input): Json<PairingRequestInput>,
) -> Result<Json<Value>, ApiError> {
    let name = input.device_name.trim();
    if name.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "device_name is required".into()));
    }

    let public_key = input.public_key.trim().to_string();
    let public_key_bytes = hex::decode(&public_key).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "public_key must be hex-encoded".into(),
        )
    })?;
    if public_key_bytes.len() != 32 {
        return Err((
            StatusCode::BAD_REQUEST,
            "public_key must be 32 bytes".into(),
        ));
    }

    let client_cap = validate_client_capability(input.client_capability.as_deref())?;
    let idempotency_key = input
        .idempotency_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref k) = idempotency_key {
        if k.len() > 128 {
            return Err((StatusCode::BAD_REQUEST, "idempotency_key too long".into()));
        }
    }

    let pid_opt = input
        .pairing_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pcode_opt = input
        .pairing_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match (pid_opt, pcode_opt) {
        (Some(_), None) | (None, Some(_)) => {
            return Err((
                StatusCode::BAD_REQUEST,
                "pairing_id and pairing_code must both be provided or both omitted".into(),
            ));
        }
        _ => {}
    }

    // Idempotent retry handling BEFORE creating duplicate rows or rechecking short QR TTL.
    if let Some(ref idem) = idempotency_key {
        let existing: Option<(String, String, String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, pairing_id, status, public_key, delivery_capability_hash, expires_at FROM pairing_requests WHERE idempotency_key = ?",
        )
        .bind(idem)
        .fetch_optional(&state.db)
        .await
        .map_err(db_err)?;

        if let Some((ex_id, ex_pid, ex_status, ex_pk, ex_cap_hash, ex_expires_at)) = existing {
            if ex_pk.as_deref() != Some(public_key.as_str()) {
                return Err((
                    StatusCode::CONFLICT,
                    "idempotency_key does not match public_key".into(),
                ));
            }
            if let Some(ref expected_hash) = ex_cap_hash {
                let Some((_, ref presented_hash)) = client_cap else {
                    return Err((
                        StatusCode::UNAUTHORIZED,
                        "matching client_capability required for idempotent retry".into(),
                    ));
                };
                if !crypto::constant_time_eq(expected_hash, presented_hash) {
                    return Err((
                        StatusCode::UNAUTHORIZED,
                        "client_capability mismatch on idempotent retry".into(),
                    ));
                }
            }
            match ex_status.as_str() {
                "expired" => {
                    return Err((StatusCode::GONE, "pairing request expired".into()));
                }
                "rejected" => {
                    return Err((StatusCode::CONFLICT, "pairing request was rejected".into()));
                }
                "pending"
                    if ex_expires_at
                        .as_deref()
                        .map(|e| is_expired(Some(e)))
                        .unwrap_or(false) =>
                {
                    let _ = sqlx::query(
                        "UPDATE pairing_requests SET status = 'expired', updated_at = ? WHERE id = ? AND status = 'pending'",
                    )
                    .bind(now())
                    .bind(&ex_id)
                    .execute(&state.db)
                    .await;
                    return Err((StatusCode::GONE, "pairing request expired".into()));
                }
                _ => {
                    return Ok(Json(json!({
                        "id": ex_id,
                        "pairing_id": ex_pid,
                        "status": ex_status,
                        "expires_at": ex_expires_at,
                        "idempotent": true,
                    })));
                }
            }
        }
    }

    expire_stale_pending_requests(&state).await?;

    let device_type = input
        .device_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_string();
    let ts = now();
    let req_expires_at = pending_request_expiry();
    let id = Uuid::new_v4().to_string();
    let cap_hash_opt = client_cap.as_ref().map(|(_, h)| h.clone());
    let client_owned_flag: i64 = if cap_hash_opt.is_some() { 1 } else { 0 };

    let resolved_pairing_id = match (pid_opt, pcode_opt) {
        (Some(pairing_id), Some(pairing_code)) => {
            let code_hash = crypto::hash_token(pairing_code);
            let session: Option<(String, String, String)> = sqlx::query_as(
                "SELECT id, expires_at, status FROM pairing_sessions WHERE id = ? AND code_hash = ?",
            )
            .bind(pairing_id)
            .bind(&code_hash)
            .fetch_optional(&state.db)
            .await
            .map_err(db_err)?;

            let Some((_, expires_at, status)) = session else {
                return Err((StatusCode::UNAUTHORIZED, "invalid pairing session".into()));
            };
            if status != "pending" {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "pairing session is not pending".into(),
                ));
            }
            if is_expired(Some(&expires_at)) {
                return Err((StatusCode::GONE, "pairing session expired".into()));
            }

            sqlx::query(
                "INSERT INTO pairing_requests (id, pairing_id, device_name, device_type, public_key, status, delivery_capability_hash, idempotency_key, expires_at, client_owned_capability, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 'pending', ?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(pairing_id)
            .bind(name)
            .bind(&device_type)
            .bind(&public_key)
            .bind(&cap_hash_opt)
            .bind(&idempotency_key)
            .bind(&req_expires_at)
            .bind(client_owned_flag)
            .bind(&ts)
            .bind(&ts)
            .execute(&state.db)
            .await
            .map_err(db_err)?;

            pairing_id.to_string()
        }
        (None, None) => {
            let active_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pairing_requests WHERE status = 'pending'",
            )
            .fetch_one(&state.db)
            .await
            .map_err(db_err)?;
            if active_count >= MAX_PENDING_PAIRING_REQUESTS {
                return Err((
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many pending pairing requests".into(),
                ));
            }

            let direct_pairing_id = Uuid::new_v4().to_string();
            let direct_code_hash = crypto::hash_token(&crypto::generate_pairing_code());
            let mut tx = state.db.begin().await.map_err(db_err)?;

            sqlx::query(
                "INSERT INTO pairing_sessions (id, code_hash, expires_at, status, created_at) VALUES (?, ?, ?, 'direct', ?)",
            )
            .bind(&direct_pairing_id)
            .bind(&direct_code_hash)
            .bind(&req_expires_at)
            .bind(&ts)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

            sqlx::query(
                "INSERT INTO pairing_requests (id, pairing_id, device_name, device_type, public_key, status, delivery_capability_hash, idempotency_key, expires_at, client_owned_capability, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 'pending', ?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(&direct_pairing_id)
            .bind(name)
            .bind(&device_type)
            .bind(&public_key)
            .bind(&cap_hash_opt)
            .bind(&idempotency_key)
            .bind(&req_expires_at)
            .bind(client_owned_flag)
            .bind(&ts)
            .bind(&ts)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

            tx.commit().await.map_err(db_err)?;
            direct_pairing_id
        }
        _ => unreachable!(),
    };

    publish_pairing_event(
        &state,
        "pairing.requested",
        json!({ "id": id, "device_name": name, "device_type": device_type }),
    );

    Ok(Json(json!({
        "id": id,
        "pairing_id": resolved_pairing_id,
        "status": "pending",
        "expires_at": req_expires_at,
    })))
}

/// Validate the delivery capability (from the Authorization header) against
/// an exact request id. Only the request's stored capability hash is used.
async fn validate_delivery_capability(
    state: &AppState,
    id: &str,
    capability: &str,
) -> Result<(), ApiError> {
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT delivery_capability_hash FROM pairing_requests WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_err)?;

    let Some((cap_hash,)) = row else {
        return Err((StatusCode::NOT_FOUND, "pairing request not found".into()));
    };

    let Some(cap_hash) = cap_hash else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "invalid delivery capability".into(),
        ));
    };

    if !crypto::constant_time_eq(&cap_hash, &crypto::hash_token(capability)) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "invalid delivery capability".into(),
        ));
    }
    Ok(())
}

/// GET /api/v1/pairing/requests/{id} — poll status or fetch encrypted delivery.
/// Authenticated with the per-request capability in the Authorization header only.
pub async fn get_request_status(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let capability = capability_from_header(&headers)?;
    validate_delivery_capability(&state, &id, &capability).await?;

    let row: Option<(
        String,
        String,
        String,
        Option<String>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
    )> = sqlx::query_as(
        "SELECT pairing_id, status, device_name, device_id, encrypted_payload, payload_nonce, payload_salt, ephemeral_public_key, delivery_expires_at, expires_at, created_at FROM pairing_requests WHERE id = ?",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_err)?;

    let Some((
        pairing_id,
        status,
        device_name,
        device_id,
        encrypted_payload,
        payload_nonce,
        payload_salt,
        ephemeral_public_key,
        delivery_expires_at,
        expires_at,
        created_at,
    )) = row
    else {
        return Err((StatusCode::NOT_FOUND, "pairing request not found".into()));
    };

    match status.as_str() {
        "pending" => {
            if expires_at
                .as_deref()
                .map(|e| is_expired(Some(e)))
                .unwrap_or(false)
            {
                let ts = now();
                sqlx::query(
                    "UPDATE pairing_requests SET status = 'expired', updated_at = ? WHERE id = ? AND status = 'pending'",
                )
                .bind(&ts)
                .bind(&id)
                .execute(&state.db)
                .await
                .map_err(db_err)?;
                return Err((StatusCode::GONE, "pairing request expired".into()));
            }
            Ok(Json(json!({
                "id": id,
                "pairing_id": pairing_id,
                "status": "pending",
                "expires_at": expires_at,
            })))
        }
        "approved_delivery_pending" => {
            if is_expired(delivery_expires_at.as_deref()) {
                sqlx::query(
                    "UPDATE pairing_requests SET status = 'expired', encrypted_payload = NULL, payload_nonce = NULL, payload_salt = NULL, ephemeral_public_key = NULL, updated_at = ? WHERE id = ? AND status = 'approved_delivery_pending' AND delivery_expires_at IS NOT NULL AND delivery_expires_at < ?",
                )
                .bind(now())
                .bind(&id)
                .bind(now())
                .execute(&state.db)
                .await
                .map_err(db_err)?;
                return Err((StatusCode::GONE, "delivery expired".into()));
            }

            let (Some(ciphertext), Some(nonce), Some(salt), Some(eph_pub), Some(exp)) = (
                encrypted_payload,
                payload_nonce,
                payload_salt,
                ephemeral_public_key,
                delivery_expires_at,
            ) else {
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "missing delivery payload".into(),
                ));
            };

            let delivery = EncryptedDelivery {
                id: id.clone(),
                pairing_id: Some(pairing_id),
                status: status.clone(),
                device_name,
                created_at,
                device_id: device_id.unwrap_or_default(),
                encrypted_payload: hex::encode(ciphertext),
                payload_nonce: hex::encode(nonce),
                payload_salt: hex::encode(salt),
                ephemeral_public_key: eph_pub,
                delivery_expires_at: exp,
            };
            Ok(Json(serde_json::to_value(delivery).unwrap()))
        }
        "expired" => Err((StatusCode::GONE, "delivery expired".into())),
        other => Ok(Json(json!({ "id": id, "status": other }))),
    }
}

/// POST /api/v1/pairing/requests/{id}/ack — acknowledge delivery of the
/// encrypted token. Authenticated with the delivery capability in the
/// Authorization header only. Idempotent: a duplicate ACK succeeds.
pub async fn ack_request(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let capability = capability_from_header(&headers)?;
    validate_delivery_capability(&state, &id, &capability).await?;

    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT status, delivery_expires_at FROM pairing_requests WHERE id = ?")
            .bind(&id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_err)?;

    let Some((status, delivery_expires_at)) = row else {
        return Err((StatusCode::NOT_FOUND, "pairing request not found".into()));
    };

    if status == "approved_delivery_pending" && !is_expired(delivery_expires_at.as_deref()) {
        let ts = now();
        let res = sqlx::query(
            "UPDATE pairing_requests SET status = 'delivery_acknowledged', acknowledged_at = ?, encrypted_payload = NULL, payload_nonce = NULL, payload_salt = NULL, ephemeral_public_key = NULL, updated_at = ? WHERE id = ? AND status = 'approved_delivery_pending' AND delivery_expires_at IS NOT NULL AND delivery_expires_at >= ?",
        )
        .bind(&ts)
        .bind(&ts)
        .bind(&id)
        .bind(now())
        .execute(&state.db)
        .await
        .map_err(db_err)?;
        if res.rows_affected() == 1 {
            publish_pairing_event(&state, "pairing.acknowledged", json!({ "id": id }));
            return Ok(Json(
                json!({ "status": "delivery_acknowledged", "acknowledged_at": ts }),
            ));
        }
    }

    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT status, acknowledged_at FROM pairing_requests WHERE id = ?")
            .bind(&id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_err)?;
    let (status, acknowledged_at) = row.expect("validated above");

    match status.as_str() {
        "delivery_acknowledged" => Ok(Json(json!({
            "status": status,
            "acknowledged_at": acknowledged_at,
        }))),
        "expired" => Err((StatusCode::GONE, "delivery expired".into())),
        "approved_delivery_pending" => {
            sqlx::query(
                "UPDATE pairing_requests SET status = 'expired', encrypted_payload = NULL, payload_nonce = NULL, payload_salt = NULL, ephemeral_public_key = NULL, updated_at = ? WHERE id = ? AND status = 'approved_delivery_pending' AND delivery_expires_at IS NOT NULL AND delivery_expires_at < ?",
            )
            .bind(now())
            .bind(&id)
            .bind(now())
            .execute(&state.db)
            .await
            .map_err(db_err)?;
            Err((StatusCode::GONE, "delivery expired".into()))
        }
        _ => Err((StatusCode::CONFLICT, "delivery not pending".into())),
    }
}

/// GET /api/v1/pairing/requests/pending — list pending requests (authenticated).
pub async fn list_pending(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<PendingPairingRequest>>, ApiError> {
    expire_stale_pending_requests(&state).await?;

    let rows: Vec<(String, String, String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT id, pairing_id, device_name, device_type, public_key, created_at FROM pairing_requests WHERE status = 'pending' ORDER BY created_at ASC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_err)?;

    let out = rows
        .into_iter()
        .map(
            |(id, pairing_id, device_name, device_type, public_key, created_at)| {
                PendingPairingRequest {
                    id,
                    pairing_id,
                    device_name,
                    device_type,
                    public_key,
                    created_at,
                }
            },
        )
        .collect();

    Ok(Json(out))
}

/// POST /api/v1/pairing/requests/{id}/approve — approve a pending request.
/// Safe and idempotent if repeated for an already-approved request (never
/// creates duplicate device rows and never re-issues a once-only server capability).
pub async fn approve_request(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<PairingApproval>, ApiError> {
    let row: Option<(
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        Option<String>,
        Option<String>,
        i64,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT id, device_name, device_type, public_key, pairing_id, status, device_id, delivery_expires_at, client_owned_capability, expires_at FROM pairing_requests WHERE id = ?",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_err)?;

    let Some((
        _,
        device_name,
        device_type,
        public_key,
        pairing_id,
        status,
        existing_device_id,
        existing_delivery_expires_at,
        client_owned_capability,
        expires_at,
    )) = row
    else {
        return Err((
            StatusCode::NOT_FOUND,
            "pending pairing request not found".into(),
        ));
    };

    match status.as_str() {
        "rejected" => {
            return Err((
                StatusCode::NOT_FOUND,
                "pending pairing request not found".into(),
            ));
        }
        "expired" => {
            return Err((StatusCode::GONE, "pairing request expired".into()));
        }
        "approved_delivery_pending" | "delivery_acknowledged" => {
            return Ok(Json(PairingApproval {
                device_id: existing_device_id.unwrap_or_default(),
                status,
                delivery_capability: String::new(),
                delivery_expires_at: existing_delivery_expires_at.unwrap_or_default(),
            }));
        }
        "pending" => {}
        _ => {
            return Err((StatusCode::CONFLICT, "invalid pairing request state".into()));
        }
    }

    if expires_at
        .as_deref()
        .map(|e| is_expired(Some(e)))
        .unwrap_or(false)
    {
        let _ = sqlx::query(
            "UPDATE pairing_requests SET status = 'expired', updated_at = ? WHERE id = ? AND status = 'pending'",
        )
        .bind(now())
        .bind(&id)
        .execute(&state.db)
        .await;
        return Err((StatusCode::GONE, "pairing request expired".into()));
    }

    let Some(public_key) = public_key else {
        return Err((
            StatusCode::BAD_REQUEST,
            "pairing request is missing a public key".into(),
        ));
    };

    let public_key_bytes = hex::decode(&public_key)
        .map_err(|_| (StatusCode::BAD_REQUEST, "invalid public key".into()))?;
    if public_key_bytes.len() != 32 {
        return Err((StatusCode::BAD_REQUEST, "invalid public key".into()));
    }

    let token = crypto::generate_token();
    let token_hash = crypto::hash_token(&token);
    let device_id = Uuid::new_v4().to_string();
    let ts = now();
    let delivery_expires_at = delivery_expiry();

    let (returned_capability, cap_hash_to_write): (String, Option<String>) =
        if client_owned_capability != 0 {
            (String::new(), None)
        } else {
            let cap = crypto::generate_capability();
            let hash = crypto::hash_token(&cap);
            (cap, Some(hash))
        };

    let aad = DeliveryAad {
        version: 2,
        pairing_request_id: id.clone(),
        pairing_session_id: pairing_id,
        device_id: device_id.clone(),
        delivery_expires_at: delivery_expires_at.clone(),
    };

    let encrypted = crypto::encrypt_token(&token, &public_key, &aad)
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("encryption failed: {}", e)))?;

    let mut tx = state.db.begin().await.map_err(db_err)?;

    sqlx::query(
        "INSERT INTO devices (id, name, device_type, token_hash, created_at, last_seen_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&device_id)
    .bind(&device_name)
    .bind(&device_type)
    .bind(&token_hash)
    .bind(&ts)
    .bind(&ts)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;

    let res = if let Some(ref cap_hash) = cap_hash_to_write {
        sqlx::query(
            "UPDATE pairing_requests SET status = 'approved_delivery_pending', device_id = ?, token_hash = ?, encrypted_payload = ?, payload_nonce = ?, payload_salt = ?, ephemeral_public_key = ?, delivery_capability_hash = ?, delivery_expires_at = ?, plaintext_token = NULL, updated_at = ? WHERE id = ? AND status = 'pending'",
        )
        .bind(&device_id)
        .bind(&token_hash)
        .bind(&encrypted.ciphertext)
        .bind(&encrypted.nonce)
        .bind(&encrypted.salt)
        .bind(&encrypted.ephemeral_public_key)
        .bind(cap_hash)
        .bind(&encrypted.delivery_expires_at)
        .bind(&ts)
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
    } else {
        sqlx::query(
            "UPDATE pairing_requests SET status = 'approved_delivery_pending', device_id = ?, token_hash = ?, encrypted_payload = ?, payload_nonce = ?, payload_salt = ?, ephemeral_public_key = ?, delivery_expires_at = ?, plaintext_token = NULL, updated_at = ? WHERE id = ? AND status = 'pending'",
        )
        .bind(&device_id)
        .bind(&token_hash)
        .bind(&encrypted.ciphertext)
        .bind(&encrypted.nonce)
        .bind(&encrypted.salt)
        .bind(&encrypted.ephemeral_public_key)
        .bind(&encrypted.delivery_expires_at)
        .bind(&ts)
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
    };

    if res.rows_affected() == 0 {
        drop(tx);
        let reread: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT status, device_id, delivery_expires_at FROM pairing_requests WHERE id = ?",
        )
        .bind(&id)
        .fetch_optional(&state.db)
        .await
        .map_err(db_err)?;
        if let Some((st, dev, exp)) = reread {
            if st == "approved_delivery_pending" || st == "delivery_acknowledged" {
                return Ok(Json(PairingApproval {
                    device_id: dev.unwrap_or_default(),
                    status: st,
                    delivery_capability: String::new(),
                    delivery_expires_at: exp.unwrap_or_default(),
                }));
            }
        }
        return Err((
            StatusCode::CONFLICT,
            "pairing request was already processed".into(),
        ));
    }

    tx.commit().await.map_err(db_err)?;

    publish_pairing_event(
        &state,
        "pairing.approved",
        json!({ "id": id, "device_id": device_id }),
    );

    Ok(Json(PairingApproval {
        device_id,
        status: "approved_delivery_pending".into(),
        delivery_capability: returned_capability,
        delivery_expires_at,
    }))
}

/// POST /api/v1/pairing/requests/{id}/reject — reject a pending request.
pub async fn reject_request(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let res = sqlx::query(
        "UPDATE pairing_requests SET status = 'rejected', updated_at = ? WHERE id = ? AND status = 'pending'",
    )
    .bind(now())
    .bind(&id)
    .execute(&state.db)
    .await
    .map_err(db_err)?;

    if res.rows_affected() == 0 {
        return Err((
            StatusCode::NOT_FOUND,
            "pending pairing request not found".into(),
        ));
    }

    publish_pairing_event(&state, "pairing.rejected", json!({ "id": id }));
    Ok(Json(json!({ "rejected": true })))
}

/// GET /api/v1/devices — list devices (authenticated).
pub async fn list_devices(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<Device>>, ApiError> {
    let rows: Vec<(String, String, String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT id, name, device_type, created_at, last_seen_at, revoked_at FROM devices ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_err)?;

    let out = rows
        .into_iter()
        .map(
            |(id, name, device_type, created_at, last_seen_at, revoked_at)| Device {
                id,
                name,
                device_type,
                created_at,
                last_seen_at,
                revoked_at,
            },
        )
        .collect();

    Ok(Json(out))
}

/// PATCH /api/v1/devices/{id} — rename a device.
pub async fn rename_device(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(input): Json<RenameInput>,
) -> Result<Json<Device>, ApiError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "name is required".into()));
    }

    let res = sqlx::query("UPDATE devices SET name = ? WHERE id = ?")
        .bind(name)
        .bind(&id)
        .execute(&state.db)
        .await
        .map_err(db_err)?;

    if res.rows_affected() == 0 {
        return Err((StatusCode::NOT_FOUND, "device not found".into()));
    }

    let row: (String, String, String, String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT id, name, device_type, created_at, last_seen_at, revoked_at FROM devices WHERE id = ?",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await
    .map_err(db_err)?;

    publish_pairing_event(&state, "device.renamed", json!({ "id": id, "name": row.1 }));

    Ok(Json(Device {
        id: row.0,
        name: row.1,
        device_type: row.2,
        created_at: row.3,
        last_seen_at: row.4,
        revoked_at: row.5,
    }))
}

#[derive(Debug, Clone, Deserialize)]
pub struct RenameInput {
    pub name: String,
}

/// DELETE /api/v1/devices/{id} — revoke a device.
pub async fn revoke_device(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let res = sqlx::query("UPDATE devices SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
        .bind(now())
        .bind(&id)
        .execute(&state.db)
        .await
        .map_err(db_err)?;

    if res.rows_affected() == 0 {
        return Err((
            StatusCode::NOT_FOUND,
            "device not found or already revoked".into(),
        ));
    }

    publish_pairing_event(&state, "device.revoked", json!({ "id": id }));
    Ok(Json(json!({ "revoked": true })))
}

/// DELETE /api/v1/devices/revoked/{id} — permanently delete a single revoked device.
/// Rejects active (non-revoked) devices with 409 Conflict and missing IDs with 404 Not Found.
pub async fn delete_revoked_device(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "device id is required".into()));
    }

    let mut tx = state.db.begin().await.map_err(db_err)?;
    let existing: Option<(Option<String>,)> =
        sqlx::query_as("SELECT revoked_at FROM devices WHERE id = ?")
            .bind(trimmed)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;

    match existing {
        None => {
            return Err((StatusCode::NOT_FOUND, "device not found".into()));
        }
        Some((None,)) => {
            return Err((
                StatusCode::CONFLICT,
                "cannot delete an active device; revoke it first".into(),
            ));
        }
        Some((Some(_),)) => {}
    }

    sqlx::query("DELETE FROM devices WHERE id = ? AND revoked_at IS NOT NULL")
        .bind(trimmed)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;

    publish_pairing_event(&state, "device.deleted", json!({ "id": trimmed }));
    Ok(Json(json!({ "deleted": true, "id": trimmed })))
}

/// DELETE /api/v1/devices/revoked — permanently delete all revoked devices in one transaction.
pub async fn delete_all_revoked_devices(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, ApiError> {
    let mut tx = state.db.begin().await.map_err(db_err)?;
    let ids: Vec<(String,)> =
        sqlx::query_as("SELECT id FROM devices WHERE revoked_at IS NOT NULL")
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;

    let deleted_ids: Vec<String> = ids.into_iter().map(|(id,)| id).collect();
    if !deleted_ids.is_empty() {
        sqlx::query("DELETE FROM devices WHERE revoked_at IS NOT NULL")
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
    }
    tx.commit().await.map_err(db_err)?;

    let deleted_count = deleted_ids.len();
    if deleted_count > 0 {
        publish_pairing_event(
            &state,
            "devices.revoked_cleared",
            json!({ "deleted_ids": deleted_ids, "deleted_count": deleted_count }),
        );
    }

    Ok(Json(json!({
        "deleted_count": deleted_count,
        "deleted_ids": deleted_ids
    })))
}

/// Validate a bearer token against the devices table (used by auth middleware).
/// Returns the active device ID when valid and unrevoked.
pub async fn validate_device_token(state: &AppState, token: &str) -> Option<String> {
    let hash = crypto::hash_token(token);
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT id FROM devices WHERE token_hash = ? AND revoked_at IS NULL LIMIT 1",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await
    .unwrap_or(None);

    if let Some((device_id,)) = row {
        let _ = sqlx::query("UPDATE devices SET last_seen_at = ? WHERE id = ?")
            .bind(now())
            .bind(&device_id)
            .execute(&state.db)
            .await;
        Some(device_id)
    } else {
        None
    }
}

/// Returns `true` if `device_id` exists and has not been revoked.
pub async fn is_device_active(state: &AppState, device_id: &str) -> bool {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT id FROM devices WHERE id = ? AND revoked_at IS NULL LIMIT 1")
            .bind(device_id)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
    row.is_some()
}

#[cfg(test)]
mod tests {
    use super::PairingRequestInput;

    #[test]
    fn pairing_request_input_deserializes_direct_and_qr_payloads() {
        let android_direct_json = serde_json::json!({
            "device_name": "OnePlus 13",
            "device_type": "android",
            "public_key": "11".repeat(32),
            "client_capability": "22".repeat(32),
            "idempotency_key": "11111111-1111-4111-8111-111111111111"
        })
        .to_string();

        let direct: PairingRequestInput = serde_json::from_str(&android_direct_json).unwrap();
        assert_eq!(direct.pairing_id, None);
        assert_eq!(direct.pairing_code, None);
        assert_eq!(direct.device_name, "OnePlus 13");
        assert_eq!(direct.device_type.as_deref(), Some("android"));
        assert!(direct.client_capability.is_some());
        assert!(direct.idempotency_key.is_some());

        let with_nulls: PairingRequestInput = serde_json::from_str(&format!(
            r#"{{"pairing_id":null,"pairing_code":null,"device_name":"Nulls","public_key":"{}"}}"#,
            "33".repeat(32)
        ))
        .unwrap();
        assert_eq!(with_nulls.pairing_id, None);
        assert_eq!(with_nulls.pairing_code, None);
        assert_eq!(with_nulls.device_type, None);

        let with_qr: PairingRequestInput = serde_json::from_str(&format!(
            r#"{{"pairing_id":"sess-99","pairing_code":"{}","device_name":"QR Phone","device_type":"android","public_key":"{}","client_capability":"{}"}}"#,
            "44".repeat(32),
            "55".repeat(32),
            "66".repeat(32)
        ))
        .unwrap();
        assert_eq!(with_qr.pairing_id.as_deref(), Some("sess-99"));
        assert_eq!(
            with_qr.pairing_code.as_deref(),
            Some("44".repeat(32).as_str())
        );
    }
}
