//! Encrypted local OIDC session persistence backed by the OS keyring with
//! owner-only (`0600`) local key fallback when no platform keyring is available.

#![forbid(unsafe_code)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use suyori_client_core::ClientCoreError;
use suyori_client_core::native::{EncryptedFileStore, MemoryStore, SessionStore, Zeroizing};
use url::Url;

use crate::DesktopError;

/// Prefix for OS credential store entries holding per-server session encryption keys.
const KEYRING_URL_PREFIX: &str = "suyori-desktop://session-key/";

/// Normalized per-server scope identifier (`32` hex characters from SHA-256).
pub(crate) fn server_scope_id(server_url: &str) -> String {
    let normalized = normalize_server_origin(server_url);
    let digest = Sha256::digest(normalized.as_bytes());
    let mut hex = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Platform keyring lookup URL scoped to one Suyori server endpoint.
pub(crate) fn session_key_url(server_url: &str) -> String {
    format!("{KEYRING_URL_PREFIX}{}", server_scope_id(server_url))
}

/// Generate a fresh cryptographically random 256-bit key for AES-256-GCM session storage.
pub(crate) fn generate_session_key() -> Result<Zeroizing<[u8; 32]>, DesktopError> {
    let mut key = Zeroizing::new([0_u8; 32]);
    getrandom::fill(&mut *key)
        .map_err(|_| DesktopError::Auth("failed to generate session encryption key".into()))?;
    Ok(key)
}

/// Default per-user directory for encrypted desktop session files.
pub(crate) fn default_sessions_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("suyori-desktop").join("sessions"))
}

/// Persistent AES-256-GCM session store with safe in-memory fallback.
pub(crate) enum DesktopSessionStore {
    /// Encrypted file store using a per-server 256-bit key (OS keyring or `0600` local key).
    Encrypted {
        inner: EncryptedFileStore,
        enc_path: PathBuf,
        fallback_key_path: Option<PathBuf>,
    },
    /// Process-only fallback when no writable local data directory exists or in tests.
    Memory(MemoryStore),
}

impl DesktopSessionStore {
    /// Open or initialize an encrypted session store for `server_url`.
    ///
    /// When `keyring_key` is provided (from the OS credential manager), the key is
    /// kept strictly in memory and any older fallback key file is removed. When no OS
    /// keyring is available, a `0600` owner-only local key file inside a `0700`
    /// directory is used to protect the AES-256-GCM session file across restarts.
    pub(crate) fn open(
        sessions_dir: Option<PathBuf>,
        server_url: &str,
        keyring_key: Option<Zeroizing<[u8; 32]>>,
    ) -> Self {
        let Some(dir) = sessions_dir else {
            return Self::Memory(MemoryStore::default());
        };
        if ensure_private_dir(&dir).is_err() {
            return Self::Memory(MemoryStore::default());
        }
        let scope = server_scope_id(server_url);
        let enc_path = dir.join(format!("{scope}.enc"));
        let key_path = dir.join(format!("{scope}.key"));

        if let Some(key) = keyring_key {
            let _ = fs::remove_file(&key_path);
            return Self::Encrypted {
                inner: EncryptedFileStore::new(enc_path.clone(), key),
                enc_path,
                fallback_key_path: None,
            };
        }

        let Ok(key) = load_or_create_local_key(&key_path) else {
            return Self::Memory(MemoryStore::default());
        };
        Self::Encrypted {
            inner: EncryptedFileStore::new(enc_path.clone(), key),
            enc_path,
            fallback_key_path: Some(key_path),
        }
    }

    /// Create an in-memory-only store (used in unit tests).
    #[cfg(test)]
    pub(crate) fn memory() -> Self {
        Self::Memory(MemoryStore::default())
    }
}

impl SessionStore for DesktopSessionStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, ClientCoreError> {
        match self {
            Self::Encrypted { inner, .. } => inner.load(),
            Self::Memory(mem) => mem.load(),
        }
    }

    fn save(&mut self, record: &[u8]) -> Result<(), ClientCoreError> {
        match self {
            Self::Encrypted {
                inner, enc_path, ..
            } => {
                inner.save(record)?;
                let _ = harden_file_permissions(enc_path);
                Ok(())
            }
            Self::Memory(mem) => mem.save(record),
        }
    }

    fn clear(&mut self) -> Result<(), ClientCoreError> {
        match self {
            Self::Encrypted {
                inner,
                fallback_key_path,
                ..
            } => {
                let res = inner.clear();
                if let Some(key_path) = fallback_key_path {
                    let _ = fs::remove_file(key_path);
                }
                res
            }
            Self::Memory(mem) => mem.clear(),
        }
    }
}

fn normalize_server_origin(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    Url::parse(trimmed)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_else(|| trimmed.to_ascii_lowercase())
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn harden_file_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn load_or_create_local_key(path: &Path) -> Result<Zeroizing<[u8; 32]>, DesktopError> {
    if let Ok(bytes) = fs::read(path)
        && bytes.len() == 32
    {
        let mut key = Zeroizing::new([0_u8; 32]);
        key.copy_from_slice(&bytes);
        let _ = harden_file_permissions(path);
        return Ok(key);
    }

    let key = generate_session_key()?;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(&*key)?;
    file.sync_all()?;
    let _ = harden_file_permissions(path);
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_store_persists_and_reloads_across_restarts_with_keyring_key() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = "https://media.example.test";
        let key = generate_session_key().expect("key");

        let mut writer =
            DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, Some(key.clone()));
        writer.save(br#"{"access":"tok-1"}"#).expect("save session");
        assert!(
            !dir.path()
                .join(format!("{}.key", server_scope_id(server)))
                .exists()
        );

        let reader = DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, Some(key));
        let loaded = reader.load().expect("load").expect("present");
        assert_eq!(&*loaded, br#"{"access":"tok-1"}"#);

        // Wrong key must fail closed rather than leaking plaintext.
        let wrong_key = generate_session_key().expect("wrong key");
        let bad =
            DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, Some(wrong_key));
        assert!(bad.load().is_err());
    }

    #[test]
    fn fallback_local_key_persists_with_owner_only_permissions_and_clears_on_logout() {
        let dir = tempfile::tempdir().expect("temp dir");
        let server = "https://suyori.example.test/";
        let scope = server_scope_id(server);

        let mut writer = DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, None);
        writer.save(br#"{"refresh":"ref-1"}"#).expect("save");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let key_mode = fs::metadata(dir.path().join(format!("{scope}.key")))
                .expect("key meta")
                .permissions()
                .mode()
                & 0o777;
            let enc_mode = fs::metadata(dir.path().join(format!("{scope}.enc")))
                .expect("enc meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(key_mode, 0o600);
            assert_eq!(enc_mode, 0o600);
        }

        let mut reader = DesktopSessionStore::open(Some(dir.path().to_path_buf()), server, None);
        let loaded = reader.load().expect("load").expect("present");
        assert_eq!(&*loaded, br#"{"refresh":"ref-1"}"#);

        reader.clear().expect("clear");
        assert!(reader.load().expect("load after clear").is_none());
        assert!(!dir.path().join(format!("{scope}.enc")).exists());
        assert!(!dir.path().join(format!("{scope}.key")).exists());
    }
}
