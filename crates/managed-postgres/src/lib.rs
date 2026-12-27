//! The PostgreSQL server that Sanctuary runs for itself, from a folder of PostgreSQL programs
//! and a data folder in the state directory.

mod tools;

use std::fs;
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use realm_platform::permissions::create_private_dir;
use realm_platform::process::isolate_from_console;
use sqlx::postgres::{PgConnectOptions, PgSslMode};
use sqlx::{AssertSqlSafe, ConnectOptions, Connection, PgConnection};

pub use tools::DatabaseTools;

pub const MAJOR_VERSION: &str = "19";

/// Creates, renames and watches databases from the database `postgres`. It never connects to one of
/// ours: what a restored backup holds would run with its rights.
const SUPERUSER: &str = "sanctuary";
/// Owns the realm's database and does all the work in it, without any special right.
const ROLE: &str = "sanctuary_realm";
const DATABASE: &str = "sanctuary";
const PASSWORD_BYTES: usize = 32;
/// Seconds `pg_ctl` waits for the server to start or stop.
const WAIT_SECONDS: &str = "60";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the running server is asked whether it is still there, and how soon a failed launch
/// is tried again.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);
/// How much of the server log an error quotes.
const LOG_TAIL_BYTES: usize = 2000;
/// The exit code of `pg_ctl status` when no server runs on the data folder.
const NOT_RUNNING: i32 = 3;
const SUPERUSER_PASSWORD_FILE: &str = "password";
const ROLE_PASSWORD_FILE: &str = "realm-password";
/// Our settings live in their own file, rewritten at every start.
const SETTINGS_FILE: &str = "sanctuary.conf";

#[derive(Debug, thiserror::Error)]
pub enum PostgresError {
    #[error(
        "PostgreSQL {MAJOR_VERSION} programs are missing from {}: set [database] bin_dir to the \
         folder with initdb and pg_ctl, or set [database] url to use your own server",
        .0.display()
    )]
    MissingPrograms(PathBuf),
    #[error(
        "{} holds {found}, not PostgreSQL {MAJOR_VERSION}: set [database] bin_dir to a \
         PostgreSQL {MAJOR_VERSION} folder",
        folder.display()
    )]
    WrongPrograms { folder: PathBuf, found: String },
    #[error(
        "the database in {} is from PostgreSQL {found}, not {MAJOR_VERSION}: dump it with \
         PostgreSQL {found}, move the folder away and restore into the new database",
        folder.display()
    )]
    WrongClusterVersion { folder: PathBuf, found: String },
    #[error(
        "port {0} is in use by another program: set [database] port to a free one, or stop that \
         program"
    )]
    PortTaken(u16),
    #[error("{tool} failed ({status}): {output}")]
    Tool {
        tool: &'static str,
        status: ExitStatus,
        output: String,
    },
    #[error("cannot {action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    #[error("the managed PostgreSQL does not answer as expected: {0}")]
    Database(#[from] sqlx::Error),
    #[error("the start of PostgreSQL ended unexpectedly: {0}")]
    Launch(tokio::task::JoinError),
    #[error("cannot get random bytes for the database password: {0}")]
    Random(getrandom::Error),
}

