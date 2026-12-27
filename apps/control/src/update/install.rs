//! What happens when the time of an update comes. Until the helper is started, every failure
//! leaves the program as it was and opens the game servers again.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use realm_domain::Gsid;
use realm_internal_api::COUNTDOWN_TICK;
use realm_persistence::AuditRepository;
use realm_platform::helper::{self, HelperError};
use realm_service::{AppContext, with_causes};
use realm_update::{BACKUP_NOTE, HELPER_SERVICE, MANIFEST, SIGNATURE, download_dir, verify};
use serde::Serialize;
use tokio::time::{Instant, sleep};

use super::{Phase, Updater, fetch};
use crate::admin::audit_entry;
use crate::control::Control;
use crate::shutdown::ORDER_DEADLINE;

/// How often the helper is asked after, once started.
const HELPER_CHECK: Duration = Duration::from_secs(2);
/// A helper that works longer than this has not stopped Sanctuary and will not.
const HELPER_DEADLINE: Duration = Duration::from_secs(15 * 60);

/// Why an update whose time had come was not installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InstallFailure {
    /// A game server did not say in time that its games are saved.
    ServersSilent,
    BackupFailed,
    /// The downloaded files are not the release's any more.
    WrongFile,
    HelperMissing,
    /// The helper could not be started, or ended without updating.
    HelperFailed,
}

impl InstallFailure {
    fn as_str(self) -> &'static str {
        match self {
            Self::ServersSilent => "servers_silent",
            Self::BackupFailed => "backup_failed",
            Self::WrongFile => "wrong_file",
            Self::HelperMissing => "helper_missing",
            Self::HelperFailed => "helper_failed",
        }
    }
}

/// The steps of an installation, in the order [`carry_out`] takes them.
pub(super) trait Steps {
    /// Waits until every engine has saved its games and ended; `false` after the time limit.
    async fn engines_closed(&self) -> bool;
    /// The new backup's name; `None` where Sanctuary makes none.
    async fn back_up(&self) -> Result<Option<String>, InstallFailure>;
    async fn check_download(&self, backup: Option<&str>) -> Result<(), InstallFailure>;
    fn start_helper(&self) -> Result<(), InstallFailure>;
    /// Returns once the helper has ended and this program is still running.
    async fn helper_ended(&self);
}

/// Returns only when nothing was installed: a helper that installs stops this program first.
pub(super) async fn carry_out(steps: &impl Steps) -> InstallFailure {
    if !steps.engines_closed().await {
        return InstallFailure::ServersSilent;
    }
    let backup = match steps.back_up().await {
        Ok(backup) => backup,
        Err(failure) => return failure,
    };
    if let Err(failure) = steps.check_download(backup.as_deref()).await {
        return failure;
    }
    if let Err(failure) = steps.start_helper() {
        return failure;
    }
    steps.helper_ended().await;
    InstallFailure::HelperFailed
}

struct Real<'a> {
    updater: &'a Updater,
    control: &'a Control,
    context: &'a AppContext,
}

impl Steps for Real<'_> {
    async fn engines_closed(&self) -> bool {
        // Without a game folder no engine runs, and none will say that it has ended.
        let gsids: Vec<Gsid> = match self.context.config.game_path(&self.updater.executable) {
            Some(_) => self.context.config.worker.gsids(),
            None => Vec::new(),
        };
        let deadline = Instant::now() + ORDER_DEADLINE;
        loop {
            let closed = {
                let directory = self.control.directory();
                directory.shutdowns.closed_for_update(&gsids)
                    && directory.games(Instant::now()).is_empty()
            };
            if closed {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            sleep(COUNTDOWN_TICK).await;
        }
    }

    async fn back_up(&self) -> Result<Option<String>, InstallFailure> {
        let backups = self.context.backups();
        let Some(backups) = backups.filter(|backups| backups.supported()) else {
            tracing::warn!(
                "updating without a backup: Sanctuary makes none of your own database server"
            );
            return Ok(None);
        };
        let failed = |error: &dyn std::error::Error| {
            tracing::error!(error = %with_causes(error), "no backup, so no update");
            InstallFailure::BackupFailed
        };
        let backup = backups.create().await.map_err(|error| failed(&error))?;
        let audit = audit_entry("backup", "backup", &backup.name, None, None);
        self.control
            .store
            .append_audit(&audit)
            .await
            .map_err(|error| failed(&error))?;
        Ok(Some(backup.name))
    }

    /// The helper checks again with higher rights; this keeps players from waiting for nothing.
    async fn check_download(&self, backup: Option<&str>) -> Result<(), InstallFailure> {
        let folder = download_dir(&self.updater.state_dir);
        let wrong = |problem: &str| {
            tracing::error!(problem, "the download cannot be installed");
            InstallFailure::WrongFile
        };
        let read = |name| fs::read(folder.join(name)).map_err(|_| wrong("a file is missing"));
        let (manifest, signature) = (read(MANIFEST)?, read(SIGNATURE)?);
        let source = self.updater.source.as_ref();
        let release = source
            .and_then(|source| verify(&manifest, &signature, &source.key).ok())
            .filter(|release| release.version > self.updater.current)
            .ok_or_else(|| wrong("its description is not accepted"))?;
        let package = release
            .windows
            .ok_or_else(|| wrong("it names no installer"))?;
        fetch::check_file(&folder.join(&package.file), &package)
            .await
            .map_err(|_| wrong("the installer is not the release's"))?;
        let note = folder.join(BACKUP_NOTE);
        let written = match backup {
            Some(name) => fs::write(note, name),
            None => Ok(()),
        };
        // The name only goes into the helper's report.
        if let Err(error) = written {
            tracing::warn!(%error, "cannot note the backup's name");
        }
        Ok(())
    }

    fn start_helper(&self) -> Result<(), InstallFailure> {
        helper::start(HELPER_SERVICE).map_err(|error| {
            tracing::error!(error = %with_causes(&error), "cannot start the update helper");
            match error {
                HelperError::NotInstalled | HelperError::Unsupported => {
                    InstallFailure::HelperMissing
                }
                #[cfg(windows)]
                HelperError::Windows(_) => InstallFailure::HelperFailed,
            }
        })
    }

    async fn helper_ended(&self) {
        let deadline = Instant::now() + HELPER_DEADLINE;
        while Instant::now() < deadline {
            sleep(HELPER_CHECK).await;
            match helper::running(HELPER_SERVICE) {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    tracing::warn!(error = %with_causes(&error), "cannot ask after the helper");
                    return;
                }
            }
        }
    }
}

impl Updater {
    /// Installs the downloaded release. The game servers are closing already; they are opened
    /// again if nothing comes of it.
    pub(crate) async fn install(self: &Arc<Self>, control: &Control, context: &AppContext) {
        let steps = Real {
            updater: self,
            control,
            context,
        };
        self.state().failure = None;
        let failure = carry_out(&steps).await;
        control.directory().shutdowns.abandon_update(Instant::now());
        {
            let mut state = self.state();
            state.failure = Some(failure);
            if failure == InstallFailure::WrongFile {
                state.phase = Phase::Idle;
                state.offer = None;
            }
        }
        let mut audit = audit_entry("update_failed", "program", "sanctuary", None, None);
        audit.metadata["why"] = failure.as_str().into();
        if let Err(error) = control.store.append_audit(&audit).await {
            tracing::error!(error = %with_causes(&error), "cannot record the failed update");
        }
        // A helper that ran may have left a word of its own.
        self.report_outcome(control).await;
    }
}
