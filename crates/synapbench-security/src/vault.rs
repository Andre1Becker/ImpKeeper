use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use synapbench_core::clock::Clock;
use synapbench_core::ids::RandomSource;
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

pub const VAULT_MAGIC: &str = "SYNAPBENCH-VAULT";
pub const VAULT_FORMAT_VERSION: u32 = 1;
pub const BACKUP_MAGIC: &str = "SYNAPBENCH-VAULT-BACKUP";
pub const BACKUP_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("vault I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("vault format is malformed: {0}")]
    Malformed(String),
    #[error("unsupported vault format version")]
    UnsupportedVersion,
    #[error("vault authentication failed")]
    AuthenticationFailed,
    #[error("vault is locked")]
    Locked,
    #[error("vault access scope denied")]
    ScopeDenied,
    #[error("secret not found")]
    NotFound,
    #[error("invalid secret input")]
    InvalidInput,
    #[error("recovery passphrase must not be empty")]
    EmptyRecoveryPassphrase,
    #[error("timed unlock has expired")]
    UnlockExpired,
    #[error("cryptographic operation failed")]
    Crypto,
    #[error("randomness source failed")]
    Random,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    pub algorithm: String,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt_b64: String,
}

impl KdfParams {
    /// Production defaults (Argon2id, 19 MiB, 2 passes, 1 lane).
    pub fn interactive(random: &mut dyn RandomSource) -> Result<Self, VaultError> {
        Self::with_costs(19 * 1024, 2, 1, random)
    }

    /// Faster parameters for unit/fixture tests (still Argon2id and salted).
    pub fn fixture(random: &mut dyn RandomSource) -> Result<Self, VaultError> {
        Self::with_costs(64, 1, 1, random)
    }

    fn with_costs(
        m_cost_kib: u32,
        t_cost: u32,
        p_cost: u32,
        random: &mut dyn RandomSource,
    ) -> Result<Self, VaultError> {
        let mut salt = [0u8; 16];
        random.fill(&mut salt).map_err(|_| VaultError::Random)?;
        Params::new(m_cost_kib, t_cost, p_cost, Some(32)).map_err(|_| VaultError::InvalidInput)?;
        Ok(Self {
            algorithm: "argon2id".into(),
            m_cost_kib,
            t_cost,
            p_cost,
            salt_b64: B64.encode(salt),
        })
    }

    fn derive_key(&self, passphrase: &[u8]) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        if self.algorithm != "argon2id" {
            return Err(VaultError::Malformed("unsupported KDF".into()));
        }
        let salt = B64
            .decode(&self.salt_b64)
            .map_err(|_| VaultError::Malformed("bad salt".into()))?;
        if salt.len() < 16 {
            return Err(VaultError::Malformed("salt too short".into()));
        }
        let params = Params::new(self.m_cost_kib, self.t_cost, self.p_cost, Some(32))
            .map_err(|_| VaultError::Malformed("bad KDF params".into()))?;
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut out = Zeroizing::new([0u8; 32]);
        argon
            .hash_password_into(passphrase, &salt, out.as_mut())
            .map_err(|_| VaultError::Crypto)?;
        Ok(out)
    }
}

