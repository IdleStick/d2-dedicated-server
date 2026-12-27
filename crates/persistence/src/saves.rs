use std::future::Future;

use realm_domain::{
    ActivationRule, CharacterId, GameEvent, Progression, SaleOutcome, record_soj_sale,
};
use realm_engine_api::{CharacterSave, SaveFormat, SaveReason};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::admin::insert_audit;
use crate::dclone::PgDCloneTransaction;
use crate::{
    CharacterSummary, FencingToken, NewAuditEntry, PersistenceError, PgStore, parse_column,
};

pub(crate) const FIRST_SAVE_VERSION: i64 = 1;
/// Older versions of a character are deleted, so that the database does not grow with play time.
pub const RETAINED_SAVE_VERSIONS: i64 = 50;

#[derive(Debug, Clone)]
pub struct StoredSave {
    pub version: i64,
    pub fencing_token: FencingToken,
    pub save: CharacterSave,
    pub reason: SaveReason,
}

/// One Stone of Jordan sale made by the character being saved.
#[derive(Clone, Copy)]
pub struct SojSale<'a> {
    pub event: &'a GameEvent,
    pub rule: &'a dyn ActivationRule,
}

#[derive(Clone, Copy)]
pub struct SaveCommit<'a> {
    pub character: CharacterId,
    /// The newest committed version.
    pub expected_version: i64,
    pub token: FencingToken,
    pub save: &'a CharacterSave,
    pub reason: SaveReason,
    pub summary: CharacterSummary,
    pub sale: Option<SojSale<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommittedSave {
    pub version: i64,
    /// Present when the commit carried a sale.
    pub sale: Option<SaleOutcome>,
}

pub trait CharacterSaveRepository {
    /// Appends a save, updates the character's summary with it and records the sale, all or
    /// nothing. Refused unless the token is the current lease and the expected version is the
    /// newest one. A sale whose event was already recorded is not counted again.
    fn commit_save(
        &self,
        commit: &SaveCommit<'_>,
    ) -> impl Future<Output = Result<CommittedSave, PersistenceError>> + Send;

    fn latest_save(
        &self,
        character: CharacterId,
    ) -> impl Future<Output = Result<Option<StoredSave>, PersistenceError>> + Send;
}

impl CharacterSaveRepository for PgStore {
    async fn commit_save(
        &self,
        commit: &SaveCommit<'_>,
    ) -> Result<CommittedSave, PersistenceError> {
        let SaveCommit {
            character,
            expected_version,
            token,
            summary,
            sale,
            ..
        } = *commit;
        let id = Uuid::from(character);
        let mut tx = self.pool.begin().await?;

        // Character before lease, the order every writer of both takes.
        sqlx::query("SELECT 1 FROM characters WHERE id = $1 FOR NO KEY UPDATE")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        // The row lock keeps another worker from taking the lease until this save is committed.
        // Expiry is deliberately not checked: a lease that expired but was not taken over is not
        // stale, and refusing its save would only lose the player's progress.
        let lease = sqlx::query(
            "SELECT fencing_token, released_at IS NOT NULL AS released \
             FROM character_leases WHERE character_id = $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PersistenceError::StaleFencingToken)?;
        if lease.try_get::<i64, _>("fencing_token")? != token.0 || lease.try_get("released")? {
            return Err(PersistenceError::StaleFencingToken);
        }

        let version = append_save(&mut tx, commit, expected_version, summary).await?;
        // Only play starts the expiry clock anew, not what the owner or the realm writes.
        sqlx::query("UPDATE characters SET last_played_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let mut outcome = None;
        if let Some(sale) = sale {
            let mut dclone = PgDCloneTransaction { tx };
            outcome = Some(record_soj_sale(&mut dclone, sale.event, sale.rule).await?);
            tx = dclone.tx;
        }
        tx.commit().await?;
        Ok(CommittedSave {
            version,
            sale: outcome,
        })
    }

    async fn latest_save(
        &self,
        character: CharacterId,
    ) -> Result<Option<StoredSave>, PersistenceError> {
        let row = sqlx::query(
            "SELECT version, fencing_token, format, payload, reason FROM character_saves \
             WHERE character_id = $1 ORDER BY version DESC LIMIT 1",
        )
        .bind(Uuid::from(character))
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(StoredSave {
                version: row.try_get("version")?,
                fencing_token: FencingToken(row.try_get("fencing_token")?),
                save: CharacterSave {
                    format: SaveFormat(row.try_get("format")?),
                    bytes: row.try_get("payload")?,
                },
                reason: parse_column(&row, "reason")?,
            })
        })
        .transpose()
    }
}

/// Fails with [`PersistenceError::LeaseHeld`] while the character is in use, and gives the token to
/// write with otherwise. The caller holds the character's row lock.
pub(crate) async fn fence_idle_character(
    connection: &mut PgConnection,
    character: CharacterId,
) -> Result<FencingToken, PersistenceError> {
    let id = Uuid::from(character);
    let lease = sqlx::query(
        "SELECT fencing_token, released_at IS NULL AND expires_at > now() AS held \
         FROM character_leases WHERE character_id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(lease) = lease else {
        return Ok(FencingToken(0));
    };
    if lease.try_get("held")? {
        return Err(PersistenceError::LeaseHeld);
    }
    // Taken and released at once: an expired holder's writes become stale.
    let token = FencingToken(lease.try_get::<i64, _>("fencing_token")? + 1);
    sqlx::query(
        "UPDATE character_leases SET fencing_token = $2, released_at = now() \
         WHERE character_id = $1",
    )
    .bind(id)
    .bind(token.0)
    .execute(&mut *connection)
    .await?;
    Ok(token)
}

