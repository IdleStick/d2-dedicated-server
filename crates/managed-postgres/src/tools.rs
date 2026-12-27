//! Dumping the running database, and restoring a dump without risking the database in use: into a
//! second database, which takes the first one's name only when all went well.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use realm_platform::process::isolate_from_console;
use sqlx::Connection;
use tokio::process::Command;

use crate::{DATABASE, PostgresError, ROLE, connect_superuser, io_error, url};

/// Where a dump is restored to.
const RESTORED: &str = "sanctuary_restored";
/// The database that a restored one has just taken the place of.
const REPLACED: &str = "sanctuary_replaced";

/// Deliberately not `Debug`: it holds the passwords.
#[derive(Clone)]
pub struct DatabaseTools {
    bin_dir: PathBuf,
    port: u16,
    superuser_password: String,
    role_password: String,
}

impl DatabaseTools {
    pub(crate) fn new(
        bin_dir: PathBuf,
        port: u16,
        superuser_password: String,
        role_password: String,
    ) -> Self {
        Self {
            bin_dir,
            port,
            superuser_password,
            role_password,
        }
    }

    /// Writes the database, as of one moment, to `file` in PostgreSQL's custom format.
    pub async fn dump(&self, file: &Path) -> Result<(), PostgresError> {
        let mut command = self.program("pg_dump", DATABASE);
        command.args(["--format=custom", "--file"]).arg(file);
        run("pg_dump", command).await
    }

    pub async fn server_version(&self) -> Result<String, PostgresError> {
        let mut connection = connect_superuser(self.port, &self.superuser_password).await?;
        let version = sqlx::query_scalar("SHOW server_version")
            .fetch_one(&mut connection)
            .await?;
        connection.close().await?;
        Ok(version)
    }

    /// Restores the dump beside the database in use and returns the URL of the result, which holds
    /// the password. The database in use is not touched.
    pub async fn restore_aside(&self, dump: &Path) -> Result<String, PostgresError> {
        // What an interrupted restore may have left behind.
        self.discard().await?;
        self.execute(&[CREATE_RESTORED]).await?;
        let mut command = self.program("pg_restore", RESTORED);
        command
            .args(["--exit-on-error", "--single-transaction", "--no-owner"])
            .arg(dump);
        run("pg_restore", command).await?;
        Ok(url(self.port, &self.role_password, RESTORED))
    }

    /// Puts the restored database in the place of the one in use, which is kept until
    /// [`Self::discard`]. Both renames happen or neither does.
    pub async fn switch_to_restored(&self) -> Result<(), PostgresError> {
        self.disconnect_clients().await?;
        self.execute(&[
            "BEGIN",
            "ALTER DATABASE sanctuary RENAME TO sanctuary_replaced",
            "ALTER DATABASE sanctuary_restored RENAME TO sanctuary",
            "COMMIT",
        ])
        .await
    }

    /// Undoes [`Self::switch_to_restored`].
    pub async fn switch_back(&self) -> Result<(), PostgresError> {
        self.disconnect_clients().await?;
        self.execute(&[
            "BEGIN",
            "ALTER DATABASE sanctuary RENAME TO sanctuary_restored",
            "ALTER DATABASE sanctuary_replaced RENAME TO sanctuary",
            "COMMIT",
        ])
        .await
    }

    /// Drops every database but the one in use.
    pub async fn discard(&self) -> Result<(), PostgresError> {
        self.execute(&[DROP_RESTORED, DROP_REPLACED]).await
    }

    /// A database cannot be renamed while anyone is connected to it.
    async fn disconnect_clients(&self) -> Result<(), PostgresError> {
        let mut connection = connect_superuser(self.port, &self.superuser_password).await?;
        sqlx::query(
            "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity \
             WHERE datname = ANY($1) AND pid <> pg_backend_pid()",
        )
        .bind([DATABASE, RESTORED, REPLACED].map(str::to_owned).to_vec())
        .execute(&mut connection)
        .await?;
        connection.close().await?;
        Ok(())
    }

    /// Runs constant statements in one session; identifiers cannot be bound parameters.
    async fn execute(&self, statements: &[&'static str]) -> Result<(), PostgresError> {
        let mut connection = connect_superuser(self.port, &self.superuser_password).await?;
        for statement in statements {
            sqlx::raw_sql(*statement).execute(&mut connection).await?;
        }
        connection.close().await?;
        Ok(())
    }

    /// A client program of PostgreSQL, connected to `database`. The password goes through the
    /// environment, which other users cannot read, unlike the command line.
    fn program(&self, name: &str, database: &str) -> Command {
        let mut command = Command::new(self.bin_dir.join(name));
        isolate_from_console(command.as_std_mut());
        command
            .args(["--host=127.0.0.1", "--no-password"])
            .arg(format!("--port={}", self.port))
            .arg(format!("--username={ROLE}"))
            .arg(format!("--dbname={database}"))
            .env("PGPASSWORD", &self.role_password)
            .env("PGSSLMODE", "disable")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }
}

const CREATE_RESTORED: &str = "CREATE DATABASE sanctuary_restored OWNER sanctuary_realm";
const DROP_RESTORED: &str = "DROP DATABASE IF EXISTS sanctuary_restored WITH (FORCE)";
const DROP_REPLACED: &str = "DROP DATABASE IF EXISTS sanctuary_replaced WITH (FORCE)";

async fn run(tool: &'static str, mut command: Command) -> Result<(), PostgresError> {
    let path = PathBuf::from(command.as_std().get_program());
    let output = command.output().await.map_err(io_error("run", &path))?;
    if output.status.success() {
        return Ok(());
    }
    // PostgreSQL quotes rows in these lines, and rows hold password data and saves.
    let errors = String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| !line.starts_with("CONTEXT:") && !line.starts_with("DETAIL:"))
        .collect::<Vec<_>>()
        .join(" ");
    Err(PostgresError::Tool {
        tool,
        status: output.status,
        output: errors,
    })
}
