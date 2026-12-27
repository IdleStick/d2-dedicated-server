//! Characters nobody plays: when they expire, their removal, and bringing removed ones back.

use std::future::Future;

use realm_domain::{AccountId, CharacterId, ModeCombination};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::admin::insert_audit;
use crate::characters::{check_room, remove_locked, small_column};
use crate::{NewAuditEntry, PersistenceError, PgStore, PlayerEventKind, modes_from};

/// A character that was deleted by its player or expired, and can be brought back.
#[derive(Debug, Clone)]
pub struct RemovedCharacter {
    pub id: CharacterId,
    pub name: String,
    pub class: u8,
    pub level: u8,
    pub modes: ModeCombination,
    pub dead: bool,
    pub removed_at: OffsetDateTime,
    pub expired: bool,
    /// Another character has taken the name since.
    pub name_taken: bool,
}

/// When a character expires, with `$1` days in force. Until the policy is recorded, and while the
/// recorded one is for more days than that, the days count from now.
macro_rules! expires_at {
    () => {
        "(greatest(c.last_played_at, coalesce((SELECT since FROM expiry_policy WHERE days <= $1), \
         now())) + make_interval(days => $1))"
    };
}

/// What the realm asks to show and enforce expiry dates.
pub trait ExpiryStore {
    /// When each of the account's characters expires if it is not played.
    fn expiry_times(
        &self,
        account: AccountId,
        days: u32,
    ) -> impl Future<Output = Result<Vec<(CharacterId, OffsetDateTime)>, PersistenceError>> + Send;
}

/// The expiry is looked at daily. After a gap this long the realm was off, or a backup of then was
/// restored: nobody could play, so nobody may lose a character for it.
const DAYS_OFF: i32 = 7;

fn days_value(days: u32) -> i32 {
    i32::try_from(days).unwrap_or(i32::MAX)
}

impl ExpiryStore for PgStore {
    async fn expiry_times(
        &self,
        account: AccountId,
        days: u32,
    ) -> Result<Vec<(CharacterId, OffsetDateTime)>, PersistenceError> {
        let rows = sqlx::query(concat!(
            "SELECT c.id, ",
            expires_at!(),
            " AS expires FROM characters c WHERE c.account_id = $2 AND c.deleted_at IS NULL"
        ))
        .bind(days_value(days))
        .bind(Uuid::from(account))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok((
                    row.try_get::<Uuid, _>("id")?.into(),
                    row.try_get("expires")?,
                ))
            })
            .collect()
    }
}

impl PgStore {
    /// Records the expiry in force, at each daily look. Switching it on, lowering the days or a
    /// realm that was off for long starts the time anew for every character, so that none of them
    /// removes anything at once.
    pub async fn set_expiry_policy(&self, days: Option<u32>) -> Result<(), PersistenceError> {
        let query = match days {
            None => sqlx::query("DELETE FROM expiry_policy"),
            Some(days) => sqlx::query(
                "INSERT INTO expiry_policy AS held (days) VALUES ($1) \
                 ON CONFLICT (only_row) DO UPDATE SET days = excluded.days, \
                 checked_at = excluded.checked_at, since = CASE WHEN excluded.days < held.days \
                 OR held.checked_at < now() - make_interval(days => $2) \
                 THEN excluded.since ELSE held.since END",
            )
            .bind(days_value(days))
            .bind(DAYS_OFF),
        };
        query.execute(&self.pool).await?;
        Ok(())
    }