/// Writes the save as the version after `expected_version`, takes the summary over and drops the
/// versions no longer kept. The caller holds the character's row lock.
pub(crate) async fn append_save(
    connection: &mut PgConnection,
    commit: &SaveCommit<'_>,
    expected_version: i64,
    summary: CharacterSummary,
) -> Result<i64, PersistenceError> {
    let id = Uuid::from(commit.character);
    let updated = sqlx::query(
        "UPDATE characters SET save_version = save_version + 1, level = $3, \
         highest_difficulty = $4, dead = $5, appearance = $6, experience = $7, \
         experience_at = CASE WHEN experience = $7 THEN experience_at ELSE now() END, \
         title_progression = $8, updated_at = now() \
         WHERE id = $1 AND save_version = $2 RETURNING save_version",
    )
    .bind(id)
    .bind(expected_version)
    .bind(i16::from(summary.level))
    .bind(summary.highest_difficulty.as_str())
    .bind(summary.dead)
    .bind(&summary.appearance[..])
    .bind(i64::from(summary.experience))
    .bind(i16::from(summary.title_progression))
    .fetch_optional(&mut *connection)
    .await?;
    let Some(updated) = updated else {
        let actual = sqlx::query("SELECT save_version FROM characters WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *connection)
            .await?
            .try_get("save_version")?;
        return Err(PersistenceError::VersionConflict {
            expected: expected_version,
            actual,
        });
    };
    let version: i64 = updated.try_get("save_version")?;

    insert_save(
        connection,
        commit.character,
        version,
        commit.token,
        commit.save,
        commit.reason,
    )
    .await?;
    prune_saves(connection, commit.character, version).await?;
    Ok(version)
}

/// Drops the versions no longer kept once `newest` is written.
pub(crate) async fn prune_saves(
    connection: &mut PgConnection,
    character: CharacterId,
    newest: i64,
) -> Result<(), PersistenceError> {
    sqlx::query("DELETE FROM character_saves WHERE character_id = $1 AND version <= $2")
        .bind(Uuid::from(character))
        .bind(newest - RETAINED_SAVE_VERSIONS)
        .execute(connection)
        .await?;
    Ok(())
}

/// The save of a character that is not on the ladder, if it still says that it is. A save that
/// does not read is left as it is: nothing is gained by changing bytes nobody can load.
pub(crate) fn without_ladder_flag(save: &CharacterSave) -> Option<CharacterSave> {
    let bytes = realm_save::to_non_ladder(&save.bytes).ok()?;
    (bytes != save.bytes).then(|| CharacterSave {
        format: save.format.clone(),
        bytes,
    })
}

impl PgStore {
    pub async fn save_at(
        &self,
        character: CharacterId,
        version: i64,
    ) -> Result<Option<CharacterSave>, PersistenceError> {
        let row = sqlx::query(
            "SELECT format, payload FROM character_saves \
             WHERE character_id = $1 AND version = $2",
        )
        .bind(Uuid::from(character))
        .bind(version)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(CharacterSave {
                format: SaveFormat(row.try_get("format")?),
                bytes: row.try_get("payload")?,
            })
        })
        .transpose()
    }

    /// Writes an earlier save again as the newest one, with its audit entry. A save from a ladder
    /// season that has ended does not bring the character back onto the ladder. Fails with
    /// [`PersistenceError::LeaseHeld`] while the character is in use.
    pub async fn restore_save(
        &self,
        character: CharacterId,
        save: &CharacterSave,
        summary: CharacterSummary,
        audit: &NewAuditEntry,
    ) -> Result<i64, PersistenceError> {
        let id = Uuid::from(character);
        let mut tx = self.pool.begin().await?;
        // Character before lease, the order every writer of both takes. The lock also keeps a
        // lease from being acquired until the restore is committed.
        let row = sqlx::query(
            "SELECT save_version, progression FROM characters \
             WHERE id = $1 AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PersistenceError::NotFound)?;
        let expected_version = row.try_get("save_version")?;
        // Read under the lock, so that a reset cannot end the season in between.
        let progression: Progression = parse_column(&row, "progression")?;
        let changed = match progression {
            Progression::NonLadder => without_ladder_flag(save),
            Progression::Ladder => None,
        };
        let save = changed.as_ref().unwrap_or(save);
        let token = fence_idle_character(&mut tx, character).await?;
        let commit = SaveCommit {
            character,
            expected_version,
            token,
            save,
            reason: SaveReason::Checkpoint,
            summary,
            sale: None,
        };
        let version = append_save(&mut tx, &commit, expected_version, summary).await?;
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(version)
    }
}

pub(crate) async fn insert_save(
    connection: &mut PgConnection,
    character: CharacterId,
    version: i64,
    token: FencingToken,
    save: &CharacterSave,
    reason: SaveReason,
) -> Result<(), PersistenceError> {
    sqlx::query(
        "INSERT INTO character_saves \
         (character_id, version, fencing_token, format, payload, reason) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::from(character))
    .bind(version)
    .bind(token.0)
    .bind(&save.format.0)
    .bind(&save.bytes)
    .bind(reason.as_str())
    .execute(connection)
    .await?;
    Ok(())
}
