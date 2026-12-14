use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zeroize::{Zeroize, Zeroizing};

/// Credentials persisted strictly via hardware/OS-backed encryption.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredCredentials {
    pub server_url: String,
    pub bearer_token: String,
    pub device_id: Option<String>,
    #[serde(default)]
    pub server_id: Option<String>,
    #[serde(default)]
    pub server_name: Option<String>,
    #[serde(default)]
    pub endpoint_urls: Vec<String>,
}

impl Drop for StoredCredentials {
    fn drop(&mut self) {
        self.bearer_token.zeroize();
    }
}

impl std::fmt::Debug for StoredCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCredentials")
            .field("server_url", &self.server_url)
            .field("bearer_token", &"<redacted>")
            .field("device_id", &self.device_id)
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("secure storage unavailable: {0}")]
    Unavailable(String),
    #[error("secure storage read/write failed: {0}")]
    Io(String),
    #[error("corrupted sealed payload")]
    Corrupted,
}

/// Abstract secure token & ephemeral pairing-record vault.
/// Never stores plaintext tokens inside ordinary preferences.
pub trait SecureStore: Send + Sync {
    fn load_credentials(&self) -> Result<Option<StoredCredentials>, StorageError>;
    fn save_credentials(&self, creds: &StoredCredentials) -> Result<(), StorageError>;
    fn clear_credentials(&self) -> Result<(), StorageError>;

    /// Persist active mid-pairing state (ephemeral private key, request ID) inside
    /// encrypted storage so recovery after process kill/restart never persists
    /// plaintext secrets. Cleared on ACK/expiry/rejection.
    fn save_pending_pairing_blob(&self, json: &[u8]) -> Result<(), StorageError>;
    fn load_pending_pairing_blob(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StorageError>;
    fn clear_pending_pairing_blob(&self) -> Result<(), StorageError>;
}

/// Isolated in-memory secure store for deterministic tests (optional write failure injection).
#[derive(Default)]
pub struct MemorySecureStore {
    creds: Mutex<Option<StoredCredentials>>,
    pending_blob: Mutex<Option<Zeroizing<Vec<u8>>>>,
    fail_on_save: Mutex<bool>,
}

impl MemorySecureStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_fail_on_save(&self, fail: bool) {
        *self.fail_on_save.lock().unwrap() = fail;
    }
}

impl SecureStore for MemorySecureStore {
    fn load_credentials(&self) -> Result<Option<StoredCredentials>, StorageError> {
        Ok(self.creds.lock().unwrap().clone())
    }

    fn save_credentials(&self, creds: &StoredCredentials) -> Result<(), StorageError> {
        if *self.fail_on_save.lock().unwrap() {
            return Err(StorageError::Io(
                "injected secure storage write error".into(),
            ));
        }
        *self.creds.lock().unwrap() = Some(creds.clone());
        Ok(())
    }

    fn clear_credentials(&self) -> Result<(), StorageError> {
        *self.creds.lock().unwrap() = None;
        Ok(())
    }

    fn save_pending_pairing_blob(&self, json: &[u8]) -> Result<(), StorageError> {
        if *self.fail_on_save.lock().unwrap() {
            return Err(StorageError::Io("injected pending write error".into()));
        }
        *self.pending_blob.lock().unwrap() = Some(Zeroizing::new(json.to_vec()));
        Ok(())
    }

    fn load_pending_pairing_blob(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StorageError> {
        Ok(self.pending_blob.lock().unwrap().clone())
    }

    fn clear_pending_pairing_blob(&self) -> Result<(), StorageError> {
        *self.pending_blob.lock().unwrap() = None;
        Ok(())
    }
}

/// Sealed host-testing vault backed by XChaCha20-Poly1305 inside the host test/preview
/// isolated directory. Android targets MUST use `AndroidKeystoreStore` via JNI.
pub struct SealedHostVault {
    dir: PathBuf,
    master_key: [u8; 32],
}

impl Drop for SealedHostVault {
    fn drop(&mut self) {
        self.master_key.zeroize();
    }
}

impl SealedHostVault {
    pub fn open(dir: &Path) -> Result<Self, StorageError> {
        std::fs::create_dir_all(dir).map_err(|e| StorageError::Io(e.to_string()))?;
        let key_path = dir.join(".vault.key");
        let master_key = if key_path.exists() {
            let bytes = std::fs::read(&key_path).map_err(|e| StorageError::Io(e.to_string()))?;
            bytes.try_into().map_err(|_| StorageError::Corrupted)?
        } else {
            let mut key = [0u8; 32];
            rand::fill(&mut key);
            std::fs::write(&key_path, key).map_err(|e| StorageError::Io(e.to_string()))?;
            key
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            master_key,
        })
    }

