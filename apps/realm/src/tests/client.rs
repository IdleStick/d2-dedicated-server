//! The realm under test and the fake control role.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::routing::{get, post};
use axum::{Json, Router};
use realm_config::RealmConfig;
use realm_domain::{AccountId, Difficulty, GameId, Gsid};
use realm_internal_api::{
    Connected, CreateGame, GameSummary, JoinGame, JoinGranted, REFUSED_STATUS, Refusal, SetPlayers,
    SyncConnections, SyncReply, control_paths,
};
use realm_service::AppContext;
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::limits::Limits;
use crate::{Realm, Store, server};

/// Generous: these only fail a test that would otherwise hang.
const PATIENCE: Duration = Duration::from_secs(10);
pub(super) const ARCHIVE: &[u8] = b"not a real archive";
pub(super) const TOKEN: u16 = 0x1234;
pub(super) const HASH: u32 = 0x9abc_def0;

#[derive(Default)]
pub(super) struct Control {
    pub(super) games: Mutex<Vec<CreateGame>>,
    pub(super) joins: Mutex<Vec<JoinGame>>,
    /// The connections of the newest report.
    pub(super) connected: Mutex<Vec<Connected>>,
    pub(super) players: Mutex<Vec<SetPlayers>>,
    /// Set to have the next reports answered by closing everything.
    pub(super) kick: AtomicBool,
    /// What the answers say about chat moderators.
    pub(super) moderators: Mutex<Option<Vec<AccountId>>>,
}

fn summary(game: &CreateGame) -> GameSummary {
    GameSummary {
        game_id: GameId::new(),
        gsid: Gsid::new(1).unwrap(),
        name: game.name.clone(),
        description: game.description.clone(),
        modes: game.modes,
        difficulty: Difficulty::Normal,
        players: 1,
        max_players: game.max_players,
        has_password: !game.password.is_empty(),
    }
}

async fn fake_control(control: Arc<Control>) -> String {
    let (listing, creating, joining) = (control.clone(), control.clone(), control.clone());
    let (syncing, setting) = (control.clone(), control);
    let app = Router::new()
        .route(
            control_paths::SYNC,
            post(move |Json(report): Json<SyncConnections>| {
                let syncing = syncing.clone();
                async move {
                    syncing
                        .connected
                        .lock()
                        .unwrap()
                        .clone_from(&report.connected);
                    let kicked = syncing.kick.load(Ordering::Relaxed);
                    Json(SyncReply {
                        disconnect: if kicked { report.connected } else { Vec::new() },
                        chat_moderators: syncing.moderators.lock().unwrap().clone(),
                        ..SyncReply::default()
                    })
                }
            }),
        )
        .route(
            control_paths::GAMES,
            get(move || {
                let listing = listing.clone();
                async move {
                    let games = listing.games.lock().unwrap();
                    Json(games.iter().map(summary).collect::<Vec<_>>())
                }
            })
            .post(move |Json(game): Json<CreateGame>| {
                let creating = creating.clone();
                async move {
                    let reply = summary(&game);
                    creating.games.lock().unwrap().push(game);
                    Json(reply)
                }
            }),
        )
        .route(
            control_paths::PLAYERS,
            post(move |Json(request): Json<SetPlayers>| {
                let setting = setting.clone();
                async move {
                    setting.players.lock().unwrap().push(request);
                    // The number asked for picks the answer, so that a test can have each one.
                    let refusal = match request.players {
                        None => Some(Refusal::InvalidPlayers),
                        Some(2) => Some(Refusal::NotInGame),
                        Some(9) => Some(Refusal::PlayersCommandOff),
                        Some(_) => None,
                    };
                    match refusal {
                        None => Ok(Json(())),
                        Some(refusal) => {
                            let status = axum::http::StatusCode::from_u16(REFUSED_STATUS).unwrap();
                            Err((status, Json(refusal)))
                        }
                    }
                }
            }),
        )
        .route(
            control_paths::JOIN,
            post(move |Json(join): Json<JoinGame>| {
                let joining = joining.clone();
                async move {
                    if join.password != "secret" {
                        let status = axum::http::StatusCode::from_u16(REFUSED_STATUS).unwrap();
                        return Err((status, Json(Refusal::WrongPassword)));
                    }
                    joining.joins.lock().unwrap().push(join);
                    Ok(Json(JoinGranted {
                        token: TOKEN,
                        hash: HASH,
                    }))
                }
            }),
        );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

pub(super) struct Harness {
    pub(super) address: SocketAddr,
    pub(super) control: Arc<Control>,
    shutdown: CancellationToken,
    server: tokio::task::JoinHandle<()>,
    _folder: tempfile::TempDir,
}

impl Harness {
    pub(super) async fn start<S: Store>(store: S, limits: Limits) -> Self {
        Self::start_with(store, limits, RealmConfig::default()).await
    }

    pub(super) async fn start_with<S: Store>(
        store: S,
        limits: Limits,
        mut config: RealmConfig,
    ) -> Self {
        fn serve<S: Store>(
            listener: TcpListener,
            realm: Realm<S>,
            shutdown: CancellationToken,
        ) -> tokio::task::JoinHandle<()> {
            tokio::spawn(server::serve(listener, Arc::new(realm), shutdown))
        }

        let folder = tempfile::tempdir().unwrap();
        let served = folder.path().join("version-check");
        std::fs::create_dir(&served).unwrap();
        std::fs::write(served.join("CheckRevision.mpq"), ARCHIVE).unwrap();
        let control = Arc::new(Control::default());
        config.realm.version_check_dir = Some(served);
        config.internal.control_url = fake_control(control.clone()).await;
        let shutdown = CancellationToken::new();
        let context = AppContext::new(
            Arc::new(config),
            shutdown.clone(),
            folder.path().to_owned(),
            None,
            "t".repeat(32),
        );
        let realm = Realm::new(&context, store, limits).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        Self {
            address,
            control,
            server: serve(listener, realm, shutdown.clone()),
            shutdown,
            _folder: folder,
        }
    }

    pub(super) async fn stop(self) {
        self.shutdown.cancel();
        timeout(PATIENCE, self.server).await.unwrap().unwrap();
    }
}
