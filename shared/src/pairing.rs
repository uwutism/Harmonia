use serde::{Deserialize, Serialize};
use url::Url;

/// Custom deep-link URI scheme for Harmonia pairing QR codes.
pub const PAIRING_DEEP_LINK_SCHEME: &str = "harmonia";
/// Custom deep-link URI host for Harmonia pairing QR codes.
pub const PAIRING_DEEP_LINK_HOST: &str = "pair";
/// Query parameter carrying the unpadded Base64URL-encoded JSON pairing payload.
pub const PAIRING_DEEP_LINK_QUERY_KEY: &str = "payload";

/// Protocol version for pairing Security v2.
pub const PAIRING_VERSION: u32 = 2;

/// Short-lived, one-time pairing session payload carried by the QR code.
/// Contains no permanent credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairingPayload {
    pub version: u32,
    pub server_url: String,
    pub pairing_id: String,
    pub pairing_code: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<String>,
}

/// Errors produced when encoding or decoding a `harmonia://pair` QR payload URI.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairingQrUriError {
    #[error("failed to serialize pairing payload: {0}")]
    Serialize(String),
    #[error("failed to construct pairing URI: {0}")]
    BuildUri(String),
    #[error("invalid pairing URI: {0}")]
    InvalidUri(String),
    #[error("unsupported pairing URI scheme '{0}' (expected 'harmonia')")]
    UnsupportedScheme(String),
    #[error("unsupported pairing URI host (expected 'pair')")]
    UnsupportedHost,
    #[error("unexpected pairing URI authority, path, or fragment")]
    UnexpectedAuthorityPathOrFragment,
    #[error("missing, empty, duplicate, or invalid 'payload' query parameter")]
    InvalidQueryPayload,
    #[error("invalid unpadded Base64URL pairing payload: {0}")]
    InvalidBase64Url(String),
    #[error("pairing payload is not valid UTF-8")]
    InvalidUtf8,
}

const BASE64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Encode arbitrary bytes using strict RFC 4648 URL-safe Base64 without `=` padding.
pub fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut chunks = input.chunks_exact(3);
    for chunk in &mut chunks {
        let n = ((chunk[0] as usize) << 16) | ((chunk[1] as usize) << 8) | (chunk[2] as usize);
        out.push(BASE64URL_ALPHABET[(n >> 18) & 0x3f] as char);
        out.push(BASE64URL_ALPHABET[(n >> 12) & 0x3f] as char);
        out.push(BASE64URL_ALPHABET[(n >> 6) & 0x3f] as char);
        out.push(BASE64URL_ALPHABET[n & 0x3f] as char);
    }
    match chunks.remainder() {
        [] => {}
        [b0] => {
            let n = (*b0 as usize) << 4;
            out.push(BASE64URL_ALPHABET[(n >> 6) & 0x3f] as char);
            out.push(BASE64URL_ALPHABET[n & 0x3f] as char);
        }
        [b0, b1] => {
            let n = ((*b0 as usize) << 10) | ((*b1 as usize) << 2);
            out.push(BASE64URL_ALPHABET[(n >> 12) & 0x3f] as char);
            out.push(BASE64URL_ALPHABET[(n >> 6) & 0x3f] as char);
            out.push(BASE64URL_ALPHABET[n & 0x3f] as char);
        }
        _ => unreachable!(),
    }
    out
}

#[inline]
fn decode_b64url_sextet(b: u8) -> Result<u8, PairingQrUriError> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'-' => Ok(62),
        b'_' => Ok(63),
        b'=' => Err(PairingQrUriError::InvalidBase64Url(
            "padding '=' is not allowed".into(),
        )),
        other => Err(PairingQrUriError::InvalidBase64Url(format!(
            "unexpected byte 0x{other:02x}"
        ))),
    }
}

