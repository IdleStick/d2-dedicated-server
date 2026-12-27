//! Needs the PostgreSQL programs (`python tools/fetch_postgres.py`); `tools/live_tests.py` sets
//! `POSTGRES_BIN_DIR`.
#![allow(clippy::unwrap_used, reason = "helpers of a test-only crate")]

use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;

use realm_managed_postgres::{ManagedPostgres, PostgresError, Settings};
use sqlx::{Connection, PgConnection};
use tempfile::TempDir;

fn settings(state: &TempDir) -> Settings {
    // Free a moment ago.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    Settings {
        bin_dir: PathBuf::from(std::env::var_os("POSTGRES_BIN_DIR").unwrap()),
        state_dir: state.path().join("state"),
        port,
    }
}

async fn connect(server: &ManagedPostgres) -> PgConnection {
    PgConnection::connect(server.url()).await.unwrap()
}

/// One test: each cluster costs seconds, and the steps build on each other.
#[tokio::test]
#[ignore = "requires the PostgreSQL programs, see docs/DEVELOPMENT.md"]
async fn lifecycle() {
    let state = tempfile::tempdir().unwrap();
    let settings = settings(&state);
    let data = settings.state_dir.join("postgres").join("data");

    // A first start that was interrupted left half a cluster behind.
    let partial = settings.state_dir.join("postgres").join("data.new");
    fs::create_dir_all(&partial).unwrap();
    fs::write(partial.join("PG_VERSION"), "19").unwrap();

    let server = ManagedPostgres::start(&settings).await.unwrap();
    let mut connection = connect(&server).await;
    sqlx::raw_sql("CREATE TABLE kept (value int); INSERT INTO kept VALUES (7)")
        .execute(&mut connection)
        .await
        .unwrap();
    let (encoding, collation): (String, String) = sqlx::query_as(
        "SELECT pg_encoding_to_char(encoding)::text, datcollate::text FROM pg_database \
         WHERE datname = current_database()",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert_eq!((encoding.as_str(), collation.as_str()), ("UTF8", "C"));
    connection.close().await.unwrap();

    server.stop().unwrap();
    assert!(!data.join("postmaster.pid").exists());

    let taken = TcpListener::bind(("127.0.0.1", settings.port)).unwrap();
    let refused = ManagedPostgres::start(&settings).await;
    assert!(matches!(refused, Err(PostgresError::PortTaken(port)) if port == settings.port));
    drop(taken);

    // Dropped without stopping, as when the program crashes: the next start takes it over.
    let abandoned = ManagedPostgres::start(&settings).await.unwrap();
    drop(abandoned);
    let server = ManagedPostgres::start(&settings).await.unwrap();
    let mut connection = connect(&server).await;
    let value: i32 = sqlx::query_scalar("SELECT value FROM kept")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(value, 7);
    connection.close().await.unwrap();
    server.stop().unwrap();

    fs::write(data.join("PG_VERSION"), "18\n").unwrap();
    let old = ManagedPostgres::start(&settings).await;
    assert!(matches!(old, Err(PostgresError::WrongClusterVersion { found, .. }) if found == "18"));
}
