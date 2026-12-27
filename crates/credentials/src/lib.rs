//! Seals the legacy password hash for storage (ADR 0006), and makes the keyed digests by which
//! CD keys are told apart.
//!
//! The 1.14d login needs the 20-byte hash itself and that hash is password-equivalent, so it is
//! stored encrypted, bound to its account, under a key that is never in the database.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use realm_domain::AccountId;
use sha2::Sha256;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Stored beside each sealed hash.
pub const SCHEME: &str = "xsha1-xchacha20poly1305-v1";
/// Length of the client's password hash.
pub const HASH_LEN: usize = 20;

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;
/// The block of SHA-256, to which HMAC pads a shorter key with zeros.
const HMAC_BLOCK_LEN: usize = 64;
/// Length of a keyed digest.
pub const DIGEST_LEN: usize = 32;
const TAG_LEN: usize = 16;
const SEALED_LEN: usize = NONCE_LEN + HASH_LEN + TAG_LEN;

#[derive(Debug, thiserror::Error)]
pub enum CredentialError {
    #[error("the credential key file {} already exists", .0.display())]
    KeyExists(PathBuf),
    #[error("cannot create the credential key file {}: {source}", path.display())]
    Create { path: PathBuf, source: io::Error },
    #[error("cannot read the credential key file {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("the credential key file {} does not hold exactly 32 bytes", .0.display())]
    KeyLength(PathBuf),
    #[error("the system random generator failed: {0}")]
    Random(getrandom::Error),
    #[error("cannot seal the credential")]
    Seal,
    #[error("unknown credential scheme {0:?}")]
    UnknownScheme(String),
    /// Wrong key, another account's record, or damaged data.
    #[error("the stored credential cannot be opened")]
    Rejected,
}

/// The key of the sealed hashes. Zeroed when dropped, and deliberately without `Debug`.
pub struct CredentialKey(Zeroizing<[u8; KEY_LEN]>);

impl CredentialKey {
    /// Writes a new random key, never overwriting one. On Unix only the owner can access the file.
    /// On Windows it inherits the folder's permissions: restrict them with
    /// `icacls <file> /inheritance:r /grant:r "<account>:F"`.
    pub fn create(path: &Path) -> Result<Self, CredentialError> {
        let failed = |source: io::Error| match source.kind() {
            io::ErrorKind::AlreadyExists => CredentialError::KeyExists(path.to_owned()),
            _ => CredentialError::Create {
                path: path.to_owned(),
                source,
            },
        };
        let mut key = Zeroizing::new([0; KEY_LEN]);
        getrandom::fill(key.as_mut_slice()).map_err(CredentialError::Random)?;
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(failed)?;
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(path).map_err(failed)?;
        let written = file
            .write_all(key.as_slice())
            .and_then(|()| file.sync_all());
        if let Err(source) = written {
            drop(file);
            // A partial key would block every later start. If removing it fails too, that start
            // reports the file's length.
            let _ = fs::remove_file(path);
            return Err(failed(source));
        }
        Ok(Self(key))
    }

    pub fn load(path: &Path) -> Result<Self, CredentialError> {
        let failed = |source| CredentialError::Read {
            path: path.to_owned(),
            source,
        };
        // One byte more than a key, to tell a longer file apart without reading all of it.
        let mut bytes = Zeroizing::new(Vec::with_capacity(KEY_LEN + 1));
        File::open(path)
            .map_err(failed)?
            .take(KEY_LEN as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        let mut key = Zeroizing::new([0; KEY_LEN]);
        if bytes.len() != KEY_LEN {
            return Err(CredentialError::KeyLength(path.to_owned()));
        }
        key.copy_from_slice(&bytes);
        Ok(Self(key))
    }

    /// Loads the key, first creating it if there is none: the first start of an installation.
    pub fn load_or_create(path: &Path) -> Result<Self, CredentialError> {
        match Self::create(path) {
            Err(CredentialError::KeyExists(_)) => Self::load(path),
            result => result,
        }
    }

    /// HMAC-SHA-256 of `data` for the purpose named by `label`, which must hold no zero byte.
    /// Without the key file the data cannot be found by trying all of it.
    pub fn digest(&self, label: &str, data: &[u8]) -> [u8; DIGEST_LEN] {
        let mut block = Zeroizing::new([0; HMAC_BLOCK_LEN]);
        block[..KEY_LEN].copy_from_slice(self.0.as_slice());
        let mut mac = Hmac::<Sha256>::new((&*block).into());
        mac.update(label.as_bytes());
        mac.update(&[0]);
        mac.update(data);
        mac.finalize().into_bytes().into()
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.0).into())
    }

    /// Returns the bytes to store with [`SCHEME`]: a random nonce, then the ciphertext and tag.
    pub fn seal(
        &self,
        account: AccountId,
        hash: &[u8; HASH_LEN],
    ) -> Result<Vec<u8>, CredentialError> {
        let mut nonce = XNonce::default();
        getrandom::fill(&mut nonce).map_err(CredentialError::Random)?;
        let account = Uuid::from(account);
        let payload = Payload {
            msg: hash,
            aad: account.as_bytes(),
        };
        let ciphertext = self
            .cipher()
            .encrypt(&nonce, payload)
            .map_err(|_| CredentialError::Seal)?;
        Ok([nonce.as_slice(), &ciphertext].concat())
    }

    /// Opens what [`Self::seal`] made for the same account.
    pub fn open(
        &self,
        account: AccountId,
        scheme: &str,
        sealed: &[u8],
    ) -> Result<Zeroizing<[u8; HASH_LEN]>, CredentialError> {
        if scheme != SCHEME {
            return Err(CredentialError::UnknownScheme(scheme.to_owned()));
        }
        if sealed.len() != SEALED_LEN {
            return Err(CredentialError::Rejected);
        }
        let (nonce, ciphertext) = sealed
            .split_first_chunk::<NONCE_LEN>()
            .ok_or(CredentialError::Rejected)?;
        let account = Uuid::from(account);
        let payload = Payload {
            msg: ciphertext,
            aad: account.as_bytes(),
        };
        let opened = Zeroizing::new(
            self.cipher()
                .decrypt(nonce.into(), payload)
                .map_err(|_| CredentialError::Rejected)?,
        );
        let mut hash = Zeroizing::new([0; HASH_LEN]);
        if opened.len() != HASH_LEN {
            return Err(CredentialError::Rejected);
        }
        hash.copy_from_slice(&opened);
        Ok(hash)
    }
}

#[cfg(test)]
mod tests;
