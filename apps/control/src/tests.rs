//! The endpoints over real loopback HTTP, with a fake worker. Those that need PostgreSQL are
//! ignored by default: run with `DATABASE_URL` set and `-- --include-ignored`.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use realm_config::WorkerConfig;
use realm_domain::{
    AccountId, CharacterId, CharacterMode, Difficulty, Edition, EventId, Gsid, ModeCombination,
    Progression, WorkerId,
};
use realm_engine_api::{
    CharacterSave, EngineCapabilities, EngineDescriptor, SaveFormat, SaveReason,
};
use realm_internal_api::SojSale;
use realm_internal_api::*;
use realm_persistence::*;
use sqlx::PgPool;
use tokio::net::TcpListener;

use crate::control::Control;
use crate::http;

pub(crate) const TOKEN: &str = "test-token-test-token-test-token";
const ENGINE_ROUTE: Route = Route {
    engine_address: std::net::SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 4001),
    engine_token: 1,
    engine_hash: 2,
};
const MODES: ModeCombination = ModeCombination {
    edition: Edition::Expansion,
    progression: Progression::NonLadder,
    character_mode: CharacterMode::Softcore,
};

#[derive(Default)]
struct FakeWorker {
    hosted: Mutex<Vec<GameSpecification>>,
    admitted: Mutex<Vec<AdmitCharacter>>,
    refuse_admission: Mutex<bool>,
}

pub(crate) async fn serve(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    url
}

async fn fake_worker(worker: Arc<FakeWorker>) -> String {
    let router = Router::new()
        .route(
            worker_paths::HOST_GAME,
            post(
                |State(worker): State<Arc<FakeWorker>>, Json(request): Json<HostGame>| async move {
                    worker.hosted.lock().unwrap().push(request.game);
                    Json(())
                },
            ),
        )
        .route(
            worker_paths::ADMIT,
            post(
                |State(worker): State<Arc<FakeWorker>>,
                 Json(request): Json<AdmitCharacter>| async move {
                    if *worker.refuse_admission.lock().unwrap() {
                        let status = axum::http::StatusCode::from_u16(REFUSED_STATUS).unwrap();
                        return (status, Json(Refusal::NoCapacity)).into_response();
                    }
                    worker.admitted.lock().unwrap().push(request);
                    Json(ENGINE_ROUTE).into_response()
                },
            ),
        )
        .with_state(worker);
    serve(router).await
}

async fn control(store: PgStore) -> (Arc<Control>, ControlClient, String) {
    let worker = WorkerConfig {
        soj_threshold: std::num::NonZeroU32::new(2),
        ..WorkerConfig::default()
    };
    let control = Arc::new(Control::new(store, TOKEN, &worker));
    let url = serve(http::router(control.clone())).await;
    (control, ControlClient::new(&url, TOKEN).unwrap(), url)
}

#[tokio::test]
async fn requests_without_the_token_are_turned_away() {
    let store = PgStore::connect_lazy("postgres://nobody@127.0.0.1:1/none", 1).unwrap();
    let (_, client, url) = control(store).await;
    assert_eq!(client.games().await.unwrap(), []);
    for token in ["", "test-token-test-token-test-toked", "test-token"] {
        let stranger = ControlClient::new(&url, token).unwrap();
        assert!(matches!(
            stranger.games().await,
            Err(ApiError::Unavailable(_))
        ));
    }
}

#[tokio::test]
async fn players_is_refused_when_the_owner_does_not_allow_it() {
    let store = PgStore::connect_lazy("postgres://nobody@127.0.0.1:1/none", 1).unwrap();
    let (_, client, _) = control(store).await;
    // Whatever the player typed, so that the answer is that of an unknown command.
    for players in [Some(8), Some(9), None] {
        let request = SetPlayers {
            character_id: CharacterId::new(),
            players,
        };
        assert!(matches!(
            client.set_players(&request).await,
            Err(ApiError::Refused(Refusal::PlayersCommandOff))
        ));
    }
}

pub(crate) struct Realm {
    pub(crate) store: PgStore,
    pub(crate) control: Arc<Control>,
    pub(crate) client: ControlClient,
    worker: Arc<FakeWorker>,
    pub(crate) report: WorkerReport,
}

pub(crate) struct Hero {
    pub(crate) account_id: AccountId,
    pub(crate) id: CharacterId,
    name: String,
}

impl Realm {
    pub(crate) async fn start(pool: PgPool) -> Self {
        let store = PgStore::from(pool);
        let worker = Arc::new(FakeWorker::default());
        let mut capabilities = EngineCapabilities {
            max_concurrent_games: 8,
            max_players_per_game: 8,
            ..Default::default()
        };
        capabilities.supported_modes.insert(MODES);
        capabilities
            .supported_difficulties
            .insert(Difficulty::Normal);
        let report = WorkerReport {
            worker_id: WorkerId::new(),
            gsid: Gsid::new(1).unwrap(),
            url: fake_worker(worker.clone()).await,
            engine: EngineDescriptor {
                name: "fake".to_owned(),
                version: "0".to_owned(),
                client_version: "1.14d".to_owned(),
                os: "test".to_owned(),
            },
            capabilities,
            accepting_games: true,
            games: Vec::new(),
            memory_bytes: None,
            restarted: None,
        };
        let (control, client, _) = control(store.clone()).await;
        client.report_worker(&report).await.unwrap();
        Self {
            store,
            control,
            client,
            worker,
            report,
        }
    }

