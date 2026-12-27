//! The reset and the expiry against a real database: `python tools/live_tests.py -p control`.

use std::time::Duration;

use realm_domain::{
    AccountId, CharacterId, CharacterMode, Difficulty, Edition, GameId, ModeCombination,
    Progression,
};
use realm_engine_api::{CharacterSave, GameSpec, SaveFormat};
use realm_internal_api::{Connected, SyncConnections, SyncRole};
use realm_persistence::*;
use serde_json::json;
use sqlx::{PgPool, Row};

use crate::season::{ResetError, Seasons};
use crate::tests::{Hero, Realm};

const LEASE: Duration = Duration::from_secs(600);
const LIMIT: u32 = 8;

fn save(name: &str, ladder: bool) -> CharacterSave {
    CharacterSave {
        format: SaveFormat("d2s".to_owned()),
        bytes: realm_save::new_character(name, 0, false, true, ladder).unwrap(),
    }
}

fn modes(progression: Progression) -> ModeCombination {
    ModeCombination {
        edition: Edition::Expansion,
        progression,
        character_mode: CharacterMode::Softcore,
    }
}

async fn character(
    store: &PgStore,
    account: AccountId,
    name: &str,
    progression: Progression,
) -> Result<CharacterId, PersistenceError> {
    let id = CharacterId::new();
    let new = NewCharacter {
        id,
        account_id: account,
        name: name.to_owned(),
        name_key: name.to_lowercase(),
        class: 0,
        modes: modes(progression),
        summary: CharacterSummary {
            level: 1,
            highest_difficulty: Difficulty::Normal,
            dead: false,
            appearance: [0; APPEARANCE_LEN],
            experience: 0,
            title_progression: 0,
        },
    };
    let first = save(name, progression == Progression::Ladder);
    store.create_character(&new, &first, LIMIT).await?;
    Ok(id)
}

async fn found(store: &PgStore, id: CharacterId) -> (Progression, i64, bool) {
    let character = store.find_character(id).await.unwrap().unwrap();
    let latest = store.latest_save(id).await.unwrap().unwrap();
    assert_eq!(latest.version, character.save_version);
    let header = realm_save::inspect(&latest.save.bytes).unwrap();
    (
        character.modes.progression,
        character.save_version,
        header.status.ladder(),
    )
}

/// Seasons of a database without backups, which is what the owner's own is.
fn seasons(realm: &Realm) -> Seasons {
    Seasons::new(realm.control.clone(), None, None, false)
}

fn audit() -> NewAuditEntry {
    NewAuditEntry {
        actor: "test".to_owned(),
        action: "test".to_owned(),
        target_type: "test".to_owned(),
        target_id: "1".to_owned(),
        reason: None,
        expires_at: None,
        metadata: json!({}),
    }
}

