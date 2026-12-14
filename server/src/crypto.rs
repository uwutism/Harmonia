//! Pairing Security v2 cryptography.
//!
//! Konstrukcija:
//! - X25519 ephemeral key agreement (server ephemeral vs Android ephemeral)
//! - HKDF-SHA256 for key derivation
//! - XChaCha20-Poly1305 AEAD with associated data binding the payload to the
//!   request/session/device/expiration
//!
//! No plaintext tokens are stored or logged. All secrets are zeroized on drop.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{EphemeralSecret, PublicKey, SharedSecret};

const HKDF_INFO_PREFIX: &[u8] = b"harmonia-pairing-v2";
const NONCE_LEN: usize = 24;
const SALT_LEN: usize = 16;

/// AAD bound to the encrypted payload. Encodes protocol version, pairing
/// request id, pairing session id, device id and delivery expiration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeliveryAad {
    pub version: u32,
    pub pairing_request_id: String,
    pub pairing_session_id: String,
    pub device_id: String,
    pub delivery_expires_at: String,
}

impl DeliveryAad {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"harmonia-pairing-v2");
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

/// Encrypted, one-time delivery payload for a single pairing request.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EncryptedPayload {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub salt: Vec<u8>,
    pub ephemeral_public_key: String, // hex-encoded 32 bytes
    pub delivery_expires_at: String,
}

/// Generate a 256-bit random device token (hex-encoded, 64 chars).
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes);
    hex::encode(bytes)
}

/// Generate a 256-bit random pairing code (hex-encoded, 64 chars).
pub fn generate_pairing_code() -> String {
    generate_token()
}

/// Generate a 256-bit delivery capability (hex-encoded, 64 chars, URL-safe).
/// Returned to the desktop exactly once in the approval response; only its
/// SHA-256 hash is stored.
pub fn generate_capability() -> String {
    generate_token()
}

/// SHA-256 hash of a token, hex-encoded. Used for storage/lookup only.
pub fn hash_token(token: &str) -> String {
    use sha2::Digest;
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    hex::encode(h.finalize())
}

/// Constant-time comparison of two secret strings (stored hash vs fresh hash).
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.as_bytes()
        .iter()
        .zip(b.as_bytes().iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

/// Ephemeral X25519 key pair for the server side of one delivery.
pub struct ServerEphemeral {
    pub secret: EphemeralSecret,
    pub public_bytes: [u8; 32],
}

impl ServerEphemeral {
    pub fn generate() -> Self {
        let secret = EphemeralSecret::random();
        let public = PublicKey::from(&secret);
        Self {
            secret,
            public_bytes: public.to_bytes(),
        }
    }
}

/// Encrypt a plaintext token for a specific Android public key.
///
/// Returns the encrypted payload plus the AAD used (so the caller can persist
/// the AAD-relevant fields and so the Android side can recompute the same AAD).
pub fn encrypt_token(
    plaintext_token: &str,
    android_public_hex: &str,
    aad: &DeliveryAad,
) -> Result<EncryptedPayload, CryptoError> {
    let android_public_bytes =
        hex::decode(android_public_hex).map_err(|_| CryptoError::InvalidPublicKey)?;
    if android_public_bytes.len() != 32 {
        return Err(CryptoError::InvalidPublicKey);
    }
    let mut android_public_arr = [0u8; 32];
    android_public_arr.copy_from_slice(&android_public_bytes);
    let android_public = PublicKey::from(android_public_arr);

    let server_ephemeral = ServerEphemeral::generate();
    let shared: SharedSecret = server_ephemeral.secret.diffie_hellman(&android_public);

    let mut salt = [0u8; SALT_LEN];
    rand::fill(&mut salt);

    let mut info = Vec::new();
    info.extend_from_slice(HKDF_INFO_PREFIX);
    info.push(0);
    info.extend_from_slice(aad.pairing_request_id.as_bytes());
    info.push(0);
    info.extend_from_slice(aad.device_id.as_bytes());

    let key = hkdf_sha256(shared.as_bytes(), &salt, &info, 32);

    let mut nonce = [0u8; NONCE_LEN];
    rand::fill(&mut nonce);

    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| CryptoError::KeyLength)?;
    let aad_bytes = aad.bytes();
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext_token.as_bytes(),
                aad: &aad_bytes,
            },
        )
        .map_err(|_| CryptoError::Encrypt)?;

    Ok(EncryptedPayload {
        ciphertext,
        nonce: nonce.to_vec(),
        salt: salt.to_vec(),
        ephemeral_public_key: hex::encode(server_ephemeral.public_bytes),
        delivery_expires_at: aad.delivery_expires_at.clone(),
    })
}