/// Decode strict RFC 4648 URL-safe unpadded Base64 bytes (rejecting padding, whitespace, and non-canonical trailing bits).
pub fn base64url_decode(input: &str) -> Result<Vec<u8>, PairingQrUriError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() % 4 == 1 {
        return Err(PairingQrUriError::InvalidBase64Url(
            "invalid Base64URL length".into(),
        ));
    }

    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut chunks = bytes.chunks_exact(4);
    for chunk in &mut chunks {
        let v0 = decode_b64url_sextet(chunk[0])?;
        let v1 = decode_b64url_sextet(chunk[1])?;
        let v2 = decode_b64url_sextet(chunk[2])?;
        let v3 = decode_b64url_sextet(chunk[3])?;
        let n = ((v0 as u32) << 18) | ((v1 as u32) << 12) | ((v2 as u32) << 6) | (v3 as u32);
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
    }

    match chunks.remainder() {
        [] => {}
        [c0, c1] => {
            let v0 = decode_b64url_sextet(*c0)?;
            let v1 = decode_b64url_sextet(*c1)?;
            if (v1 & 0x0f) != 0 {
                return Err(PairingQrUriError::InvalidBase64Url(
                    "non-zero trailing unused bits".into(),
                ));
            }
            out.push((v0 << 2) | (v1 >> 4));
        }
        [c0, c1, c2] => {
            let v0 = decode_b64url_sextet(*c0)?;
            let v1 = decode_b64url_sextet(*c1)?;
            let v2 = decode_b64url_sextet(*c2)?;
            if (v2 & 0x03) != 0 {
                return Err(PairingQrUriError::InvalidBase64Url(
                    "non-zero trailing unused bits".into(),
                ));
            }
            out.push((v0 << 2) | (v1 >> 4));
            out.push(((v1 & 0x0f) << 4) | (v2 >> 2));
        }
        _ => unreachable!(),
    }

    Ok(out)
}

/// Encode a serialized `PairingPayload` into `harmonia://pair?payload=<base64url>`.
pub fn encode_pairing_qr_uri(payload: &PairingPayload) -> Result<String, PairingQrUriError> {
    let json =
        serde_json::to_vec(payload).map_err(|e| PairingQrUriError::Serialize(e.to_string()))?;
    let encoded = base64url_encode(&json);
    let mut uri = Url::parse(&format!(
        "{PAIRING_DEEP_LINK_SCHEME}://{PAIRING_DEEP_LINK_HOST}"
    ))
    .map_err(|e| PairingQrUriError::BuildUri(e.to_string()))?;
    uri.query_pairs_mut()
        .append_pair(PAIRING_DEEP_LINK_QUERY_KEY, &encoded);
    Ok(uri.into())
}

/// Decode a strict `harmonia://pair?payload=<base64url>` URI into its raw JSON payload string.
pub fn decode_pairing_qr_uri_to_json(raw_uri: &str) -> Result<String, PairingQrUriError> {
    let trimmed = raw_uri.trim();
    if trimmed.is_empty() {
        return Err(PairingQrUriError::InvalidUri(
            "pairing URI cannot be empty".into(),
        ));
    }
    let parsed = Url::parse(trimmed).map_err(|e| PairingQrUriError::InvalidUri(e.to_string()))?;
    if parsed.scheme() != PAIRING_DEEP_LINK_SCHEME {
        return Err(PairingQrUriError::UnsupportedScheme(
            parsed.scheme().to_string(),
        ));
    }
    if parsed.host_str() != Some(PAIRING_DEEP_LINK_HOST) {
        return Err(PairingQrUriError::UnsupportedHost);
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || !(parsed.path().is_empty() || parsed.path() == "/")
        || parsed.fragment().is_some()
    {
        return Err(PairingQrUriError::UnexpectedAuthorityPathOrFragment);
    }

    let mut pairs = parsed.query_pairs();
    let Some((key, value)) = pairs.next() else {
        return Err(PairingQrUriError::InvalidQueryPayload);
    };
    if key != PAIRING_DEEP_LINK_QUERY_KEY || pairs.next().is_some() || value.is_empty() {
        return Err(PairingQrUriError::InvalidQueryPayload);
    }

    let decoded_bytes = base64url_decode(&value)?;
    if decoded_bytes.is_empty() {
        return Err(PairingQrUriError::InvalidQueryPayload);
    }
    let decoded_json =
        String::from_utf8(decoded_bytes).map_err(|_| PairingQrUriError::InvalidUtf8)?;
    if decoded_json.trim().is_empty() {
        return Err(PairingQrUriError::InvalidQueryPayload);
    }
    Ok(decoded_json)
}

/// Extract pairing JSON from either a `harmonia://pair?payload=...` deep link or legacy raw v2 JSON.
pub fn extract_pairing_payload_json(raw: &str) -> Result<String, PairingQrUriError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PairingQrUriError::InvalidUri(
            "pairing payload cannot be empty".into(),
        ));
    }
    if trimmed.starts_with('{') {
        return Ok(trimmed.to_owned());
    }
    decode_pairing_qr_uri_to_json(trimmed)
}

