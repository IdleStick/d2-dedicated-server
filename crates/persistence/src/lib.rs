//! PostgreSQL persistence, the durable authority of the realm (ADR 0002).
//!
//! Queries are checked at run time so that building needs no database.

mod accounts;
mod admin;
mod characters;
mod dclone;
mod error;
mod expiry;
mod history;
mod ladder;
mod leases;
mod outbox;
mod saves;
mod seasons;
mod servers;
mod views;

pub use accounts::{Account, AccountRepository, AccountStatus, Credential, NewAccount};
pub use admin::{
    AuditRepository, Ban, BanRepository, BanTarget, CdKeyDigest, CdKeyRepository, IpBanRepository,
    NewAuditEntry, NewBan, REMEMBERED_CD_KEYS,
};
pub use characters::{
    APPEARANCE_LEN, Character, CharacterRepository, CharacterSummary, NewCharacter,
};
pub use dclone::DCLONE_ACTIVATION_TOPIC;
pub use error::{Conflict, PersistenceError};
pub use expiry::{ExpiryStore, RemovedCharacter};
pub use history::{NewPlayerEvent, PlayerEventKind, PlayerHistoryRepository};
pub use ladder::{LadderEntry, LadderRepository};
pub use leases::{CharacterLease, CharacterLeaseRepository, FencingToken};
pub use outbox::OutboxMessage;
pub use saves::{
    CharacterSaveRepository, CommittedSave, RETAINED_SAVE_VERSIONS, SaveCommit, SojSale, StoredSave,
};
pub use seasons::{PastSeason, Season, SeasonStore, season_name};
pub use servers::{
    GameRepository, GameServer, GameServerRepository, NewGame, Worker, WorkerRepository,
};
pub use views::Page;

use sqlx::{PgPool, postgres::PgPoolOptions};

#[derive(Debug, Clone)]
pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    /// Connections are opened on first use, so a process can start while the database is down.
    pub fn connect_lazy(url: &str, max_connections: u32) -> Result<Self, PersistenceError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .connect_lazy(url)?;
        Ok(Self { pool })
    }

    pub async fn migrate(&self) -> Result<(), PersistenceError> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        Ok(())
    }

    /// Waits for every connection to end.
    pub async fn close(&self) {
        self.pool.close().await;
    }

    pub async fn ping(&self) -> Result<(), PersistenceError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }
}

impl From<PgPool> for PgStore {
    fn from(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Stored text that no longer parses is corruption, not a caller mistake.
fn parse_column<T>(row: &sqlx::postgres::PgRow, column: &str) -> Result<T, PersistenceError>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    use sqlx::Row;

    let text: &str = row.try_get(column)?;
    text.parse()
        .map_err(|error| PersistenceError::corrupt(column, error))
}

fn modes_from(
    row: &sqlx::postgres::PgRow,
) -> Result<realm_domain::ModeCombination, PersistenceError> {
    Ok(realm_domain::ModeCombination {
        edition: parse_column(row, "edition")?,
        progression: parse_column(row, "progression")?,
        character_mode: parse_column(row, "character_mode")?,
    })
}