    /// Removes the expired characters that are not in a game, as a deletion by the player would,
    /// each with its entry in the player history. Returns how many.
    pub async fn remove_expired(&self, days: u32) -> Result<u64, PersistenceError> {
        let candidates = sqlx::query(concat!(
            "SELECT c.id FROM characters c WHERE c.deleted_at IS NULL AND ",
            expires_at!(),
            " <= now()"
        ))
        .bind(days_value(days))
        .fetch_all(&self.pool)
        .await?;
        let mut removed = 0;
        for row in candidates {
            let id: Uuid = row.try_get("id")?;
            let mut tx = self.pool.begin().await?;
            // Asked again under the lock: it may have been played or deleted since.
            let still = sqlx::query(concat!(
                "SELECT c.account_id, c.name FROM characters c \
                 WHERE c.id = $2 AND c.deleted_at IS NULL AND ",
                expires_at!(),
                " <= now() FOR UPDATE OF c"
            ))
            .bind(days_value(days))
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(character) = still else {
                continue;
            };
            match remove_locked(&mut tx, id).await {
                Err(PersistenceError::LeaseHeld) => continue,
                result => result?,
            }
            sqlx::query("UPDATE characters SET expired = true WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "INSERT INTO player_events (kind, account_id, character_name) VALUES ($1, $2, $3)",
            )
            .bind(PlayerEventKind::CharacterExpired.as_str())
            .bind(character.try_get::<Uuid, _>("account_id")?)
            .bind(character.try_get::<String, _>("name")?)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            removed += 1;
        }
        Ok(removed)
    }

    /// The most recently removed first, at most `limit`.
    pub async fn removed_characters(
        &self,
        account: AccountId,
        limit: u32,
    ) -> Result<Vec<RemovedCharacter>, PersistenceError> {
        let rows = sqlx::query(
            "SELECT c.id, c.name, c.class, c.level, c.edition, c.progression, c.character_mode, \
             c.dead, c.deleted_at, c.expired, EXISTS (SELECT 1 FROM characters o \
             WHERE o.name_key = c.name_key AND o.deleted_at IS NULL) AS name_taken \
             FROM characters c WHERE c.account_id = $1 AND c.deleted_at IS NOT NULL \
             ORDER BY c.deleted_at DESC, c.id LIMIT $2",
        )
        .bind(Uuid::from(account))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(RemovedCharacter {
                    id: row.try_get::<Uuid, _>("id")?.into(),
                    name: row.try_get("name")?,
                    class: small_column(row, "class")?,
                    level: small_column(row, "level")?,
                    modes: modes_from(row)?,
                    dead: row.try_get("dead")?,
                    removed_at: row.try_get("deleted_at")?,
                    expired: row.try_get("expired")?,
                    name_taken: row.try_get("name_taken")?,
                })
            })
            .collect()
    }

    /// Undoes a removal, with its audit entry. Fails with [`PersistenceError::NotFound`] unless
    /// the character is a removed one, [`PersistenceError::Conflict`] if its name is taken and
    /// [`PersistenceError::CharacterLimit`] if the account holds `max_per_account` already.
    pub async fn bring_back_character(
        &self,
        id: CharacterId,
        max_per_account: u32,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let id = Uuid::from(id);
        let account: Uuid = sqlx::query(
            "SELECT account_id FROM characters WHERE id = $1 AND deleted_at IS NOT NULL",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(PersistenceError::NotFound)?
        .try_get("account_id")?;
        let mut tx = self.pool.begin().await?;
        // Account before character, as a creation takes them.
        check_room(&mut tx, account, max_per_account).await?;
        // Its expiry clock starts anew, or the next round would remove it again.
        let back = sqlx::query(
            "UPDATE characters SET deleted_at = NULL, expired = false, last_played_at = now(), \
             updated_at = now() WHERE id = $1 AND deleted_at IS NOT NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if back.rows_affected() == 0 {
            return Err(PersistenceError::NotFound);
        }
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The name of a removed character.
    pub async fn removed_character_name(
        &self,
        id: CharacterId,
    ) -> Result<Option<String>, PersistenceError> {
        let row =
            sqlx::query("SELECT name FROM characters WHERE id = $1 AND deleted_at IS NOT NULL")
                .bind(Uuid::from(id))
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|row| row.try_get("name")).transpose()?)
    }
}