    pub(crate) async fn hero(&self, name: &str) -> Hero {
        let account_id = AccountId::new();
        let account = NewAccount {
            id: account_id,
            name: name.to_owned(),
            name_key: name.to_lowercase(),
            credential: Credential {
                scheme: "test".to_owned(),
                bytes: vec![0],
            },
        };
        self.store.create_account(&account).await.unwrap();
        let id = CharacterId::new();
        let character = NewCharacter {
            id,
            account_id,
            name: name.to_owned(),
            name_key: name.to_lowercase(),
            class: 0,
            modes: MODES,
            summary: CharacterSummary {
                level: 1,
                highest_difficulty: Difficulty::Normal,
                dead: false,
                appearance: [0; APPEARANCE_LEN],
                experience: 0,
                title_progression: 0,
            },
        };
        let first = CharacterSave {
            format: SaveFormat("d2s".to_owned()),
            bytes: save(name, false),
        };
        self.store
            .create_character(&character, &first, 8)
            .await
            .unwrap();
        Hero {
            account_id,
            id,
            name: name.to_owned(),
        }
    }

    pub(crate) async fn create(&self, name: &str, max_players: u8, creator: &Hero) -> GameSummary {
        self.client
            .create_game(&CreateGame {
                name: name.to_owned(),
                password: "pw".to_owned(),
                description: String::new(),
                modes: MODES,
                difficulty: Difficulty::Normal,
                max_players,
                level_difference: Some(3),
                creator: creator.id,
            })
            .await
            .unwrap()
    }

    pub(crate) async fn join(&self, game: &str, hero: &Hero) -> Result<JoinGranted, Refusal> {
        refused(
            self.client
                .join_game(&JoinGame {
                    name: game.to_owned(),
                    password: "pw".to_owned(),
                    account_id: hero.account_id,
                    character_id: hero.id,
                })
                .await,
        )
    }

    fn last_admission(&self) -> AdmitCharacter {
        self.worker.admitted.lock().unwrap().last().unwrap().clone()
    }
}

fn refused<T>(result: Result<T, ApiError>) -> Result<T, Refusal> {
    match result {
        Ok(value) => Ok(value),
        Err(ApiError::Refused(refusal)) => Err(refusal),
        Err(error) => panic!("{error}"),
    }
}

/// A non-ladder save, or with `ladder` the form the engine writes back.
fn save(name: &str, ladder: bool) -> Vec<u8> {
    realm_save::new_character(name, 0, false, true, ladder).unwrap()
}

