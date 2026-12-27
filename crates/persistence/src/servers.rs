use std::future::Future;

use realm_domain::{GameId, Gsid, WorkerId};
use realm_engine_api::{EngineCapabilities, EngineDescriptor, GameSpec};
use sqlx::Row;
use uuid::Uuid;

use crate::{PersistenceError, PgStore};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameServer {
    pub gsid: Gsid,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worker {
    pub id: WorkerId,
    pub engine: EngineDescriptor,
    pub capabilities: EngineCapabilities,
}

#[derive(Debug, Clone)]
pub struct NewGame {
    pub spec: GameSpec,
    pub worker_id: WorkerId,
    pub name_key: String,
}

pub trait GameServerRepository {
    fn create_game_server(
        &self,
        gsid: Gsid,
        name: &str,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    fn find_game_server(
        &self,
        gsid: Gsid,
    ) -> impl Future<Output = Result<Option<GameServer>, PersistenceError>> + Send;
}

pub trait WorkerRepository {
    fn register_worker(
        &self,
        worker: &Worker,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    fn find_worker(
        &self,
        id: WorkerId,
    ) -> impl Future<Output = Result<Option<Worker>, PersistenceError>> + Send;

    /// Explicitly allows a worker to host games of a logical server.
    fn assign_gsid(
        &self,
        worker: WorkerId,
        gsid: Gsid,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    fn assigned_gsids(
        &self,
        worker: WorkerId,
    ) -> impl Future<Output = Result<Vec<Gsid>, PersistenceError>> + Send;
}

pub trait GameRepository {
    fn create_game(
        &self,
        game: &NewGame,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    /// Frees the name for reuse.
    fn end_game(&self, id: GameId) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    /// Ends whatever open game holds the name, such as one left over from before a restart.
    fn end_games_named(
        &self,
        name_key: &str,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    /// Ends the open games a logical server's earlier workers left: a worker's games die with it.
    fn end_games_of_other_workers(
        &self,
        gsid: Gsid,
        worker: WorkerId,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;
}

impl GameServerRepository for PgStore {
    async fn create_game_server(&self, gsid: Gsid, name: &str) -> Result<(), PersistenceError> {
        sqlx::query("INSERT INTO logical_game_servers (gsid, name) VALUES ($1, $2)")
            .bind(gsid.get())
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn find_game_server(&self, gsid: Gsid) -> Result<Option<GameServer>, PersistenceError> {
        let row = sqlx::query("SELECT name, enabled FROM logical_game_servers WHERE gsid = $1")
            .bind(gsid.get())
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| {
            Ok(GameServer {
                gsid,
                name: row.try_get("name")?,
                enabled: row.try_get("enabled")?,
            })
        })
        .transpose()
    }
}

impl WorkerRepository for PgStore {
    async fn register_worker(&self, worker: &Worker) -> Result<(), PersistenceError> {
        sqlx::query(
            "INSERT INTO workers (id, os, engine_name, engine_version, client_version, \
             capabilities) VALUES ($1, $2, $3, $4, $5, $6::jsonb)",
        )
        .bind(Uuid::from(worker.id))
        .bind(&worker.engine.os)
        .bind(&worker.engine.name)
        .bind(&worker.engine.version)
        .bind(&worker.engine.client_version)
        .bind(serde_json::to_string(&worker.capabilities)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn find_worker(&self, id: WorkerId) -> Result<Option<Worker>, PersistenceError> {
        let row = sqlx::query(
            "SELECT os, engine_name, engine_version, client_version, \
             capabilities::text AS capabilities FROM workers WHERE id = $1",
        )
        .bind(Uuid::from(id))
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(Worker {
                id,
                engine: EngineDescriptor {
                    name: row.try_get("engine_name")?,
                    version: row.try_get("engine_version")?,
                    client_version: row.try_get("client_version")?,
                    os: row.try_get("os")?,
                },
                capabilities: serde_json::from_str(row.try_get("capabilities")?)?,
            })
        })
        .transpose()
    }

    async fn assign_gsid(&self, worker: WorkerId, gsid: Gsid) -> Result<(), PersistenceError> {
        sqlx::query(
            "INSERT INTO worker_gsids (worker_id, gsid) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(Uuid::from(worker))
        .bind(gsid.get())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn assigned_gsids(&self, worker: WorkerId) -> Result<Vec<Gsid>, PersistenceError> {
        let rows = sqlx::query("SELECT gsid FROM worker_gsids WHERE worker_id = $1 ORDER BY gsid")
            .bind(Uuid::from(worker))
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| {
                Gsid::new(row.try_get::<i32, _>("gsid")?.into())
                    .map_err(|error| PersistenceError::corrupt("gsid", error))
            })
            .collect()
    }
}

impl GameRepository for PgStore {
    async fn create_game(&self, game: &NewGame) -> Result<(), PersistenceError> {
        let spec = &game.spec;
        sqlx::query(
            "INSERT INTO games (id, gsid, worker_id, name, name_key, edition, progression, \
             character_mode, difficulty, max_players) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(Uuid::from(spec.game_id))
        .bind(spec.gsid.get())
        .bind(Uuid::from(game.worker_id))
        .bind(&spec.name)
        .bind(&game.name_key)
        .bind(spec.modes.edition.as_str())
        .bind(spec.modes.progression.as_str())
        .bind(spec.modes.character_mode.as_str())
        .bind(spec.difficulty.as_str())
        .bind(i16::from(spec.max_players))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn end_game(&self, id: GameId) -> Result<(), PersistenceError> {
        let ended =
            sqlx::query("UPDATE games SET ended_at = now() WHERE id = $1 AND ended_at IS NULL")
                .bind(Uuid::from(id))
                .execute(&self.pool)
                .await?;
        if ended.rows_affected() == 0 {
            return Err(PersistenceError::NotFound);
        }
        Ok(())
    }

    async fn end_games_named(&self, name_key: &str) -> Result<(), PersistenceError> {
        sqlx::query("UPDATE games SET ended_at = now() WHERE name_key = $1 AND ended_at IS NULL")
            .bind(name_key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn end_games_of_other_workers(
        &self,
        gsid: Gsid,
        worker: WorkerId,
    ) -> Result<(), PersistenceError> {
        sqlx::query(
            "UPDATE games SET ended_at = now() \
             WHERE gsid = $1 AND worker_id <> $2 AND ended_at IS NULL",
        )
        .bind(gsid.get())
        .bind(Uuid::from(worker))
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