#[cfg(test)]
mod qr_uri_tests {
    use super::*;

    fn sample_payload() -> PairingPayload {
        PairingPayload {
            version: PAIRING_VERSION,
            server_url: "http://100.78.60.25:8083".into(),
            pairing_id: "019d8f34-1234-7abc-8000-abcdef012345".into(),
            pairing_code: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            expires_at: "2026-11-26T15:00:00Z".into(),
            endpoints: vec![
                "http://192.168.1.50:8083".into(),
                "http://uwupc.tail738802.ts.net:8083".into(),
                "http://100.78.60.25:8083".into(),
            ],
        }
    }

    #[test]
    fn base64url_rfc4648_vectors_and_unpadded_roundtrip() {
        assert_eq!(base64url_encode(b""), "");
        assert_eq!(base64url_encode(b"f"), "Zg");
        assert_eq!(base64url_encode(b"fo"), "Zm8");
        assert_eq!(base64url_encode(b"foo"), "Zm9v");
        assert_eq!(base64url_encode(b"foob"), "Zm9vYg");
        assert_eq!(base64url_encode(b"fooba"), "Zm9vYmE");
        assert_eq!(base64url_encode(b"foobar"), "Zm9vYmFy");
        // Verify URL-safe alphabet uses '-' and '_' instead of '+' and '/'
        let bytes = [0xfbu8, 0xff, 0xbf];
        let enc = base64url_encode(&bytes);
        assert_eq!(enc, "-_-_", "must emit URL-safe characters");
        assert_eq!(base64url_decode(&enc).unwrap(), bytes);

        for sample in [
            b"".as_slice(),
            b"a",
            b"ab",
            b"abc",
            b"{\"version\":2,\"server_url\":\"http://100.78.60.25:8083\"}",
        ] {
            let encoded = base64url_encode(sample);
            assert!(!encoded.contains('='));
            assert!(!encoded.contains('+'));
            assert!(!encoded.contains('/'));
            assert_eq!(base64url_decode(&encoded).unwrap(), sample);
        }
    }

    #[test]
    fn base64url_decode_rejects_padding_standard_alphabet_and_noncanonical_bits() {
        assert!(matches!(
            base64url_decode("Zg=="),
            Err(PairingQrUriError::InvalidBase64Url(_))
        ));
        assert!(matches!(
            base64url_decode("Zm9v+bar"),
            Err(PairingQrUriError::InvalidBase64Url(_))
        ));
        assert!(matches!(
            base64url_decode("Zm9v/bar"),
            Err(PairingQrUriError::InvalidBase64Url(_))
        ));
        assert!(matches!(
            base64url_decode("abcde"),
            Err(PairingQrUriError::InvalidBase64Url(_))
        ));
        // 'Zh' has non-zero lower 4 unused bits for 2-char remainder (only 'Zg' is canonical for 'f')
        assert!(matches!(
            base64url_decode("Zh"),
            Err(PairingQrUriError::InvalidBase64Url(_))
        ));
        // 'Zm9' has non-zero lower 2 unused bits for 3-char remainder
        assert!(matches!(
            base64url_decode("Zm9"),
            Err(PairingQrUriError::InvalidBase64Url(_))
        ));
    }

    #[test]
    fn encode_and_extract_pairing_qr_uri_roundtrip() {
        let payload = sample_payload();
        let uri = encode_pairing_qr_uri(&payload).expect("encode pairing URI");
        let encoded_value = uri
            .strip_prefix("harmonia://pair?payload=")
            .expect("must use harmonia://pair?payload= prefix");
        assert!(
            !encoded_value.is_empty() && !encoded_value.contains('='),
            "Base64URL payload must be unpadded"
        );
        assert!(
            !uri.contains("http://"),
            "deep-link URI must not expose plain http:// substring"
        );
        assert!(
            !uri.contains("token") && !uri.contains("capability") && !uri.contains("Bearer"),
            "pairing QR must never embed credentials"
        );

        let extracted_json =
            extract_pairing_payload_json(&uri).expect("extract pairing JSON from URI");
        let parsed: PairingPayload = serde_json::from_str(&extracted_json).unwrap();
        assert_eq!(parsed, payload);
    }

