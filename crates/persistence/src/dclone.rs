use realm_domain::{DCloneActivation, DCloneProgress, DCloneTransaction, GameEvent, Gsid};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{PersistenceError, PgStore};

pub const DCLONE_ACTIVATION_TOPIC: &str = "dclone.activation";

/// Runs the DClone steps inside a transaction its caller commits.
pub(crate) struct PgDCloneTransaction {
    pub(crate) tx: Transaction<'static, Postgres>,
}

impl PgStore {
    /// Zeroes for a GSID that has recorded no sale.
    pub async fn dclone_progress(&self, gsid: Gsid) -> Result<DCloneProgress, PersistenceError> {
        let row = sqlx::query(
            "SELECT sales_since_activation, total_sales, activations FROM dclone_progress \
             WHERE gsid = $1",
        )
        .bind(gsid.get())
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(row) => progress_from(gsid, &row),
            None => Ok(DCloneProgress::new(gsid)),
        }
    }

    /// When the server's counter last reached the number that calls Diablo Clone.
    pub async fn last_dclone_activation(
        &self,
        gsid: Gsid,
    ) -> Result<Option<OffsetDateTime>, PersistenceError> {
        let row = sqlx::query(
            "SELECT max(created_at) AS last FROM event_outbox \
             WHERE topic = $1 AND (payload ->> 'gsid')::bigint = $2",
        )
        .bind(DCLONE_ACTIVATION_TOPIC)
        .bind(i64::from(gsid.get()))
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get("last")?)
    }
}

fn progress_from(gsid: Gsid, row: &PgRow) -> Result<DCloneProgress, PersistenceError> {
    Ok(DCloneProgress {
        gsid,
        sales_since_activation: counter(row, "sales_since_activation")?,
        total_sales: counter(row, "total_sales")?,
        activations: counter(row, "activations")?,
    })
}

fn counter(row: &PgRow, column: &str) -> Result<u64, PersistenceError> {
    u64::try_from(row.try_get::<i64, _>(column)?)
        .map_err(|error| PersistenceError::corrupt(column, error))
}

fn to_column(value: u64, column: &str) -> Result<i64, PersistenceError> {
    i64::try_from(value).map_err(|error| PersistenceError::corrupt(column, error))
}

impl DCloneTransaction for PgDCloneTransaction {
    type Error = PersistenceError;

    async fn claim_event(&mut self, event: &GameEvent) -> Result<bool, PersistenceError> {
        let version = i32::try_from(event.payload_version.get())
            .map_err(|error| PersistenceError::corrupt("payload_version", error))?;
        // The payload column holds only the `payload` member of the envelope.
        let envelope = serde_json::to_value(&event.payload)?;
        let inserted = sqlx::query(
            "INSERT INTO event_inbox (event_id, event_type, gsid, game_id, worker_id, \
             occurred_at, payload_version, payload) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::jsonb) ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(Uuid::from(event.event_id))
        .bind(event.payload.event_type())
        .bind(event.gsid.get())
        .bind(Uuid::from(event.game_id))
        .bind(Uuid::from(event.worker_id))
        .bind(event.occurred_at)
        .bind(version)
        .bind(envelope["payload"].to_string())
        .execute(&mut *self.tx)
        .await?;
        Ok(inserted.rows_affected() == 1)
    }

    async fn load_progress(&mut self, gsid: Gsid) -> Result<DCloneProgress, PersistenceError> {
        // Without an existing row there is nothing to lock, and two first sales would race.
        sqlx::query("INSERT INTO dclone_progress (gsid) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(gsid.get())
            .execute(&mut *self.tx)
            .await?;
        let row = sqlx::query(
            "SELECT sales_since_activation, total_sales, activations FROM dclone_progress \
             WHERE gsid = $1 FOR UPDATE",
        )
        .bind(gsid.get())
        .fetch_one(&mut *self.tx)
        .await?;
        progress_from(gsid, &row)
    }

    async fn store_progress(&mut self, progress: &DCloneProgress) -> Result<(), PersistenceError> {
        sqlx::query(
            "UPDATE dclone_progress SET sales_since_activation = $2, total_sales = $3, \
             activations = $4, updated_at = now() WHERE gsid = $1",
        )
        .bind(progress.gsid.get())
        .bind(to_column(
            progress.sales_since_activation,
            "sales_since_activation",
        )?)
        .bind(to_column(progress.total_sales, "total_sales")?)
        .bind(to_column(progress.activations, "activations")?)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn enqueue_activation(
        &mut self,
        activation: &DCloneActivation,
    ) -> Result<(), PersistenceError> {
        sqlx::query(
            "INSERT INTO event_outbox (id, topic, payload, causation_event_id) \
             VALUES ($1, $2, $3::jsonb, $4)",
        )
        .bind(Uuid::now_v7())
        .bind(DCLONE_ACTIVATION_TOPIC)
        .bind(serde_json::to_string(activation)?)
        .bind(Uuid::from(activation.trigger_event_id))
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }
}
