//! Updating Sanctuary from its pages: asking for a newer release when the owner clicks,
//! downloading and checking it, and, in [`install`], handing it to the update helper.

mod fetch;
mod install;
mod outcome;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use realm_service::AppContext;
use realm_update::{
    MANIFEST, Package, PublicKey, SIGNATURE, UpdateError, Version, download_dir, verify,
};
use serde::Serialize;

use self::fetch::{MAX_INSTALLER_BYTES, Remote, cannot_write};
pub(crate) use self::install::InstallFailure;
pub(crate) use self::outcome::OutcomeView;

/// Why there is no checked download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Problem {
    NoConnection,
    /// Nothing has been released yet.
    NoRelease,
    BadSignature,
    /// What was offered is not what the release describes.
    WrongFile,
    NoSpace,
    CannotWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    /// Downloaded and checked: it can be installed.
    Ready,
}

/// Where this build looks for releases, and the key it trusts.
pub(crate) struct Source {
    base: String,
    key: PublicKey,
    https_only: bool,
}

/// `None` in a build without a repository or a key: it has no updates.
fn source() -> Option<Source> {
    // For trying the whole path against a server of one's own; a release build has only its own. The
    // names do not start with `SANCTUARY_`, which the configuration takes for its settings.
    #[cfg(debug_assertions)]
    if let (Ok(base), Ok(key)) = (
        std::env::var("TEST_SANCTUARY_UPDATE_URL"),
        std::env::var("TEST_SANCTUARY_UPDATE_KEY"),
    ) {
        return Some(Source {
            base,
            key: PublicKey::from_hex(&key).ok()?,
            https_only: false,
        });
    }
    let repository = realm_update::repository()?;
    Some(Source {
        base: format!("https://github.com/{repository}/releases/latest/download/"),
        key: realm_update::built_in_key()?,
        https_only: true,
    })
}

/// A newer release.
struct Offer {
    manifest: Vec<u8>,
    signature: Vec<u8>,
    version: Version,
    notes: String,
    /// The package for this system, if the release has one.
    package: Option<Package>,
    /// The Linux package names, which the owner installs by hand.
    linux: Vec<String>,
}

#[derive(Default)]
struct State {
    phase: Phase,
    offer: Option<Offer>,
    problem: Option<Problem>,
    /// Why the last installation attempt did not happen.
    failure: Option<InstallFailure>,
}

/// What the pages are told.
#[derive(Serialize)]
pub(crate) struct View {
    supported: bool,
    /// Whether this system installs by itself; else the pages name the package.
    installable: bool,
    current: String,
    phase: Phase,
    available: Option<Available>,
    received: u64,
    problem: Option<Problem>,
    failure: Option<InstallFailure>,
    /// An update is being installed.
    installing: bool,
    outcome: Option<OutcomeView>,
}

#[derive(Serialize)]
struct Available {
    version: String,
    notes: String,
    size: Option<u64>,
    files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Refused {
    #[error("this build has no updates")]
    Unsupported,
    #[error("a check or a download is under way")]
    Busy,
    #[error("there is nothing to download")]
    NothingToDownload,
}

pub(crate) struct Updater {
    source: Option<Source>,
    current: Version,
    installable: bool,
    state_dir: PathBuf,
    /// This program, which the update replaces.
    executable: PathBuf,
    program_dir: PathBuf,
    state: Mutex<State>,
    received: AtomicU64,
}

impl Updater {
    pub(crate) fn new(context: &AppContext, executable: PathBuf) -> Result<Self, UpdateError> {
        Ok(Self::with(
            source(),
            realm_update::current_version()?,
            context.state_dir().to_owned(),
            executable,
        ))
    }

    fn with(
        source: Option<Source>,
        current: Version,
        state_dir: PathBuf,
        executable: PathBuf,
    ) -> Self {
        Self {
            source,
            current,
            installable: cfg!(windows),
            state_dir,
            program_dir: executable.parent().map(Path::to_owned).unwrap_or_default(),
            executable,
            state: Mutex::default(),
            received: AtomicU64::new(0),
        }
    }

    // Every change to the state is complete before the lock is released.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The version that is downloaded, checked and waiting to be installed.
    pub(crate) fn ready(&self) -> Option<String> {
        let state = self.state();
        let offer = state.offer.as_ref().filter(|_| state.phase == Phase::Ready);
        offer.map(|offer| offer.version.to_string())
    }

