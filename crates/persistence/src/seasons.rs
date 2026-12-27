//! Ladder seasons and their reset.

use std::future::Future;

use realm_domain::{CharacterId, CharacterMode, Edition};
use realm_engine_api::{CharacterSave, SaveFormat, SaveReason};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::admin::insert_audit;
use crate::ladder::entry_from;
use crate::saves::{fence_idle_character, insert_save, prune_saves, without_ladder_flag};
use crate::{LadderEntry, NewAuditEntry, PersistenceError, PgStore};

/// What a season is called to people. Season 0 is the unofficial first ladder, which the owner
/// ends by hand to start the official Ladder 1.
#[must_use]
pub fn season_name(number: i32) -> String {
    format!("Ladder {number}")
}

/// The running season.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Season {
    pub number: i32,
    pub started_at: OffsetDateTime,
    /// A reset is under way: the ladder takes no new characters, games or joins.
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PastSeason {
    pub number: i32,
    pub started_at: OffsetDateTime,
    pub ended_at: OffsetDateTime,
}

/// What the realm asks before it lets a character be played.
pub trait SeasonStore {
    fn ladder_closed(&self) -> impl Future<Output = Result<bool, PersistenceError>> + Send;
}

impl SeasonStore for PgStore {
    async fn ladder_closed(&self) -> Result<bool, PersistenceError> {
        Ok(self.season().await?.closed)
    }
}

