//! Backups of the managed database with the key that its passwords need, made daily and on request,
//! and restored without risking what there is.

mod folder;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use realm_config::RealmConfig;
use realm_credentials::{CredentialError, CredentialKey};
use realm_managed_postgres::{DatabaseTools, PostgresError};
use realm_persistence::{AuditRepository, NewAuditEntry, PersistenceError, PgStore};
use realm_platform::permissions::create_private_dir;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;

pub use folder::Backup;
use folder::{
    DUMP_FILE, KEY_FILE, MANIFEST_FILE, Manifest, NAME_FORMAT, PARTIAL_SUFFIX, VERSION, path_of,
};

/// Long enough after a start for the realm to be up and its first players to be in.
const FIRST_CHECK: Duration = Duration::from_secs(3 * 60);
const CHECK_EVERY: Duration = Duration::from_secs(10 * 60);
const DAILY: time::Duration = time::Duration::days(1);
/// The settings file's name in a backup, whatever it is called where it is used.
const SETTINGS_COPY: &str = "realm.toml";
/// Shows whether the folder can be written.
const PROBE_FILE: &str = "write-test";
/// Of the key file that waits to replace the one in use.
const NEW_KEY_SUFFIX: &str = ".restored";

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// The database belongs to the owner, who backs it up.
    #[error("there are no backups of a database that Sanctuary does not run itself")]
    Unsupported,
    #[error("there is no such backup")]
    NotFound,
    #[error("the backup was made by a newer Sanctuary ({0}): update Sanctuary first")]
    Newer(String),
    #[error("cannot {action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    #[error(transparent)]
    Postgres(#[from] PostgresError),
    #[error(transparent)]
    Credential(#[from] CredentialError),
    #[error(transparent)]
    Database(#[from] PersistenceError),
    #[error("cannot describe the backup: {0}")]
    Manifest(#[from] serde_json::Error),
}

fn io_error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> BackupError {
    let path = path.to_owned();
    move |source| BackupError::Io {
        action,
        path,
        source,
    }
}

/// How the last restore ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub name: String,
    pub at: OffsetDateTime,
    pub failed: bool,
}

/// What outlives the restarts of the roles.
#[derive(Debug, Default)]
pub struct History {
    /// Held while the database or the backup folder is being worked on.
    busy: tokio::sync::Mutex<()>,
    last_backup_failed: AtomicBool,
    last_restore: Mutex<Option<Restored>>,
}

/// Deliberately not `Debug`: its tools hold the database password.
pub struct Backups {
    /// `None` with the owner's own database.
    tools: Option<DatabaseTools>,
    folder: PathBuf,
    keep: usize,
    key_file: PathBuf,
    settings_file: PathBuf,
    history: Arc<History>,
}

impl Backups {
    pub fn new(
        config: &RealmConfig,
        state_dir: &Path,
        settings_file: PathBuf,
        tools: Option<DatabaseTools>,
        history: Arc<History>,
    ) -> Self {
        Self {
            tools,
            folder: config.backup_path(state_dir),
            keep: config.backup.keep.get().try_into().unwrap_or(usize::MAX),
            key_file: config.credential_key_path(state_dir),
            settings_file,
            history,
        }
    }

    pub fn supported(&self) -> bool {
        self.tools.is_some()
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn keep(&self) -> usize {
        self.keep
    }

    /// The complete backups, newest first.
    pub fn list(&self) -> Result<Vec<Backup>, BackupError> {
        folder::list(&self.folder).map_err(io_error("read", &self.folder))
    }

    pub fn last_restore(&self) -> Option<Restored> {
        let last = self.history.last_restore.lock();
        last.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether the owner has to look after the backups: the last one failed, or the folder cannot
    /// be written now.
    pub fn failing(&self) -> bool {
        if !self.supported() {
            return false;
        }
        if self.history.last_backup_failed.load(Ordering::Relaxed) {
            return true;
        }
        let probe = self.folder.join(PROBE_FILE);
        let written = create_private_dir(&self.folder).and_then(|()| fs::write(&probe, ""));
        if let Err(error) = written {
            tracing::debug!(folder = %self.folder.display(), %error, "cannot write backups");
            return true;
        }
        // Another check at the same moment may have removed it already.
        match fs::remove_file(&probe) {
            Ok(()) => false,
            Err(error) => error.kind() != io::ErrorKind::NotFound,
        }
    }

    /// The backup of that name, if this program can restore it.
    pub fn restorable(&self, name: &str) -> Result<Backup, BackupError> {
        if !self.supported() {
            return Err(BackupError::Unsupported);
        }
        let backup = self.list()?.into_iter().find(|backup| backup.name == name);
        let backup = backup.ok_or(BackupError::NotFound)?;
        if backup.newer {
            return Err(BackupError::Newer(backup.version));
        }
        Ok(backup)
    }

    /// Makes a backup of the present state and drops those that are now too many.
    pub async fn create(&self) -> Result<Backup, BackupError> {
        let _busy = self.history.busy.lock().await;
        self.create_sparing(None).await
    }

    async fn create_sparing(&self, spare: Option<&str>) -> Result<Backup, BackupError> {
        let tools = self.tools.as_ref().ok_or(BackupError::Unsupported)?;
        let written = self.write(tools).await;
        self.history
            .last_backup_failed
            .store(written.is_err(), Ordering::Relaxed);
        let backup = written?;
        tracing::info!(name = backup.name, "backup made");

        let backups = self.list()?;
        for old in folder::expired(&backups, self.keep, spare) {
            let path = path_of(&self.folder, old);
            match fs::remove_dir_all(&path) {
                Ok(()) => tracing::info!(name = old.name, "old backup removed"),
                Err(error) => {
                    tracing::warn!(folder = %path.display(), %error, "cannot remove an old backup");
                }
            }
        }
        Ok(backup)
    }

    /// Writes under a temporary name, so that a half backup never looks like one.
    async fn write(&self, tools: &DatabaseTools) -> Result<Backup, BackupError> {
        let folder = &self.folder;
        create_private_dir(folder).map_err(io_error("create the folder", folder))?;
        folder::remove_partial(folder).map_err(io_error("clean", folder))?;

        let stem = chrono::Local::now().format(NAME_FORMAT).to_string();
        let name = folder::free_name(folder, &stem);
        let partial = folder.join(format!("{name}{PARTIAL_SUFFIX}"));
        // Private by itself, whatever the permissions of a folder that the owner chose.
        create_private_dir(&partial).map_err(io_error("create the folder", &partial))?;

        let dump = partial.join(DUMP_FILE);
        tools.dump(&dump).await?;
        sync(&dump)?;
        copy(&self.key_file, &partial.join(KEY_FILE))?;
        if self.settings_file.is_file() {
            copy(&self.settings_file, &partial.join(SETTINGS_COPY))?;
        }
        let manifest = Manifest {
            sanctuary_version: VERSION.to_owned(),
            created_at: OffsetDateTime::now_utc(),
            postgres_version: tools.server_version().await?,
        };
        let path = partial.join(MANIFEST_FILE);
        fs::write(&path, serde_json::to_vec_pretty(&manifest)?)
            .map_err(io_error("write", &path))?;
        sync(&path)?;

        let done = folder.join(&name);
        fs::rename(&partial, &done).map_err(io_error("rename", &partial))?;
        self.list()?
            .into_iter()
            .find(|backup| backup.name == name)
            .ok_or(BackupError::NotFound)
    }

    /// Restores database and key from the backup of that name, after making a backup of the present
    /// state. Nothing may use the database meanwhile. `audit` is recorded in the restored database.
    /// On failure the database and the key are as they were.
    pub async fn restore(&self, name: &str, audit: &NewAuditEntry) -> Result<(), BackupError> {
        let _busy = self.history.busy.lock().await;
        let result = self.restore_locked(name, audit).await;
        let restored = Restored {
            name: name.to_owned(),
            at: OffsetDateTime::now_utc(),
            failed: result.is_err(),
        };
        let last = self.history.last_restore.lock();
        *last.unwrap_or_else(PoisonError::into_inner) = Some(restored);
        result
    }

    async fn restore_locked(&self, name: &str, audit: &NewAuditEntry) -> Result<(), BackupError> {
        let tools = self.tools.as_ref().ok_or(BackupError::Unsupported)?;
        let source = path_of(&self.folder, &self.restorable(name)?);
        let key = source.join(KEY_FILE);
        // Before anything changes: a key of the wrong length would stop the realm from starting.
        CredentialKey::load(&key)?;
        self.create_sparing(Some(name)).await?;

        let new_key = sibling(&self.key_file, NEW_KEY_SUFFIX);
        let switched = async {
            let url = tools.restore_aside(&source.join(DUMP_FILE)).await?;
            upgrade(&url, audit).await?;
            copy(&key, &new_key)?;
            tools.switch_to_restored().await?;
            if let Err(source) = fs::rename(&new_key, &self.key_file) {
                tools.switch_back().await?;
                return Err(io_error("replace", &self.key_file)(source));
            }
            Ok(())
        }
        .await;

        // Both are harmless if they stay, and the next restore removes them.
        if let Err(error) = tools.discard().await {
            tracing::warn!(%error, "cannot drop the database that is no longer needed");
        }
        if let Err(error) = fs::remove_file(&new_key)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(file = %new_key.display(), %error, "cannot remove");
        }
        switched
    }

    /// Makes a backup whenever the newest is older than a day, until `shutdown`.
    pub async fn run_daily(&self, shutdown: CancellationToken) {
        if !self.supported() {
            return;
        }
        let daily = async {
            let mut wait = FIRST_CHECK;
            loop {
                tokio::time::sleep(wait).await;
                wait = CHECK_EVERY;
                if let Err(error) = self.create_if_due().await {
                    tracing::error!(%error, "the daily backup failed");
                }
            }
        };
        // Dropping the future ends the dump that may be running.
        tokio::select! {
            () = shutdown.cancelled() => {}
            () = daily => {}
        }
    }

    async fn create_if_due(&self) -> Result<(), BackupError> {
        let newest = self.list()?.first().map(|backup| backup.created_at);
        if newest.is_some_and(|made| OffsetDateTime::now_utc() - made < DAILY) {
            return Ok(());
        }
        self.create().await.map(drop)
    }
}

/// Gives a restored database the migrations it lacks and the record of its restoring.
async fn upgrade(url: &str, audit: &NewAuditEntry) -> Result<(), BackupError> {
    let store = PgStore::connect_lazy(url, 1)?;
    let upgraded = async {
        store.migrate().await?;
        store.append_audit(audit).await?;
        Ok(())
    }
    .await;
    store.close().await;
    upgraded
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn sync(file: &Path) -> Result<(), BackupError> {
    fs::OpenOptions::new()
        .write(true)
        .open(file)
        .and_then(|file| file.sync_all())
        .map_err(io_error("write", file))
}

/// Copies a file to disk for good. On Unix the copy has the original's permissions.
fn copy(from: &Path, to: &Path) -> Result<(), BackupError> {
    fs::copy(from, to).map_err(io_error("copy", from))?;
    sync(to)
}
