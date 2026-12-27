//! One update, from the downloaded files to the record of how it went. What needs Windows is
//! behind [`Machine`].

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use realm_update::{
    BACKUP_NOTE, BrokenReason, MANIFEST, MAX_MANIFEST_BYTES, NothingReason, Outcome, OutcomeKind,
    Package, PublicKey, PutBackReason, SIGNATURE, UpdateError, Version, check_package, helper_dir,
    verify, write_outcome,
};
use time::OffsetDateTime;

use crate::files;

/// The installer's own copy and the copy of the program from before, in the helper's folder.
const WORK_DIR: &str = "work";
const PREVIOUS_DIR: &str = "previous";
pub(crate) const INSTALLER_LOG: &str = "installer.log";
const MAX_SIGNATURE_BYTES: usize = 64;
const MAX_BACKUP_NAME_BYTES: usize = 200;
/// Room the installer needs for what it unpacks, as a multiple of its own size.
const UNPACKED_FACTOR: u64 = 6;
const SPARE_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallEnd {
    #[cfg_attr(
        not(windows),
        expect(dead_code, reason = "only Windows starts installers")
    )]
    NotStarted,
    Succeeded,
    Failed,
    TimedOut,
}

pub(crate) trait Machine {
    /// Runs the installer silently and waits for it, for a limited time.
    fn install(&mut self, installer: &Path, log: &Path) -> InstallEnd;
    fn start_server(&mut self) -> io::Result<()>;
    fn stop_server(&mut self) -> io::Result<()>;
    /// The version that answers now.
    fn server_version(&mut self) -> Option<Version>;
    /// Whether `version` comes to answer, and goes on answering, within the time a start takes.
    fn wait_for_server(&mut self, version: &Version) -> bool;
    fn free_space(&mut self, folder: &Path) -> io::Result<u64>;
}

pub(crate) struct Update<'a> {
    pub(crate) program: &'a Path,
    /// Where the server left the release's files. Hostile.
    pub(crate) download: &'a Path,
    /// The version of the program as it is now.
    pub(crate) current: Version,
    pub(crate) key: Option<PublicKey>,
}

/// Why nothing was changed.
struct Refusal(NothingReason, String);

fn refuse<E: std::fmt::Display>(reason: NothingReason) -> impl FnOnce(E) -> Refusal {
    move |error| Refusal(reason, error.to_string())
}