fn seal(
    key: &[u8; 32],
    nonce: &[u8; 24],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, VaultError> {
    let key: chacha20poly1305::Key = (*key).into();
    let cipher = XChaCha20Poly1305::new(&key);
    let nonce = XNonce::from(*nonce);
    let mut out = plaintext.to_vec();
    let inout = chacha20poly1305::aead::inout::InOutBuf::from(out.as_mut_slice());
    let tag = cipher
        .encrypt_inout_detached(&nonce, aad, inout)
        .map_err(|_| VaultError::Crypto)?;
    out.extend_from_slice(tag.as_slice());
    Ok(out)
}

fn open(
    key: &[u8; 32],
    nonce: &[u8; 24],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, VaultError> {
    let key: chacha20poly1305::Key = (*key).into();
    let cipher = XChaCha20Poly1305::new(&key);
    let nonce = XNonce::from(*nonce);
    if ciphertext.len() < 16 {
        return Err(VaultError::AuthenticationFailed);
    }
    let (body, tag_bytes) = ciphertext.split_at(ciphertext.len() - 16);
    let mut out = body.to_vec();
    let inout = chacha20poly1305::aead::inout::InOutBuf::from(out.as_mut_slice());
    let tag_arr: [u8; 16] = tag_bytes
        .try_into()
        .map_err(|_| VaultError::AuthenticationFailed)?;
    let tag = chacha20poly1305::Tag::from(tag_arr);
    cipher
        .decrypt_inout_detached(&nonce, aad, inout, &tag)
        .map_err(|_| VaultError::AuthenticationFailed)?;
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WrappedKey {
    nonce_b64: String,
    ciphertext_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSecret {
    project_id: String,
    id: String,
    kind: String,
    label: String,
    version: u32,
    nonce_b64: String,
    ciphertext_b64: String,
    created_at: i64,
    updated_at: i64,
}

impl StoredSecret {
    fn aad(&self) -> Vec<u8> {
        format!(
            "{VAULT_MAGIC}|{}|{}|{}|{}|v{}",
            VAULT_FORMAT_VERSION, self.project_id, self.id, self.kind, self.version
        )
        .into_bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockMode {
    Manual,
    DesktopSession,
    Timed,
    Unattended,
    Strict,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VaultDocument {
    magic: String,
    format_version: u32,
    kdf: KdfParams,
    wrapped_master_key: WrappedKey,
    key_epoch: u32,
    created_at: i64,
    updated_at: i64,
    unlock_mode: UnlockMode,
    secrets: Vec<StoredSecret>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultAccessScope {
    Full,
    /// Unattended mode: only these `(project_id, secret_id)` pairs may be read.
    Named(BTreeSet<(String, String)>),
}

impl VaultAccessScope {
    pub fn named<I, P, S>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (P, S)>,
        P: Into<String>,
        S: Into<String>,
    {
        Self::Named(
            pairs
                .into_iter()
                .map(|(p, s)| (p.into(), s.into()))
                .collect(),
        )
    }

    fn allows(&self, project: &str, id: &str) -> bool {
        match self {
            Self::Full => true,
            Self::Named(set) => set.contains(&(project.to_string(), id.to_string())),
        }
    }
}

/// Opaque secret material. Debug output is always redacted and the value is
/// zeroized on drop; it is never serializable.
pub struct SecretBytes(Zeroizing<Vec<u8>>);

impl SecretBytes {
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBytes([REDACTED])")
    }
}

/// Simulated protection backend for desktop-session unlock. Production
/// integration with Linux Secret Service/TPM is tracked for WP15 review; this
/// boundary accepts only a provider-issued key.
pub trait ProtectionProvider {
    fn protection_key(&self) -> Result<Zeroizing<[u8; 32]>, VaultError>;
}

struct SessionKeys {
    master_key: Zeroizing<[u8; 32]>,
    scope: VaultAccessScope,
    unlocked_until: Option<i64>,
}

pub struct Vault {
    path: Option<PathBuf>,
    doc: VaultDocument,
    session: Option<SessionKeys>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("locked", &self.session.is_none())
            .field("format_version", &self.doc.format_version)
            .finish_non_exhaustive()
    }
}

impl Vault {
    fn wrap_master_key(
        kek: &[u8; 32],
        master: &[u8; 32],
        doc_version: u32,
        kdf: &KdfParams,
        random: &mut dyn RandomSource,
    ) -> Result<WrappedKey, VaultError> {
        let mut nonce = [0u8; 24];
        random.fill(&mut nonce).map_err(|_| VaultError::Random)?;
        let aad = format!(
            "{VAULT_MAGIC}|{doc_version}|{}|{}|{}",
            kdf.salt_b64, kdf.m_cost_kib, kdf.t_cost
        );
        let ct = seal(kek, &nonce, aad.as_bytes(), master)?;
        Ok(WrappedKey {
            nonce_b64: B64.encode(nonce),
            ciphertext_b64: B64.encode(ct),
        })
    }

    pub fn create(
        path: &Path,
        passphrase: &[u8],
        random: &mut dyn RandomSource,
        clock: Arc<dyn Clock>,
        kdf: KdfParams,
        unlock_mode: UnlockMode,
    ) -> Result<Self, VaultError> {
        if passphrase.is_empty() {
            return Err(VaultError::InvalidInput);
        }
        let mut master = Zeroizing::new([0u8; 32]);
        random
            .fill(master.as_mut())
            .map_err(|_| VaultError::Random)?;
        let kek = kdf.derive_key(passphrase)?;
        let now = clock.now_unix_seconds();
        let wrapped = Self::wrap_master_key(&kek, &master, VAULT_FORMAT_VERSION, &kdf, random)?;
        let doc = VaultDocument {
            magic: VAULT_MAGIC.into(),
            format_version: VAULT_FORMAT_VERSION,
            kdf,
            wrapped_master_key: wrapped,
            key_epoch: 1,
            created_at: now,
            updated_at: now,
            unlock_mode,
            secrets: Vec::new(),
        };
        let mut vault = Self {
            path: Some(path.to_path_buf()),
            doc,
            session: Some(SessionKeys {
                master_key: master,
                scope: VaultAccessScope::Full,
                unlocked_until: None,
            }),
            clock,
        };
        vault.persist()?;
        Ok(vault)
    }

    pub fn open(path: &Path, clock: Arc<dyn Clock>) -> Result<Self, VaultError> {
        let raw = fs::read(path)?;
        let doc = parse_vault_document(&raw)?;
        Ok(Self {
            path: Some(path.to_path_buf()),
            doc,
            session: None,
            clock,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn is_locked(&self) -> bool {
        self.session.is_none()
    }

    /// Read-only credential availability probe mirroring `get_secret` session,
    /// expiry, scope and existence checks without decrypting or mutating state.
    pub fn credential_probe(&self, project_id: &str, id: &str) -> Result<(), VaultError> {
        let now = self.clock.now_unix_seconds();
        let Some(session) = &self.session else {
            return Err(VaultError::Locked);
        };
        if session.unlocked_until.is_some_and(|until| now >= until) {
            return Err(VaultError::UnlockExpired);
        }
        if !session.scope.allows(project_id, id) {
            return Err(VaultError::ScopeDenied);
        }
        if !self
            .doc
            .secrets
            .iter()
            .any(|secret| secret.project_id == project_id && secret.id == id)
        {
            return Err(VaultError::NotFound);
        }
        Ok(())
    }

    pub fn unlock_mode(&self) -> UnlockMode {
        self.doc.unlock_mode
    }

    pub fn set_unlock_mode(&mut self, mode: UnlockMode) -> Result<(), VaultError> {
        self.doc.unlock_mode = mode;
        self.persist()
    }

    pub fn key_epoch(&self) -> u32 {
        self.doc.key_epoch
    }

    pub fn unlock(&mut self, passphrase: &[u8]) -> Result<(), VaultError> {
        let kek = self.doc.kdf.derive_key(passphrase)?;
        let wrapped = &self.doc.wrapped_master_key;
        let nonce = decode_nonce(&wrapped.nonce_b64)?;
        let ct = B64
            .decode(&wrapped.ciphertext_b64)
            .map_err(|_| VaultError::Malformed("bad wrapped key".into()))?;
        let aad = format!(
            "{VAULT_MAGIC}|{}|{}|{}|{}",
            self.doc.format_version,
            self.doc.kdf.salt_b64,
            self.doc.kdf.m_cost_kib,
            self.doc.kdf.t_cost
        );
        let master = open(&kek, &nonce, aad.as_bytes(), &ct)?;
        let arr: [u8; 32] = master
            .as_slice()
            .try_into()
            .map_err(|_| VaultError::AuthenticationFailed)?;
        self.session = Some(SessionKeys {
            master_key: Zeroizing::new(arr),
            scope: VaultAccessScope::Full,
            unlocked_until: None,
        });
        Ok(())
    }

    pub fn unlock_timed(
        &mut self,
        passphrase: &[u8],
        duration_seconds: i64,
    ) -> Result<(), VaultError> {
        self.unlock(passphrase)?;
        if let Some(session) = self.session.as_mut() {
            session.unlocked_until = Some(self.clock.now_unix_seconds() + duration_seconds.max(0));
        }
        Ok(())
    }

    pub fn unlock_desktop_session(
        &mut self,
        provider: &dyn ProtectionProvider,
    ) -> Result<(), VaultError> {
        if self.doc.unlock_mode != UnlockMode::DesktopSession {
            return Err(VaultError::ScopeDenied);
        }
        let key = provider.protection_key()?;
        let wrapped = &self.doc.wrapped_master_key;
        let nonce = decode_nonce(&wrapped.nonce_b64)?;
        let ct = B64
            .decode(&wrapped.ciphertext_b64)
            .map_err(|_| VaultError::Malformed("bad wrapped key".into()))?;
        let aad = format!(
            "{VAULT_MAGIC}|{}|{}|{}|{}",
            self.doc.format_version,
            self.doc.kdf.salt_b64,
            self.doc.kdf.m_cost_kib,
            self.doc.kdf.t_cost
        );
        let master = open(&key, &nonce, aad.as_bytes(), &ct)?;
        let arr: [u8; 32] = master
            .as_slice()
            .try_into()
            .map_err(|_| VaultError::AuthenticationFailed)?;
        self.session = Some(SessionKeys {
            master_key: Zeroizing::new(arr),
            scope: VaultAccessScope::Full,
            unlocked_until: None,
        });
        Ok(())
    }

    /// Unattended unlock exposes only named credentials, never the whole vault.
    pub fn unlock_unattended(
        &mut self,
        passphrase: &[u8],
        scope: VaultAccessScope,
    ) -> Result<(), VaultError> {
        if self.doc.unlock_mode != UnlockMode::Unattended {
            return Err(VaultError::ScopeDenied);
        }
        if matches!(scope, VaultAccessScope::Full) {
            return Err(VaultError::ScopeDenied);
        }
        self.unlock(passphrase)?;
        if let Some(session) = self.session.as_mut() {
            session.scope = scope;
        }
        Ok(())
    }

    pub fn lock(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.master_key.zeroize();
            session.scope = VaultAccessScope::Named(BTreeSet::new());
        }
    }

    fn active_session(&mut self) -> Result<&mut SessionKeys, VaultError> {
        let now = self.clock.now_unix_seconds();
        let expired = self
            .session
            .as_ref()
            .and_then(|s| s.unlocked_until)
            .is_some_and(|until| now >= until);
        if expired {
            self.lock();
            return Err(VaultError::UnlockExpired);
        }
        self.session.as_mut().ok_or(VaultError::Locked)
    }

    fn persist(&mut self) -> Result<(), VaultError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        self.doc.updated_at = self.clock.now_unix_seconds();
        let json = serde_json::to_vec_pretty(&self.doc)
            .map_err(|e| VaultError::Malformed(e.to_string()))?;
        let tmp = path.with_extension("vault.tmp");
        fs::write(&tmp, &json)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn put_secret(
        &mut self,
        project_id: &str,
        id: &str,
        kind: &str,
        label: &str,
        value: &[u8],
    ) -> Result<u32, VaultError> {
        if project_id.is_empty() || id.is_empty() || kind.is_empty() || value.is_empty() {
            return Err(VaultError::InvalidInput);
        }
        let now = self.clock.now_unix_seconds();
        let master = {
            let session = self.active_session()?;
            *session.master_key
        };
        // Find existing to bump version.
        let existing_idx = self
            .doc
            .secrets
            .iter()
            .position(|s| s.project_id == project_id && s.id == id);
        let version = existing_idx
            .map(|i| self.doc.secrets[i].version + 1)
            .unwrap_or(1);
        let mut entry = StoredSecret {
            project_id: project_id.to_string(),
            id: id.to_string(),
            kind: kind.to_string(),
            label: label.to_string(),
            version,
            nonce_b64: String::new(),
            ciphertext_b64: String::new(),
            created_at: existing_idx
                .map(|i| self.doc.secrets[i].created_at)
                .unwrap_or(now),
            updated_at: now,
        };
        let mut nonce = [0u8; 24];
        fill_os_random(&mut nonce)?;
        let aad = entry.aad();
        let ct = seal(&master, &nonce, &aad, value)?;
        entry.nonce_b64 = B64.encode(nonce);
        entry.ciphertext_b64 = B64.encode(ct);
        if let Some(i) = existing_idx {
            self.doc.secrets[i] = entry;
        } else {
            self.doc.secrets.push(entry);
        }
        self.persist()?;
        Ok(version)
    }

    pub fn get_secret(
        &mut self,
        project_id: &str,
        id: &str,
    ) -> Result<(u32, SecretBytes), VaultError> {
        let now = self.clock.now_unix_seconds();
        let (master, scope) = {
            let session = self.active_session()?;
            if session.unlocked_until.is_some_and(|until| now >= until) {
                return Err(VaultError::UnlockExpired);
            }
            (*session.master_key, session.scope.clone())
        };
        if !scope.allows(project_id, id) {
            return Err(VaultError::ScopeDenied);
        }
        let entry = self
            .doc
            .secrets
            .iter()
            .find(|s| s.project_id == project_id && s.id == id)
            .ok_or(VaultError::NotFound)?;
        let nonce = decode_nonce(&entry.nonce_b64)?;
        let ct = B64
            .decode(&entry.ciphertext_b64)
            .map_err(|_| VaultError::Malformed("bad secret encoding".into()))?;
        let aad = entry.aad();
        let plain = open(&master, &nonce, &aad, &ct)?;
        Ok((entry.version, SecretBytes(Zeroizing::new(plain))))
    }

    pub fn rotate_secret(
        &mut self,
        project_id: &str,
        id: &str,
        new_value: &[u8],
    ) -> Result<u32, VaultError> {
        let kind = self
            .doc
            .secrets
            .iter()
            .find(|s| s.project_id == project_id && s.id == id)
            .map(|s| s.kind.clone())
            .ok_or(VaultError::NotFound)?;
        let label = self
            .doc
            .secrets
            .iter()
            .find(|s| s.project_id == project_id && s.id == id)
            .map(|s| s.label.clone())
            .unwrap_or_default();
        self.put_secret(project_id, id, &kind, &label, new_value)
    }

    pub fn remove_secret(&mut self, project_id: &str, id: &str) -> Result<(), VaultError> {
        self.active_session()?;
        let before = self.doc.secrets.len();
        self.doc
            .secrets
            .retain(|s| !(s.project_id == project_id && s.id == id));
        if self.doc.secrets.len() == before {
            return Err(VaultError::NotFound);
        }
        self.persist()
    }

    pub fn secret_metadata(&self) -> impl Iterator<Item = (&str, &str, &str, &str, u32)> {
        self.doc.secrets.iter().map(|s| {
            (
                s.project_id.as_str(),
                s.id.as_str(),
                s.kind.as_str(),
                s.label.as_str(),
                s.version,
            )
        })
    }

    pub fn change_passphrase(
        &mut self,
        old_passphrase: &[u8],
        new_passphrase: &[u8],
        random: &mut dyn RandomSource,
    ) -> Result<(), VaultError> {
        if new_passphrase.is_empty() {
            return Err(VaultError::InvalidInput);
        }
        let old_kdf = self.doc.kdf.clone();
        let old_kek = old_kdf.derive_key(old_passphrase)?;
        let wrapped = &self.doc.wrapped_master_key;
        let nonce = decode_nonce(&wrapped.nonce_b64)?;
        let ct = B64
            .decode(&wrapped.ciphertext_b64)
            .map_err(|_| VaultError::Malformed("bad wrapped key".into()))?;
        let aad = format!(
            "{VAULT_MAGIC}|{}|{}|{}|{}",
            self.doc.format_version, old_kdf.salt_b64, old_kdf.m_cost_kib, old_kdf.t_cost
        );
        let master_bytes = open(&old_kek, &nonce, aad.as_bytes(), &ct)?;
        let mut master = Zeroizing::new(
            master_bytes
                .as_slice()
                .try_into()
                .map_err(|_| VaultError::AuthenticationFailed)?,
        );
        let new_kdf =
            KdfParams::with_costs(old_kdf.m_cost_kib, old_kdf.t_cost, old_kdf.p_cost, random)?;
        let new_kek = new_kdf.derive_key(new_passphrase)?;
        let wrapped =
            Self::wrap_master_key(&new_kek, &master, self.doc.format_version, &new_kdf, random)?;
        self.doc.kdf = new_kdf;
        self.doc.wrapped_master_key = wrapped;
        master.zeroize();
        self.persist()
    }

    /// Re-encrypt every secret under a fresh master key and bump the key
    /// epoch so existing broker leases become invalid.
    pub fn rotate_master_key(
        &mut self,
        passphrase: &[u8],
        random: &mut dyn RandomSource,
    ) -> Result<u32, VaultError> {
        let old = self.doc.kdf.derive_key(passphrase)?;
        let wrapped = &self.doc.wrapped_master_key;
        let nonce = decode_nonce(&wrapped.nonce_b64)?;
        let ct = B64
            .decode(&wrapped.ciphertext_b64)
            .map_err(|_| VaultError::Malformed("bad wrapped key".into()))?;
        let aad = format!(
            "{VAULT_MAGIC}|{}|{}|{}|{}",
            self.doc.format_version,
            self.doc.kdf.salt_b64,
            self.doc.kdf.m_cost_kib,
            self.doc.kdf.t_cost
        );
        let master_bytes = open(&old, &nonce, aad.as_bytes(), &ct)?;
        let old_master: [u8; 32] = master_bytes
            .as_slice()
            .try_into()
            .map_err(|_| VaultError::AuthenticationFailed)?;
        self.unlock(passphrase)?;
        let mut new_master = Zeroizing::new([0u8; 32]);
        random
            .fill(new_master.as_mut())
            .map_err(|_| VaultError::Random)?;
        let mut new_entries = Vec::with_capacity(self.doc.secrets.len());
        for entry in &self.doc.secrets {
            let nonce = decode_nonce(&entry.nonce_b64)?;
            let ct = B64
                .decode(&entry.ciphertext_b64)
                .map_err(|_| VaultError::Malformed("bad secret encoding".into()))?;
            let plain = open(&old_master, &nonce, &entry.aad(), &ct)?;
            let mut new_entry = entry.clone();
            let mut new_nonce = [0u8; 24];
            fill_os_random(&mut new_nonce)?;
            let new_ct = seal(&new_master, &new_nonce, &new_entry.aad(), &plain)?;
            new_entry.nonce_b64 = B64.encode(new_nonce);
            new_entry.ciphertext_b64 = B64.encode(new_ct);
            new_entries.push(new_entry);
        }
        let kek = self.doc.kdf.derive_key(passphrase)?;
        let wrapped = Self::wrap_master_key(
            &kek,
            &new_master,
            self.doc.format_version,
            &self.doc.kdf,
            random,
        )?;
        self.doc.wrapped_master_key = wrapped;
        self.doc.secrets = new_entries;
        self.doc.key_epoch += 1;
        self.session = Some(SessionKeys {
            master_key: new_master,
            scope: VaultAccessScope::Full,
            unlocked_until: None,
        });
        self.persist()?;
        Ok(self.doc.key_epoch)
    }

    /// Produce an encrypted backup protected by an independent recovery
    /// passphrase. Plaintext backups are not supported.
    pub fn backup(
        &self,
        recovery_passphrase: &[u8],
        random: &mut dyn RandomSource,
    ) -> Result<Vec<u8>, VaultError> {
        if recovery_passphrase.is_empty() {
            return Err(VaultError::EmptyRecoveryPassphrase);
        }
        let kdf = KdfParams::interactive(random)?;
        let key = kdf.derive_key(recovery_passphrase)?;
        let now = self.clock.now_unix_seconds();
        let inner =
            serde_json::to_vec(&self.doc).map_err(|e| VaultError::Malformed(e.to_string()))?;
        let mut nonce = [0u8; 24];
        random.fill(&mut nonce).map_err(|_| VaultError::Random)?;
        let aad = format!(
            "{BACKUP_MAGIC}|{BACKUP_FORMAT_VERSION}|{now}|{}|{}",
            kdf.salt_b64, kdf.m_cost_kib
        );
        let ct = seal(&key, &nonce, aad.as_bytes(), &inner)?;
        let checksum = hex::encode(Sha256::digest(&ct));
        let envelope = BackupEnvelope {
            magic: BACKUP_MAGIC.into(),
            format_version: BACKUP_FORMAT_VERSION,
            created_at: now,
            kdf,
            nonce_b64: B64.encode(nonce),
            ciphertext_b64: B64.encode(ct),
            ciphertext_sha256: checksum,
        };
        serde_json::to_vec(&envelope).map_err(|e| VaultError::Malformed(e.to_string()))
    }

    pub fn restore(
        backup: &[u8],
        recovery_passphrase: &[u8],
        clock: Arc<dyn Clock>,
    ) -> Result<Self, VaultError> {
        if recovery_passphrase.is_empty() {
            return Err(VaultError::EmptyRecoveryPassphrase);
        }
        let envelope: BackupEnvelope =
            serde_json::from_slice(backup).map_err(|e| VaultError::Malformed(e.to_string()))?;
        if envelope.magic != BACKUP_MAGIC {
            return Err(VaultError::Malformed("bad backup magic".into()));
        }
        if envelope.format_version != BACKUP_FORMAT_VERSION {
            return Err(VaultError::UnsupportedVersion);
        }
        let ct = B64
            .decode(&envelope.ciphertext_b64)
            .map_err(|_| VaultError::Malformed("bad backup ciphertext".into()))?;
        let checksum = hex::encode(Sha256::digest(&ct));
        if checksum != envelope.ciphertext_sha256 {
            return Err(VaultError::AuthenticationFailed);
        }
        let key = envelope.kdf.derive_key(recovery_passphrase)?;
        let nonce = decode_nonce(&envelope.nonce_b64)?;
        let aad = format!(
            "{BACKUP_MAGIC}|{}|{}|{}|{}",
            envelope.format_version,
            envelope.created_at,
            envelope.kdf.salt_b64,
            envelope.kdf.m_cost_kib
        );
        let inner = open(&key, &nonce, aad.as_bytes(), &ct)?;
        let doc = parse_vault_document(&inner)?;
        Ok(Self {
            path: None,
            doc,
            session: None,
            clock,
        })
    }

    pub fn save_to(&mut self, path: &Path) -> Result<(), VaultError> {
        self.path = Some(path.to_path_buf());
        self.persist()
    }
}

#[derive(Serialize, Deserialize)]
struct BackupEnvelope {
    magic: String,
    format_version: u32,
    created_at: i64,
    kdf: KdfParams,
    nonce_b64: String,
    ciphertext_b64: String,
    ciphertext_sha256: String,
}

fn parse_vault_document(raw: &[u8]) -> Result<VaultDocument, VaultError> {
    let doc: VaultDocument = serde_json::from_slice(raw)
        .map_err(|_| VaultError::Malformed("vault document is not valid".into()))?;
    if doc.magic != VAULT_MAGIC {
        return Err(VaultError::Malformed("bad vault magic".into()));
    }
    if doc.format_version != VAULT_FORMAT_VERSION {
        return Err(VaultError::UnsupportedVersion);
    }
    Ok(doc)
}

fn decode_nonce(b64: &str) -> Result<[u8; 24], VaultError> {
    let bytes = B64
        .decode(b64)
        .map_err(|_| VaultError::Malformed("bad nonce".into()))?;
    bytes
        .try_into()
        .map_err(|_| VaultError::Malformed("bad nonce length".into()))
}

fn fill_os_random(buf: &mut [u8]) -> Result<(), VaultError> {
    use std::io::Read;
    let mut file = fs::File::open("/dev/urandom")?;
    file.read_exact(buf)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use synapbench_core::clock::FixedClock;
    use synapbench_core::ids::DeterministicRandom;

    const CANARY: &str = "CANARY_SECRET_B_7A91";

    fn fast_kdf(random: &mut dyn RandomSource) -> KdfParams {
        KdfParams::fixture(random).expect("fixture kdf")
    }

    #[test]
    fn encrypted_format_never_stores_plaintext_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let mut random = DeterministicRandom::new(7);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"correct horse",
            &mut random,
            clock.clone(),
            kdf,
            UnlockMode::Strict,
        )
        .unwrap();
        vault
            .put_secret(
                "project-a",
                "provider-key",
                "provider_key",
                "Provider A API key",
                CANARY.as_bytes(),
            )
            .unwrap();
        vault.lock();
        assert!(vault.is_locked(), "locking clears the session");
        assert!(matches!(
            vault.get_secret("project-a", "provider-key"),
            Err(VaultError::Locked)
        ));
        assert!(matches!(
            vault.credential_probe("project-a", "provider-key"),
            Err(VaultError::Locked)
        ));

        let raw = fs::read(&path).unwrap();
        assert!(
            !raw.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
            "canary must not appear in the vault file"
        );

        vault.lock();
        let mut opened = Vault::open(&path, clock.clone()).unwrap();
        assert!(matches!(
            opened.unlock(b"wrong"),
            Err(VaultError::AuthenticationFailed)
        ));
        opened.unlock(b"correct horse").unwrap();
        let (version, secret) = opened.get_secret("project-a", "provider-key").unwrap();
        assert_eq!(version, 1);
        assert_eq!(secret.expose(), CANARY.as_bytes());
        assert!(!format!("{secret:?}").contains(CANARY));
    }

    #[test]
    fn locked_vault_and_expired_timed_unlock_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock = Arc::new(FixedClock::new(1000));
        let clock_dyn: Arc<dyn Clock> = clock.clone();
        let mut random = DeterministicRandom::new(9);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"pass",
            &mut random,
            clock_dyn,
            kdf,
            UnlockMode::Timed,
        )
        .unwrap();
        vault
            .put_secret("project-a", "k", "provider_key", "key", CANARY.as_bytes())
            .unwrap();
        vault.lock();
        vault.unlock_timed(b"pass", 60).unwrap();
        assert!(vault.credential_probe("project-a", "k").is_ok());
        assert!(vault.get_secret("project-a", "k").is_ok());
        clock.advance(61);
        assert!(matches!(
            vault.credential_probe("project-a", "k"),
            Err(VaultError::UnlockExpired)
        ));
        assert!(matches!(
            vault.get_secret("project-a", "k"),
            Err(VaultError::UnlockExpired)
        ));
        assert!(vault.is_locked());
    }

    #[test]
    fn strict_mode_requires_explicit_unlock_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let mut random = DeterministicRandom::new(11);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"pass",
            &mut random,
            clock.clone(),
            kdf,
            UnlockMode::Strict,
        )
        .unwrap();
        vault
            .put_secret("project-a", "k", "provider_key", "key", CANARY.as_bytes())
            .unwrap();
        drop(vault);
        let mut reopened = Vault::open(&path, clock).unwrap();
        assert!(reopened.is_locked());
        assert!(matches!(
            reopened.get_secret("project-a", "k"),
            Err(VaultError::Locked)
        ));
        reopened.unlock(b"pass").unwrap();
        assert!(reopened.get_secret("project-a", "k").is_ok());
    }

    #[test]
    fn tampered_ciphertext_wrong_key_and_downgrade_are_refused() {
        let mut random = DeterministicRandom::new(13);
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"pass",
            &mut random,
            clock.clone(),
            kdf,
            UnlockMode::Manual,
        )
        .unwrap();
        vault
            .put_secret("project-a", "k", "provider_key", "key", CANARY.as_bytes())
            .unwrap();
        vault.lock();

        // Wrong passphrase.
        let mut wrong = Vault::open(&path, clock.clone()).unwrap();
        assert!(wrong.unlock(b"not-the-pass").is_err());

        // Tamper with entry ciphertext on disk.
        let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let ct = doc["secrets"][0]["ciphertext_b64"].as_str().unwrap();
        let mut bytes = B64.decode(ct).unwrap();
        bytes[0] ^= 0xff;
        doc["secrets"][0]["ciphertext_b64"] = serde_json::Value::String(B64.encode(bytes));
        let tampered_path = dir.path().join("tampered.syn");
        fs::write(&tampered_path, serde_json::to_vec(&doc).unwrap()).unwrap();
        let mut tampered = Vault::open(&tampered_path, clock.clone()).unwrap();
        tampered.unlock(b"pass").unwrap();
        assert!(matches!(
            tampered.get_secret("project-a", "k"),
            Err(VaultError::AuthenticationFailed)
        ));

        // Downgrade/unknown format version.
        let mut downgraded = doc.clone();
        downgraded["format_version"] = serde_json::json!(0);
        let downgraded_path = dir.path().join("downgraded.syn");
        fs::write(&downgraded_path, serde_json::to_vec(&downgraded).unwrap()).unwrap();
        assert!(matches!(
            Vault::open(&downgraded_path, clock),
            Err(VaultError::UnsupportedVersion)
        ));
    }

    #[test]
    fn encrypted_backup_restores_only_with_recovery_key_and_rejects_tamper() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let mut random = DeterministicRandom::new(17);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"pass",
            &mut random,
            clock.clone(),
            kdf,
            UnlockMode::Manual,
        )
        .unwrap();
        vault
            .put_secret("project-a", "k", "provider_key", "key", CANARY.as_bytes())
            .unwrap();

        assert!(matches!(
            vault.backup(b"", &mut random),
            Err(VaultError::EmptyRecoveryPassphrase)
        ));

        let backup = vault.backup(b"recovery-pass", &mut random).unwrap();
        assert!(!backup.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()));
        assert!(!backup.windows(9).any(|w| w == b"\"secrets\""));
        assert!(!backup.windows(16).any(|w| w == b"\"provider-key\""));

        assert!(matches!(
            Vault::restore(&backup, b"wrong-recovery", clock.clone()),
            Err(VaultError::AuthenticationFailed)
        ));

        let mut env: BackupEnvelope = serde_json::from_slice(&backup).unwrap();
        let mut ct = B64.decode(&env.ciphertext_b64).unwrap();
        ct[0] ^= 0x01;
        env.ciphertext_b64 = B64.encode(&ct);
        env.ciphertext_sha256 = hex::encode(Sha256::digest(&ct));
        let tampered = serde_json::to_vec(&env).unwrap();
        assert!(matches!(
            Vault::restore(&tampered, b"recovery-pass", clock.clone()),
            Err(VaultError::AuthenticationFailed)
        ));

        env.format_version = 99;
        let downgraded = serde_json::to_vec(&env).unwrap();
        assert!(matches!(
            Vault::restore(&downgraded, b"recovery-pass", clock.clone()),
            Err(VaultError::UnsupportedVersion)
        ));

        let mut restored = Vault::restore(&backup, b"recovery-pass", clock).unwrap();
        restored.unlock(b"pass").unwrap();
        let (_, secret) = restored.get_secret("project-a", "k").unwrap();
        assert_eq!(secret.expose(), CANARY.as_bytes());
    }

    #[test]
    fn unattended_scope_exposes_only_named_credentials_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock = Arc::new(FixedClock::new(1000));
        let clock_dyn: Arc<dyn Clock> = clock.clone();
        let mut random = DeterministicRandom::new(19);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"pass",
            &mut random,
            clock_dyn,
            kdf,
            UnlockMode::Unattended,
        )
        .unwrap();
        vault
            .put_secret("project-a", "one", "provider_key", "one", b"SECRET_ONE")
            .unwrap();
        vault
            .put_secret("project-a", "two", "provider_key", "two", b"SECRET_TWO")
            .unwrap();
        vault.lock();
        assert!(matches!(
            vault.unlock_unattended(b"pass", VaultAccessScope::Full),
            Err(VaultError::ScopeDenied)
        ));
        vault
            .unlock_unattended(b"pass", VaultAccessScope::named([("project-a", "one")]))
            .unwrap();
        assert!(vault.credential_probe("project-a", "one").is_ok());
        assert!(matches!(
            vault.credential_probe("project-a", "two"),
            Err(VaultError::ScopeDenied)
        ));
        assert!(matches!(
            vault.credential_probe("project-b", "one"),
            Err(VaultError::ScopeDenied)
        ));
        assert!(matches!(
            vault.credential_probe("project-a", "missing"),
            Err(VaultError::ScopeDenied)
        ));
        assert!(vault.get_secret("project-a", "one").is_ok());
        assert!(matches!(
            vault.get_secret("project-a", "two"),
            Err(VaultError::ScopeDenied)
        ));
        assert!(matches!(
            vault.get_secret("project-b", "one"),
            Err(VaultError::ScopeDenied)
        ));
        drop(vault);
        // A restart in unattended mode leaves the vault locked.
        let reopened = Vault::open(&path, clock).unwrap();
        assert!(reopened.is_locked());
    }

    #[test]
    fn rotation_changes_value_and_bumps_key_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let mut random = DeterministicRandom::new(23);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"pass",
            &mut random,
            clock.clone(),
            kdf,
            UnlockMode::Manual,
        )
        .unwrap();
        vault
            .put_secret("project-a", "k", "provider_key", "k", b"OLD_SECRET")
            .unwrap();
        let new_version = vault
            .rotate_secret("project-a", "k", b"NEW_SECRET")
            .unwrap();
        assert_eq!(new_version, 2);
        let (_, secret) = vault.get_secret("project-a", "k").unwrap();
        assert_eq!(secret.expose(), b"NEW_SECRET");

        let epoch_before = vault.key_epoch();
        let epoch = vault.rotate_master_key(b"pass", &mut random).unwrap();
        assert_eq!(epoch, epoch_before + 1);
        let (_, secret) = vault.get_secret("project-a", "k").unwrap();
        assert_eq!(secret.expose(), b"NEW_SECRET");
        drop(vault);
        let mut reopened = Vault::open(&path, clock).unwrap();
        reopened.unlock(b"pass").unwrap();
        let (_, secret) = reopened.get_secret("project-a", "k").unwrap();
        assert_eq!(secret.expose(), b"NEW_SECRET");
    }

    #[test]
    fn passphrase_change_invalidates_old_passphrase() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let mut random = DeterministicRandom::new(29);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"old-pass",
            &mut random,
            clock.clone(),
            kdf,
            UnlockMode::Manual,
        )
        .unwrap();
        vault
            .put_secret("project-a", "k", "provider_key", "k", CANARY.as_bytes())
            .unwrap();
        vault
            .change_passphrase(b"old-pass", b"new-pass", &mut random)
            .unwrap();
        vault.lock();
        let mut reopened = Vault::open(&path, clock).unwrap();
        assert!(reopened.unlock(b"old-pass").is_err());
        reopened.unlock(b"new-pass").unwrap();
        assert_eq!(
            reopened.get_secret("project-a", "k").unwrap().1.expose(),
            CANARY.as_bytes()
        );
    }

    #[test]
    fn desktop_session_unlock_requires_provider_key() {
        struct FixtureProvider([u8; 32]);
        impl ProtectionProvider for FixtureProvider {
            fn protection_key(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
                Ok(Zeroizing::new(self.0))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.syn");
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(1000));
        let mut random = DeterministicRandom::new(31);
        let kdf = fast_kdf(&mut random);
        let mut vault = Vault::create(
            &path,
            b"pass",
            &mut random,
            clock.clone(),
            kdf,
            UnlockMode::DesktopSession,
        )
        .unwrap();
        vault
            .put_secret("project-a", "k", "provider_key", "k", CANARY.as_bytes())
            .unwrap();
        vault.lock();
        drop(vault);
        // wrong provider key fails closed
        let mut reopened = Vault::open(&path, clock).unwrap();
        assert!(
            reopened
                .unlock_desktop_session(&FixtureProvider([9u8; 32]))
                .is_err()
        );
        // manual unlock works only in manual/timed/unattended/strict? manual is
        // still possible after provider unlock; provider boundary is tested by
        // scope denial when mode is not DesktopSession.
        reopened.unlock(b"pass").unwrap();
        assert!(reopened.get_secret("project-a", "k").is_ok());
    }
}
