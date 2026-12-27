//! What every role receives from the program.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use realm_backup::Backups;
use realm_config::RealmConfig;
use realm_persistence::PgStore;
use time::OffsetDateTime;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::ports::ClosedPorts;

pub type AppError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this program has no {0} connection")]
pub struct NotConfigured(&'static str);

/// What a role may ask of the program as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// End cleanly, as on Ctrl+C.
    Stop,
    /// Stop the roles, read the configuration again and start them; the database keeps running.
    Restart,
    /// Stop the roles, restore the backup of that name and start them again.
    Restore(String),
}

/// What the program tells its roles about itself.
#[derive(Debug, Clone)]
pub struct Program {
    /// The configuration file that was loaded, or would be if it existed.
    pub config_file: PathBuf,
    pub started_at: OffsetDateTime,
    pub requests: UnboundedSender<Request>,
}

/// Deliberately not `Debug`: it holds the internal token.
#[derive(Clone)]
pub struct AppContext {
    pub config: Arc<RealmConfig>,
    /// Cancelled when the program should stop. A role must return soon afterwards.
    pub shutdown: CancellationToken,
    state_dir: Arc<Path>,
    postgres: Option<PgStore>,
    internal_token: Arc<str>,
    program: Option<Arc<Program>>,
    closed_ports: ClosedPorts,
    backups: Option<Arc<Backups>>,
}

impl AppContext {
    pub fn new(
        config: Arc<RealmConfig>,
        shutdown: CancellationToken,
        state_dir: PathBuf,
        postgres: Option<PgStore>,
        internal_token: impl Into<Arc<str>>,
    ) -> Self {
        Self {
            config,
            shutdown,
            state_dir: state_dir.into(),
            postgres,
            internal_token: internal_token.into(),
            program: None,
            closed_ports: ClosedPorts::default(),
            backups: None,
        }
    }

    /// Without this, as in a role's tests, requests do nothing and there is no file or start time.
    #[must_use]
    pub fn with_program(mut self, program: Program) -> Self {
        self.program = Some(Arc::new(program));
        self
    }

    #[must_use]
    pub fn with_backups(mut self, backups: Arc<Backups>) -> Self {
        self.backups = Some(backups);
        self
    }

    /// `None` without a program, as in a role's tests.
    pub fn backups(&self) -> Option<&Arc<Backups>> {
        self.backups.as_ref()
    }

    pub fn restore(&self, backup: String) {
        self.request(Request::Restore(backup));
    }

    pub fn stop(&self) {
        self.request(Request::Stop);
    }

    pub fn restart(&self) {
        self.request(Request::Restart);
    }

    fn request(&self, request: Request) {
        let sent = self
            .program
            .as_ref()
            .is_some_and(|program| program.requests.send(request.clone()).is_ok());
        if !sent {
            tracing::warn!(?request, "no program is there to act on the request");
        }
    }

    pub fn config_file(&self) -> Option<&Path> {
        self.program
            .as_ref()
            .map(|program| program.config_file.as_path())
    }

    /// When the program started; restarts of the roles do not change it.
    pub fn started_at(&self) -> Option<OffsetDateTime> {
        self.program.as_ref().map(|program| program.started_at)
    }

    /// Folder for what the program itself keeps between starts. It exists.
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    pub fn postgres(&self) -> Result<&PgStore, NotConfigured> {
        self.postgres.as_ref().ok_or(NotConfigured("PostgreSQL"))
    }

    /// The public ports the roles are still waiting for; shared by all clones of this context.
    pub fn closed_ports(&self) -> &ClosedPorts {
        &self.closed_ports
    }

    /// Bearer token of the endpoints between the roles.
    pub fn internal_token(&self) -> &str {
        &self.internal_token
    }
}
