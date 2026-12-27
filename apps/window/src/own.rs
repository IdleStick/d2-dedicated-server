//! This program's own file, which a silent update renames and replaces while the window stays
//! open.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use realm_update::{current_version, running_version};

/// Given to the program that takes over from a window that was in the tray.
const HIDDEN_ARGUMENT: &str = "--hidden";

pub(crate) fn starts_hidden() -> bool {
    std::env::args_os().any(|argument| argument == OsStr::new(HIDDEN_ARGUMENT))
}

/// Size and time of the last change: what tells one build's file from another's.
type Stamp = (u64, SystemTime);

fn stamp(path: &Path) -> io::Result<Stamp> {
    let file = fs::metadata(path)?;
    Ok((file.len(), file.modified()?))
}

#[derive(Debug, Clone)]
pub(crate) struct OwnProgram {
    path: PathBuf,
    started_as: Stamp,
}

impl OwnProgram {
    pub(crate) fn find() -> io::Result<Self> {
        Self::at(std::env::current_exe()?)
    }

    fn at(path: PathBuf) -> io::Result<Self> {
        let started_as = stamp(&path)?;
        Ok(Self { path, started_as })
    }

    /// Whether the file is gone or another than the one that runs.
    pub(crate) fn replaced(&self) -> bool {
        stamp(&self.path).map_or(true, |now| now != self.started_as)
    }

    /// Whether another program is in this one's place and the server of another version answers.
    /// Both: a changed file alone may be an installation that is about to be undone.
    pub(crate) fn outdated(&self, health: SocketAddr) -> bool {
        self.replaced()
            && self.path.is_file()
            && running_version(health)
                .is_some_and(|server| current_version().is_ok_and(|own| own != server))
    }

    pub(crate) fn start_again(&self, hidden: bool) -> io::Result<()> {
        let mut command = Command::new(&self.path);
        if hidden {
            command.arg(HIDDEN_ARGUMENT);
        }
        command.spawn().map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_and_replaced_file_is_noticed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Sanctuary.exe");
        fs::write(&path, "old").unwrap();
        let own = OwnProgram::at(path.clone()).unwrap();
        assert!(!own.replaced());
        fs::rename(&path, folder.path().join("Sanctuary.exe.1.old")).unwrap();
        assert!(own.replaced());
        fs::write(&path, "newer").unwrap();
        assert!(own.replaced());
    }
}
