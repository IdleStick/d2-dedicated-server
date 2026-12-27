//! Run with `DATABASE_URL` set and `-- --include-ignored`; each test gets its own database.
#![allow(clippy::unwrap_used, reason = "helpers of a test-only crate")]

use std::{num::NonZeroU32, sync::Arc, time::Duration};

use realm_domain::{
    AccountId, ActivationRule, CharacterId, CharacterMode, DCloneActivation, DCloneProgress,
    Difficulty, Edition, EventId, EventPayload, GameEvent, GameId, Gsid, ModeCombination,
    PayloadVersion, Progression, SaleOutcome, WorkerId,
};
use realm_engine_api::{
    CharacterSave, EngineCapabilities, EngineDescriptor, GameSpec, SaveFormat, SaveReason,
};
use realm_persistence::*;
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use time::OffsetDateTime;

const LONG: Duration = Duration::from_secs(600);
const SHORT: Duration = Duration::from_millis(50);
const PAST_SHORT: Duration = Duration::from_millis(100);
/// A lease that a busy CI runner cannot let run out between taking it and asserting that it is held.
const HELD_FOR_AN_ASSERTION: Duration = Duration::from_secs(1);
const PAST_HELD_FOR_AN_ASSERTION: Duration = Duration::from_millis(1200);

/// Arbitrary test rules; they say nothing about the real trigger.
struct Never;
struct Always;

impl ActivationRule for Never {
    fn should_activate(&self, _: &DCloneProgress) -> bool {
        false
    }
}

impl ActivationRule for Always {
    fn should_activate(&self, _: &DCloneProgress) -> bool {
        true
    }
}

fn modes() -> ModeCombination {
    ModeCombination {
        edition: Edition::Expansion,
        progression: Progression::NonLadder,
        character_mode: CharacterMode::Softcore,
    }
}

fn account(name_key: &str) -> NewAccount {
    NewAccount {
        id: AccountId::new(),
        name: name_key.to_uppercase(),
        name_key: name_key.to_owned(),
        credential: Credential {
            scheme: "test".to_owned(),
            bytes: vec![1, 2, 3],
        },
    }
}

fn character(account_id: AccountId, name_key: &str) -> NewCharacter {
    NewCharacter {
        id: CharacterId::new(),
        account_id,
        name: name_key.to_uppercase(),
        name_key: name_key.to_owned(),
        class: 0,
        modes: modes(),
        summary: summary(1),
    }
}

fn summary(level: u8) -> CharacterSummary {
    CharacterSummary {
        level,
        highest_difficulty: Difficulty::Normal,
        dead: false,
        appearance: [level; APPEARANCE_LEN],
        experience: 0,
        title_progression: 0,
    }
}

/// Well above what any test creates.
const CAP: u32 = 18;

async fn create(store: &PgStore, new: &NewCharacter) -> Result<(), PersistenceError> {
    store.create_character(new, &save(0), CAP).await
}

async fn new_character(store: &PgStore) -> CharacterId {
    let owner = account("owner");
    store.create_account(&owner).await.unwrap();
    let hero = character(owner.id, "hero");
    create(store, &hero).await.unwrap();
    hero.id
}

fn worker() -> Worker {
    let mut capabilities = EngineCapabilities::default();
    capabilities.supported_modes.insert(modes());
    Worker {
        id: WorkerId::new(),
        engine: EngineDescriptor {
            name: "test".to_owned(),
            version: "0".to_owned(),
            client_version: "1.14d".to_owned(),
            os: "test".to_owned(),
        },
        capabilities,
    }
}

async fn new_worker(store: &PgStore) -> WorkerId {
    let worker = worker();
    store.register_worker(&worker).await.unwrap();
    worker.id
}

async fn new_server(store: &PgStore, id: i64) -> Gsid {
    let gsid = Gsid::new(id).unwrap();
    store.create_game_server(gsid, "server").await.unwrap();
    gsid
}

fn sale(gsid: Gsid) -> GameEvent {
    GameEvent {
        event_id: EventId::new(),
        occurred_at: OffsetDateTime::now_utc(),
        gsid,
        game_id: GameId::new(),
        worker_id: WorkerId::new(),
        payload_version: PayloadVersion::CURRENT,
        payload: EventPayload::SojSold {},
    }
}

