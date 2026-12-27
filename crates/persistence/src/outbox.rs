//! Durable records of what still has to be acted on, written with the change that caused it.

use sqlx::Row;
use uuid::Uuid;

use crate::admin::insert_audit;
use crate::{NewAuditEntry, PersistenceError, PgStore};

#[derive(Debug, Clone)]
pub struct OutboxMessage {
    pub id: Uuid,
    pub topic: String,
    pub payload: serde_json::Value,
}

/// Delivery is at least once: a message stays unpublished until marked, so consumers must
/// tolerate repeats.
impl PgStore {
    /// Oldest first.
    pub async fn fetch_unpublished(
        &self,
        limit: u32,
    ) -> Result<Vec<OutboxMessage>, PersistenceError> {
        let rows = sqlx::query(
            "SELECT id, topic, payload::text AS payload FROM event_outbox \
             WHERE published_at IS NULL ORDER BY created_at, id LIMIT $1",
        )
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(OutboxMessage {
                    id: row.try_get("id")?,
                    topic: row.try_get("topic")?,
                    payload: serde_json::from_str(row.try_get("payload")?)?,
                })
            })
            .collect()
    }

    /// Marks a message published, together with the audit entry that records it if there is one.
    /// A message that already is published gets no second entry.
    pub async fn mark_published(
        &self,
        id: Uuid,
        audit: Option<&NewAuditEntry>,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        let marked = sqlx::query(
            "UPDATE event_outbox SET published_at = now() \
             WHERE id = $1 AND published_at IS NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if let Some(audit) = audit
            && marked.rows_affected() == 1
        {
            insert_audit(&mut tx, audit).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
