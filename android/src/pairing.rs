use crate::crypto_v2::{decrypt_delivery_token, parse_pairing_qr, ClientKeyPair, CryptoV2Error};
use crate::storage::{SecureStore, StorageError, StoredCredentials};
use harmonia_shared::{
    merge_endpoints, normalize_http_server_url, resolve_server_endpoint, verify_server_health,
    ApiClient, DeliveryAck, EncryptedDelivery, PairingRequest, SharedError, DISCOVERY_DEFAULT_PORT,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;
use zeroize::Zeroize;

/// Encrypted mid-pairing checkpoint saved in `SecureStore` so process kill or
/// transient network drops can resume polling/ACK without regenerating keys or
/// dropping the request ID. Wiped on completion, expiry, or rejection.
#[derive(Clone, Serialize, Deserialize)]
pub struct PendingPairingRecord {
    pub server_url: String,
    pub pairing_session_id: String,
    pub pairing_request_id: String,
    pub device_name: String,
    pub session_expires_at: String,
    pub client_secret_bytes: [u8; 32],
    /// Per-request capability stored sealed inside `SecureStore` while pending,
    /// cleared immediately on completion.
    pub delivery_capability: Option<String>,
    #[serde(default)]
    pub server_id: Option<String>,
    #[serde(default)]
    pub server_name: Option<String>,
    #[serde(default)]
    pub endpoint_urls: Vec<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

impl Zeroize for PendingPairingRecord {
    fn zeroize(&mut self) {
        self.server_url.zeroize();
        self.pairing_session_id.zeroize();
        self.pairing_request_id.zeroize();
        self.device_name.zeroize();
        self.session_expires_at.zeroize();
        self.client_secret_bytes.zeroize();
        if let Some(ref mut cap) = self.delivery_capability {
            cap.zeroize();
        }
        if let Some(ref mut sid) = self.server_id {
            sid.zeroize();
        }
        if let Some(ref mut sname) = self.server_name {
            sname.zeroize();
        }
        for u in &mut self.endpoint_urls {
            u.zeroize();
        }
        if let Some(ref mut k) = self.idempotency_key {
            k.zeroize();
        }
    }
}

impl Drop for PendingPairingRecord {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl std::fmt::Debug for PendingPairingRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingPairingRecord")
            .field("server_url", &self.server_url)
            .field("server_id", &self.server_id)
            .field("pairing_session_id", &self.pairing_session_id)
            .field("pairing_request_id", &self.pairing_request_id)
            .field("device_name", &self.device_name)
            .field("session_expires_at", &self.session_expires_at)
            .field("client_secret_bytes", &"<redacted>")
            .field(
                "delivery_capability",
                &self.delivery_capability.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingOutcome {
    WaitingForApproval {
        request_id: String,
        server_url: String,
    },
    RequestApprovedPendingCapability,
    StillPending,
    Connected {
        server_url: String,
        device_id: String,
    },
    Expired,
    Rejected,
}

#[derive(Debug, thiserror::Error)]
pub enum PairingError {
    #[error("{0}")]
    Crypto(#[from] CryptoV2Error),
    #[error("{0}")]
    Storage(#[from] StorageError),
    #[error("network/api failure: {0}")]
    Api(#[from] SharedError),
    #[error("invalid server URL: {0}")]
    InvalidUrl(String),
    #[error("missing active pairing request")]
    NoPendingPairing,
    #[error("delivery capability must be 64 hex characters")]
    InvalidCapabilityFormat,
    #[error("server returned expired delivery (410)")]
    DeliveryExpired,
    #[error("pairing request rejected by desktop")]
    RequestRejected,
    #[error("capability invalid or request still pending approval (401)")]
    UnauthorizedOrNotYetApproved,
    #[error("server protocol state conflict: {0}")]
    Conflict(String),
    #[error(
        "server does not support direct Pairing v3 (upgrade/restart server or use QR pairing)"
    )]
    UnsupportedServerPairingV3,
}

pub fn build_direct_pairing_request(
    device_name: &str,
    public_key_hex: String,
    client_capability_hex: String,
    idempotency_key: String,
) -> PairingRequest {
    PairingRequest {
        pairing_id: None,
        pairing_code: None,
        device_name: device_name.to_string(),
        device_type: Some("android".into()),
        public_key: public_key_hex,
        client_capability: Some(client_capability_hex),
        idempotency_key: Some(idempotency_key),
    }
}

pub fn build_qr_pairing_request(
    pairing_id: String,
    pairing_code: String,
    device_name: &str,
    public_key_hex: String,
    client_capability_hex: String,
    idempotency_key: String,
) -> PairingRequest {
    PairingRequest {
        pairing_id: Some(pairing_id),
        pairing_code: Some(pairing_code),
        device_name: device_name.to_string(),
        device_type: Some("android".into()),
        public_key: public_key_hex,
        client_capability: Some(client_capability_hex),
        idempotency_key: Some(idempotency_key),
    }
}

fn generate_capability_hex() -> String {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes);
    hex::encode(bytes)
}

pub struct PairingController {
    store: Arc<dyn SecureStore>,
}

impl PairingController {
    pub fn new(store: Arc<dyn SecureStore>) -> Self {
        Self { store }
    }

    pub fn load_pending(&self) -> Result<Option<PendingPairingRecord>, PairingError> {
        let Some(bytes) = self.store.load_pending_pairing_blob()? else {
            return Ok(None);
        };
        let rec: PendingPairingRecord =
            serde_json::from_slice(&bytes).map_err(|_| StorageError::Corrupted)?;
        Ok(Some(rec))
    }

    fn save_pending(&self, rec: &PendingPairingRecord) -> Result<(), PairingError> {
        let json = serde_json::to_vec(rec).map_err(|e| StorageError::Io(e.to_string()))?;
        self.store.save_pending_pairing_blob(&json)?;
        Ok(())
    }

    pub fn clear_pending(&self) -> Result<(), PairingError> {
        self.store.clear_pending_pairing_blob()?;
        Ok(())
    }

    /// Initiates a direct QR-free Pairing v3 request against a discovered or manually
    /// entered server address: verifies `/api/v1/health` identity first, generates
    /// an X25519 keypair + client poll capability + idempotency key, submits the request,
    /// and seals the pending state inside `SecureStore`.
    pub async fn submit_direct(
        &self,
        raw_server_url: &str,
        device_name: &str,
        known_endpoints: &[String],
    ) -> Result<PendingPairingRecord, PairingError> {
        let norm_url = normalize_http_server_url(raw_server_url)
            .map_err(|e| PairingError::InvalidUrl(e.to_string()))?;

        let probe_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(6))
            .build()
            .unwrap_or_default();
        let (verified_url, health) = verify_server_health(&probe_client, &norm_url).await?;
        if !health.pairing_v3 {
            return Err(PairingError::UnsupportedServerPairingV3);
        }

        let trimmed_name = device_name.trim();
        let name = if trimmed_name.is_empty() {
            "Harmonia Android"
        } else {
            trimmed_name
        };

        let keys = ClientKeyPair::generate();
        let client_cap = generate_capability_hex();
        let idem_key = Uuid::new_v4().to_string();

        let client = ApiClient::new(&verified_url, "");
        let req = build_direct_pairing_request(
            name,
            keys.public_key_hex(),
            client_cap.clone(),
            idem_key.clone(),
        );
        let resp = client.submit_pairing_request(&req).await?;
        let request_id = resp
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SharedError::InvalidResponse("missing pairing request id".into()))?
            .to_string();
        let pairing_session_id = resp
            .get("pairing_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SharedError::InvalidResponse("missing pairing session id".into()))?
            .to_string();
        let expires_at = resp
            .get("expires_at")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339());

        let rec = PendingPairingRecord {
            server_url: verified_url.clone(),
            pairing_session_id,
            pairing_request_id: request_id,
            device_name: name.to_string(),
            session_expires_at: expires_at,
            client_secret_bytes: keys.secret_bytes(),
            delivery_capability: Some(client_cap),
            server_id: (!health.server_id.trim().is_empty()).then_some(health.server_id),
            server_name: (!health.server_name.trim().is_empty()).then_some(health.server_name),
            endpoint_urls: merge_endpoints(&verified_url, known_endpoints, &[]),
            idempotency_key: Some(idem_key),
        };
        self.save_pending(&rec)?;
        Ok(rec)
    }

    /// Submit a scanned QR payload (`harmonia://pair?payload=...` or legacy JSON):
    /// 1. Validates QR JSON payload & expiry.
    /// 2. Verifies `/api/v1/health` before sending keys (allowing 404/405/501 only for minimal mocks).
    /// 3. Generates fresh X25519 keypair + client poll capability + idempotency key.
    /// 4. Submits `POST /api/v1/pairing/requests`.
    /// 5. Persists sealed `PendingPairingRecord` in `SecureStore`.
    pub async fn submit_qr(
        &self,
        raw_qr_json: &str,
        device_name: &str,
    ) -> Result<PendingPairingRecord, PairingError> {
        let payload = parse_pairing_qr(raw_qr_json, chrono::Utc::now())?;
        let probe_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(6))
            .build()
            .unwrap_or_default();

        let candidate_urls = merge_endpoints(&payload.server_url, &payload.endpoints, &[]);
        let mut active_url = payload.server_url.clone();
        let mut health_opt = None;
        let mut first_hard_err: Option<SharedError> = None;

        for candidate in &candidate_urls {
            match verify_server_health(&probe_client, candidate).await {
                Ok((verified_url, health)) => {
                    active_url = verified_url;
                    health_opt = Some(health);
                    first_hard_err = None;
                    break;
                }
                Err(SharedError::Http {
                    status: 404 | 405 | 501,
                    ..
                }) => {
                    active_url = candidate.clone();
                    health_opt = None;
                    first_hard_err = None;
                    break;
                }
                Err(e) => {
                    if first_hard_err.is_none() {
                        first_hard_err = Some(e);
                    }
                }
            }
        }
        if let Some(err) = first_hard_err {
            return Err(PairingError::Api(err));
        }

        let merged_endpoints = merge_endpoints(&active_url, &candidate_urls, &[]);

        let trimmed_name = device_name.trim();
        let name = if trimmed_name.is_empty() {
            "Harmonia Android"
        } else {
            trimmed_name
        };

        let keys = ClientKeyPair::generate();
        let client_cap = generate_capability_hex();
        let idem_key = Uuid::new_v4().to_string();
        let client = ApiClient::new(&active_url, "");

        let req = build_qr_pairing_request(
            payload.pairing_id.clone(),
            payload.pairing_code.clone(),
            name,
            keys.public_key_hex(),
            client_cap.clone(),
            idem_key.clone(),
        );
        let resp = client.submit_pairing_request(&req).await?;
        let request_id = resp
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SharedError::InvalidResponse("missing pairing request id".into()))?
            .to_string();

        let rec = PendingPairingRecord {
            server_url: active_url,
            pairing_session_id: payload.pairing_id,
            pairing_request_id: request_id,
            device_name: name.to_string(),
            session_expires_at: payload.expires_at,
            client_secret_bytes: keys.secret_bytes(),
            delivery_capability: Some(client_cap),
            server_id: health_opt
                .as_ref()
                .map(|h| h.server_id.trim().to_string())
                .filter(|s| !s.is_empty()),
            server_name: health_opt
                .as_ref()
                .map(|h| h.server_name.trim().to_string())
                .filter(|s| !s.is_empty()),
            endpoint_urls: merged_endpoints,
            idempotency_key: Some(idem_key),
        };
        self.save_pending(&rec)?;
        Ok(rec)
    }

    /// Save a scanned/entered 64-hex delivery capability inside the sealed
    /// pending record (legacy v2.1 server compatibility fallback).
    pub fn attach_capability(
        &self,
        capability: &str,
    ) -> Result<PendingPairingRecord, PairingError> {
        let normalized = capability.trim();
        let decoded = hex::decode(normalized).map_err(|_| PairingError::InvalidCapabilityFormat)?;
        if decoded.len() != 32 {
            return Err(PairingError::InvalidCapabilityFormat);
        }
        let mut rec = self.load_pending()?.ok_or(PairingError::NoPendingPairing)?;
        rec.delivery_capability = Some(normalized.to_string());
        self.save_pending(&rec)?;
        Ok(rec)
    }

    /// Poll `GET /api/v1/pairing/requests/{id}` with `Authorization: Bearer <capability>`,
    /// verify expiration and ciphertext/AAD, persist decrypted token inside `SecureStore`,
    /// and ONLY THEN call `POST /api/v1/pairing/requests/{id}/ack`.
    pub async fn poll_and_complete(
        &self,
        capability_override: Option<&str>,
    ) -> Result<PairingOutcome, PairingError> {
        let mut rec = self.load_pending()?.ok_or(PairingError::NoPendingPairing)?;

        if let Some(cap) = capability_override {
            let trimmed = cap.trim();
            if !trimmed.is_empty() {
                let decoded =
                    hex::decode(trimmed).map_err(|_| PairingError::InvalidCapabilityFormat)?;
                if decoded.len() != 32 {
                    return Err(PairingError::InvalidCapabilityFormat);
                }
                rec.delivery_capability = Some(trimmed.to_string());
                self.save_pending(&rec)?;
            }
        }

        let Some(ref capability) = rec.delivery_capability else {
            return Ok(PairingOutcome::RequestApprovedPendingCapability);
        };

        let mut active_url = rec.server_url.clone();
        let mut client = ApiClient::new(&active_url, "");
        let status_res = match client
            .pairing_status(&rec.pairing_request_id, capability)
            .await
        {
            Ok(v) => Ok(v),
            Err(SharedError::Network(_))
                if rec.endpoint_urls.len() > 1 || rec.server_id.is_some() =>
            {
                // If user roamed between LAN / Tailscale mid-pairing (via direct or QR), safely
                // switch only to endpoints matching the bound server_id.
                let http = reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(4))
                    .build()
                    .unwrap_or_default();
                if let Ok((resolved, _health, merged)) = resolve_server_endpoint(
                    &http,
                    rec.server_id.as_deref(),
                    &rec.server_url,
                    &rec.endpoint_urls,
                    rec.server_id.is_some(),
                    DISCOVERY_DEFAULT_PORT,
                )
                .await
                {
                    active_url = resolved;
                    rec.server_url = active_url.clone();
                    rec.endpoint_urls = merged;
                    let _ = self.save_pending(&rec);
                    client = ApiClient::new(&active_url, "");
                    client
                        .pairing_status(&rec.pairing_request_id, capability)
                        .await
                } else {
                    client
                        .pairing_status(&rec.pairing_request_id, capability)
                        .await
                }
            }
            other => other,
        };

        let value = match status_res {
            Ok(v) => v,
            Err(SharedError::Http { status: 410, .. }) => {
                let _ = self.clear_pending();
                return Ok(PairingOutcome::Expired);
            }
            Err(SharedError::Unauthorized) => {
                return Err(PairingError::UnauthorizedOrNotYetApproved);
            }
            Err(SharedError::Http {
                status: 409,
                message,
            }) => {
                return Err(PairingError::Conflict(message));
            }
            Err(e) => return Err(PairingError::Api(e)),
        };

        let status_str = value
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or_default();

        match status_str {
            "rejected" => {
                let _ = self.clear_pending();
                return Ok(PairingOutcome::Rejected);
            }
            "expired" => {
                let _ = self.clear_pending();
                return Ok(PairingOutcome::Expired);
            }
            "pending" => return Ok(PairingOutcome::StillPending),
            "delivery_acknowledged" => {
                if let Some(creds) = self.store.load_credentials()? {
                    let _ = self.clear_pending();
                    return Ok(PairingOutcome::Connected {
                        server_url: creds.server_url.clone(),
                        device_id: creds.device_id.clone().unwrap_or_default(),
                    });
                }
                let _ = self.clear_pending();
                return Err(PairingError::Conflict(
                    "delivery already acknowledged without local token".into(),
                ));
            }
            "approved_delivery_pending" => {}
            other => {
                return Err(PairingError::Conflict(format!(
                    "unexpected pairing status '{}'",
                    other
                )));
            }
        }

        let delivery: EncryptedDelivery = serde_json::from_value(value)
            .map_err(|e| SharedError::InvalidResponse(e.to_string()))?;

        if let Ok(exp) = chrono::DateTime::parse_from_rfc3339(&delivery.delivery_expires_at) {
            if exp < chrono::Utc::now() {
                let _ = self.clear_pending();
                return Err(PairingError::DeliveryExpired);
            }
        }

        let session_id = delivery
            .pairing_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&rec.pairing_session_id);
        let keys = ClientKeyPair::from_bytes(rec.client_secret_bytes);
        let token = decrypt_delivery_token(&keys, session_id, &delivery)?;

        // STRICT INVARIANT: Securely persist token inside Keystore BEFORE sending ACK.
        let creds = StoredCredentials {
            server_url: active_url.clone(),
            bearer_token: (*token).clone(),
            device_id: Some(delivery.device_id.clone()),
            server_id: rec.server_id.clone(),
            server_name: rec.server_name.clone(),
            endpoint_urls: merge_endpoints(&active_url, &rec.endpoint_urls, &[]),
        };
        self.store.save_credentials(&creds)?;

        let ack: DeliveryAck = match client
            .ack_pairing_request(&rec.pairing_request_id, capability)
            .await
        {
            Ok(a) => a,
            Err(SharedError::Http { status: 410, .. }) => {
                return Err(PairingError::DeliveryExpired);
            }
            Err(e) => return Err(PairingError::Api(e)),
        };

        if ack.status == "delivery_acknowledged" {
            let _ = self.clear_pending();
            let authed_client = ApiClient::new(&active_url, &creds.bearer_token);
            if let Ok(net_info) = authed_client.network_endpoints().await {
                let remote_urls: Vec<String> =
                    net_info.endpoints.into_iter().map(|e| e.url).collect();
                if !remote_urls.is_empty() {
                    let mut updated_creds = creds.clone();
                    updated_creds.endpoint_urls =
                        merge_endpoints(&active_url, &creds.endpoint_urls, &remote_urls);
                    if updated_creds.server_id.is_none() && !net_info.server_id.trim().is_empty() {
                        updated_creds.server_id = Some(net_info.server_id);
                    }
                    if updated_creds.server_name.is_none()
                        && !net_info.server_name.trim().is_empty()
                    {
                        updated_creds.server_name = Some(net_info.server_name);
                    }
                    let _ = self.store.save_credentials(&updated_creds);
                }
            }
            Ok(PairingOutcome::Connected {
                server_url: creds.server_url.clone(),
                device_id: delivery.device_id,
            })
        } else {
            Err(PairingError::Conflict(format!(
                "unexpected ack status '{}'",
                ack.status
            )))
        }
    }
}