async fn ladder_setup(realm: &Realm) -> (Hero, CharacterId) {
    let owner = realm.hero("Owner").await;
    let id = character(
        &realm.store,
        owner.account_id,
        "Climber",
        Progression::Ladder,
    )
    .await
    .unwrap();
    (owner, id)
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_reset_moves_row_and_save_and_keeps_the_standings(pool: PgPool) {
    let realm = Realm::start(pool.clone()).await;
    let store = &realm.store;
    let (owner, climber) = ladder_setup(&realm).await;
    let gone = character(store, owner.account_id, "Gone", Progression::Ladder)
        .await
        .unwrap();
    store
        .delete_character(owner.account_id, gone)
        .await
        .unwrap();
    // Connected with the ladder character, so it is to be disconnected.
    let connected = Connected {
        account_id: owner.account_id,
        character_id: Some(climber),
        address: std::net::Ipv4Addr::LOCALHOST.into(),
    };
    let report = SyncConnections {
        role: SyncRole::Realm,
        connected: vec![connected],
    };
    realm.control.sync(report.clone()).await.unwrap();

    assert_eq!(seasons(&realm).attempt(true).await.unwrap(), 2);
    let after = realm.control.sync(report).await.unwrap();
    assert_eq!(after.disconnect, [connected]);
    assert_eq!(
        after.notices.len(),
        2,
        "that the season ends, and the new one"
    );

    assert_eq!(
        found(store, climber).await,
        (Progression::NonLadder, 2, false)
    );
    assert_eq!(found(store, owner.id).await.1, 1, "others are not touched");
    let season = store.season().await.unwrap();
    assert_eq!((season.number, season.closed), (2, false));
    let board = store
        .standings(1, Edition::Expansion, CharacterMode::Softcore, 10)
        .await
        .unwrap();
    assert_eq!(
        board.iter().map(|e| &*e.name).collect::<Vec<_>>(),
        ["Climber"]
    );
    let now = store
        .ladder(Edition::Expansion, CharacterMode::Softcore, None, 10)
        .await
        .unwrap();
    assert!(now.is_empty());

    // Version 1 has the ladder flag; writing it again must not bring the flag back.
    let old = store.save_at(climber, 1).await.unwrap().unwrap();
    assert!(realm_save::inspect(&old.bytes).unwrap().status.ladder());
    let summary = store
        .find_character(climber)
        .await
        .unwrap()
        .unwrap()
        .summary;
    store
        .restore_save(climber, &old, summary, &audit())
        .await
        .unwrap();
    assert_eq!(
        found(store, climber).await,
        (Progression::NonLadder, 3, false)
    );

    // The deleted one was converted too, so bringing it back does not put it on the new ladder.
    store
        .bring_back_character(gone, LIMIT, &audit())
        .await
        .unwrap();
    assert_eq!(found(store, gone).await, (Progression::NonLadder, 2, false));
    let entry = sqlx::query(
        "SELECT metadata ->> 'characters' AS n FROM admin_audit_log WHERE action = 'ladder_reset'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(entry.get::<String, _>("n"), "2");
    // A second reset of the season that ended.
    assert!(matches!(
        store.reset_season(1, &audit()).await,
        Err(PersistenceError::NotFound)
    ));
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_reset_that_cannot_finish_changes_nothing(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let store = &realm.store;
    let (owner, climber) = ladder_setup(&realm).await;
    let worker = realm.report.worker_id;
    let mut seasons = seasons(&realm);
    seasons.drain_deadline = Duration::from_millis(100);
    let unchanged = async || {
        assert_eq!(found(store, climber).await, (Progression::Ladder, 1, true));
        let season = store.season().await.unwrap();
        assert_eq!((season.number, season.closed), (1, false));
    };

    assert!(matches!(
        seasons.attempt(false).await,
        Err(ResetError::NeedsConfirmation)
    ));
    unchanged().await;

    // A game that does not let go of its player.
    let lease = store
        .acquire_lease(climber, worker, None, LEASE)
        .await
        .unwrap();
    assert!(matches!(
        seasons.attempt(true).await,
        Err(ResetError::GamesDidNotEnd)
    ));
    unchanged().await;
    // The transaction itself refuses as well, with whatever it had already done undone.
    assert!(matches!(
        store.reset_season(1, &audit()).await,
        Err(PersistenceError::LeaseHeld)
    ));
    unchanged().await;
    store
        .release_lease(climber, lease.fencing_token)
        .await
        .unwrap();

    // Shut, as during a reset or after a program that stopped in the middle of one.
    store.close_ladder().await.unwrap();
    assert!(matches!(
        store.acquire_lease(climber, worker, None, LEASE).await,
        Err(PersistenceError::LadderClosed)
    ));
    assert!(matches!(
        character(store, owner.account_id, "Late", Progression::Ladder).await,
        Err(PersistenceError::LadderClosed)
    ));
    store.reopen_ladder().await.unwrap();
    unchanged().await;

    // A ladder game of the old season takes nobody of the new one.
    let game = GameId::new();
    let spec = GameSpec {
        game_id: game,
        gsid: realm.report.gsid,
        name: "old".to_owned(),
        modes: modes(Progression::Ladder),
        difficulty: Difficulty::Normal,
        max_players: 8,
    };
    let new_game = NewGame {
        spec,
        worker_id: worker,
        name_key: "old".to_owned(),
    };
    store.create_game(&new_game).await.unwrap();
    seasons.attempt(true).await.unwrap();
    let fresh = character(store, owner.account_id, "Fresh", Progression::Ladder)
        .await
        .unwrap();
    assert!(matches!(
        store.acquire_lease(fresh, worker, Some(game), LEASE).await,
        Err(PersistenceError::LadderClosed)
    ));
    store
        .acquire_lease(fresh, worker, None, LEASE)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn expiry_waits_spares_who_plays_and_can_be_undone(pool: PgPool) {
    const DAYS: u32 = 90;
    let realm = Realm::start(pool.clone()).await;
    let store = &realm.store;
    let idle = realm.hero("Idle").await;
    let playing = realm.hero("Playing").await;
    let recent = realm.hero("Recent").await;
    sqlx::query(
        "UPDATE characters SET last_played_at = now() - interval '200 days' WHERE id <> $1",
    )
    .bind(uuid::Uuid::from(recent.id))
    .execute(&pool)
    .await
    .unwrap();

    store.set_expiry_policy(Some(DAYS)).await.unwrap();
    assert_eq!(
        store.remove_expired(DAYS).await.unwrap(),
        0,
        "just switched on"
    );
    let switched_on = async |days_ago: &'static str| {
        sqlx::query("UPDATE expiry_policy SET since = now() - $1::interval")
            .bind(days_ago)
            .execute(&pool)
            .await
            .unwrap();
    };
    // Fewer days count from the change, so that lowering them removes nothing at once either.
    switched_on("91 days").await;
    store.set_expiry_policy(Some(10)).await.unwrap();
    assert_eq!(store.remove_expired(10).await.unwrap(), 0);
    // Nor does the first start after the realm was off for long.
    switched_on("91 days").await;
    sqlx::query("UPDATE expiry_policy SET checked_at = now() - interval '91 days'")
        .execute(&pool)
        .await
        .unwrap();
    store.set_expiry_policy(Some(DAYS)).await.unwrap();
    assert_eq!(store.remove_expired(DAYS).await.unwrap(), 0);
    switched_on("91 days").await;
    // Restarting with the same days keeps the moment.
    store.set_expiry_policy(Some(DAYS)).await.unwrap();

    store
        .acquire_lease(playing.id, realm.report.worker_id, None, LEASE)
        .await
        .unwrap();
    assert_eq!(store.remove_expired(DAYS).await.unwrap(), 1);
    assert!(store.find_character(idle.id).await.unwrap().is_none());
    assert!(store.find_character(playing.id).await.unwrap().is_some());
    assert!(store.find_character(recent.id).await.unwrap().is_some());
    let events =
        sqlx::query("SELECT character_name FROM player_events WHERE kind = 'character_expired'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].get::<String, _>("character_name"), "Idle");

    // The name is free; while another has it, or the account is full, there is no way back.
    let taker = character(store, recent.account_id, "Idle", Progression::NonLadder)
        .await
        .unwrap();
    let removed = store.removed_characters(idle.account_id, 10).await.unwrap();
    assert!(removed[0].expired && removed[0].name_taken);
    assert!(matches!(
        store.bring_back_character(idle.id, LIMIT, &audit()).await,
        Err(PersistenceError::Conflict(Conflict::CharacterName))
    ));
    store
        .delete_character(recent.account_id, taker)
        .await
        .unwrap();
    assert!(matches!(
        store.bring_back_character(idle.id, 0, &audit()).await,
        Err(PersistenceError::CharacterLimit { .. })
    ));
    store
        .bring_back_character(idle.id, LIMIT, &audit())
        .await
        .unwrap();
    assert!(store.find_character(idle.id).await.unwrap().is_some());
    assert_eq!(store.remove_expired(DAYS).await.unwrap(), 0, "a new clock");
}
