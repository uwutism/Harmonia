use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use harmonia_shared::{EncryptedDelivery, PairingPayload, PAIRING_VERSION};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey, SharedSecret, StaticSecret};
use zeroize::{Zeroize, Zeroizing};

const HKDF_INFO_PREFIX: &[u8] = b"harmonia-pairing-v2";
const NONCE_LEN: usize = 24;
const SALT_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryAad {
    pub version: u32,
    pub pairing_request_id: String,
    pub pairing_session_id: String,
    pub device_id: String,
    pub delivery_expires_at: String,
}

impl DeliveryAad {
    /// Exact byte serialization matching `server/src/crypto.rs::DeliveryAad::bytes`.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(HKDF_INFO_PREFIX);
        out.push(0);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.push(0);
        out.extend_from_slice(self.pairing_request_id.as_bytes());
        out.push(0);
        out.extend_from_slice(self.pairing_session_id.as_bytes());
        out.push(0);
        out.extend_from_slice(self.device_id.as_bytes());
        out.push(0);
        out.extend_from_slice(self.delivery_expires_at.as_bytes());
        out
    }
}

/// Client X25519 pairing keypair. Private key is zeroized on drop and wiped as
/// soon as pairing finishes, expires, or fails terminally.
#[derive(Clone)]
pub struct ClientKeyPair {
    secret_bytes: [u8; 32],
}

impl Zeroize for ClientKeyPair {
    fn zeroize(&mut self) {
        self.secret_bytes.zeroize();
    }
}

impl Drop for ClientKeyPair {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ClientKeyPair {
    pub fn generate() -> Self {
        let secret = StaticSecret::random();
        Self {
            secret_bytes: secret.to_bytes(),
        }
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self {
            secret_bytes: bytes,
        }
    }

    pub fn secret_bytes(&self) -> [u8; 32] {
        self.secret_bytes
    }

