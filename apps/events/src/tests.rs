//! Run with `python tools/live_tests.py -p events`.

use std::path::PathBuf;
use std::sync::Arc;

use realm_config::RealmConfig;
use realm_domain::{EventId, Gsid};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::*;

async fn insert(pool: &PgPool, topic: &str, payload: serde_json::Value) {
    sqlx::query("INSERT INTO event_outbox (id, topic, payload) VALUES ($1, $2, $3::jsonb)")
        .bind(Uuid::now_v7())
        .bind(topic)
        .bind(payload.to_string())
        .execute(pool)
        .await
        .unwrap();
}

async fn count(pool: &PgPool, query: &'static str) -> i64 {
    sqlx::query_scalar(query).fetch_one(pool).await.unwrap()
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn each_activation_is_audited_once_and_other_rows_do_not_block_it(pool: PgPool) {
    const AUDITED: &str = "SELECT count(*) FROM admin_audit_log \
        WHERE action = 'diablo_clone_activated' AND target_id = '2'";
    const PENDING: &str = "SELECT count(*) FROM event_outbox WHERE published_at IS NULL";
    let store = PgStore::from(pool.clone());
    let activation = DCloneActivation {
        gsid: Gsid::new(2).unwrap(),
        activation_number: 1,
        trigger_event_id: EventId::new(),
    };
    insert(&pool, "no.such.topic", serde_json::json!({})).await;
    insert(&pool, DCLONE_ACTIVATION_TOPIC, serde_json::json!({})).await;
    let payload = serde_json::to_value(activation).unwrap();
    insert(&pool, DCLONE_ACTIVATION_TOPIC, payload).await;

    deliver(&store).await.unwrap();
    assert_eq!(count(&pool, AUDITED).await, 1);
    assert_eq!(count(&pool, PENDING).await, 0);
    // As after a restart.
    deliver(&store).await.unwrap();
    assert_eq!(count(&pool, AUDITED).await, 1);
}

#[tokio::test]
async fn an_unreachable_database_does_not_end_the_role() {
    let store = PgStore::connect_lazy("postgres://nobody@127.0.0.1:1/none", 1).unwrap();
    let shutdown = CancellationToken::new();
    let context = AppContext::new(
        Arc::new(RealmConfig::default()),
        shutdown.clone(),
        PathBuf::new(),
        Some(store),
        "token",
    );
    let role = tokio::spawn(run(context));
    tokio::time::sleep(POLL / 6).await;
    assert!(!role.is_finished());
    shutdown.cancel();
    role.await.unwrap().unwrap();
}