    #[test]
    fn extract_preserves_legacy_raw_json() {
        let payload = sample_payload();
        let raw_json = serde_json::to_string(&payload).unwrap();
        let extracted = extract_pairing_payload_json(&format!("  {raw_json}\n")).unwrap();
        let parsed: PairingPayload = serde_json::from_str(&extracted).unwrap();
        assert_eq!(parsed, payload);
    }

    #[test]
    fn pairing_payload_endpoints_backward_compat_and_roundtrip() {
        let legacy_json = r#"{
            "version": 2,
            "server_url": "http://100.78.60.25:8083",
            "pairing_id": "pid-1",
            "pairing_code": "code-1",
            "expires_at": "2026-11-26T15:00:00Z"
        }"#;
        let legacy: PairingPayload = serde_json::from_str(legacy_json).unwrap();
        assert!(legacy.endpoints.is_empty());
        let reserialized = serde_json::to_value(&legacy).unwrap();
        assert!(reserialized.get("endpoints").is_none());

        let with_eps = sample_payload();
        let uri = encode_pairing_qr_uri(&with_eps).unwrap();
        let extracted = extract_pairing_payload_json(&uri).unwrap();
        let roundtripped: PairingPayload = serde_json::from_str(&extracted).unwrap();
        assert_eq!(roundtripped, with_eps);
        assert_eq!(roundtripped.endpoints.len(), 3);
    }

    #[test]
    fn extract_rejects_wrong_scheme_host_path_or_malformed_payload() {
        let encoded = base64url_encode(b"{\"version\":2}");
        let bad_inputs = [
            "",
            "   ",
            "http://100.78.60.25:8083/pair",
            &format!("https://pair?payload={encoded}"),
            &format!("harmonia://other?payload={encoded}"),
            &format!("harmonia:pair?payload={encoded}"),
            &format!("harmonia://user@pair?payload={encoded}"),
            &format!("harmonia://pair:8083?payload={encoded}"),
            &format!("harmonia://pair/extra?payload={encoded}"),
            &format!("harmonia://pair?payload={encoded}#frag"),
            "harmonia://pair",
            "harmonia://pair?payload=",
            &format!("harmonia://pair?other={encoded}"),
            &format!("harmonia://pair?payload={encoded}&extra=1"),
            &format!("harmonia://pair?payload={encoded}&payload={encoded}"),
            "harmonia://pair?payload=Zg==",
            "harmonia://pair?payload=!!!notbase64!!!",
            // Invalid UTF-8 bytes 0xff 0xfe encoded in Base64URL: "__4"
            &format!(
                "harmonia://pair?payload={}",
                base64url_encode(&[0xff, 0xfe])
            ),
        ];
        for bad in bad_inputs {
            assert!(
                extract_pairing_payload_json(bad).is_err(),
                "expected rejection for input: {bad}"
            );
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairingSession {
    pub pairing_id: String,
    pub pairing_code: String,
    pub expires_at: String,
    pub status: String,
}

/// Client -> server: submit a pairing request with an ephemeral X25519 public key.
/// Supports both QR session binding (`pairing_id` + `pairing_code`) and direct
/// discovery / manual-address pairing (`pairing_id` / `pairing_code` omitted).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PairingRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_code: Option<String>,
    pub device_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_type: Option<String>,
    /// Hex-encoded 32-byte X25519 public key.
    pub public_key: String,
    /// Client-generated 256-bit hex secret authenticating status polling and ACK
    /// (stored hash-only on the server) so users never enter 64-hex capabilities manually.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_capability: Option<String>,
    /// Client-generated idempotency key so retries never create duplicate requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PendingPairingRequest {
    pub id: String,
    pub pairing_id: String,
    pub device_name: String,
    pub device_type: String,
    pub public_key: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub device_type: String,
    pub created_at: String,
    pub last_seen_at: Option<String>,
    pub revoked_at: Option<String>,
}

/// Desktop receives this after approval. Contains NO token; the one-time
/// `delivery_capability` is handed to the user out-of-band (never logged).
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct PairingApproval {
    pub device_id: String,
    pub status: String,
    pub delivery_capability: String,
    pub delivery_expires_at: String,
}

/// Never prints the delivery capability.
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

/// Returned after a successful (or duplicate) delivery acknowledgement.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeliveryAck {
    pub status: String,
    pub acknowledged_at: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_debug_redacts_capability() {
        let capability = "c".repeat(64);
        let a = PairingApproval {
            device_id: "dev-1".into(),
            status: "approved_delivery_pending".into(),
            delivery_capability: capability.clone(),
            delivery_expires_at: "2026-11-25T12:00:00Z".into(),
        };
        let dbg = format!("{:?}", a);
        assert!(
            !dbg.contains(&capability),
            "Debug must not print the capability"
        );
        assert!(dbg.contains("dev-1"));
        assert!(dbg.contains("approved_delivery_pending"));
        assert!(dbg.contains("<redacted>"));
    }

    #[test]
    fn delivery_ack_roundtrip() {
        let ack = DeliveryAck {
            status: "delivery_acknowledged".into(),
            acknowledged_at: Some("2026-11-25T12:00:01Z".into()),
        };
        let json = serde_json::to_string(&ack).unwrap();
        assert_eq!(serde_json::from_str::<DeliveryAck>(&json).unwrap(), ack);
        let none: DeliveryAck =
            serde_json::from_str(r#"{"status":"delivery_acknowledged"}"#).unwrap();
        assert_eq!(none.acknowledged_at, None);
    }

    #[test]
    fn pairing_request_canonical_schema_with_and_without_pairing_id() {
        let direct = PairingRequest {
            pairing_id: None,
            pairing_code: None,
            device_name: "OnePlus 13".into(),
            device_type: Some("android".into()),
            public_key: "ab".repeat(32),
            client_capability: Some("cd".repeat(32)),
            idempotency_key: Some("00000000-0000-4000-8000-000000000001".into()),
        };
        let direct_json = serde_json::to_value(&direct).unwrap();
        assert!(direct_json.get("pairing_id").is_none());
        assert!(direct_json.get("pairing_code").is_none());
        assert_eq!(direct_json["device_name"], "OnePlus 13");
        assert_eq!(direct_json["device_type"], "android");

        let parsed_omitted: PairingRequest = serde_json::from_value(direct_json).unwrap();
        assert_eq!(parsed_omitted, direct);

        let minimal_no_type: PairingRequest =
            serde_json::from_str(r#"{"device_name":"Minimal","public_key":"aa"}"#).unwrap();
        assert_eq!(minimal_no_type.pairing_id, None);
        assert_eq!(minimal_no_type.device_type, None);
        let min_val = serde_json::to_value(&minimal_no_type).unwrap();
        assert!(min_val.get("device_type").is_none());

        let with_qr = PairingRequest {
            pairing_id: Some("sess-1".into()),
            pairing_code: Some("12".repeat(32)),
            device_name: "OnePlus 13".into(),
            device_type: Some("android".into()),
            public_key: "ab".repeat(32),
            client_capability: Some("cd".repeat(32)),
            idempotency_key: None,
        };
        let qr_val = serde_json::to_value(&with_qr).unwrap();
        assert_eq!(qr_val["pairing_id"], "sess-1");
        assert_eq!(
            serde_json::from_value::<PairingRequest>(qr_val).unwrap(),
            with_qr
        );
    }
}

/// Android polls this while the delivery is pending and unexpired; every
/// poll returns the identical encrypted fields. The token is never returned
/// in plaintext; it is encrypted with the Android ephemeral public key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EncryptedDelivery {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_id: Option<String>,
    pub status: String,
    pub device_name: String,
    pub created_at: String,
    pub device_id: String,
    /// Hex-encoded ciphertext (XChaCha20-Poly1305).
    pub encrypted_payload: String,
    /// Hex-encoded 24-byte nonce.
    pub payload_nonce: String,
    /// Hex-encoded 16-byte HKDF salt.
    pub payload_salt: String,
    /// Hex-encoded 32-byte server ephemeral public key.
    pub ephemeral_public_key: String,
    pub delivery_expires_at: String,
}