fn hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8], len: usize) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut okm = [0u8; 32];
    hk.expand(info, &mut okm[..len]).expect("HKDF expand");
    okm
}

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("invalid public key")]
    InvalidPublicKey,
    #[error("key length error")]
    KeyLength,
    #[error("encryption failed")]
    Encrypt,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_generation_is_256_bit_hex() {
        let t = generate_token();
        assert_eq!(t.len(), 64);
        assert!(hex::decode(&t).is_ok());
    }

    #[test]
    fn hash_token_is_deterministic() {
        assert_eq!(hash_token("abc"), hash_token("abc"));
        assert_ne!(hash_token("abc"), hash_token("abd"));
    }

    #[test]
    fn encrypt_and_decrypt_roundtrip() {
        // Simulate the Android side: generate ephemeral pair, encrypt with server,
        // decrypt with Android private key.
        let android_secret = EphemeralSecret::random();
        let android_public = PublicKey::from(&android_secret);
        let android_public_hex = hex::encode(android_public.to_bytes());

        let aad = DeliveryAad {
            version: 2,
            pairing_request_id: "req-1".into(),
            pairing_session_id: "sess-1".into(),
            device_id: "dev-1".into(),
            delivery_expires_at: "2026-11-25T00:00:00Z".into(),
        };

        let token = generate_token();
        let enc = encrypt_token(&token, &android_public_hex, &aad).unwrap();

        // Android side: derive shared secret, key, decrypt.
        let server_public = PublicKey::from(
            <[u8; 32]>::try_from(hex::decode(&enc.ephemeral_public_key).unwrap().as_slice())
                .unwrap(),
        );
        let shared = android_secret.diffie_hellman(&server_public);

        let mut info = Vec::new();
        info.extend_from_slice(HKDF_INFO_PREFIX);
        info.push(0);
        info.extend_from_slice(aad.pairing_request_id.as_bytes());
        info.push(0);
        info.extend_from_slice(aad.device_id.as_bytes());

        let key = hkdf_sha256(shared.as_bytes(), &enc.salt, &info, 32);
        let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
        let aad_bytes = aad.bytes();
        let plain = cipher
            .decrypt(
                XNonce::from_slice(&enc.nonce),
                Payload {
                    msg: &enc.ciphertext,
                    aad: &aad_bytes,
                },
            )
            .unwrap();
        assert_eq!(String::from_utf8(plain).unwrap(), token);
    }

    #[test]
    fn aad_mismatch_fails_decryption() {
        let android_secret = EphemeralSecret::random();
        let android_public = PublicKey::from(&android_secret);
        let android_public_hex = hex::encode(android_public.to_bytes());

        let aad = DeliveryAad {
            version: 2,
            pairing_request_id: "req-1".into(),
            pairing_session_id: "sess-1".into(),
            device_id: "dev-1".into(),
            delivery_expires_at: "2026-11-25T00:00:00Z".into(),
        };

        let token = generate_token();
        let enc = encrypt_token(&token, &android_public_hex, &aad).unwrap();

        let server_public = PublicKey::from(
            <[u8; 32]>::try_from(hex::decode(&enc.ephemeral_public_key).unwrap().as_slice())
                .unwrap(),
        );
        let shared = android_secret.diffie_hellman(&server_public);

        let mut info = Vec::new();
        info.extend_from_slice(HKDF_INFO_PREFIX);
        info.push(0);
        info.extend_from_slice(aad.pairing_request_id.as_bytes());
        info.push(0);
        info.extend_from_slice(aad.device_id.as_bytes());

        let key = hkdf_sha256(shared.as_bytes(), &enc.salt, &info, 32);
        let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();

        let mut bad_aad = aad.clone();
        bad_aad.device_id = "dev-2".into();
        let bad_aad_bytes = bad_aad.bytes();

        let result = cipher.decrypt(
            XNonce::from_slice(&enc.nonce),
            Payload {
                msg: &enc.ciphertext,
                aad: &bad_aad_bytes,
            },
        );
        assert!(result.is_err());
    }

    #[test]
    fn wrong_key_fails_decryption() {
        let android_secret = EphemeralSecret::random();
        let android_public = PublicKey::from(&android_secret);
        let android_public_hex = hex::encode(android_public.to_bytes());

        let aad = DeliveryAad {
            version: 2,
            pairing_request_id: "req-1".into(),
            pairing_session_id: "sess-1".into(),
            device_id: "dev-1".into(),
            delivery_expires_at: "2026-11-25T00:00:00Z".into(),
        };

        let token = generate_token();
        let enc = encrypt_token(&token, &android_public_hex, &aad).unwrap();

        // Different Android keypair (wrong private key)
        let wrong_secret = EphemeralSecret::random();
        let server_public = PublicKey::from(
            <[u8; 32]>::try_from(hex::decode(&enc.ephemeral_public_key).unwrap().as_slice())
                .unwrap(),
        );
        let shared = wrong_secret.diffie_hellman(&server_public);

        let mut info = Vec::new();
        info.extend_from_slice(HKDF_INFO_PREFIX);
        info.push(0);
        info.extend_from_slice(aad.pairing_request_id.as_bytes());
        info.push(0);
        info.extend_from_slice(aad.device_id.as_bytes());

        let key = hkdf_sha256(shared.as_bytes(), &enc.salt, &info, 32);
        let cipher = XChaCha20Poly1305::new_from_slice(&key).unwrap();
        let aad_bytes = aad.bytes();

        let result = cipher.decrypt(
            XNonce::from_slice(&enc.nonce),
            Payload {
                msg: &enc.ciphertext,
                aad: &aad_bytes,
            },
        );
        assert!(result.is_err());
    }

    #[test]
    fn nonce_uniqueness_across_encryptions() {
        let android_secret = EphemeralSecret::random();
        let android_public = PublicKey::from(&android_secret);
        let android_public_hex = hex::encode(android_public.to_bytes());

        let aad = DeliveryAad {
            version: 2,
            pairing_request_id: "req-1".into(),
            pairing_session_id: "sess-1".into(),
            device_id: "dev-1".into(),
            delivery_expires_at: "2026-11-25T00:00:00Z".into(),
        };

        let mut nonces = std::collections::HashSet::new();
        for _ in 0..50 {
            let enc = encrypt_token("token", &android_public_hex, &aad).unwrap();
            assert!(nonces.insert(enc.nonce.clone()), "nonce reused!");
        }
    }
}
