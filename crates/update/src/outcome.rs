use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use semver::Version;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{UpdateError, helper_dir};

const RESULT_FILE: &str = "result.json";
const MAX_RESULT_BYTES: u64 = 4096;

/// What the helper did, the latest run only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    /// The version the helper belonged to.
    pub from: Version,
    /// Unknown when the release's description could not be trusted.
    pub to: Option<Version>,
    pub result: OutcomeKind,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    /// The backup the server made before the update.
    pub backup: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reason", rename_all = "kebab-case")]
pub enum OutcomeKind {
    /// The helper has not finished; or, when it no longer runs, it was ended midway.
    Underway,
    Installed,
    /// The installer never ran: the program is as it was and still runs.
    NothingChanged(NothingReason),
    /// The installer failed, and the old program runs again.
    PutBack(PutBackReason),
    /// Somebody has to look at it.
    Broken(BrokenReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NothingReason {
    /// The downloaded files are missing or cannot be read.
    NoDownload,
    /// Signature or description are not acceptable.
    BadRelease,
    /// The package is not the one the release names.
    BadPackage,
    NotNewer,
    NoSpace,
    /// The program files could not be copied aside.
    CannotCopy,
    InstallerDidNotStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PutBackReason {
    InstallerFailed,
    InstallerTimedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BrokenReason {
    /// The new version is installed but does not answer. It is left in place, since it may have
    /// changed the database already.
    NewVersionSilent,
    /// The installer failed and the old files could not all be put back.
    PutBackFailed,
    /// The old files are back, but the old version does not answer.
    OldVersionSilent,
}

/// `None` when the helper has never run.
pub fn read_outcome(program_dir: &Path) -> Result<Option<Outcome>, UpdateError> {
    let file = match File::open(helper_dir(program_dir).join(RESULT_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_RESULT_BYTES).read_to_end(&mut bytes)?;
    Ok(Some(serde_json::from_slice(&bytes)?))
}

/// Replaces the record as a whole, so that a reader never sees half of one.
pub fn write_outcome(program_dir: &Path, outcome: &Outcome) -> Result<(), UpdateError> {
    let folder = helper_dir(program_dir);
    fs::create_dir_all(&folder)?;
    let partial = folder.join("result.new");
    fs::write(&partial, serde_json::to_vec(outcome)?)?;
    fs::rename(partial, folder.join(RESULT_FILE))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_result_reads_back() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(read_outcome(folder.path()).unwrap(), None);
        for result in [
            OutcomeKind::Installed,
            OutcomeKind::PutBack(PutBackReason::InstallerTimedOut),
        ] {
            let outcome = Outcome {
                from: Version::new(1, 0, 0),
                to: Some(Version::new(1, 1, 0)),
                result,
                at: OffsetDateTime::UNIX_EPOCH,
                backup: None,
            };
            write_outcome(folder.path(), &outcome).unwrap();
            assert_eq!(read_outcome(folder.path()).unwrap(), Some(outcome));
        }
    }
}