    pub(crate) fn view(&self, installing: bool) -> View {
        let outcome = self.outcome();
        let state = self.state();
        View {
            supported: self.source.is_some(),
            installable: self.installable,
            current: self.current.to_string(),
            phase: state.phase,
            available: state.offer.as_ref().map(|offer| Available {
                version: offer.version.to_string(),
                notes: offer.notes.clone(),
                size: offer.package.as_ref().map(|package| package.size),
                files: offer.linux.clone(),
            }),
            received: self.received.load(Ordering::Relaxed),
            problem: state.problem,
            failure: state.failure,
            installing,
            outcome,
        }
    }

    /// Takes the phase for a piece of work, if no other is under way.
    fn begin(&self, phase: Phase) -> Result<(), Refused> {
        let mut state = self.state();
        if matches!(state.phase, Phase::Checking | Phase::Downloading) {
            return Err(Refused::Busy);
        }
        state.phase = phase;
        state.problem = None;
        state.failure = None;
        Ok(())
    }

    /// Asks the release server what the latest release is. Only the owner's click leads here.
    pub(crate) async fn check(self: Arc<Self>) -> Result<(), Refused> {
        if self.source.is_none() {
            return Err(Refused::Unsupported);
        }
        self.begin(Phase::Checking)?;
        // A task of its own: a page that stops waiting must not leave the check half done.
        let updater = Arc::clone(&self);
        let checking = tokio::spawn(async move {
            let found = updater.look().await;
            let mut state = updater.state();
            state.offer = None;
            match found {
                Ok(Some(offer)) => {
                    state.offer = Some(offer);
                    state.phase = Phase::Available;
                }
                Ok(None) => state.phase = Phase::UpToDate,
                Err(problem) => {
                    state.phase = Phase::Idle;
                    state.problem = Some(problem);
                }
            }
        });
        if let Err(error) = checking.await {
            tracing::error!(%error, "the check for updates crashed");
            self.state().phase = Phase::Idle;
        }
        Ok(())
    }

    /// `None` when the latest release is not newer than this program.
    async fn look(&self) -> Result<Option<Offer>, Problem> {
        let Some(source) = &self.source else {
            return Ok(None);
        };
        let remote = Remote::new(source.base.clone(), source.https_only)?;
        let (manifest, signature) = remote.description().await?;
        let release = verify(&manifest, &signature, &source.key).map_err(|error| {
            tracing::warn!(%error, "the release's description is not accepted");
            match error {
                UpdateError::BadSignature => Problem::BadSignature,
                _ => Problem::WrongFile,
            }
        })?;
        if release.version <= self.current {
            return Ok(None);
        }
        let package = release.windows.filter(|_| self.installable);
        if self.installable
            && package
                .as_ref()
                .is_none_or(|package| package.size > MAX_INSTALLER_BYTES)
        {
            tracing::warn!("the release has no usable installer");
            return Err(Problem::WrongFile);
        }
        Ok(Some(Offer {
            manifest,
            signature,
            version: release.version,
            notes: release.notes,
            package,
            linux: release.linux.into_iter().map(|p| p.file).collect(),
        }))
    }

    /// Starts downloading the offered installer; [`Self::view`] tells how far it is.
    pub(crate) fn download(self: Arc<Self>) -> Result<(), Refused> {
        let Some(source) = &self.source else {
            return Err(Refused::Unsupported);
        };
        let remote = Remote::new(source.base.clone(), source.https_only);
        let offered = {
            let state = self.state();
            state.offer.as_ref().and_then(|offer| {
                let package = offer.package.clone()?;
                Some((package, offer.manifest.clone(), offer.signature.clone()))
            })
        };
        let (package, manifest, signature) = offered.ok_or(Refused::NothingToDownload)?;
        self.begin(Phase::Downloading)?;
        self.received.store(0, Ordering::Relaxed);
        tokio::spawn(async move {
            let folder = download_dir(&self.state_dir);
            let fetched = async {
                remote?.package(&package, &folder, &self.received).await?;
                // Last, so that the helper finds them only beside a checked package.
                fs::write(folder.join(MANIFEST), manifest)
                    .and_then(|()| fs::write(folder.join(SIGNATURE), signature))
                    .map_err(|error| cannot_write(&error))
            }
            .await;
            let mut state = self.state();
            match fetched {
                Ok(()) => state.phase = Phase::Ready,
                Err(problem) => {
                    state.phase = Phase::Available;
                    state.problem = Some(problem);
                }
            }
        });
        Ok(())
    }

    /// Forgets what the owner has read.
    pub(crate) fn dismiss(&self) {
        self.state().failure = None;
        self.dismiss_outcome();
    }
}