    pub fn public_key_hex(&self) -> String {
        let secret = StaticSecret::from(self.secret_bytes);
        let public = PublicKey::from(&secret);
        hex::encode(public.to_bytes())
    }
}

impl std::fmt::Debug for ClientKeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientKeyPair")
            .field("public_key_hex", &self.public_key_hex())
            .field("secret_bytes", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CryptoV2Error {
    #[error("invalid server ephemeral public key")]
    InvalidServerPublicKey,
    #[error("invalid nonce encoding or length")]
    InvalidNonce,
    #[error("invalid salt encoding or length")]
    InvalidSalt,
    #[error("invalid ciphertext encoding")]
    InvalidCiphertextHex,
    #[error("decryption failed or AAD mismatch")]
    DecryptionFailed,
    #[error("decrypted token is not valid UTF-8 or empty")]
    InvalidPlaintextToken,
    #[error("invalid QR payload: {0}")]
    InvalidQr(String),
}

/// Validate a scanned/pasted QR payload (`harmonia://pair?payload=<base64url>` or legacy v2 JSON)
/// strictly according to Pairing v2.1.
pub fn parse_pairing_qr(
    raw: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<PairingPayload, CryptoV2Error> {
    let json = harmonia_shared::extract_pairing_payload_json(raw)
        .map_err(|e| CryptoV2Error::InvalidQr(e.to_string()))?;
    let payload: PairingPayload =
        serde_json::from_str(json.trim()).map_err(|e| CryptoV2Error::InvalidQr(e.to_string()))?;

    if payload.version != PAIRING_VERSION {
        return Err(CryptoV2Error::InvalidQr(format!(
            "unsupported pairing version {}",
            payload.version
        )));
    }
    let parsed_url = url::Url::parse(payload.server_url.trim())
        .map_err(|_| CryptoV2Error::InvalidQr("invalid server_url".into()))?;
    if matches!(parsed_url.scheme(), "https" | "wss") {
        return Err(CryptoV2Error::InvalidQr(
            "HTTPS/WSS is not supported without verified TLS configuration; use plain http://"
                .into(),
        ));
    }
    if parsed_url.scheme() != "http" || parsed_url.host_str().is_none() {
        return Err(CryptoV2Error::InvalidQr(
            "server_url must use plain http:// with a valid host".into(),
        ));
    }
    if payload.pairing_id.trim().is_empty() {
        return Err(CryptoV2Error::InvalidQr("pairing_id is empty".into()));
    }
    let code_bytes = hex::decode(payload.pairing_code.trim())
        .map_err(|_| CryptoV2Error::InvalidQr("pairing_code must be valid hex".into()))?;
    if code_bytes.len() != 32 {
        return Err(CryptoV2Error::InvalidQr(
            "pairing_code must be 32 bytes (64 hex chars)".into(),
        ));
    }
    let exp = chrono::DateTime::parse_from_rfc3339(payload.expires_at.trim())
        .map_err(|_| CryptoV2Error::InvalidQr("invalid expires_at timestamp".into()))?;
    if exp < now {
        return Err(CryptoV2Error::InvalidQr("pairing session expired".into()));
    }

    let mut endpoints = Vec::new();
    for raw_ep in &payload.endpoints {
        let trimmed = raw_ep.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(ep_url) = url::Url::parse(trimmed) else {
            continue;
        };
        if ep_url.scheme() != "http" {
            continue;
        }
        let Some(host) = ep_url.host_str() else {
            continue;
        };
        let host_lower = host.trim_matches(['[', ']']).to_ascii_lowercase();
        if host_lower == "localhost"
            || host_lower == "127.0.0.1"
            || host_lower == "::1"
            || host_lower.starts_with("127.")
        {
            continue;
        }
        let normalized = ep_url.as_str().trim_end_matches('/').to_string();
        if !endpoints.contains(&normalized) {
            endpoints.push(normalized);
        }
    }

    Ok(PairingPayload {
        version: payload.version,
        server_url: parsed_url.as_str().trim_end_matches('/').to_string(),
        pairing_id: payload.pairing_id.trim().to_string(),
        pairing_code: payload.pairing_code.trim().to_string(),
        expires_at: payload.expires_at.trim().to_string(),
        endpoints,
    })
}

/// Decrypt an `EncryptedDelivery` returned by `GET /api/v1/pairing/requests/{id}`.
pub fn decrypt_delivery_token(
    client_keys: &ClientKeyPair,
    pairing_session_id: &str,
    delivery: &EncryptedDelivery,
) -> Result<Zeroizing<String>, CryptoV2Error> {
    let server_pub_bytes = hex::decode(delivery.ephemeral_public_key.trim())
        .map_err(|_| CryptoV2Error::InvalidServerPublicKey)?;
    let server_pub_arr: [u8; 32] = server_pub_bytes
        .try_into()
        .map_err(|_| CryptoV2Error::InvalidServerPublicKey)?;
    let server_public = PublicKey::from(server_pub_arr);

    let salt = hex::decode(delivery.payload_salt.trim()).map_err(|_| CryptoV2Error::InvalidSalt)?;
    if salt.len() != SALT_LEN {
        return Err(CryptoV2Error::InvalidSalt);
    }

    let nonce_bytes =
        hex::decode(delivery.payload_nonce.trim()).map_err(|_| CryptoV2Error::InvalidNonce)?;
    let nonce_arr: [u8; NONCE_LEN] = nonce_bytes
        .try_into()
        .map_err(|_| CryptoV2Error::InvalidNonce)?;
    let nonce = XNonce::from(nonce_arr);

    let ciphertext = hex::decode(delivery.encrypted_payload.trim())
        .map_err(|_| CryptoV2Error::InvalidCiphertextHex)?;

    let secret = StaticSecret::from(client_keys.secret_bytes);
    let shared: SharedSecret = secret.diffie_hellman(&server_public);

    let mut info = Vec::new();
    info.extend_from_slice(HKDF_INFO_PREFIX);
    info.push(0);
    info.extend_from_slice(delivery.id.as_bytes());
    info.push(0);
    info.extend_from_slice(delivery.device_id.as_bytes());

    let mut key = derive_hkdf_sha256(shared.as_bytes(), &salt, &info);
    let cipher =
        XChaCha20Poly1305::new_from_slice(&key).map_err(|_| CryptoV2Error::DecryptionFailed)?;

    let aad = DeliveryAad {
        version: PAIRING_VERSION,
        pairing_request_id: delivery.id.clone(),
        pairing_session_id: pairing_session_id.to_string(),
        device_id: delivery.device_id.clone(),
        delivery_expires_at: delivery.delivery_expires_at.clone(),
    };
    let aad_bytes = aad.bytes();

    let plain = cipher.decrypt(
        &nonce,
        Payload {
            msg: &ciphertext,
            aad: &aad_bytes,
        },
    );
    key.zeroize();

    let plain_bytes = plain.map_err(|_| CryptoV2Error::DecryptionFailed)?;
    let token_str =
        String::from_utf8(plain_bytes).map_err(|_| CryptoV2Error::InvalidPlaintextToken)?;
    if token_str.trim().is_empty() {
        return Err(CryptoV2Error::InvalidPlaintextToken);
    }
    Ok(Zeroizing::new(token_str))
}

fn derive_hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut okm = [0u8; 32];
    hk.expand(info, &mut okm).expect("HKDF expand 32 bytes");
    okm
}

#[cfg(test)]
mod qr_pairing_tests {
    use chrono::{Duration, Utc};
    use harmonia_shared::{encode_pairing_qr_uri, PairingPayload, PAIRING_VERSION};

    use super::{parse_pairing_qr, CryptoV2Error};

    fn valid_payload(now: chrono::DateTime<Utc>) -> PairingPayload {
        PairingPayload {
            version: PAIRING_VERSION,
            server_url: "http://100.78.60.25:8083".to_string(),
            pairing_id: "019d8f34-1234-7abc-8000-abcdef012345".to_string(),
            pairing_code: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
            expires_at: (now + Duration::minutes(5)).to_rfc3339(),
            endpoints: Vec::new(),
        }
    }

    #[test]
    fn accepts_harmonia_deep_link_uri_and_legacy_raw_json() {
        let now = Utc::now();
        let payload = valid_payload(now);

        let uri = encode_pairing_qr_uri(&payload).expect("encode deep link");
        assert!(uri.starts_with("harmonia://pair?payload="));
        let parsed_from_uri = parse_pairing_qr(&uri, now).expect("parse deep-link QR");
        assert_eq!(parsed_from_uri, payload);

        let raw_json = serde_json::to_string(&payload).unwrap();
        let parsed_from_json = parse_pairing_qr(&raw_json, now).expect("parse legacy v2 JSON");
        assert_eq!(parsed_from_json, payload);
    }

    #[test]
    fn rejects_wrong_scheme_host_padded_base64_or_malformed_deep_link() {
        let now = Utc::now();
        let payload = valid_payload(now);
        let raw_json = serde_json::to_string(&payload).unwrap();
        let uri = encode_pairing_qr_uri(&payload).unwrap();

        let bad_inputs = [
            uri.replace("harmonia://", "https://"),
            uri.replace("harmonia://", "http://"),
            uri.replace("harmonia://pair", "harmonia://other"),
            format!("{uri}=="),
            format!("{uri}#fragment"),
            "harmonia://pair".to_string(),
            "harmonia://pair?payload=".to_string(),
            "harmonia://pair?payload=not_valid_utf8_or_json".to_string(),
            raw_json.replace("\"version\":2", "\"version\":1"),
            raw_json.replace("http://100.78.60.25:8083", "https://100.78.60.25:8083"),
        ];
        for bad in bad_inputs {
            assert!(
                parse_pairing_qr(&bad, now).is_err(),
                "expected parse failure for: {bad}"
            );
        }

        // Expired session inside valid deep-link URI still fails cleanly
        let mut expired = payload.clone();
        expired.expires_at = (now - Duration::seconds(1)).to_rfc3339();
        let expired_uri = encode_pairing_qr_uri(&expired).unwrap();
        assert!(matches!(
            parse_pairing_qr(&expired_uri, now),
            Err(CryptoV2Error::InvalidQr(_))
        ));
    }
}
