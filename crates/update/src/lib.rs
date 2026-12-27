//! What the server, the update helper and the release tool agree on: the signed description of a
//! release, and the record of how an update went.

mod health;
mod manifest;
mod outcome;

use std::io;
use std::path::{Path, PathBuf};

pub use ed25519_dalek::SigningKey;
pub use health::running_version;
pub use manifest::{
    MAX_MANIFEST_BYTES, MAX_NOTES_BYTES, MAX_PACKAGE_BYTES, Manifest, Package, PublicKey,
    check_package, sign, verify,
};
pub use outcome::{
    BrokenReason, NothingReason, Outcome, OutcomeKind, PutBackReason, read_outcome, write_outcome,
};
pub use semver::Version;

pub const MANIFEST: &str = "update.json";
pub const SIGNATURE: &str = "update.json.sig";
/// Beside them, when the server made one: the name of the backup from before the update.
pub const BACKUP_NOTE: &str = "backup-name";
pub const HELPER_SERVICE: &str = "SanctuaryUpdater";
/// The folder for updates, in both the state folder and the program folder.
const UPDATE_DIR: &str = "update";

/// Where the server puts the manifest, its signature and the package for the helper.
pub fn download_dir(state_dir: &Path) -> PathBuf {
    state_dir.join(UPDATE_DIR)
}

/// Where the helper works and leaves its result: in the program folder, which only
/// administrators can write.
pub fn helper_dir(program_dir: &Path) -> PathBuf {
    program_dir.join(UPDATE_DIR)
}

/// The key releases are signed with. `None` in a build made before there was one.
pub fn built_in_key() -> Option<PublicKey> {
    PublicKey::from_hex(option_env!("SANCTUARY_UPDATE_KEY")?).ok()
}

/// `owner/name` on GitHub, where releases are published. `None`: this build has no updates.
pub fn repository() -> Option<&'static str> {
    option_env!("SANCTUARY_REPOSITORY").filter(|name| !name.is_empty())
}

/// The version of this build, which all programs of the workspace share.
pub fn current_version() -> Result<Version, UpdateError> {
    Ok(Version::parse(env!("CARGO_PKG_VERSION"))?)
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the key is not 64 hexadecimal digits of an Ed25519 public key")]
    BadKey,
    #[error("the signature does not fit the release's description")]
    BadSignature,
    #[error("the release's description is too large")]
    TooLarge,
    #[error("the release's description is not readable: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the release's description has a format this version does not know")]
    Format,
    #[error("the release's description has a value that is not allowed")]
    BadValue,
    #[error("the version is not a plain version number: {0}")]
    Version(#[from] semver::Error),
    #[error("the package has not the size the release names")]
    WrongSize,
    #[error("the package's content is not what the release names")]
    WrongHash,
    #[error("cannot read or write an update file: {0}")]
    Io(#[from] io::Error),
}