    fn seal_write(&self, name: &str, aad: &[u8], plain: &[u8]) -> Result<(), StorageError> {
        let mut nonce = [0u8; 24];
        rand::fill(&mut nonce);
        let cipher = XChaCha20Poly1305::new_from_slice(&self.master_key)
            .map_err(|_| StorageError::Unavailable("bad vault key".into()))?;
        let ct = cipher
            .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad })
            .map_err(|_| StorageError::Io("encrypt failed".into()))?;
        let mut blob = Vec::with_capacity(24 + ct.len());
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&ct);
        std::fs::write(self.dir.join(name), blob).map_err(|e| StorageError::Io(e.to_string()))
    }

    fn unseal_read(
        &self,
        name: &str,
        aad: &[u8],
    ) -> Result<Option<Zeroizing<Vec<u8>>>, StorageError> {
        let path = self.dir.join(name);
        if !path.exists() {
            return Ok(None);
        }
        let data = std::fs::read(&path).map_err(|e| StorageError::Io(e.to_string()))?;
        if data.len() < 24 {
            return Err(StorageError::Corrupted);
        }
        let (nonce_bytes, ct) = data.split_at(24);
        let nonce: [u8; 24] = nonce_bytes
            .try_into()
            .map_err(|_| StorageError::Corrupted)?;
        let cipher = XChaCha20Poly1305::new_from_slice(&self.master_key)
            .map_err(|_| StorageError::Unavailable("bad vault key".into()))?;
        let plain = cipher
            .decrypt(&XNonce::from(nonce), Payload { msg: ct, aad })
            .map_err(|_| StorageError::Corrupted)?;
        Ok(Some(Zeroizing::new(plain)))
    }
}

impl SecureStore for SealedHostVault {
    fn load_credentials(&self) -> Result<Option<StoredCredentials>, StorageError> {
        let Some(plain) = self.unseal_read("creds.sealed", b"harmonia-creds-v1")? else {
            return Ok(None);
        };
        let creds: StoredCredentials =
            serde_json::from_slice(&plain).map_err(|_| StorageError::Corrupted)?;
        Ok(Some(creds))
    }

    fn save_credentials(&self, creds: &StoredCredentials) -> Result<(), StorageError> {
        let json = serde_json::to_vec(creds).map_err(|e| StorageError::Io(e.to_string()))?;
        self.seal_write("creds.sealed", b"harmonia-creds-v1", &json)
    }

    fn clear_credentials(&self) -> Result<(), StorageError> {
        let path = self.dir.join("creds.sealed");
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| StorageError::Io(e.to_string()))?;
        }
        Ok(())
    }

    fn save_pending_pairing_blob(&self, json: &[u8]) -> Result<(), StorageError> {
        self.seal_write("pairing_pending.sealed", b"harmonia-pending-v21", json)
    }

    fn load_pending_pairing_blob(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StorageError> {
        self.unseal_read("pairing_pending.sealed", b"harmonia-pending-v21")
    }

    fn clear_pending_pairing_blob(&self) -> Result<(), StorageError> {
        let path = self.dir.join("pairing_pending.sealed");
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| StorageError::Io(e.to_string()))?;
        }
        Ok(())
    }
}

/// Hardware/TEE Keystore-backed bridge on Android (`KeystoreSecureStorage.kt`).
#[cfg(target_os = "android")]
pub struct AndroidKeystoreStore;

#[cfg(target_os = "android")]
impl SecureStore for AndroidKeystoreStore {
    fn load_credentials(&self) -> Result<Option<StoredCredentials>, StorageError> {
        crate::bridge::keystore_load_credentials()
    }

    fn save_credentials(&self, creds: &StoredCredentials) -> Result<(), StorageError> {
        crate::bridge::keystore_save_credentials(creds)
    }

    fn clear_credentials(&self) -> Result<(), StorageError> {
        crate::bridge::keystore_clear_credentials()
    }

    fn save_pending_pairing_blob(&self, json: &[u8]) -> Result<(), StorageError> {
        crate::bridge::keystore_save_pending(json)
    }

    fn load_pending_pairing_blob(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StorageError> {
        crate::bridge::keystore_load_pending()
    }

    fn clear_pending_pairing_blob(&self) -> Result<(), StorageError> {
        crate::bridge::keystore_clear_pending()
    }
}

pub fn default_secure_store(app_dir: &Path) -> Arc<dyn SecureStore> {
    #[cfg(target_os = "android")]
    {
        let _ = app_dir;
        Arc::new(AndroidKeystoreStore)
    }
    #[cfg(not(target_os = "android"))]
    {
        Arc::new(
            SealedHostVault::open(&app_dir.join("vault"))
                .expect("failed to initialize isolated host sealed vault"),
        )
    }
}