fn io_error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> PostgresError {
    let path = path.to_owned();
    move |source| PostgresError::Io {
        action,
        path,
        source,
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    /// Folder with `initdb` and `pg_ctl`.
    pub bin_dir: PathBuf,
    pub state_dir: PathBuf,
    pub port: u16,
}

/// A running server. Deliberately not `Debug`: it holds the password.
#[derive(Clone)]
pub struct ManagedPostgres {
    bin_dir: PathBuf,
    data_dir: PathBuf,
    port: u16,
    superuser_password: String,
    role_password: String,
    url: String,
}

impl ManagedPostgres {
    /// Creates the cluster and database on first use. A server that survived a crash of ours is
    /// taken over, so the caller must make sure that no one else uses the state directory.
    pub async fn start(settings: &Settings) -> Result<Self, PostgresError> {
        let bin_dir = settings.bin_dir.clone();
        check_programs(&bin_dir)?;

        let folder = settings.state_dir.join("postgres");
        create_private_dir(&folder).map_err(io_error("create the folder", &folder))?;
        let data_dir = folder.join("data");
        let superuser_password = password(&folder.join(SUPERUSER_PASSWORD_FILE))?;
        let role_password = password(&folder.join(ROLE_PASSWORD_FILE))?;
        if data_dir.exists() {
            check_cluster_version(&data_dir)?;
        } else {
            initialise(&bin_dir, &folder, &data_dir)?;
        }

        let server = Self {
            bin_dir,
            data_dir,
            port: settings.port,
            url: url(settings.port, &role_password, DATABASE),
            superuser_password,
            role_password,
        };
        match server.running_port().await {
            Some(port) if port == settings.port => {
                tracing::warn!("taking over the PostgreSQL that an earlier run left behind");
            }
            Some(_) => {
                server.pg_ctl_stop()?;
                server.launch(&folder, settings.port)?;
            }
            None => server.launch(&folder, settings.port)?,
        }
        if let Err(error) = server.create_role_and_database().await {
            server.pg_ctl_stop()?;
            return Err(error);
        }
        Ok(server)
    }

    /// Holds the password: never log it.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// What backs the database up and restores it, for as long as the server runs.
    pub fn tools(&self) -> DatabaseTools {
        DatabaseTools::new(
            self.bin_dir.clone(),
            self.port,
            self.superuser_password.clone(),
            self.role_password.clone(),
        )
    }

    /// Shuts the server down, disconnecting its clients, and waits for it.
    /// One that is already gone is not an error: the program's own stop stays clean.
    pub fn stop(self) -> Result<(), PostgresError> {
        let Err(error) = self.pg_ctl_stop() else {
            return Ok(());
        };
        let mut command = program(&self.bin_dir, "pg_ctl");
        command.args(["status", "-D"]).arg(&self.data_dir);
        match run("pg_ctl status", command) {
            Err(PostgresError::Tool { status, .. }) if status.code() == Some(NOT_RUNNING) => Ok(()),
            _ => Err(error),
        }
    }

    /// Launches the server again whenever it is gone, until `stop` completes. A launch in flight
    /// then is finished first, so that it cannot overlap with what the caller does next.
    pub async fn keep_running(&self, stop: impl Future<Output = ()>) {
        let mut stop = pin!(stop);
        // Kept open: a new connection for every look would cost a server process each.
        let mut connection = None;
        loop {
            tokio::select! {
                () = &mut stop => return,
                () = tokio::time::sleep(WATCH_INTERVAL) => {}
            }
            if let Some(open) = &mut connection {
                let answered = tokio::time::timeout(CONNECT_TIMEOUT, Connection::ping(open)).await;
                if matches!(answered, Ok(Ok(()))) {
                    continue;
                }
            }
            if let Err(error) = self.ensure_running().await {
                tracing::error!(%error, "cannot start PostgreSQL again; trying again");
                connection = None;
                continue;
            }
            connection = match connect_superuser(self.port, &self.superuser_password).await {
                Ok(open) => Some(open),
                Err(error) => {
                    tracing::warn!(%error, "cannot watch PostgreSQL");
                    None
                }
            };
        }
    }

    /// Launches the server if ours does not answer. One that is merely slow still holds its port,
    /// so it is never doubled.
    pub async fn ensure_running(&self) -> Result<(), PostgresError> {
        if self.running_port().await == Some(self.port) {
            return Ok(());
        }
        tracing::warn!("PostgreSQL is gone; starting it again");
        let server = self.clone();
        // `pg_ctl` waits for the server, which would hold up an async thread.
        let launched = tokio::task::spawn_blocking(move || {
            let folder = server.data_dir.parent().unwrap_or(&server.data_dir);
            server.launch(folder, server.port)
        });
        launched.await.map_err(PostgresError::Launch)??;
        tracing::info!("PostgreSQL is back");
        Ok(())
    }

    /// The port of a server that is already running on our cluster and accepts our password.
    async fn running_port(&self) -> Option<u16> {
        // The fourth line of the server's lock file is its port.
        let lock_file = fs::read_to_string(self.data_dir.join("postmaster.pid")).ok()?;
        let port = lock_file.lines().nth(3)?.trim().parse().ok()?;
        // A stale lock file is normal after a power loss, so failures only mean "not running".
        let mut connection = connect_superuser(port, &self.superuser_password)
            .await
            .ok()?;
        let directory: String = sqlx::query_scalar("SHOW data_directory")
            .fetch_one(&mut connection)
            .await
            .ok()?;
        let ours = fs::canonicalize(&self.data_dir).ok()?;
        (fs::canonicalize(directory).ok()? == ours).then_some(port)
    }

    fn launch(&self, folder: &Path, port: u16) -> Result<(), PostgresError> {
        check_port(port)?;
        let settings = self.data_dir.join(SETTINGS_FILE);
        // A week of logs, one file per weekday, so they cannot fill the disk.
        let text = format!(
            "listen_addresses = '127.0.0.1'\n\
             port = {port}\n\
             unix_socket_directories = ''\n\
             logging_collector = on\n\
             log_directory = 'log'\n\
             log_filename = 'postgresql-%a.log'\n\
             log_rotation_age = '1d'\n\
             log_rotation_size = 0\n\
             log_truncate_on_rotation = on\n"
        );
        fs::write(&settings, text).map_err(io_error("write", &settings))?;

        // What the server prints before its own logging starts.
        let log = folder.join("start.log");
        fs::write(&log, "").map_err(io_error("write", &log))?;
        let mut command = program(&self.bin_dir, "pg_ctl");
        command
            .args(["start", "-w", "-t", WAIT_SECONDS, "-D"])
            .arg(&self.data_dir)
            .arg("-l")
            .arg(&log)
            // The server would inherit pipes and keep them open for as long as it runs.
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = command
            .status()
            .map_err(io_error("run pg_ctl in", &self.bin_dir))?;
        if status.success() {
            return Ok(());
        }
        let printed = fs::read(&log).map_err(io_error("read", &log))?;
        let tail = &printed[printed.len().saturating_sub(LOG_TAIL_BYTES)..];
        Err(PostgresError::Tool {
            tool: "pg_ctl start",
            status,
            output: format!(
                "{} (see also {})",
                String::from_utf8_lossy(tail).trim(),
                self.data_dir.join("log").display()
            ),
        })
    }

    /// Also sets the role's rights and password again, so that they are what the file says.
    async fn create_role_and_database(&self) -> Result<(), PostgresError> {
        let mut connection = connect_superuser(self.port, &self.superuser_password).await?;
        // A statement that fails is otherwise written to the server log, password and all.
        sqlx::raw_sql("SET log_min_error_statement = panic")
            .execute(&mut connection)
            .await?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_roles WHERE rolname = $1)")
                .bind(ROLE)
                .fetch_one(&mut connection)
                .await?;
        if !exists {
            sqlx::raw_sql(AssertSqlSafe(format!("CREATE ROLE {ROLE}")))
                .execute(&mut connection)
                .await?;
        }
        // Neither names nor passwords can be bound parameters here.
        let password = self.role_password.replace('\'', "''");
        sqlx::raw_sql(AssertSqlSafe(format!(
            "ALTER ROLE {ROLE} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION \
             NOBYPASSRLS PASSWORD '{password}'"
        )))
        .execute(&mut connection)
        .await?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_database WHERE datname = $1)")
                .bind(DATABASE)
                .fetch_one(&mut connection)
                .await?;
        if !exists {
            sqlx::raw_sql(AssertSqlSafe(format!(
                "CREATE DATABASE {DATABASE} OWNER {ROLE}"
            )))
            .execute(&mut connection)
            .await?;
        }
        connection.close().await?;
        Ok(())
    }

    fn pg_ctl_stop(&self) -> Result<(), PostgresError> {
        let mut command = program(&self.bin_dir, "pg_ctl");
        command
            .args(["stop", "-m", "fast", "-w", "-t", WAIT_SECONDS, "-D"])
            .arg(&self.data_dir);
        run("pg_ctl stop", command).map(drop)
    }
}

