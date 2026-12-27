//! A fake engine on the store socket and a fake control, around the real worker.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router, extract::State};
use realm_config::RealmConfig;
use realm_domain::{
    AccountId, CharacterId, CharacterMode, Difficulty, Edition, GameId, Gsid, ModeCombination,
    Progression,
};
use realm_internal_api::{
    AdmitCharacter, ApiError, CommitSave, DCloneStatus, GameSpecification, HostGame, Lease, Player,
    REFUSED_STATUS, Refusal, ReleaseCharacter, Route, SaveBytes, SaveCommitted, SetGamePlayers,
    ShutdownAction, ShutdownNotice, WorkerClient, WorkerReport, WorkerReportAccepted,
    control_paths,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use crate::Worker;
use crate::shard::account_key;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const SEEDED_SALES: u64 = 7;
const SEEDED_WALKS: u64 = 2;

/// How the fake control treats the next save.
#[derive(Clone, Copy)]
enum Fault {
    /// It answers nothing useful and commits nothing.
    Down,
    /// It commits, and the answer is lost.
    LostReply,
}

#[derive(Default)]
struct Control {
    faults: Vec<Fault>,
    /// The newest version of each character and the request that made it.
    saves: Vec<CommitSave>,
    released: Vec<Lease>,
    reports: Vec<WorkerReport>,
    lost: Vec<Lease>,
    sales: u64,
    shutdown: Vec<ShutdownNotice>,
}

type Shared = Arc<Mutex<Control>>;

async fn report(
    State(control): State<Shared>,
    Json(request): Json<WorkerReport>,
) -> Json<WorkerReportAccepted> {
    let mut control = control.lock().unwrap();
    control.reports.push(request);
    Json(WorkerReportAccepted {
        lost_leases: control.lost.clone(),
        dclone: DCloneStatus {
            total_sales: SEEDED_SALES + control.sales,
            activations: SEEDED_WALKS,
        },
        shutdown: control.shutdown.clone(),
        ..WorkerReportAccepted::default()
    })
}

async fn save(State(control): State<Shared>, Json(request): Json<CommitSave>) -> Response {
    let mut control = control.lock().unwrap();
    let fault = control.faults.pop();
    if matches!(fault, Some(Fault::Down)) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let version = request.expected_version + 1;
    let newest = control
        .saves
        .iter()
        .rev()
        .find(|save| save.lease.character_id == request.lease.character_id);
    let repeated = newest == Some(&request);
    if !repeated && newest.is_some_and(|save| save.expected_version + 1 != request.expected_version)
    {
        let status = StatusCode::from_u16(REFUSED_STATUS).unwrap();
        return (status, Json(Refusal::StaleSave)).into_response();
    }
    if !repeated {
        control.sales += u64::from(request.sale.is_some());
        control.saves.push(request.clone());
    }
    if matches!(fault, Some(Fault::LostReply)) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let dclone = request.sale.map(|_| DCloneStatus {
        total_sales: SEEDED_SALES + control.sales,
        activations: SEEDED_WALKS + 1,
    });
    Json(SaveCommitted { version, dclone }).into_response()
}

async fn release(State(control): State<Shared>, Json(request): Json<ReleaseCharacter>) -> Json<()> {
    control.lock().unwrap().released.push(request.lease);
    Json(())
}

#[derive(Debug, PartialEq)]
enum Resp {
    Line(String),
    Bulk(Option<Vec<u8>>),
    Array(Vec<Option<Vec<u8>>>),
}

fn line(text: &str) -> Resp {
    Resp::Line(text.to_owned())
}

fn bulk(value: &str) -> Resp {
    Resp::Bulk(Some(value.as_bytes().to_vec()))
}

struct Engine(BufReader<TcpStream>);

impl Engine {
    async fn send(&mut self, args: &[&[u8]]) -> Resp {
        let mut request = format!("*{}\r\n", args.len()).into_bytes();
        for arg in args {
            request.extend_from_slice(format!("${}\r\n", arg.len()).as_bytes());
            request.extend_from_slice(arg);
            request.extend_from_slice(b"\r\n");
        }
        self.0.get_mut().write_all(&request).await.unwrap();
        let head = self.line().await;
        if let Some(count) = head.strip_prefix('*') {
            let mut values = Vec::new();
            for _ in 0..count.parse::<usize>().unwrap() {
                let head = self.line().await;
                values.push(self.bulk_body(&head).await);
            }
            Resp::Array(values)
        } else if head.starts_with('$') {
            Resp::Bulk(self.bulk_body(&head).await)
        } else {
            Resp::Line(head)
        }
    }

    async fn line(&mut self) -> String {
        let mut line = String::new();
        self.0.read_line(&mut line).await.unwrap();
        line.trim_end().to_owned()
    }

    async fn bulk_body(&mut self, head: &str) -> Option<Vec<u8>> {
        let length: usize = head.strip_prefix('$').unwrap().parse().ok()?;
        let mut body = vec![0; length + 2];
        self.0.read_exact(&mut body).await.unwrap();
        body.truncate(length);
        Some(body)
    }

    async fn request(&mut self) -> Vec<u8> {
        loop {
            if let Resp::Bulk(Some(packet)) = self.send(&[b"LPOP", b"realmd:gsq:1"]).await {
                return packet;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Answers a create or join request with success.
    async fn accept(&mut self, request: &[u8], game: u32) {
        let mut reply = 16_u16.to_le_bytes().to_vec();
        reply.extend_from_slice(&request[2..8]);
        reply.extend_from_slice(&0_u32.to_le_bytes());
        reply.extend_from_slice(&game.to_le_bytes());
        let answer = self
            .send(&[b"SET", b"realmd:gsreply:1", &reply, b"PX", b"30000"])
            .await;
        assert_eq!(answer, line("+OK"));
    }

    async fn membership(&mut self, flag: u32, account: &str, character: &str) {
        let mut body = Vec::new();
        for word in [flag, 1, 1, 12, 1] {
            body.extend_from_slice(&word.to_le_bytes());
        }
        for text in [character, account] {
            body.extend_from_slice(text.as_bytes());
            body.push(0);
        }
        let mut packet = (8 + body.len() as u16).to_le_bytes().to_vec();
        packet.extend_from_slice(&[0x22, 0, 1, 0, 0, 0]);
        packet.extend_from_slice(&body);
        let answer = self.send(&[b"RPUSH", b"realmd:gsev", &packet]).await;
        assert_eq!(answer, line(":1"));
    }

    async fn save(&mut self, account: &str, expected: &str, original: &[u8], new: &[u8]) -> Resp {
        let (save_key, version_key) = keys(account);
        self.send(&[
            b"EVAL",
            b"test save script",
            b"4",
            &save_key,
            &version_key,
            b"index",
            b"realmd:dirty",
            expected.as_bytes(),
            b"Hero",
            b"member",
            new,
            original,
        ])
        .await
    }

    async fn sale(&mut self, account: &str, expected: &str, original: &[u8], new: &[u8]) -> Resp {
        let (save_key, version_key) = keys(account);
        self.send(&[
            b"EVAL",
            b"test sale script",
            b"5",
            &save_key,
            &version_key,
            b"index",
            b"realmd:dirty",
            b"realmd:soj:4",
            expected.as_bytes(),
            b"Hero",
            b"member",
            new,
            original,
            b"next",
            b"id:00000000000000010000000000000002",
            b"1",
            b"75",
        ])
        .await
    }
}

fn keys(account: &str) -> (Vec<u8>, Vec<u8>) {
    (
        format!("realmd:char:{account}:Hero").into_bytes(),
        format!("realmd:charver:{account}/Hero").into_bytes(),
    )
}

struct Harness {
    control: Shared,
    client: WorkerClient,
    api: SocketAddr,
    engine: Engine,
    stop: CancellationToken,
    worker: tokio::task::JoinHandle<()>,
}

async fn start() -> Harness {
    let control = Shared::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = RealmConfig::default();
    config.internal.control_url = format!("http://{}", listener.local_addr().unwrap());
    config.internal.worker_bind = "127.0.0.1:0".parse().unwrap();
    let router = Router::new()
        .route(control_paths::WORKER_REPORT, post(report))
        .route(control_paths::COMMIT_SAVE, post(save))
        .route(control_paths::RELEASE_CHARACTER, post(release))
        .with_state(control.clone());
    tokio::spawn(axum::serve(listener, router).into_future());

    let worker = Worker::bind(&config, TOKEN, &std::env::temp_dir())
        .await
        .unwrap();
    let api = worker.api.local_addr().unwrap();
    let store = worker.servers[0].store_address;
    let stop = CancellationToken::new();
    let worker = tokio::spawn({
        let stop = stop.clone();
        async move { worker.serve(stop).await.unwrap() }
    });
    let mut engine = Engine(BufReader::new(TcpStream::connect(store).await.unwrap()));
    let heartbeat = engine
        .send(&[b"SET", b"realmd:gs:1", b"record", b"PX", b"90000"])
        .await;
    assert_eq!(heartbeat, line("+OK"));
    wait(&control, |control| {
        control.reports.iter().any(|report| report.accepting_games)
    })
    .await;
    Harness {
        control,
        client: WorkerClient::new(&format!("http://{api}"), TOKEN).unwrap(),
        api,
        engine,
        stop,
        worker,
    }
}

async fn wait(control: &Shared, done: impl Fn(&Control) -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !done(&control.lock().unwrap()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

fn host(name: &str) -> HostGame {
    HostGame {
        gsid: Gsid::new(1).unwrap(),
        game: GameSpecification {
            game_id: GameId::new(),
            name: name.to_owned(),
            password: "secret".to_owned(),
            description: String::new(),
            modes: ModeCombination {
                edition: Edition::Expansion,
                progression: Progression::Ladder,
                character_mode: CharacterMode::Softcore,
            },
            difficulty: Difficulty::Hell,
            max_players: 8,
            level_range: None,
            created_at: 0,
        },
    }
}

fn admission(game_id: GameId) -> AdmitCharacter {
    AdmitCharacter {
        gsid: Gsid::new(1).unwrap(),
        game_id,
        account_id: AccountId::new(),
        lease: Lease {
            character_id: CharacterId::new(),
            fencing_token: 3,
        },
        player: Player {
            character_name: "Hero".to_owned(),
            class: 1,
            level: 12,
        },
        save_version: 1,
        save: SaveBytes(b"first".to_vec()),
    }
}

/// Creates a game and admits one character, who then loads and enters it.
async fn enter(harness: &mut Harness) -> (AdmitCharacter, String, Route) {
    let game = host("Baal Run");
    let request = admission(game.game.game_id);
    let account = account_key(request.account_id);
    let client = harness.client.clone();
    let hosting = tokio::spawn({
        let client = client.clone();
        async move { client.host_game(&game).await }
    });
    let create = harness.engine.request().await;
    assert_eq!(&create[8..], b"\x01\x01\x02\x00Baal Run\0\0\0");
    harness.engine.accept(&create, 1).await;
    hosting.await.unwrap().unwrap();

    let admitting = tokio::spawn({
        let request = request.clone();
        async move { client.admit(&request).await }
    });
    let join = harness.engine.request().await;
    let expected = [b"\x01\0\0\0\x01\0\0\0Hero\0", account.as_bytes(), b"\0\0"].concat();
    assert_eq!(&join[8..], expected);
    let (save_key, version_key) = keys(&account);
    assert_eq!(
        harness
            .engine
            .send(&[b"MGET", &version_key, &save_key])
            .await,
        Resp::Array(vec![Some(b"1".to_vec()), Some(b"first".to_vec())])
    );
    harness.engine.accept(&join, 1).await;
    let route = admitting.await.unwrap().unwrap();
    harness.engine.membership(1, &account, "Hero").await;
    (request, account, route)
}

#[tokio::test]
async fn a_game_from_creation_to_leave() {
    let mut harness = start().await;
    let (request, account, route) = enter(&mut harness).await;
    assert_eq!((route.engine_token, route.engine_hash), (1, 0));
    let engine = &mut harness.engine;

    assert_eq!(
        engine.save(&account, "1", b"first", b"second").await,
        bulk("2")
    );
    // An outdated writer, by version and by content.
    assert_eq!(
        engine.save(&account, "1", b"first", b"other").await,
        Resp::Bulk(None)
    );
    assert_eq!(
        engine.save(&account, "2", b"first", b"other").await,
        Resp::Bulk(None)
    );

    // Control is down, then loses its answer: one commit either way.
    harness.control.lock().unwrap().faults = vec![Fault::LostReply, Fault::Down];
    assert_eq!(
        engine.save(&account, "2", b"second", b"third").await,
        bulk("3")
    );
    assert_eq!(harness.control.lock().unwrap().saves.len(), 2);

    // A sale whose answer the engine lost is asked again.
    for _ in 0..2 {
        assert_eq!(
            engine.sale(&account, "3", b"third", b"sold").await,
            bulk("4")
        );
    }
    assert_eq!(harness.control.lock().unwrap().sales, 1);
    assert_eq!(
        engine.send(&[b"HGET", b"realmd:soj:4", b"head"]).await,
        bulk("8:3")
    );
    assert_eq!(
        engine
            .send(&[b"HMGET", b"realmd:soj:4", b"7", b"8", b"9"])
            .await,
        Resp::Array(vec![Some(b"2".to_vec()), Some(b"3".to_vec()), None])
    );

    engine.membership(2, &account, "Hero").await;
    wait(&harness.control, |control| {
        control.released == [request.lease]
    })
    .await;
    assert_eq!(
        engine.save(&account, "4", b"sold", b"late").await,
        Resp::Bulk(None)
    );

    harness.stop.cancel();
    harness.worker.await.unwrap();
}

#[tokio::test]
async fn the_players_of_a_game_are_set_through_the_engine() {
    let mut harness = start().await;
    let (request, _, _) = enter(&mut harness).await;
    let set = |game_id| {
        let client = harness.client.clone();
        let request = SetGamePlayers {
            gsid: Gsid::new(1).unwrap(),
            game_id,
            players: 8,
        };
        async move { client.set_players(&request).await }
    };

    assert!(matches!(
        set(GameId::new()).await,
        Err(ApiError::Refused(Refusal::UnknownGame))
    ));

    let setting = tokio::spawn(set(request.game_id));
    let packet = harness.engine.request().await;
    // Size 16, type 0x40; then game 1 and 8 players.
    assert_eq!(&packet[..4], b"\x10\0\x40\0");
    assert_eq!(&packet[8..], b"\x01\0\0\0\x08\0\0\0");
    harness.engine.accept(&packet, 1).await;
    setting.await.unwrap().unwrap();

    harness.stop.cancel();
    harness.worker.await.unwrap();
}

#[tokio::test]
async fn a_shutdown_warning_is_said_in_the_games() {
    let mut harness = start().await;
    enter(&mut harness).await;
    harness.control.lock().unwrap().shutdown = vec![ShutdownNotice {
        id: 1,
        action: ShutdownAction::Restart,
        in_ms: 20_000,
        waiting: false,
        cancelled: false,
    }];

    let packet = harness.engine.request().await;
    // Type 0x41; then game 1 and the line.
    assert_eq!(&packet[2..4], b"\x41\0");
    assert_eq!(
        &packet[8..],
        b"\x01\0\0\0Server shutting down in 20 seconds.\0"
    );

    harness.stop.cancel();
    harness.worker.await.unwrap();
}

#[tokio::test]
async fn refusals() {
    let mut harness = start().await;
    let (request, account, _) = enter(&mut harness).await;

    let refused = |result: Result<(), ApiError>| match result {
        Err(ApiError::Refused(refusal)) => refusal,
        other => panic!("not refused: {other:?}"),
    };
    assert_eq!(
        refused(harness.client.host_game(&host("baal run")).await),
        Refusal::GameNameTaken
    );
    let again = harness.client.admit(&request).await.map(|_| ());
    assert_eq!(refused(again), Refusal::CharacterInUse);
    let stranger = WorkerClient::new(
        &format!("http://{}", harness.api),
        "ffffffffffffffffffffffffffffffff",
    )
    .unwrap();
    assert!(matches!(
        stranger.host_game(&host("Other")).await,
        Err(ApiError::Unavailable(_))
    ));

    let engine = &mut harness.engine;
    for command in [
        &[b"FLUSHALL".as_slice()][..],
        &[b"EVAL", b"another script", b"4"],
        &[b"SET", b"realmd:gs:2", b"record", b"PX", b"90000"],
    ] {
        let Resp::Line(answer) = engine.send(command).await else {
            panic!("expected an error");
        };
        assert!(answer.starts_with("-ERR"), "{answer}");
    }

    // A lost lease stops the writes of its character.
    harness.control.lock().unwrap().lost = vec![request.lease];
    // The next change makes the worker report at once.
    let client = harness.client.clone();
    let hosting = tokio::spawn(async move { client.host_game(&host("Second")).await });
    let create = engine.request().await;
    engine.accept(&create, 2).await;
    hosting.await.unwrap().unwrap();
    wait(&harness.control, |control| {
        control
            .reports
            .last()
            .is_some_and(|report| report.games.iter().all(|g| g.characters.is_empty()))
    })
    .await;
    assert_eq!(
        engine.save(&account, "1", b"first", b"second").await,
        Resp::Bulk(None)
    );
    assert!(harness.control.lock().unwrap().saves.is_empty());

    harness.stop.cancel();
    harness.worker.await.unwrap();
}
