//! The events role: acts on the durable event records. The Stone of Jordan sales themselves are
//! counted by control, in the transaction of the seller's save; what is left is to record each
//! Diablo Clone activation in the audit log.

#[cfg(test)]
mod tests;

use std::time::Duration;

use realm_domain::DCloneActivation;
use realm_persistence::{
    DCLONE_ACTIVATION_TOPIC, GameServerRepository, NewAuditEntry, OutboxMessage, PersistenceError,
    PgStore,
};
use realm_service::{AppContext, AppError, with_causes};
use tokio::time::interval;

const POLL: Duration = Duration::from_secs(3);
/// Far more than can wait for one poll; what is left comes with the next.
const BATCH: u32 = 100;
/// Who the audit log names for what the program does by itself.
const ACTOR: &str = "sanctuary";

pub async fn run(context: AppContext) -> Result<(), AppError> {
    let store = context.postgres()?;
    let mut ticks = interval(POLL);
    let mut failing = false;
    let delivering = async {
        loop {
            ticks.tick().await;
            match deliver(store).await {
                Ok(()) if failing => {
                    tracing::info!("events are processed again");
                    failing = false;
                }
                Ok(()) => {}
                Err(error) if !failing => {
                    let error = with_causes(&error);
                    tracing::error!(%error, "cannot process events; trying again");
                    failing = true;
                }
                Err(_) => {}
            }
        }
    };
    // Abandoning a delivery is safe: its transaction is rolled back.
    tokio::select! {
        () = context.shutdown.cancelled() => Ok(()),
        () = delivering => Ok(()),
    }
}

/// Acts on what is unpublished.
async fn deliver(store: &PgStore) -> Result<(), PersistenceError> {
    for message in store.fetch_unpublished(BATCH).await? {
        let audit = match activation(&message) {
            Some(activation) => Some(activation_audit(store, activation).await?),
            None => None,
        };
        store.mark_published(message.id, audit.as_ref()).await?;
        if let Some(audit) = audit {
            tracing::info!(gsid = %audit.target_id, "Diablo Clone was activated");
        }
    }
    Ok(())
}

/// `None` for what this program cannot read. It is logged and then counts as published, so that
/// it is reported once and holds nothing up; the row stays in the database.
fn activation(message: &OutboxMessage) -> Option<DCloneActivation> {
    if message.topic != DCLONE_ACTIVATION_TOPIC {
        tracing::error!(id = %message.id, topic = %message.topic, "unknown event topic");
        return None;
    }
    serde_json::from_value(message.payload.clone())
        .inspect_err(|error| {
            tracing::error!(id = %message.id, %error, "unreadable Diablo Clone activation");
        })
        .ok()
}

async fn activation_audit(
    store: &PgStore,
    activation: DCloneActivation,
) -> Result<NewAuditEntry, PersistenceError> {
    let server = store.find_game_server(activation.gsid).await?;
    Ok(NewAuditEntry {
        actor: ACTOR.to_owned(),
        action: "diablo_clone_activated".to_owned(),
        target_type: "server".to_owned(),
        target_id: activation.gsid.to_string(),
        reason: None,
        expires_at: None,
        metadata: serde_json::json!({ "target_name": server.map(|server| server.name) }),
    })
}
