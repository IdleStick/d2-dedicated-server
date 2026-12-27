//! Who did what and from where. Unlike the audit log it is pruned, so it has no trigger.

use std::future::Future;
use std::net::IpAddr;
use std::num::NonZeroU32;

use realm_domain::{AccountId, text_enum};
use uuid::Uuid;

use crate::{PersistenceError, PgStore};

const SECONDS_PER_DAY: i64 = 24 * 60 * 60;

text_enum!(PlayerEventKind {
    AccountCreated = "account_created",
    Login = "login",
    LoginRefused = "login_refused",
    Logout = "logout",
    PasswordChanged = "password_changed",
    PasswordChangeRefused = "password_change_refused",
    CharacterCreated = "character_created",
    CharacterDeleted = "character_deleted",
    CharacterConverted = "character_converted",
    CharacterExpired = "character_expired",
    GameCreated = "game_created",
    GameJoined = "game_joined",
});

/// It holds no password, hash or proof, the game's password included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPlayerEvent {
    pub kind: PlayerEventKind,
    /// `None` for a refused login of an account that does not exist.
    pub account_id: Option<AccountId>,
    pub character_name: Option<String>,
    pub game_name: Option<String>,
    pub address: IpAddr,
}

pub trait PlayerHistoryRepository {
    fn record_player_event(
        &self,
        event: &NewPlayerEvent,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;
}

impl PlayerHistoryRepository for PgStore {
    async fn record_player_event(&self, event: &NewPlayerEvent) -> Result<(), PersistenceError> {
        sqlx::query(
            "INSERT INTO player_events \
             (kind, account_id, character_name, game_name, address) \
             VALUES ($1, $2, $3, $4, $5::inet)",
        )
        .bind(event.kind.as_str())
        .bind(event.account_id.map(Uuid::from))
        .bind(&event.character_name)
        .bind(&event.game_name)
        .bind(event.address.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

impl PgStore {
    /// Deletes what is older than `days` days and returns how much that was.
    pub async fn prune_player_history(&self, days: NonZeroU32) -> Result<u64, PersistenceError> {
        // Compared as a number of seconds: subtracting a huge number of days from now would
        // leave the range of timestamps.
        let pruned = sqlx::query(
            "DELETE FROM player_events WHERE extract(epoch FROM now() - occurred_at) > $1",
        )
        .bind(i64::from(days.get()) * SECONDS_PER_DAY)
        .execute(&self.pool)
        .await?;
        Ok(pruned.rows_affected())
    }
}
