//! From configuration to the last process stopped. What asks it to stop is the caller's choice:
//! signals, or the Windows service manager.

use std::collections::BTreeSet;
use std::fs::{File, TryLockError};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::Duration;

use realm_backup::{Backups, History};
use realm_config::{CONFIG_FILE_NAME, ConfigError, ConfigSource, RealmConfig, ThisPc};
use realm_managed_postgres::{ManagedPostgres, PostgresError, Settings};
use realm_persistence::{NewAuditEntry, PersistenceError, PgStore};
use realm_platform::blizzard;
use realm_platform::paths::{self, Dirs, Os, PathError};
use realm_platform::permissions::create_private_dir;
use realm_service::{
    AppContext, AppError, ListenError, Program, Request, TelemetryError, init_logging, listen,
    serve_health, with_causes,
};
use time::OffsetDateTime;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::task::{JoinError, JoinSet};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use crate::args::{Options, Role};

/// Held in the state directory for as long as a server uses it.
const LOCK_FILE_NAME: &str = "server.lock";
const TOKEN_BYTES: usize = 32;
/// Longer than the 30 s the game worker waits for final saves.
const FIRST_STAGE_GRACE: Duration = Duration::from_secs(45);
const LAST_STAGE_GRACE: Duration = Duration::from_secs(10);
/// A role that cannot work with its settings says so at once; a failure within this time after a
/// restart is blamed on the new configuration.
const PROOF_TIME: Duration = Duration::from_secs(10);
/// Where an installation keeps the PostgreSQL programs, relative to this program.
const BUNDLED_POSTGRES: &str = "postgres/bin";