fn program(bin_dir: &Path, name: &str) -> Command {
    let mut command = Command::new(bin_dir.join(name));
    isolate_from_console(&mut command);
    command.stdin(Stdio::null());
    command
}

/// Runs a PostgreSQL tool to its end and returns what it printed.
fn run(tool: &'static str, mut command: Command) -> Result<String, PostgresError> {
    let path = PathBuf::from(command.get_program());
    let output = command.output().map_err(io_error("run", &path))?;
    let printed = String::from_utf8_lossy(&output.stdout);
    if output.status.success() {
        return Ok(printed.into_owned());
    }
    let errors = String::from_utf8_lossy(&output.stderr);
    Err(PostgresError::Tool {
        tool,
        status: output.status,
        output: format!("{} {}", errors.trim(), printed.trim()),
    })
}

fn check_programs(bin_dir: &Path) -> Result<(), PostgresError> {
    let present = ["initdb", "pg_ctl", "postgres"].into_iter().all(|name| {
        bin_dir
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
            .is_file()
    });
    if !present {
        return Err(PostgresError::MissingPrograms(bin_dir.to_owned()));
    }
    let mut command = program(bin_dir, "pg_ctl");
    command.arg("--version");
    // "pg_ctl (PostgreSQL) 19.0"
    let version = run("pg_ctl --version", command)?;
    let major = version
        .split_whitespace()
        .last()
        .and_then(|number| number.split('.').next());
    if major != Some(MAJOR_VERSION) {
        return Err(PostgresError::WrongPrograms {
            folder: bin_dir.to_owned(),
            found: version.trim().to_owned(),
        });
    }
    Ok(())
}