impl Update<'_> {
    pub(crate) fn run(&self, machine: &mut impl Machine) -> Result<OutcomeKind, UpdateError> {
        let work = helper_dir(self.program).join(WORK_DIR);
        let previous = helper_dir(self.program).join(PREVIOUS_DIR);
        // Written first: a run that is killed leaves this, not the result of an earlier one.
        let mut outcome = Outcome {
            from: self.current.clone(),
            to: None,
            result: OutcomeKind::Underway,
            at: OffsetDateTime::now_utc(),
            backup: self.backup_name(),
        };
        write_outcome(self.program, &outcome)?;

        // What a killed run left.
        files::remove_folder(&work)?;
        files::remove_folder(&previous)?;
        files::clear_aside(self.program);

        outcome.result = match self.prepare(machine, &work, &previous) {
            Err(Refusal(reason, detail)) => {
                tracing::error!(?reason, %detail, "nothing is changed");
                OutcomeKind::NothingChanged(reason)
            }
            Ok((installer, to)) => {
                outcome.to = Some(to.clone());
                write_outcome(self.program, &outcome)?;
                self.install(machine, &installer, &to, &previous)
            }
        };
        tracing::info!(result = ?outcome.result, "finished");
        outcome.at = OffsetDateTime::now_utc();
        write_outcome(self.program, &outcome)?;
        // The copy of the old program is kept only where somebody may need it.
        if !matches!(outcome.result, OutcomeKind::Broken(_)) {
            for folder in [&previous, &work] {
                if let Err(error) = files::remove_folder(folder) {
                    tracing::warn!(folder = %folder.display(), %error, "cannot delete");
                }
            }
        }
        files::clear_aside(self.program);
        Ok(outcome.result)
    }

    /// Checks the release and copies everything the installation needs into the helper's own
    /// folder. Returns the installer's copy and its version.
    fn prepare(
        &self,
        machine: &mut impl Machine,
        work: &Path,
        previous: &Path,
    ) -> Result<(PathBuf, Version), Refusal> {
        let manifest = read_capped(&self.download.join(MANIFEST), MAX_MANIFEST_BYTES)
            .map_err(refuse(NothingReason::NoDownload))?;
        let signature = read_capped(&self.download.join(SIGNATURE), MAX_SIGNATURE_BYTES)
            .map_err(refuse(NothingReason::NoDownload))?;
        let key = self.key.as_ref().ok_or_else(|| {
            Refusal(
                NothingReason::BadRelease,
                "this build has no key".to_owned(),
            )
        })?;
        let manifest =
            verify(&manifest, &signature, key).map_err(refuse(NothingReason::BadRelease))?;
        if manifest.version <= self.current {
            let detail = format!("{} is not newer than {}", manifest.version, self.current);
            return Err(Refusal(NothingReason::NotNewer, detail));
        }
        let package = manifest
            .windows
            .ok_or_else(|| Refusal(NothingReason::BadRelease, "no Windows installer".to_owned()))?;

        let program_size =
            files::program_size(self.program).map_err(refuse(NothingReason::CannotCopy))?;
        let needed = program_size + package.size * (1 + UNPACKED_FACTOR) + SPARE_BYTES;
        let free = machine
            .free_space(self.program)
            .map_err(refuse(NothingReason::NoSpace))?;
        if free < needed {
            let detail = format!("{free} bytes are free and {needed} are needed");
            return Err(Refusal(NothingReason::NoSpace, detail));
        }

        let installer = self.fetch_package(&package, work)?;
        files::copy_program(self.program, previous).map_err(refuse(NothingReason::CannotCopy))?;
        Ok((installer, manifest.version))
    }

    /// Copies the package to where only administrators can change it, and checks the copy.
    fn fetch_package(&self, package: &Package, work: &Path) -> Result<PathBuf, Refusal> {
        fs::create_dir_all(work).map_err(refuse(NothingReason::CannotCopy))?;
        // `verify` lets only a bare file name through.
        let source = open_regular(&self.download.join(&package.file))
            .map_err(refuse(NothingReason::NoDownload))?;
        let target = work.join(&package.file);
        let mut copy = File::create_new(&target).map_err(refuse(NothingReason::CannotCopy))?;
        // One byte more than named, so that a longer file is seen as such.
        io::copy(&mut source.take(package.size + 1), &mut copy)
            .map_err(refuse(NothingReason::CannotCopy))?;
        drop(copy);
        let mut copy = File::open(&target).map_err(refuse(NothingReason::CannotCopy))?;
        check_package(&mut copy, package).map_err(refuse(NothingReason::BadPackage))?;
        Ok(target)
    }

    fn install(
        &self,
        machine: &mut impl Machine,
        installer: &Path,
        to: &Version,
        previous: &Path,
    ) -> OutcomeKind {
        let log = helper_dir(self.program).join(INSTALLER_LOG);
        let end = machine.install(installer, &log);
        tracing::info!(?end, "the installer is done");
        let reason = match end {
            InstallEnd::NotStarted => {
                return OutcomeKind::NothingChanged(NothingReason::InstallerDidNotStart);
            }
            InstallEnd::Succeeded => {
                start(machine);
                // Never put back from here: the new version may have changed the database.
                return if machine.wait_for_server(to) {
                    OutcomeKind::Installed
                } else {
                    OutcomeKind::Broken(BrokenReason::NewVersionSilent)
                };
            }
            InstallEnd::Failed => PutBackReason::InstallerFailed,
            InstallEnd::TimedOut => PutBackReason::InstallerTimedOut,
        };
        // It can fail after it has started the new version, which then stays.
        if machine.server_version().as_ref() == Some(to) {
            return OutcomeKind::Installed;
        }
        if let Err(error) = machine.stop_server() {
            tracing::error!(%error, "cannot stop the server");
        }
        if let Err(error) = files::put_back(previous, self.program) {
            tracing::error!(%error, "cannot put the old files back");
            start(machine);
            return OutcomeKind::Broken(BrokenReason::PutBackFailed);
        }
        start(machine);
        if machine.wait_for_server(&self.current) {
            OutcomeKind::PutBack(reason)
        } else {
            OutcomeKind::Broken(BrokenReason::OldVersionSilent)
        }
    }

    /// The server's note of the backup it made, for the result. Only a bare name is taken over.
    fn backup_name(&self) -> Option<String> {
        let bytes = read_capped(&self.download.join(BACKUP_NOTE), MAX_BACKUP_NAME_BYTES).ok()?;
        let name = String::from_utf8(bytes).ok()?.trim().to_owned();
        let plain = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c));
        plain.then_some(name)
    }
}

/// Whether it worked shows in whether the server answers afterwards.
fn start(machine: &mut impl Machine) {
    if let Err(error) = machine.start_server() {
        tracing::error!(%error, "cannot start the server");
    }
}

/// Refuses links, which could name a file that the server's account may not read.
fn open_regular(path: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("not an ordinary file"));
    }
    File::open(path)
}

fn read_capped(path: &Path, cap: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err(io::Error::other("the file is too large"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