#[derive(Debug, thiserror::Error)]
pub(crate) enum ServerError {
    #[error(transparent)]
    Paths(#[from] PathError),
    #[error("cannot create the state directory {} (see --state-dir): {source}", path.display())]
    StateDir { path: PathBuf, source: io::Error },
    #[error(
        "another sanctuary-server is already running with the state directory {}",
        .0.display()
    )]
    AlreadyRunning(PathBuf),
    #[error("cannot lock the state directory {}: {source}", path.display())]
    Lock { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Telemetry(#[from] TelemetryError),
    #[error("--only needs internal.token in the configuration, so that the processes share it")]
    TokenRequired,
    #[error("cannot get random bytes for the internal token: {0}")]
    Random(getrandom::Error),
    #[error("cannot find this program's folder for the bundled PostgreSQL: {0}")]
    Executable(io::Error),
    #[error(transparent)]
    Postgres(#[from] PostgresError),
    #[error("database error: {}", with_causes(.0))]
    Database(#[from] PersistenceError),
    #[error(transparent)]
    Listen(#[from] ListenError),
    #[error("cannot serve health endpoints on {address}: {source}")]
    Health {
        address: SocketAddr,
        source: io::Error,
    },
    #[error("the {role} role failed: {}", with_causes(source.as_ref()))]
    Role {
        role: &'static str,
        source: AppError,
    },
    #[error("the {0} role ended although the program was not asked to stop")]
    RoleEnded(&'static str),
    #[error("a role crashed: {0}")]
    RoleCrashed(JoinError),
}

/// What stays for the whole life of the process, across restarts of the roles.
struct Process {
    source: ConfigSource,
    state_dir: PathBuf,
    /// Empty on the command line means every role.
    partial: bool,
    roles: BTreeSet<Role>,
    program: Program,
    requests: UnboundedReceiver<Request>,
    backup_history: Arc<History>,
}

/// Runs until `stop` completes, a role asks for it or a role fails, and leaves no process behind.
pub(crate) async fn run(
    options: Options,
    stop: impl Future<Output = ()> + Send,
) -> Result<(), ServerError> {
    let started_at = OffsetDateTime::now_utc();
    let config_dir = system_dirs().ok().map(|dirs| dirs.config);
    let state_dir = state_dir(options.state_dir.as_deref())?;
    create_private_dir(&state_dir).map_err(|source| ServerError::StateDir {
        path: state_dir.clone(),
        source,
    })?;

    // Before anything that a second server could disturb, above all the database.
    let _lock = lock(&state_dir)?;

    let source = ConfigSource::explicit(options.config).unwrap_or_else(|| {
        ConfigSource::Default(config_dir.unwrap_or_default().join(CONFIG_FILE_NAME))
    });
    let loaded = load_config(&source);
    // Started even for a bad configuration, so that the log file says what is wrong with it.
    let logging = loaded
        .as_ref()
        .map(|config| config.logging.clone())
        .unwrap_or_default();
    let log_dir = logging
        .directory
        .clone()
        .unwrap_or_else(|| state_dir.join("logs"));
    init_logging(&logging, &log_dir)?;
    let config = loaded?;
    realm_config::use_this_pc(this_pc());

    let (ConfigSource::Explicit(file) | ConfigSource::Default(file)) = &source;
    let (sender, requests) = mpsc::unbounded_channel();
    let process = Process {
        program: Program {
            config_file: std::path::absolute(file).unwrap_or_else(|_| file.clone()),
            started_at,
            requests: sender,
        },
        partial: !options.only.is_empty(),
        roles: if options.only.is_empty() {
            Role::ALL.into()
        } else {
            options.only
        },
        source,
        state_dir,
        requests,
        backup_history: Arc::default(),
    };
    process.run(config, stop).await?;
    tracing::info!("stopped");
    Ok(())
}

/// What this computer's own Diablo II offers to stand in for unset folders.
fn this_pc() -> ThisPc {
    let game_folder = blizzard::diablo_ii_folder().unwrap_or_else(|error| {
        tracing::warn!(error = %with_causes(&error), "cannot look up where Diablo II is installed");
        None
    });
    ThisPc {
        game_folder,
        cache_file: blizzard::diablo_ii_cache(),
    }
}

fn system_dirs() -> Result<Dirs, PathError> {
    paths::resolve(Os::CURRENT, |name| std::env::var_os(name))
}

/// The folder chosen on the command line, or the system's.
pub(crate) fn state_dir(chosen: Option<&Path>) -> Result<PathBuf, PathError> {
    match chosen {
        Some(folder) => Ok(folder.to_owned()),
        None => Ok(system_dirs()?.data),
    }
}

/// The operating system releases the lock when the process ends, however it ends.
fn lock(state_dir: &Path) -> Result<File, ServerError> {
    let error = |source| ServerError::Lock {
        path: state_dir.to_owned(),
        source,
    };
    let file = File::create(state_dir.join(LOCK_FILE_NAME)).map_err(error)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(ServerError::AlreadyRunning(state_dir.to_owned())),
        Err(TryLockError::Error(source)) => Err(error(source)),
    }
}

fn load_config(source: &ConfigSource) -> Result<RealmConfig, ConfigError> {
    let config = RealmConfig::load(source.clone())?;
    for warning in config.validate()? {
        tracing::warn!("{warning}");
    }
    Ok(config)
}

/// The PostgreSQL in use: our own, the owner's, or none when no chosen role needs one.
struct Database {
    managed: Option<ManagedPostgres>,
    url: Option<String>,
}

impl Database {
    async fn open(
        config: &RealmConfig,
        state_dir: &Path,
        needed: bool,
    ) -> Result<Self, ServerError> {
        let (managed, url) = match &config.database.url {
            _ if !needed => (None, None),
            Some(url) => (None, Some(url.expose().to_owned())),
            None => {
                let server = start_postgres(config, state_dir).await?;
                let url = server.url().to_owned();
                (Some(server), Some(url))
            }
        };
        Ok(Self { managed, url })
    }

    fn close(self) -> Result<(), ServerError> {
        if let Some(server) = self.managed {
            server.stop()?;
        }
        Ok(())
    }
}

/// Whether a running database still serves the new settings.
fn same_database(old: &RealmConfig, new: &RealmConfig) -> bool {
    let (old, new) = (&old.database, &new.database);
    old.url == new.url && old.bin_dir == new.bin_dir && old.port == new.port
}

impl Process {
    async fn run(
        mut self,
        mut config: RealmConfig,
        stop: impl Future<Output = ()> + Send,
    ) -> Result<(), ServerError> {
        let mut stop = pin!(stop);
        let mut database = None;
        // The configuration to go back to while a new one has not proved itself.
        let mut previous: Option<RealmConfig> = None;
        let result = loop {
            let started = Instant::now();
            let ended = self.serve(&config, &mut database, stop.as_mut()).await;
            let next = match ended {
                Ok(Request::Stop) => break Ok(()),
                Ok(Request::Restore(name)) => {
                    // The settings stay as they are: a restore brings back players, not settings.
                    self.restore(&config, database.as_ref(), &name).await;
                    continue;
                }
                Ok(Request::Restart) => {
                    tracing::info!("restarting the roles");
                    match load_config(&self.source) {
                        Ok(new) => {
                            if new.logging != config.logging {
                                tracing::warn!("logging settings apply after a full restart");
                            }
                            previous = Some(config.clone());
                            new
                        }
                        Err(error) => {
                            let error = with_causes(&error);
                            tracing::error!(%error, "keeping the running configuration");
                            continue;
                        }
                    }
                }
                Err(error) => match previous.take() {
                    Some(old) if started.elapsed() < PROOF_TIME => {
                        tracing::error!(
                            %error,
                            "cannot start with the new configuration; going back to the last one"
                        );
                        old
                    }
                    _ => break Err(error),
                },
            };
            if !same_database(&config, &next)
                && let Some(open) = database.take()
                && let Err(error) = Database::close(open)
            {
                break Err(error);
            }
            config = next;
        };
        let closed = database.map_or(Ok(()), Database::close);
        result.and(closed)
    }

    fn backups(&self, config: &RealmConfig, database: Option<&Database>) -> Backups {
        let tools = database
            .and_then(|database| database.managed.as_ref())
            .map(ManagedPostgres::tools);
        Backups::new(
            config,
            &self.state_dir,
            self.program.config_file.clone(),
            tools,
            Arc::clone(&self.backup_history),
        )
    }

    /// Called while no role runs. A failed restore leaves the realm as it was.
    async fn restore(&self, config: &RealmConfig, database: Option<&Database>, name: &str) {
        tracing::info!(name, "restoring a backup");
        let audit = NewAuditEntry {
            actor: "sanctuary".to_owned(),
            action: "restore_backup".to_owned(),
            target_type: "backup".to_owned(),
            target_id: name.to_owned(),
            reason: None,
            expires_at: None,
            metadata: Default::default(),
        };
        match self.backups(config, database).restore(name, &audit).await {
            Ok(()) => tracing::info!(name, "backup restored"),
            Err(error) => tracing::error!(
                name,
                error = %with_causes(&error),
                "cannot restore the backup; nothing was changed"
            ),
        }
    }

    /// One life of the roles, from migrations to the last role's end.
    async fn serve(
        &mut self,
        config: &RealmConfig,
        database: &mut Option<Database>,
        stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> Result<Request, ServerError> {
        let token = internal_token(config, self.partial)?;
        let database = match database {
            // Gone since the last life of the roles: the migrations need it now.
            Some(open) => {
                if let Some(server) = &open.managed {
                    server.ensure_running().await?;
                }
                open
            }
            None => {
                let needed = self
                    .roles
                    .iter()
                    .any(|role| matches!(role, Role::Control | Role::Realm | Role::Events));
                database.insert(Database::open(config, &self.state_dir, needed).await?)
            }
        };
        let postgres = match &database.url {
            Some(url) => {
                let store = PgStore::connect_lazy(url, config.database.max_connections.get())?;
                store.migrate().await?;
                Some(store)
            }
            None => None,
        };

        let address = config.health.bind;
        let health_error = |source| ServerError::Health { address, source };
        let listener = listen(address, "health.bind").await?;
        let backups = Arc::new(self.backups(config, Some(database)));
        // Every role gets the token of its stage instead of this one.
        let context = AppContext::new(
            Arc::new(config.clone()),
            CancellationToken::new(),
            self.state_dir.clone(),
            postgres.clone(),
            token,
        )
        .with_program(self.program.clone())
        .with_backups(Arc::clone(&backups));
        let health_stop = CancellationToken::new();
        let health = tokio::spawn(serve_health(
            listener,
            postgres,
            context.closed_ports().clone(),
            health_stop.clone(),
        ));
        tracing::info!(%address, "health endpoints listening");
        let daily_stop = health_stop.clone();
        let daily = tokio::spawn(async move { backups.run_daily(daily_stop).await });
        let requests = &mut self.requests;
        // The database is watched only while the roles run: whatever ends their life may stop or
        // restore it next.
        let ending = CancellationToken::new();
        let watch = async {
            if let Some(server) = &database.managed {
                server.keep_running(ending.cancelled()).await;
            }
        };
        let until = async {
            let request = tokio::select! {
                () = stop => Request::Stop,
                // The sender lives in `self`, so the channel cannot close.
                Some(request) = requests.recv() => request,
            };
            ending.cancel();
            request
        };
        let supervised = async {
            let result = supervise(context, self.roles.iter().copied(), run_role, until).await;
            // A failed role ends their life without a request.
            ending.cancel();
            result
        };
        let (result, ()) = tokio::join!(supervised, watch);

        health_stop.cancel();
        match health.await {
            Ok(served) => served.map_err(health_error)?,
            Err(error) => tracing::error!(%error, "the health endpoints crashed"),
        }
        if let Err(error) = daily.await {
            tracing::error!(%error, "the daily backups crashed");
        }
        result
    }
}

fn internal_token(config: &RealmConfig, partial: bool) -> Result<String, ServerError> {
    if let Some(token) = &config.internal.token {
        return Ok(token.expose().to_owned());
    }
    if partial {
        return Err(ServerError::TokenRequired);
    }
    let mut bytes = [0; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(ServerError::Random)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

async fn start_postgres(
    config: &RealmConfig,
    state_dir: &Path,
) -> Result<ManagedPostgres, ServerError> {
    let bin_dir = match &config.database.bin_dir {
        Some(folder) => folder.clone(),
        None => std::env::current_exe()
            .map_err(ServerError::Executable)?
            .with_file_name(BUNDLED_POSTGRES),
    };
    let settings = Settings {
        bin_dir,
        state_dir: state_dir.to_owned(),
        port: config.database.port.get(),
    };
    Ok(ManagedPostgres::start(&settings).await?)
}

async fn run_role(role: Role, context: AppContext) -> Result<(), AppError> {
    match role {
        Role::Control => control::run(context).await,
        Role::Realm => realm::run(context).await,
        Role::Ingress => ingress::run(context).await,
        Role::GameWorker => game_worker::run(context).await,
        Role::Events => events::run(context).await,
    }
}

/// The roles that must end before the others may be asked to: the game worker commits its last
/// saves through control.
const fn stops_first(role: Role) -> bool {
    matches!(role, Role::Realm | Role::Ingress | Role::GameWorker)
}

struct Stage {
    shutdown: CancellationToken,
    running: JoinSet<(Role, Result<(), AppError>)>,
    grace: Duration,
}

impl Stage {
    fn new(grace: Duration) -> Self {
        Self {
            shutdown: CancellationToken::new(),
            running: JoinSet::new(),
            grace,
        }
    }

    /// Asks the stage's roles to end, waits for them and returns the first thing that went wrong.
    async fn stop(mut self) -> Option<ServerError> {
        self.shutdown.cancel();
        let mut failure = None;
        let drain = async {
            while let Some(ended) = self.running.join_next().await {
                let error = match ended {
                    Ok((_, Ok(()))) => continue,
                    Ok((role, Err(source))) => ServerError::Role {
                        role: role.name(),
                        source,
                    },
                    Err(error) => ServerError::RoleCrashed(error),
                };
                tracing::error!(%error, "a role did not stop cleanly");
                failure.get_or_insert(error);
            }
        };
        if tokio::time::timeout(self.grace, drain).await.is_err() {
            tracing::error!(
                open = self.running.len(),
                "abandoning roles that did not stop in time"
            );
            self.running.shutdown().await;
        }
        failure
    }
}

/// Runs the roles until `until` completes or one of them ends early.
async fn supervise<F>(
    context: AppContext,
    roles: impl IntoIterator<Item = Role>,
    run: impl Fn(Role, AppContext) -> F,
    until: impl Future<Output = Request> + Send,
) -> Result<Request, ServerError>
where
    F: Future<Output = Result<(), AppError>> + Send + 'static,
{
    let mut first = Stage::new(FIRST_STAGE_GRACE);
    let mut last = Stage::new(LAST_STAGE_GRACE);
    for role in roles {
        let stage = if stops_first(role) {
            &mut first
        } else {
            &mut last
        };
        let mut context = context.clone();
        context.shutdown = stage.shutdown.clone();
        let run = run(role, context);
        // error_span, so that no filter level drops the role's name.
        let span = tracing::error_span!("role", role = role.name());
        stage
            .running
            .spawn(async move { (role, run.await) }.instrument(span));
        tracing::info!(role = role.name(), "role started");
    }

    let mut until = pin!(until);
    let ended = tokio::select! {
        request = &mut until => Err(request),
        Some(ended) = first.running.join_next() => Ok(ended),
        Some(ended) = last.running.join_next() => Ok(ended),
    };
    let outcome = match ended {
        Err(request) => {
            tracing::info!(?request, "asked to end the roles");
            Ok(request)
        }
        Ok(ended) => {
            let error = match ended {
                Ok((role, Ok(()))) => ServerError::RoleEnded(role.name()),
                Ok((role, Err(source))) => ServerError::Role {
                    role: role.name(),
                    source,
                },
                Err(error) => ServerError::RoleCrashed(error),
            };
            tracing::error!(%error, "stopping");
            Err(error)
        }
    };

    let first_failure = first.stop().await;
    let failure = first_failure.or(last.stop().await);
    match (outcome, failure) {
        // A role that did not end cleanly must not turn a restart into a stop.
        (Ok(Request::Stop), Some(error)) => Err(error),
        (outcome, _) => outcome,
    }
}

#[cfg(test)]
mod tests {
    mod backups;

    use std::sync::Mutex;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn control_is_asked_to_stop_only_after_the_worker_has_ended() {
        let context = AppContext::new(
            Arc::new(RealmConfig::default()),
            CancellationToken::new(),
            PathBuf::new(),
            None,
            "token",
        );
        let events = Arc::new(Mutex::new(Vec::new()));
        let run = |role: Role, context: AppContext| {
            let events = Arc::clone(&events);
            async move {
                context.shutdown.cancelled().await;
                events.lock().unwrap().push(("asked", role));
                if role == Role::GameWorker {
                    // Collecting final saves takes a while.
                    tokio::time::sleep(Duration::from_secs(20)).await;
                }
                events.lock().unwrap().push(("ended", role));
                Ok(())
            }
        };
        supervise(
            context,
            [Role::Control, Role::GameWorker],
            run,
            std::future::ready(Request::Stop),
        )
        .await
        .unwrap();
        assert_eq!(
            *events.lock().unwrap(),
            [
                ("asked", Role::GameWorker),
                ("ended", Role::GameWorker),
                ("asked", Role::Control),
                ("ended", Role::Control),
            ]
        );
    }

    #[test]
    fn a_state_directory_has_one_server_at_a_time() {
        let folder = tempfile::tempdir().unwrap();
        let held = lock(folder.path()).unwrap();
        assert!(matches!(
            lock(folder.path()),
            Err(ServerError::AlreadyRunning(_))
        ));
        drop(held);
        lock(folder.path()).unwrap();
    }

    /// A port that was free a moment ago.
    fn free_port() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    async fn answers(port: u16) {
        for _ in 0..200 {
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("nothing listens on port {port}");
    }

    #[tokio::test]
    async fn a_restart_applies_the_new_file_and_survives_a_bad_one() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("realm.toml");
        let health = free_port();
        let write = |health: u16, ingress: u16| {
            std::fs::write(
                &file,
                format!(
                    "[health]\nbind = \"127.0.0.1:{health}\"\n\
                     [network]\ningress_bind = \"127.0.0.1:{ingress}\"\n\
                     [internal]\ntoken = \"{}\"\n",
                    "t".repeat(32)
                ),
            )
            .unwrap();
        };
        let first = free_port();
        write(health, first);

        let (sender, requests) = mpsc::unbounded_channel();
        let process = Process {
            source: ConfigSource::Explicit(file.clone()),
            state_dir: folder.path().to_owned(),
            partial: true,
            roles: [Role::Ingress].into(),
            program: Program {
                config_file: file.clone(),
                started_at: OffsetDateTime::now_utc(),
                requests: sender.clone(),
            },
            requests,
            backup_history: Arc::default(),
        };
        let config = load_config(&process.source).unwrap();
        let running = tokio::spawn(process.run(config, std::future::pending()));
        answers(first).await;

        let second = free_port();
        write(health, second);
        sender.send(Request::Restart).unwrap();
        answers(second).await;

        // A needed port that another program holds: nothing can start, so the last file's values
        // stay.
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        write(taken.local_addr().unwrap().port(), first);
        sender.send(Request::Restart).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        answers(second).await;

        // A taken public port is waited for, and the program keeps running meanwhile.
        write(health, taken.local_addr().unwrap().port());
        sender.send(Request::Restart).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        answers(health).await;
        write(health, second);
        sender.send(Request::Restart).unwrap();
        answers(second).await;

        std::fs::write(&file, "not a configuration").unwrap();
        sender.send(Request::Restart).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        answers(second).await;
        answers(health).await;

        sender.send(Request::Stop).unwrap();
        running.await.unwrap().unwrap();
    }
}
