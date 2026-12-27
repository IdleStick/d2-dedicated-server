use std::fs::File;
use std::io::{Read, Seek};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::Version;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::UpdateError;

pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
pub const MAX_NOTES_BYTES: usize = 4000;
/// Above the installer, which carries the game's files (about 530 MB), and far below a download that
/// could fill a disk.
pub const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_LINUX_PACKAGES: usize = 4;
const MAX_FILE_NAME_BYTES: usize = 128;
const FILE_NAME_PREFIX: &str = "sanctuary-";
const WINDOWS_SUFFIXES: &[&str] = &[".exe"];
const LINUX_SUFFIXES: &[&str] = &[".deb", ".tar.gz"];
const FORMAT: u32 = 1;

/// An Ed25519 public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey(VerifyingKey);

impl PublicKey {
    pub fn from_hex(text: &str) -> Result<Self, UpdateError> {
        let bytes = from_hex(text).ok_or(UpdateError::BadKey)?;
        VerifyingKey::from_bytes(&bytes)
            .map(Self)
            .map_err(|_| UpdateError::BadKey)
    }

    pub fn to_hex(&self) -> String {
        to_hex(self.0.as_bytes())
    }
}

impl From<&SigningKey> for PublicKey {
    fn from(key: &SigningKey) -> Self {
        Self(key.verifying_key())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    /// A bare file name: [`verify`] refuses anything that could be taken for a path.
    pub file: String,
    pub size: u64,
    #[serde(serialize_with = "hex_out", deserialize_with = "hex_in")]
    pub sha256: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: Version,
    /// What is new, as plain text.
    pub notes: String,
    pub windows: Option<Package>,
    #[serde(default)]
    pub linux: Vec<Package>,
}

/// The file's content: the manifest and the number of its format.
#[derive(Serialize, Deserialize)]
struct Document {
    format: u32,
    #[serde(flatten)]
    manifest: Manifest,
}

impl Manifest {
    fn check(&self) -> Result<(), UpdateError> {
        // Build metadata would make the same release count as newer than itself.
        if !self.version.pre.is_empty() || !self.version.build.is_empty() {
            return Err(UpdateError::BadValue);
        }
        if self.notes.len() > MAX_NOTES_BYTES || self.linux.len() > MAX_LINUX_PACKAGES {
            return Err(UpdateError::TooLarge);
        }
        let windows = self.windows.iter().map(|p| (p, WINDOWS_SUFFIXES));
        let linux = self.linux.iter().map(|p| (p, LINUX_SUFFIXES));
        for (package, suffixes) in windows.chain(linux) {
            if package.size > MAX_PACKAGE_BYTES {
                return Err(UpdateError::TooLarge);
            }
            if !allowed_name(&package.file, suffixes) {
                return Err(UpdateError::BadValue);
            }
        }
        Ok(())
    }
}

/// The prefix also rules out the names Windows reserves for devices.
fn allowed_name(name: &str, suffixes: &[&str]) -> bool {
    name.len() <= MAX_FILE_NAME_BYTES
        && name.starts_with(FILE_NAME_PREFIX)
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && suffixes.iter().any(|suffix| name.ends_with(suffix))
}

/// Reads a manifest whose exact bytes `key` has signed.
pub fn verify(
    manifest_bytes: &[u8],
    signature: &[u8],
    key: &PublicKey,
) -> Result<Manifest, UpdateError> {
    if manifest_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(UpdateError::TooLarge);
    }
    let signature = Signature::from_slice(signature).map_err(|_| UpdateError::BadSignature)?;
    key.0
        .verify_strict(manifest_bytes, &signature)
        .map_err(|_| UpdateError::BadSignature)?;
    let document: Document = serde_json::from_slice(manifest_bytes)?;
    if document.format != FORMAT {
        return Err(UpdateError::Format);
    }
    document.manifest.check()?;
    Ok(document.manifest)
}

/// The content of `update.json` and of its signature file.
pub fn sign(manifest: Manifest, key: &SigningKey) -> Result<(Vec<u8>, Vec<u8>), UpdateError> {
    manifest.check()?;
    let bytes = serde_json::to_vec_pretty(&Document {
        format: FORMAT,
        manifest,
    })?;
    let signature = key.sign(&bytes).to_bytes().to_vec();
    Ok((bytes, signature))
}