impl PgStore {
    pub async fn season(&self) -> Result<Season, PersistenceError> {
        let row = sqlx::query(
            "SELECT number, started_at, closed_at IS NOT NULL AS closed \
             FROM ladder_seasons WHERE ended_at IS NULL",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(Season {
            number: row.try_get("number")?,
            started_at: row.try_get("started_at")?,
            closed: row.try_get("closed")?,
        })
    }

    /// When the running season is `months` months old, and how many seconds that is from now
    /// (negative once it has passed).
    pub async fn season_end(
        &self,
        months: u32,
    ) -> Result<(Season, OffsetDateTime, i64), PersistenceError> {
        let season = self.season().await?;
        let row = sqlx::query(
            "SELECT $1 + make_interval(months => $2) AS due, \
             floor(extract(epoch FROM $1 + make_interval(months => $2) - now()))::bigint AS left",
        )
        .bind(season.started_at)
        .bind(i32::try_from(months).unwrap_or(i32::MAX))
        .fetch_one(&self.pool)
        .await?;
        Ok((season, row.try_get("due")?, row.try_get("left")?))
    }

    /// Newest first.
    pub async fn past_seasons(&self) -> Result<Vec<PastSeason>, PersistenceError> {
        let rows = sqlx::query(
            "SELECT number, started_at, ended_at FROM ladder_seasons \
             WHERE ended_at IS NOT NULL ORDER BY number DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(PastSeason {
                    number: row.try_get("number")?,
                    started_at: row.try_get("started_at")?,
                    ended_at: row.try_get("ended_at")?,
                })
            })
            .collect()
    }

    /// The best `limit` of one board as a finished season left it.
    pub async fn standings(
        &self,
        season: i32,
        edition: Edition,
        mode: CharacterMode,
        limit: u32,
    ) -> Result<Vec<LadderEntry>, PersistenceError> {
        let rows = sqlx::query(
            "SELECT name, class, level, experience, dead, title_progression \
             FROM ladder_standings WHERE season = $1 AND edition = $2 AND character_mode = $3 \
             ORDER BY rank LIMIT $4",
        )
        .bind(season)
        .bind(edition.as_str())
        .bind(mode.as_str())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(entry_from).collect()
    }

    /// Shuts the ladder for a reset. [`Self::reset_season`] or [`Self::reopen_ladder`] opens it.
    pub async fn close_ladder(&self) -> Result<(), PersistenceError> {
        sqlx::query("UPDATE ladder_seasons SET closed_at = now() WHERE ended_at IS NULL")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// For a reset that was given up, or that the program did not live to finish.
    pub async fn reopen_ladder(&self) -> Result<(), PersistenceError> {
        sqlx::query(
            "UPDATE ladder_seasons SET closed_at = NULL \
             WHERE ended_at IS NULL AND closed_at IS NOT NULL",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The ladder characters a game still holds.
    pub async fn ladder_lease_holders(&self) -> Result<Vec<CharacterId>, PersistenceError> {
        let rows = sqlx::query(
            "SELECT c.id FROM character_leases l JOIN characters c ON c.id = l.character_id \
             WHERE c.progression = 'ladder' AND l.released_at IS NULL AND l.expires_at > now()",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| Ok(row.try_get::<Uuid, _>("id")?.into()))
            .collect()
    }

    /// Those of `characters` that are on the ladder.
    pub async fn ladder_characters_among(
        &self,
        characters: &[CharacterId],
    ) -> Result<Vec<CharacterId>, PersistenceError> {
        let ids: Vec<Uuid> = characters.iter().map(|&id| id.into()).collect();
        let rows =
            sqlx::query("SELECT id FROM characters WHERE id = ANY($1) AND progression = 'ladder'")
                .bind(ids)
                .fetch_all(&self.pool)
                .await?;
        rows.iter()
            .map(|row| Ok(row.try_get::<Uuid, _>("id")?.into()))
            .collect()
    }

    /// Ends season `number` in one transaction: keeps its boards, makes every ladder character,
    /// deleted ones too, a non-ladder one and opens the next season. Returns how many characters
    /// that were. Fails with [`PersistenceError::LeaseHeld`] while one of them is in a game, and
    /// with [`PersistenceError::NotFound`] if the season has ended already.
    pub async fn reset_season(
        &self,
        number: i32,
        audit: &NewAuditEntry,
    ) -> Result<u64, PersistenceError> {
        let mut tx = self.pool.begin().await?;
        // Held to the end: a second reset waits here and then finds the season ended, and no
        // ladder character is created meanwhile.
        sqlx::query(
            "SELECT 1 FROM ladder_seasons WHERE number = $1 AND ended_at IS NULL FOR UPDATE",
        )
        .bind(number)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PersistenceError::NotFound)?;

        sqlx::query(
            "INSERT INTO ladder_standings (season, edition, character_mode, rank, name, class, \
             level, experience, dead, title_progression) \
             SELECT $1, c.edition, c.character_mode, row_number() OVER (\
             PARTITION BY c.edition, c.character_mode \
             ORDER BY c.experience DESC, c.experience_at, c.id), \
             c.name, c.class, c.level, c.experience, c.dead, c.title_progression \
             FROM characters c JOIN accounts a ON a.id = c.account_id \
             WHERE c.deleted_at IS NULL AND c.progression = 'ladder' AND a.status = 'active'",
        )
        .bind(number)
        .execute(&mut *tx)
        .await?;

        // The row locks keep new leases out until the commit.
        let converted = sqlx::query(
            "UPDATE characters SET progression = 'non_ladder', updated_at = now() \
             WHERE progression = 'ladder' RETURNING id",
        )
        .fetch_all(&mut *tx)
        .await?;
        for row in &converted {
            clear_ladder_flag(&mut tx, row.try_get::<Uuid, _>("id")?.into()).await?;
        }

        sqlx::query(
            "UPDATE ladder_seasons SET ended_at = now(), closed_at = NULL WHERE number = $1",
        )
        .bind(number)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO ladder_seasons (number) VALUES ($1 + 1)")
            .bind(number)
            .execute(&mut *tx)
            .await?;
        let converted = converted.len() as u64;
        let mut audit = audit.clone();
        audit.metadata["characters"] = converted.into();
        insert_audit(&mut tx, &audit).await?;
        tx.commit().await?;
        Ok(converted)
    }
}

/// Writes the newest save again without the ladder flag, as a new version. The caller holds the
/// character's row lock.
async fn clear_ladder_flag(
    connection: &mut PgConnection,
    character: CharacterId,
) -> Result<(), PersistenceError> {
    let token = fence_idle_character(connection, character).await?;
    let id = Uuid::from(character);
    let Some(row) = sqlx::query(
        "SELECT format, payload FROM character_saves \
         WHERE character_id = $1 ORDER BY version DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(());
    };
    let save = CharacterSave {
        format: SaveFormat(row.try_get("format")?),
        bytes: row.try_get("payload")?,
    };
    let Some(save) = without_ladder_flag(&save) else {
        return Ok(());
    };
    let version: i64 = sqlx::query(
        "UPDATE characters SET save_version = save_version + 1 WHERE id = $1 \
         RETURNING save_version",
    )
    .bind(id)
    .fetch_one(&mut *connection)
    .await?
    .try_get("save_version")?;
    insert_save(
        connection,
        character,
        version,
        token,
        &save,
        SaveReason::Checkpoint,
    )
    .await?;
    prune_saves(connection, character, version).await
}