/// The password in `path`, made on first use. The folder keeps it private.
fn password(path: &Path) -> Result<String, PostgresError> {
    match fs::read_to_string(path) {
        Ok(text) if !text.trim().is_empty() => return Ok(text.trim().to_owned()),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_error("read", path)(error)),
    }
    let mut bytes = [0; PASSWORD_BYTES];
    getrandom::fill(&mut bytes).map_err(PostgresError::Random)?;
    let password: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();

    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).map_err(io_error("create", path))?;
    file.write_all(password.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(io_error("write", path))?;
    Ok(password)
}

fn check_cluster_version(data_dir: &Path) -> Result<(), PostgresError> {
    let path = data_dir.join("PG_VERSION");
    let found = fs::read_to_string(&path).map_err(io_error("read", &path))?;
    if found.trim() != MAJOR_VERSION {
        return Err(PostgresError::WrongClusterVersion {
            folder: data_dir.to_owned(),
            found: found.trim().to_owned(),
        });
    }
    Ok(())
}

/// Builds the cluster beside its place and renames it, so that an interrupted first start leaves
/// nothing that a later one would take for a cluster.
fn initialise(bin_dir: &Path, folder: &Path, data_dir: &Path) -> Result<(), PostgresError> {
    let partial = folder.join("data.new");
    if partial.exists() {
        fs::remove_dir_all(&partial).map_err(io_error("remove", &partial))?;
    }
    tracing::info!(folder = %data_dir.display(), "creating the database cluster");
    let mut command = program(bin_dir, "initdb");
    command
        .args(["--encoding=UTF8", "--no-locale", "--username", SUPERUSER])
        .args(["--auth-local=scram-sha-256", "--auth-host=scram-sha-256"])
        .arg("--pwfile")
        .arg(folder.join(SUPERUSER_PASSWORD_FILE))
        .arg("-D")
        .arg(&partial);
    run("initdb", command)?;

    let config = partial.join("postgresql.conf");
    fs::OpenOptions::new()
        .append(true)
        .open(&config)
        .and_then(|mut file| writeln!(file, "\ninclude_if_exists = '{SETTINGS_FILE}'"))
        .map_err(io_error("extend", &config))?;
    fs::rename(&partial, data_dir).map_err(io_error("rename", &partial))
}

// Without this check a taken port shows only as a start that times out or fails obscurely.
fn check_port(port: u16) -> Result<(), PostgresError> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    // Windows lets a loopback bind succeed beside a wildcard listener, so also try to connect.
    let answered =
        std::net::TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok();
    if answered || TcpListener::bind(address).is_err() {
        return Err(PostgresError::PortTaken(port));
    }
    Ok(())
}

fn url(port: u16, role_password: &str, database: &str) -> String {
    format!("postgres://{ROLE}:{role_password}@127.0.0.1:{port}/{database}?sslmode=disable")
}

/// Always into the database `postgres`, see [`SUPERUSER`].
async fn connect_superuser(port: u16, password: &str) -> Result<PgConnection, sqlx::Error> {
    let options = PgConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username(SUPERUSER)
        .password(password)
        .database("postgres")
        .ssl_mode(PgSslMode::Disable)
        // One statement holds a password.
        .disable_statement_logging();
    tokio::time::timeout(CONNECT_TIMEOUT, PgConnection::connect_with(&options))
        .await
        .map_err(|_| sqlx::Error::PoolTimedOut)?
}