/// Whether the whole of `file` is the package, by size and SHA-256.
pub fn check_package(file: &mut File, package: &Package) -> Result<(), UpdateError> {
    if file.metadata()?.len() != package.size {
        return Err(UpdateError::WrongSize);
    }
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut read = 0;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        read += count as u64;
        if read > package.size {
            return Err(UpdateError::WrongSize);
        }
        hash.update(&buffer[..count]);
    }
    file.rewind()?;
    if <[u8; 32]>::from(hash.finalize()) != package.sha256 {
        return Err(UpdateError::WrongHash);
    }
    Ok(())
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 32];
    for (byte, pair) in bytes.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

fn hex_out<S: Serializer>(bytes: &[u8; 32], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&to_hex(bytes))
}

fn hex_in<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
    let text = String::deserialize(deserializer)?;
    from_hex(&text).ok_or_else(|| D::Error::custom("not a SHA-256 in hexadecimal"))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    fn package(file: &str) -> Package {
        Package {
            file: file.to_owned(),
            size: 3,
            sha256: Sha256::digest(b"abc").into(),
        }
    }

    fn manifest(file: &str) -> Manifest {
        Manifest {
            version: Version::new(9, 0, 0),
            notes: "new".to_owned(),
            windows: Some(package(file)),
            linux: vec![],
        }
    }

    /// Signs without the checks of [`sign`], as a hostile signer could.
    fn signed(document: &str) -> (Vec<u8>, Vec<u8>) {
        let signature = key(1).sign(document.as_bytes()).to_bytes().to_vec();
        (document.as_bytes().to_vec(), signature)
    }

    #[test]
    fn only_the_signed_bytes_of_the_right_key_are_accepted() {
        let good = manifest("sanctuary-9.0.0-windows-x64-setup.exe");
        let (mut bytes, signature) = sign(good.clone(), &key(1)).unwrap();
        let public = PublicKey::from(&key(1));
        assert_eq!(verify(&bytes, &signature, &public).unwrap(), good);
        let other = PublicKey::from(&key(2));
        assert!(matches!(
            verify(&bytes, &signature, &other),
            Err(UpdateError::BadSignature)
        ));
        assert!(matches!(
            verify(&bytes, &signature[1..], &public),
            Err(UpdateError::BadSignature)
        ));
        bytes[10] ^= 1;
        assert!(matches!(
            verify(&bytes, &signature, &public),
            Err(UpdateError::BadSignature)
        ));
    }

    #[test]
    fn hostile_names_and_values_are_refused_even_when_signed() {
        let public = PublicKey::from(&key(1));
        for name in [
            "..\\sanctuary-9.exe",
            "sanctuary-../x.exe",
            "C:\\sanctuary-9.exe",
            "sanctuary-9/x.exe",
            "sanctuary-9.exe:stream",
            "nul.exe",
            "sanctuary-9.cmd",
        ] {
            assert!(sign(manifest(name), &key(1)).is_err(), "{name}");
        }
        let with = |format: u32, version: &str, size: u64| {
            signed(&format!(
                r#"{{"format":{format},"version":"{version}","notes":"","windows":{{"file":"sanctuary-9.exe","size":{size},"sha256":"{}"}}}}"#,
                "0".repeat(64)
            ))
        };
        for (bytes, signature) in [
            with(2, "9.0.0", 1),
            with(1, "9.0.0+again", 1),
            with(1, "9.0.0", MAX_PACKAGE_BYTES + 1),
            signed(&" ".repeat(MAX_MANIFEST_BYTES + 1)),
        ] {
            assert!(verify(&bytes, &signature, &public).is_err());
        }
        let (bytes, signature) = with(1, "9.0.0", 1);
        assert!(verify(&bytes, &signature, &public).is_ok());
    }

    #[test]
    fn a_package_of_other_size_or_content_is_refused() {
        let package = package("sanctuary-9.exe");
        for (content, fits) in [(&b"abc"[..], true), (b"abd", false), (b"abcd", false)] {
            let mut file = tempfile::tempfile().unwrap();
            file.write_all(content).unwrap();
            assert_eq!(check_package(&mut file, &package).is_ok(), fits);
        }
    }
}
