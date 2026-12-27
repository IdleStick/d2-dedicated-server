use std::{future::Future, time::Duration};

use realm_domain::{CharacterId, GameId, WorkerId};
use sqlx::{Row, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{PersistenceError, PgStore};

/// Increases every time a character's lease is acquired, so writes by an earlier holder can be
/// told apart and refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FencingToken(pub i64);

#[derive(Debug, Clone)]
pub struct CharacterLease {
    pub character_id: CharacterId,
    pub worker_id: WorkerId,
    pub game_id: Option<GameId>,
    pub fencing_token: FencingToken,
    /// Set from the database clock.
    pub expires_at: OffsetDateTime,
}

pub trait CharacterLeaseRepository {
    /// Fails with [`PersistenceError::LeaseHeld`] while another lease is neither released nor
    /// expired, with [`PersistenceError::NotFound`] for a deleted or unknown character, and with
    /// [`PersistenceError::LadderClosed`] for a ladder character while the season is being reset,
    /// or for a game of the other progression or of an ended season.
    fn acquire_lease(
        &self,
        character: CharacterId,
        worker: WorkerId,
        game: Option<GameId>,
        ttl: Duration,
    ) -> impl Future<Output = Result<CharacterLease, PersistenceError>> + Send;

    fn renew_lease(
        &self,
        character: CharacterId,
        token: FencingToken,
        ttl: Duration,
    ) -> impl Future<Output = Result<CharacterLease, PersistenceError>> + Send;

    fn release_lease(
        &self,
        character: CharacterId,
        token: FencingToken,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;
}

fn lease_from(row: &PgRow) -> Result<CharacterLease, PersistenceError> {
    Ok(CharacterLease {
        character_id: row.try_get::<Uuid, _>("character_id")?.into(),
        worker_id: row.try_get::<Uuid, _>("worker_id")?.into(),
        game_id: row.try_get::<Option<Uuid>, _>("game_id")?.map(Into::into),
        fencing_token: FencingToken(row.try_get("fencing_token")?),
        expires_at: row.try_get("expires_at")?,
    })
}

impl CharacterLeaseRepository for PgStore {
    async fn acquire_lease(
        &self,
        character: CharacterId,
        worker: WorkerId,
        game: Option<GameId>,
        ttl: Duration,
    ) -> Result<CharacterLease, PersistenceError> {
        let mut tx = self.pool.begin().await?;
        // Held to the end of the transaction, so that a deletion cannot slip in between.
        // A reset that holds the row is waited for, and then the row says what the reset made it.
        let row = sqlx::query(
            "SELECT progression FROM characters WHERE id = $1 AND deleted_at IS NULL FOR SHARE",
        )
        .bind(Uuid::from(character))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PersistenceError::NotFound)?;
        // A statement of its own, to see what was committed while the one above waited. A game
        // made before the season began still holds the last season's items.
        let allowed = sqlx::query(
            "SELECT ($1 <> 'ladder' OR EXISTS (SELECT 1 FROM ladder_seasons s \
             WHERE s.ended_at IS NULL AND s.closed_at IS NULL AND NOT EXISTS \
             (SELECT 1 FROM games g WHERE g.id = $2 AND g.created_at < s.started_at))) \
             AND NOT EXISTS (SELECT 1 FROM games g WHERE g.id = $2 AND g.progression <> $1) \
             AS allowed",
        )
        .bind(row.try_get::<String, _>("progression")?)
        .bind(game.map(Uuid::from))
        .fetch_one(&mut *tx)
        .await?
        .try_get::<bool, _>("allowed")?;
        if !allowed {
            return Err(PersistenceError::LadderClosed);
        }
        let row = sqlx::query(
            "INSERT INTO character_leases AS held \
             (character_id, worker_id, game_id, fencing_token, acquired_at, expires_at) \
             VALUES ($1, $2, $3, 1, now(), now() + make_interval(secs => $4)) \
             ON CONFLICT (character_id) DO UPDATE SET worker_id = excluded.worker_id, \
             game_id = excluded.game_id, fencing_token = held.fencing_token + 1, \
             acquired_at = excluded.acquired_at, expires_at = excluded.expires_at, \
             released_at = NULL \
             WHERE held.released_at IS NOT NULL OR held.expires_at <= now() \
             RETURNING character_id, worker_id, game_id, fencing_token, expires_at",
        )
        .bind(Uuid::from(character))
        .bind(Uuid::from(worker))
        .bind(game.map(Uuid::from))
        .bind(ttl.as_secs_f64())
        .fetch_optional(&mut *tx)
        .await?;
        let lease = lease_from(&row.ok_or(PersistenceError::LeaseHeld)?)?;
        tx.commit().await?;
        Ok(lease)
    }

    async fn renew_lease(
        &self,
        character: CharacterId,
        token: FencingToken,
        ttl: Duration,
    ) -> Result<CharacterLease, PersistenceError> {
        let row = sqlx::query(
            "UPDATE character_leases SET expires_at = now() + make_interval(secs => $3) \
             WHERE character_id = $1 AND fencing_token = $2 AND released_at IS NULL \
             RETURNING character_id, worker_id, game_id, fencing_token, expires_at",
        )
        .bind(Uuid::from(character))
        .bind(token.0)
        .bind(ttl.as_secs_f64())
        .fetch_optional(&self.pool)
        .await?;
        lease_from(&row.ok_or(PersistenceError::StaleFencingToken)?)
    }

    async fn release_lease(
        &self,
        character: CharacterId,
        token: FencingToken,
    ) -> Result<(), PersistenceError> {
        let released = sqlx::query(
            "UPDATE character_leases SET released_at = now() \
             WHERE character_id = $1 AND fencing_token = $2 AND released_at IS NULL",
        )
        .bind(Uuid::from(character))
        .bind(token.0)
        .execute(&self.pool)
        .await?;
        if released.rows_affected() == 0 {
            return Err(PersistenceError::StaleFencingToken);
        }
        Ok(())
    }
}