pub(crate) fn redeem(ticket: JoinGranted, name: &str) -> RedeemTicket {
    RedeemTicket {
        token: ticket.token,
        hash: ticket.hash,
        character_name: name.to_owned(),
        class: 0,
        address: std::net::Ipv4Addr::LOCALHOST.into(),
    }
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn create_join_and_redeem(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let (hero, other) = (realm.hero("Hero").await, realm.hero("Other").await);
    let game = realm.create("Baal Run", 8, &hero).await;
    assert_eq!(realm.client.games().await.unwrap(), [game]);
    assert_eq!(realm.worker.hosted.lock().unwrap().len(), 1);

    assert_eq!(
        realm.join("nowhere", &hero).await,
        Err(Refusal::UnknownGame)
    );
    let stranger = Hero {
        account_id: other.account_id,
        id: hero.id,
        name: hero.name.clone(),
    };
    assert_eq!(
        realm.join("baal run", &stranger).await,
        Err(Refusal::UnknownCharacter)
    );

    let ticket = realm.join("baal run", &hero).await.unwrap();
    let stored = realm.store.latest_save(hero.id).await.unwrap().unwrap();
    assert_eq!(realm.last_admission().save.0, stored.save.bytes);
    assert_eq!(
        realm.join("Baal Run", &hero).await,
        Err(Refusal::CharacterInUse)
    );
    let redeemed = refused(realm.client.redeem_ticket(&redeem(ticket, "HERO")).await);
    assert!(redeemed.is_ok_and(|r| r.route == ENGINE_ROUTE && r.character_id == hero.id));
    let again = refused(realm.client.redeem_ticket(&redeem(ticket, "Hero")).await);
    assert!(again == Err(Refusal::InvalidTicket));

    // A wrong name uses the ticket up.
    let ticket = realm.join("Baal Run", &other).await.unwrap();
    for name in ["Hero", "Other"] {
        let result = refused(realm.client.redeem_ticket(&redeem(ticket, name)).await);
        assert!(result == Err(Refusal::InvalidTicket));
    }
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn joins_at_once_cannot_both_take_one_seat_or_character(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let (hero, other) = (realm.hero("Hero").await, realm.hero("Other").await);
    realm.create("one", 1, &hero).await;
    realm.create("many", 8, &hero).await;

    let results = tokio::join!(realm.join("one", &hero), realm.join("one", &other));
    let results = [results.0.map(drop), results.1.map(drop)];
    assert!(results.contains(&Ok(())) && results.contains(&Err(Refusal::GameFull)));

    let third = realm.hero("Third").await;
    let results = tokio::join!(realm.join("many", &third), realm.join("many", &third));
    let results = [results.0.map(drop), results.1.map(drop)];
    assert!(results.contains(&Ok(())) && results.contains(&Err(Refusal::CharacterInUse)));
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_failed_join_releases_the_lease_and_bans_are_refused(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let hero = realm.hero("Hero").await;
    realm.create("one", 1, &hero).await;

    *realm.worker.refuse_admission.lock().unwrap() = true;
    assert_eq!(realm.join("one", &hero).await, Err(Refusal::NoCapacity));
    *realm.worker.refuse_admission.lock().unwrap() = false;
    realm.join("one", &hero).await.unwrap();

    let banned = realm.hero("Banned").await;
    realm.create("two", 8, &hero).await;
    let ban = NewBan {
        target: BanTarget::Character(banned.id),
        reason: "test".to_owned(),
        created_by: "test".to_owned(),
        expires_at: None,
        cd_keys: false,
    };
    realm.store.create_ban(&ban).await.unwrap();
    assert_eq!(
        realm.join("two", &banned).await,
        Err(Refusal::UnknownCharacter)
    );
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn saves_are_checked_fenced_and_counted_once(pool: PgPool) {
    let mut realm = Realm::start(pool).await;
    let hero = realm.hero("Hero").await;
    let game = realm.create("one", 8, &hero).await;
    realm.join("one", &hero).await.unwrap();
    let admission = realm.last_admission();

    let mut request = CommitSave {
        lease: admission.lease,
        expected_version: admission.save_version,
        save: SaveBytes(save("Other", false)),
        reason: SaveReason::Checkpoint,
        sale: None,
    };
    let other = refused(realm.client.commit_save(&request).await);
    assert_eq!(other, Err(Refusal::UnknownCharacter));

    // The engine sets the ladder bit on a non-ladder character too.
    request.save = SaveBytes(save("Hero", true));
    request.sale = Some(SojSale {
        event_id: EventId::new(),
        gsid: realm.report.gsid,
        game_id: game.game_id,
        worker_id: realm.report.worker_id,
    });
    let first = realm.client.commit_save(&request).await.unwrap();
    assert_eq!(first.version, admission.save_version + 1);
    let repeated = realm.client.commit_save(&request).await.unwrap();
    assert_eq!(repeated, first);
    assert_eq!(first.dclone.unwrap().total_sales, 1);

    // The second sale reaches the threshold of two.
    request.expected_version = first.version;
    request.sale.as_mut().unwrap().event_id = EventId::new();
    let second = realm.client.commit_save(&request).await.unwrap();
    assert_eq!(second.dclone.unwrap().activations, 1);

    request.expected_version = admission.save_version;
    let stale = refused(realm.client.commit_save(&request).await);
    assert_eq!(stale, Err(Refusal::StaleSave));

    realm.report.games = vec![HostedGame {
        game: realm.worker.hosted.lock().unwrap()[0].clone(),
        characters: vec![HeldCharacter {
            lease: admission.lease,
            player: admission.player,
            in_game: true,
        }],
    }];
    let reply = realm.client.report_worker(&realm.report).await.unwrap();
    assert_eq!(reply.lost_leases, []);
    assert_eq!(reply.dclone.total_sales, 2);

    let release = ReleaseCharacter {
        lease: admission.lease,
    };
    realm.client.release_character(&release).await.unwrap();
    realm.client.release_character(&release).await.unwrap();
    let reply = realm.client.report_worker(&realm.report).await.unwrap();
    // The whole lease, so that the worker can tell it from a later one of the same character.
    assert_eq!(reply.lost_leases, [admission.lease]);
    request.expected_version = second.version;
    request.save = SaveBytes(save("Hero", false));
    let released = refused(realm.client.commit_save(&request).await);
    assert_eq!(released, Err(Refusal::StaleSave));
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_stopped_server_stays_stopped_after_a_new_start_and_gets_no_games(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let hero = realm.hero("Hero").await;
    let audit = crate::admin::audit_entry("server_stopped", "server", 1, None, None);
    realm
        .store
        .set_game_server_stopped(realm.report.gsid, "GSID 1", true, &audit)
        .await
        .unwrap();

    let (control, client, _) = control(realm.store.clone()).await;
    control.load_stopped_servers().await.unwrap();
    let accepted = client.report_worker(&realm.report).await.unwrap();
    assert!(accepted.stop);
    let create = CreateGame {
        name: "Run".to_owned(),
        password: String::new(),
        description: String::new(),
        modes: MODES,
        difficulty: Difficulty::Normal,
        max_players: 8,
        level_difference: None,
        creator: hero.id,
    };
    assert_eq!(
        refused(client.create_game(&create).await),
        Err(Refusal::NoCapacity)
    );
}