fn save(byte: u8) -> CharacterSave {
    CharacterSave {
        format: SaveFormat("test".to_owned()),
        bytes: vec![byte],
    }
}

async fn count(pool: &PgPool, query: &'static str) -> i64 {
    sqlx::query(query)
        .fetch_one(pool)
        .await
        .unwrap()
        .get::<i64, _>(0)
}

async fn progress(store: &PgStore, gsid: Gsid) -> DCloneProgress {
    store.dclone_progress(gsid).await.unwrap()
}

/// A leased character that sales can be committed with.
#[derive(Clone, Copy)]
struct Seller {
    character: CharacterId,
    token: FencingToken,
}

async fn new_seller(store: &PgStore, name: &str) -> Seller {
    let owner = account(name);
    store.create_account(&owner).await.unwrap();
    let hero = character(owner.id, name);
    create(store, &hero).await.unwrap();
    let worker = new_worker(store).await;
    let lease = store
        .acquire_lease(hero.id, worker, None, LONG)
        .await
        .unwrap();
    Seller {
        character: hero.id,
        token: lease.fencing_token,
    }
}

async fn commit(
    store: &PgStore,
    seller: Seller,
    expected_version: i64,
    sale: Option<SojSale<'_>>,
) -> Result<CommittedSave, PersistenceError> {
    store
        .commit_save(&SaveCommit {
            character: seller.character,
            expected_version,
            token: seller.token,
            save: &save(1),
            reason: SaveReason::Checkpoint,
            summary: summary(1),
            sale,
        })
        .await
}

/// Sells with the seller's current version.
async fn sell(
    store: &PgStore,
    seller: Seller,
    event: &GameEvent,
    rule: &dyn ActivationRule,
) -> SaleOutcome {
    let found = store.find_character(seller.character).await.unwrap();
    let version = found.unwrap().save_version;
    let sale = SojSale { event, rule };
    let committed = commit(store, seller, version, Some(sale)).await.unwrap();
    committed.sale.unwrap()
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn migrations_apply_and_are_repeatable(pool: PgPool) {
    let store = PgStore::from(pool);
    store.migrate().await.unwrap();
    store.ping().await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn duplicate_names_give_typed_conflicts(pool: PgPool) {
    let store = PgStore::from(pool);
    let owner = account("name");
    store.create_account(&owner).await.unwrap();
    assert!(matches!(
        store.create_account(&account("name")).await,
        Err(PersistenceError::Conflict(Conflict::AccountName))
    ));
    let found = store.find_account("name").await.unwrap().unwrap();
    assert_eq!(found.id, owner.id);
    assert_eq!(found.credential, owner.credential);
    assert_eq!(found.status, AccountStatus::Active);

    let other = account("other");
    store.create_account(&other).await.unwrap();
    let hero = character(owner.id, "hero");
    create(&store, &hero).await.unwrap();
    assert!(matches!(
        create(&store, &character(other.id, "hero")).await,
        Err(PersistenceError::Conflict(Conflict::CharacterName))
    ));
    let found = store.find_character(hero.id).await.unwrap().unwrap();
    assert_eq!((found.modes, found.save_version), (modes(), 1));

    assert!(matches!(
        create(&store, &character(AccountId::new(), "orphan")).await,
        Err(PersistenceError::MissingReference { constraint })
            if constraint == "characters_account_fk"
    ));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn concurrent_creations_cannot_pass_the_cap(pool: PgPool) {
    let store = PgStore::from(pool);
    let owner = account("owner");
    store.create_account(&owner).await.unwrap();
    let creations: Vec<_> = (0..6)
        .map(|index| {
            let store = store.clone();
            let new = character(owner.id, &format!("hero{index}"));
            tokio::spawn(async move { store.create_character(&new, &save(0), 2).await })
        })
        .collect();
    let mut created = 0;
    for creation in creations {
        match creation.await.unwrap() {
            Ok(()) => created += 1,
            Err(PersistenceError::CharacterLimit { limit: 2 }) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(created, 2);
    assert_eq!(store.list_characters(owner.id).await.unwrap().len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn deletion_respects_leases_frees_the_name_and_keeps_saves(pool: PgPool) {
    let store = PgStore::from(pool);
    let owner = account("owner");
    store.create_account(&owner).await.unwrap();
    let (first, second) = (character(owner.id, "first"), character(owner.id, "second"));
    create(&store, &first).await.unwrap();
    create(&store, &second).await.unwrap();
    let listed = store.list_characters(owner.id).await.unwrap();
    assert_eq!(
        listed.iter().map(|one| one.id).collect::<Vec<_>>(),
        [first.id, second.id]
    );

    assert!(matches!(
        store.delete_character(AccountId::new(), first.id).await,
        Err(PersistenceError::NotFound)
    ));
    let worker = new_worker(&store).await;
    let lease = store
        .acquire_lease(first.id, worker, None, HELD_FOR_AN_ASSERTION)
        .await
        .unwrap();
    assert!(matches!(
        store.delete_character(owner.id, first.id).await,
        Err(PersistenceError::LeaseHeld)
    ));
    tokio::time::sleep(PAST_HELD_FOR_AN_ASSERTION).await;
    store.delete_character(owner.id, first.id).await.unwrap();

    assert!(store.find_character(first.id).await.unwrap().is_none());
    assert_eq!(store.list_characters(owner.id).await.unwrap().len(), 1);
    let late_save = Seller {
        character: first.id,
        token: lease.fencing_token,
    };
    let late = commit(&store, late_save, 1, None).await;
    assert!(matches!(late, Err(PersistenceError::StaleFencingToken)));
    assert!(matches!(
        store.acquire_lease(first.id, worker, None, LONG).await,
        Err(PersistenceError::NotFound)
    ));
    assert_eq!(
        store.latest_save(first.id).await.unwrap().unwrap().save,
        save(0)
    );
    create(&store, &character(owner.id, "first")).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn servers_workers_and_games(pool: PgPool) {
    let store = PgStore::from(pool);
    let gsid = new_server(&store, 1).await;
    assert!(matches!(
        store.create_game_server(gsid, "again").await,
        Err(PersistenceError::Conflict(Conflict::GameServer))
    ));
    assert!(store.find_game_server(gsid).await.unwrap().unwrap().enabled);

    let worker = worker();
    store.register_worker(&worker).await.unwrap();
    assert_eq!(
        store.find_worker(worker.id).await.unwrap(),
        Some(worker.clone())
    );
    store.assign_gsid(worker.id, gsid).await.unwrap();
    assert_eq!(store.assigned_gsids(worker.id).await.unwrap(), [gsid]);

    let game = || NewGame {
        spec: GameSpec {
            game_id: GameId::new(),
            gsid,
            name: "Game".to_owned(),
            modes: modes(),
            difficulty: Difficulty::Normal,
            max_players: 8,
        },
        worker_id: worker.id,
        name_key: "game".to_owned(),
    };
    let first = game();
    store.create_game(&first).await.unwrap();
    assert!(matches!(
        store.create_game(&game()).await,
        Err(PersistenceError::Conflict(Conflict::OpenGameName))
    ));
    store.end_game(first.spec.game_id).await.unwrap();
    let second = game();
    store.create_game(&second).await.unwrap();

    // The worker's own report keeps its game; its successor's ends it.
    store
        .end_games_of_other_workers(gsid, worker.id)
        .await
        .unwrap();
    assert!(store.create_game(&game()).await.is_err());
    let successor = new_worker(&store).await;
    store
        .end_games_of_other_workers(gsid, successor)
        .await
        .unwrap();
    assert!(matches!(
        store.end_game(second.spec.game_id).await,
        Err(PersistenceError::NotFound)
    ));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn lease_is_exclusive_and_token_only_increases(pool: PgPool) {
    let store = PgStore::from(pool);
    let hero = new_character(&store).await;
    let (a, b) = (new_worker(&store).await, new_worker(&store).await);

    let first = store.acquire_lease(hero, a, None, LONG).await.unwrap();
    assert!(matches!(
        store.acquire_lease(hero, b, None, LONG).await,
        Err(PersistenceError::LeaseHeld)
    ));
    store
        .renew_lease(hero, first.fencing_token, LONG)
        .await
        .unwrap();
    store
        .release_lease(hero, first.fencing_token)
        .await
        .unwrap();
    assert!(matches!(
        store.renew_lease(hero, first.fencing_token, LONG).await,
        Err(PersistenceError::StaleFencingToken)
    ));

    let second = store.acquire_lease(hero, b, None, SHORT).await.unwrap();
    assert!(second.fencing_token > first.fencing_token);
    tokio::time::sleep(PAST_SHORT).await;
    let third = store.acquire_lease(hero, a, None, LONG).await.unwrap();
    assert!(third.fencing_token > second.fencing_token);
    assert!(matches!(
        store.release_lease(hero, second.fencing_token).await,
        Err(PersistenceError::StaleFencingToken)
    ));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn crashed_worker_cannot_overwrite_newer_save(pool: PgPool) {
    let store = PgStore::from(pool);
    let hero = new_character(&store).await;
    let (a, b) = (new_worker(&store).await, new_worker(&store).await);
    let reason = SaveReason::Checkpoint;

    let lease_a = store.acquire_lease(hero, a, None, SHORT).await.unwrap();
    tokio::time::sleep(PAST_SHORT).await;
    // Expired but not taken over: still accepted.
    let version = store
        .commit_save(&SaveCommit {
            character: hero,
            expected_version: 1,
            token: lease_a.fencing_token,
            save: &save(1),
            reason,
            summary: summary(2),
            sale: None,
        })
        .await
        .unwrap();
    assert_eq!(version.version, 2);

    let lease_b = store.acquire_lease(hero, b, None, LONG).await.unwrap();
    assert!(matches!(
        store
            .commit_save(&SaveCommit {
                character: hero,
                expected_version: 1,
                token: lease_b.fencing_token,
                save: &save(2),
                reason,
                summary: summary(9),
                sale: None
            })
            .await,
        Err(PersistenceError::VersionConflict {
            expected: 1,
            actual: 2
        })
    ));
    store
        .commit_save(&SaveCommit {
            character: hero,
            expected_version: 2,
            token: lease_b.fencing_token,
            save: &save(2),
            reason,
            summary: summary(3),
            sale: None,
        })
        .await
        .unwrap();

    for expected in [2, 3] {
        assert!(matches!(
            store
                .commit_save(&SaveCommit {
                    character: hero,
                    expected_version: expected,
                    token: lease_a.fencing_token,
                    save: &save(3),
                    reason,
                    summary: summary(9),
                    sale: None
                })
                .await,
            Err(PersistenceError::StaleFencingToken)
        ));
    }
    let latest = store.latest_save(hero).await.unwrap().unwrap();
    assert_eq!((latest.version, latest.save), (3, save(2)));
    // The summary follows accepted saves only.
    let found = store.find_character(hero).await.unwrap().unwrap();
    assert_eq!(found.summary, summary(3));

    store
        .release_lease(hero, lease_b.fencing_token)
        .await
        .unwrap();
    assert!(matches!(
        store
            .commit_save(&SaveCommit {
                character: hero,
                expected_version: 3,
                token: lease_b.fencing_token,
                save: &save(4),
                reason,
                summary: summary(9),
                sale: None
            })
            .await,
        Err(PersistenceError::StaleFencingToken)
    ));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn concurrent_redelivery_is_counted_once(pool: PgPool) {
    let store = PgStore::from(pool);
    // The first sale on the GSID, so the progress row does not exist yet.
    let gsid = new_server(&store, 1).await;
    let event = Arc::new(sale(gsid));
    // One seller each, so that only the event id can make the deliveries collide.
    let mut deliveries = Vec::new();
    for index in 0..10 {
        let seller = new_seller(&store, &format!("seller{index}")).await;
        let (store, event) = (store.clone(), Arc::clone(&event));
        deliveries.push(tokio::spawn(async move {
            sell(&store, seller, &event, &Never).await
        }));
    }
    let mut counted = 0;
    for delivery in deliveries {
        if delivery.await.unwrap() != SaleOutcome::Duplicate {
            counted += 1;
        }
    }
    assert_eq!(counted, 1);
    assert_eq!(progress(&store, gsid).await.total_sales, 1);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn concurrent_first_sales_are_all_counted(pool: PgPool) {
    let store = PgStore::from(pool);
    let gsid = new_server(&store, 1).await;
    let mut sales = Vec::new();
    for index in 0..10 {
        let seller = new_seller(&store, &format!("seller{index}")).await;
        let store = store.clone();
        sales.push(tokio::spawn(async move {
            sell(&store, seller, &sale(gsid), &Never).await
        }));
    }
    for task in sales {
        task.await.unwrap();
    }
    assert_eq!(progress(&store, gsid).await.total_sales, 10);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn gsids_are_independent_and_progress_is_durable(pool: PgPool) {
    let store = PgStore::from(pool.clone());
    let (one, two) = (new_server(&store, 1).await, new_server(&store, 2).await);
    let seller = new_seller(&store, "seller").await;
    for gsid in [one, one, two] {
        sell(&store, seller, &sale(gsid), &Never).await;
    }
    let options = (*pool.connect_options()).clone();
    let reopened = PgStore::from(PgPoolOptions::new().connect_with(options).await.unwrap());
    assert_eq!(progress(&reopened, one).await.total_sales, 2);
    assert_eq!(progress(&reopened, two).await.total_sales, 1);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_refused_save_counts_no_sale_and_an_accepted_one_activates_once(pool: PgPool) {
    const INBOX: &str = "SELECT count(*) FROM event_inbox";
    const OUTBOX: &str = "SELECT count(*) FROM event_outbox";
    const PROGRESS: &str = "SELECT count(*) FROM dclone_progress";
    let store = PgStore::from(pool.clone());
    let gsid = new_server(&store, 1).await;
    let seller = new_seller(&store, "seller").await;
    let event = sale(gsid);
    let sold = SojSale {
        event: &event,
        rule: &Always,
    };

    assert!(matches!(
        commit(&store, seller, 9, Some(sold)).await,
        Err(PersistenceError::VersionConflict { .. })
    ));
    for query in [INBOX, OUTBOX, PROGRESS] {
        assert_eq!(count(&pool, query).await, 0, "{query}");
    }
    assert_eq!(progress(&store, gsid).await, DCloneProgress::new(gsid));

    let outcome = sell(&store, seller, &event, &Always).await;
    let SaleOutcome::Activated(activation, after) = outcome else {
        panic!("expected an activation, got {outcome:?}");
    };
    assert_eq!((after.activations, after.sales_since_activation), (1, 0));
    assert_eq!(
        sell(&store, seller, &event, &Always).await,
        SaleOutcome::Duplicate
    );
    assert_eq!(progress(&store, gsid).await, after);

    let pending = store.fetch_unpublished(10).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].topic, DCLONE_ACTIVATION_TOPIC);
    let stored: DCloneActivation = serde_json::from_value(pending[0].payload.clone()).unwrap();
    assert_eq!(stored, activation);
    assert!(store.last_dclone_activation(gsid).await.unwrap().is_some());
    store.mark_published(pending[0].id, None).await.unwrap();
    assert!(store.fetch_unpublished(10).await.unwrap().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn only_the_newest_save_versions_are_kept(pool: PgPool) {
    let store = PgStore::from(pool.clone());
    let seller = new_seller(&store, "seller").await;
    let newest = RETAINED_SAVE_VERSIONS + 2;
    for expected in 1..newest {
        commit(&store, seller, expected, None).await.unwrap();
    }
    let kept = sqlx::query("SELECT min(version), max(version), count(*) FROM character_saves")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((kept.get::<i64, _>(0), kept.get::<i64, _>(1)), (3, newest));
    assert_eq!(kept.get::<i64, _>(2), RETAINED_SAVE_VERSIONS);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn only_unexpired_unlifted_bans_are_active(pool: PgPool) {
    let store = PgStore::from(pool);
    let owner = account("banned");
    store.create_account(&owner).await.unwrap();
    let ban = |expires_at| NewBan {
        target: BanTarget::Account(owner.id),
        reason: "test".to_owned(),
        created_by: "admin".to_owned(),
        expires_at,
        cd_keys: false,
    };
    let hour = time::Duration::hours(1);
    let now = OffsetDateTime::now_utc();
    let permanent = store.create_ban(&ban(None)).await.unwrap();
    let temporary = store.create_ban(&ban(Some(now + hour))).await.unwrap();
    store.create_ban(&ban(Some(now - hour))).await.unwrap();
    let lifted = store.create_ban(&ban(None)).await.unwrap();
    store.lift_ban(lifted, "admin").await.unwrap();
    store
        .create_ban(&NewBan {
            target: BanTarget::IpNetwork("192.0.2.0/24".to_owned()),
            ..ban(None)
        })
        .await
        .unwrap();

    let active: Vec<_> = store
        .active_account_bans(owner.id)
        .await
        .unwrap()
        .into_iter()
        .map(|ban| ban.id)
        .collect();
    assert_eq!(active, [permanent, temporary]);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn cd_keys_are_banned_with_their_account_for_as_long_as_the_ban(pool: PgPool) {
    let store = PgStore::from(pool.clone());
    let owner = account("cheat");
    store.create_account(&owner).await.unwrap();
    let key = |byte| CdKeyDigest([byte; 32]);
    // Twice in one login is one key.
    store
        .remember_cd_keys(owner.id, &[key(1), key(2), key(1)])
        .await
        .unwrap();
    assert_eq!(store.banned_cd_key(&[key(1)]).await.unwrap(), None);

    let ban = NewBan {
        target: BanTarget::Account(owner.id),
        reason: "test".to_owned(),
        created_by: "admin".to_owned(),
        expires_at: None,
        cd_keys: true,
    };
    let id = store.create_ban(&ban).await.unwrap();
    for (keys, banned) in [
        (vec![key(3), key(2)], Some(1)),
        (vec![key(1), key(2)], Some(0)),
        (vec![key(3)], None),
        (vec![], None),
    ] {
        assert_eq!(store.banned_cd_key(&keys).await.unwrap(), banned);
    }
    store.lift_ban(id, "admin").await.unwrap();
    assert_eq!(store.banned_cd_key(&[key(1)]).await.unwrap(), None);

    // Logins with ever new keys cannot grow what is stored.
    for byte in 10..30 {
        store
            .remember_cd_keys(owner.id, &[key(byte)])
            .await
            .unwrap();
    }
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM account_cd_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kept, REMEMBERED_CD_KEYS);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn audit_log_is_immutable(pool: PgPool) {
    let store = PgStore::from(pool.clone());
    store
        .append_audit(&NewAuditEntry {
            actor: "admin".to_owned(),
            action: "ban".to_owned(),
            target_type: "account".to_owned(),
            target_id: "x".to_owned(),
            reason: None,
            expires_at: None,
            metadata: serde_json::json!({}),
        })
        .await
        .unwrap();
    for change in [
        "UPDATE admin_audit_log SET actor = 'someone else'",
        "DELETE FROM admin_audit_log",
        "TRUNCATE admin_audit_log",
    ] {
        assert!(
            sqlx::query(change).execute(&pool).await.is_err(),
            "{change}"
        );
    }
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM admin_audit_log WHERE actor = 'admin'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "needs PostgreSQL in DATABASE_URL"]
async fn only_an_idle_classic_character_of_the_owner_becomes_expansion(pool: PgPool) {
    let store = PgStore::from(pool);
    let owner = account("owner");
    store.create_account(&owner).await.unwrap();
    let mut new = character(owner.id, "classic");
    new.modes.edition = Edition::Classic;
    create(&store, &new).await.unwrap();
    let convert = async |account, version| {
        store
            .convert_to_expansion(account, new.id, version, &save(2), summary(1))
            .await
    };

    assert!(matches!(
        convert(AccountId::new(), 1).await,
        Err(PersistenceError::NotFound)
    ));
    let lease = store
        .acquire_lease(new.id, new_worker(&store).await, None, LONG)
        .await
        .unwrap();
    assert!(matches!(
        convert(owner.id, 1).await,
        Err(PersistenceError::LeaseHeld)
    ));
    store
        .release_lease(new.id, lease.fencing_token)
        .await
        .unwrap();
    assert!(matches!(
        convert(owner.id, 7).await,
        Err(PersistenceError::VersionConflict { .. })
    ));
    let unchanged = store.find_character(new.id).await.unwrap().unwrap();
    assert_eq!(unchanged.modes.edition, Edition::Classic);

    convert(owner.id, 1).await.unwrap();
    let converted = store.find_character(new.id).await.unwrap().unwrap();
    assert_eq!(converted.modes.edition, Edition::Expansion);
    assert_eq!(converted.save_version, 2);
    assert!(matches!(
        convert(owner.id, 2).await,
        Err(PersistenceError::NotFound)
    ));
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn player_history_is_searched_paged_and_pruned(pool: PgPool) {
    let store = PgStore::from(pool.clone());
    let owner = account("watcher");
    store.create_account(&owner).await.unwrap();
    let login = NewPlayerEvent {
        kind: PlayerEventKind::Login,
        account_id: Some(owner.id),
        character_name: None,
        game_name: None,
        address: "192.0.2.7".parse().unwrap(),
    };
    for event in [
        &login,
        &NewPlayerEvent {
            kind: PlayerEventKind::GameCreated,
            character_name: Some("Hero".to_owned()),
            game_name: Some("Cows".to_owned()),
            ..login.clone()
        },
        &NewPlayerEvent {
            kind: PlayerEventKind::LoginRefused,
            account_id: None,
            address: "2001:db8::1".parse().unwrap(),
            ..login.clone()
        },
    ] {
        store.record_player_event(event).await.unwrap();
    }

    let kinds = async |search: &str, account: Option<AccountId>| -> Vec<String> {
        let page = store
            .player_history_page(search, account.map(Into::into), None, 10)
            .await
            .unwrap();
        page.items
            .iter()
            .map(|item| item["kind"].as_str().unwrap().to_owned())
            .collect()
    };
    let newest_first = ["login_refused", "game_created", "login"];
    assert_eq!(kinds("", None).await, newest_first);
    assert_eq!(kinds("", Some(owner.id)).await, newest_first[1..]);
    assert_eq!(kinds("WATCH", None).await, newest_first[1..]);
    assert_eq!(kinds("her", None).await, ["game_created"]);
    assert_eq!(kinds("co", None).await, ["game_created"]);
    assert_eq!(kinds("2001:DB8", None).await, ["login_refused"]);
    assert!(kinds("atcher", None).await.is_empty());

    let first = store.player_history_page("", None, None, 2).await.unwrap();
    let after = first.next.unwrap().parse().unwrap();
    let rest = store
        .player_history_page("", None, Some(after), 2)
        .await
        .unwrap();
    assert_eq!(rest.items.len(), 1);
    assert_eq!(rest.next, None);
    assert_eq!(rest.items[0]["account_name"], owner.name);
    assert_eq!(rest.items[0]["address"], "192.0.2.7");

    sqlx::query("UPDATE player_events SET occurred_at = now() - interval '31 days' WHERE id = $1")
        .bind(after)
        .execute(&pool)
        .await
        .unwrap();
    let month = NonZeroU32::new(30).unwrap();
    assert_eq!(store.prune_player_history(month).await.unwrap(), 1);
    assert_eq!(
        store.prune_player_history(NonZeroU32::MAX).await.unwrap(),
        0
    );
    assert_eq!(kinds("", None).await, ["login_refused", "login"]);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn the_ladder_ranks_by_experience_and_then_by_who_was_first(pool: PgPool) {
    let store = PgStore::from(pool.clone());
    let owner = account("owner");
    let closed = account("closed");
    store.create_account(&owner).await.unwrap();
    store.create_account(&closed).await.unwrap();
    let add = async |account: AccountId, name: &str, experience, change: fn(&mut NewCharacter)| {
        let mut new = character(account, name);
        new.modes.progression = Progression::Ladder;
        new.summary.experience = experience;
        change(&mut new);
        create(&store, &new).await.unwrap();
        new.id
    };
    let first = add(owner.id, "first", 500, |_| {}).await;
    add(owner.id, "second", 500, |_| {}).await;
    add(owner.id, "top", u32::MAX, |new| new.class = 4).await;
    add(owner.id, "fallen", 100, |new| {
        new.modes.character_mode = CharacterMode::Hardcore;
        new.summary.dead = true;
    })
    .await;
    add(owner.id, "classic", 900, |new| {
        new.modes.edition = Edition::Classic
    })
    .await;
    add(owner.id, "offladder", 900, |new| {
        new.modes.progression = Progression::NonLadder;
    })
    .await;
    let gone = add(owner.id, "deleted", 900, |_| {}).await;
    store.delete_character(owner.id, gone).await.unwrap();
    add(closed.id, "disabled", 900, |_| {}).await;
    sqlx::query("UPDATE accounts SET status = 'disabled' WHERE name_key = 'closed'")
        .execute(&pool)
        .await
        .unwrap();

    let names = async |edition, mode, class, limit| {
        let board = store.ladder(edition, mode, class, limit).await.unwrap();
        board
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>()
    };
    let (expansion, softcore) = (Edition::Expansion, CharacterMode::Softcore);
    assert_eq!(
        names(expansion, softcore, None, 10).await,
        ["TOP", "FIRST", "SECOND"]
    );
    assert_eq!(names(expansion, softcore, None, 2).await, ["TOP", "FIRST"]);
    assert_eq!(names(expansion, softcore, Some(4), 10).await, ["TOP"]);
    assert_eq!(
        names(Edition::Classic, softcore, None, 10).await,
        ["CLASSIC"]
    );
    let hardcore = store
        .ladder(expansion, CharacterMode::Hardcore, None, 10)
        .await
        .unwrap();
    assert!(hardcore.len() == 1 && hardcore[0].dead);

    // A save that leaves the experience as it was keeps the place; a gain that only draws level
    // goes behind the one already there.
    let lease = store
        .acquire_lease(first, new_worker(&store).await, None, LONG)
        .await
        .unwrap();
    let gain = async |version, experience| {
        store
            .commit_save(&SaveCommit {
                character: first,
                expected_version: version,
                token: lease.fencing_token,
                save: &save(1),
                reason: SaveReason::Checkpoint,
                summary: CharacterSummary {
                    experience,
                    title_progression: 5,
                    ..summary(2)
                },
                sale: None,
            })
            .await
            .unwrap();
    };
    gain(1, 500).await;
    assert_eq!(
        names(expansion, softcore, None, 10).await,
        ["TOP", "FIRST", "SECOND"]
    );
    gain(2, 400).await;
    gain(3, 500).await;
    let board = store.ladder(expansion, softcore, None, 10).await.unwrap();
    let ranked: Vec<_> = board.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(ranked, ["TOP", "SECOND", "FIRST"]);
    assert_eq!(
        (
            board[2].level,
            board[2].experience,
            board[2].title_progression
        ),
        (2, 500, 5)
    );
}

/// The migration before the one that numbers the first season 0.
const BEFORE_LADDER_ZERO: i64 = 5;

async fn migrate_to(pool: &PgPool, version: i64) {
    sqlx::migrate!("./migrations")
        .run_to(version, pool)
        .await
        .unwrap();
}

async fn season_numbers(pool: &PgPool) -> Vec<(i32, bool)> {
    sqlx::query("SELECT number, ended_at IS NULL AS running FROM ladder_seasons ORDER BY number")
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get("number"), row.get("running")))
        .collect()
}

#[sqlx::test(migrations = false)]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_realm_that_never_reset_has_its_running_season_renumbered_to_zero(pool: PgPool) {
    migrate_to(&pool, BEFORE_LADDER_ZERO).await;
    assert_eq!(season_numbers(&pool).await, [(1, true)]);
    let store = PgStore::from(pool.clone());
    store.migrate().await.unwrap();
    assert_eq!(season_numbers(&pool).await, [(0, true)]);
    assert_eq!(store.season().await.unwrap().number, 0);
}

#[sqlx::test(migrations = false)]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_realm_that_reset_before_keeps_its_season_numbers(pool: PgPool) {
    migrate_to(&pool, BEFORE_LADDER_ZERO).await;
    sqlx::query("UPDATE ladder_seasons SET ended_at = now() WHERE number = 1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO ladder_seasons (number) VALUES (2)")
        .execute(&pool)
        .await
        .unwrap();
    let store = PgStore::from(pool.clone());
    store.migrate().await.unwrap();
    assert_eq!(season_numbers(&pool).await, [(1, false), (2, true)]);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_fresh_realm_starts_at_ladder_zero_and_a_reset_makes_ladder_one(pool: PgPool) {
    let store = PgStore::from(pool.clone());
    assert_eq!(store.season().await.unwrap().number, 0);
    let owner = account("owner");
    store.create_account(&owner).await.unwrap();
    let mut new = character(owner.id, "climber");
    new.modes.progression = Progression::Ladder;
    new.summary.experience = 500;
    create(&store, &new).await.unwrap();

    let audit = NewAuditEntry {
        actor: "test".to_owned(),
        action: "ladder_reset".to_owned(),
        target_type: "ladder_season".to_owned(),
        target_id: "0".to_owned(),
        reason: None,
        expires_at: None,
        metadata: serde_json::json!({}),
    };
    assert_eq!(store.reset_season(0, &audit).await.unwrap(), 1);

    assert_eq!(season_numbers(&pool).await, [(0, false), (1, true)]);
    let kept = store
        .standings(0, Edition::Expansion, CharacterMode::Softcore, 10)
        .await
        .unwrap();
    assert_eq!(
        kept.iter().map(|e| &*e.name).collect::<Vec<_>>(),
        ["CLIMBER"]
    );
    assert_eq!(store.past_seasons().await.unwrap()[0].number, 0);
}
