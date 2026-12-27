//! The game worker: runs one engine process per logical server, gives each the store it asks
//! for, and offers games and admissions to the control role.

mod api;
mod engine;
mod ledger;
mod shard;
mod store;
mod wire;

#[cfg(test)]
mod tests;

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;

use realm_config::{MAX_GAME_SLOTS, RealmConfig};
use realm_domain::{CharacterMode, Difficulty, Edition, ModeCombination, Progression, WorkerId};
use realm_engine_api::EngineCapabilities;
use realm_internal_api::{ApiError, ControlClient};
use realm_service::{AppContext, AppError, ListenError, listen};
use tokio::net::TcpListener;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::engine::{Launch, STOP_GRACE};
use crate::shard::{SEATS_PER_GAME, Shard};

#[derive(Debug, thiserror::Error)]
enum WorkerError {
    #[error(transparent)]
    Listen(#[from] ListenError),
    #[error("worker.engine_listen must be an IPv4 address with room for one port per GSID")]
    EngineListen,
    #[error("cannot reach control: {0}")]
    Control(#[from] ApiError),
    #[error("cannot find this program's folder for the bundled engine: {0}")]
    Executable(io::Error),
    #[error("the worker API failed: {0}")]
    Serve(io::Error),
}

struct Server {
    shard: Arc<Shard>,
    store: TcpListener,
    store_address: SocketAddr,
}

struct Worker {
    api: TcpListener,
    servers: Vec<Server>,
    launch: Option<Launch>,
    token: Arc<str>,
    url: String,
    capabilities: EngineCapabilities,
}

pub async fn run(context: AppContext) -> Result<(), AppError> {
    let worker = Worker::bind(
        &context.config,
        context.internal_token(),
        context.state_dir(),
    )
    .await?;
    worker.serve(context.shutdown).await?;
    Ok(())
}

async fn bind_internal(
    address: SocketAddr,
    setting: &'static str,
) -> Result<(TcpListener, SocketAddr), WorkerError> {
    let listener = listen(address, setting).await?;
    let bound = listener.local_addr().map_err(WorkerError::Serve)?;
    Ok((listener, bound))
}

/// The address of server number `index`, counting up from the configured port.
fn offset(base: SocketAddr, index: usize) -> Option<SocketAddr> {
    let port = base.port().checked_add(u16::try_from(index).ok()?)?;
    Some(SocketAddr::new(base.ip(), port))
}

impl Worker {
    async fn bind(
        config: &RealmConfig,
        token: &str,
        work_dir: &std::path::Path,
    ) -> Result<Self, WorkerError> {
        let worker = &config.worker;
        let slots = worker.games_per_engine().min(MAX_GAME_SLOTS);
        let soj_threshold = worker.soj_threshold.map(std::num::NonZeroU32::get);
        let executable = std::env::current_exe().map_err(WorkerError::Executable)?;
        let launch = match config.game_path(&executable) {
            None => {
                tracing::warn!("worker.game_dir is not set: no games are hosted");
                None
            }
            Some(game_dir) => Some(Launch {
                program: worker.engine_path(&executable),
                game_dir,
                work_dir: work_dir.to_owned(),
                game_slots: slots,
                soj_threshold,
                extra_args: worker.engine_args.clone(),
            }),
        };

        let control = ControlClient::new(&config.internal.control_url, token)?;
        let worker_id = WorkerId::new();
        let (api, _) = bind_internal(config.internal.worker_bind, "internal.worker_bind").await?;
        let mut servers = Vec::new();
        for (index, gsid) in worker.gsids().into_iter().enumerate() {
            let engine = match offset(worker.engine_listen, index) {
                Some(SocketAddr::V4(address)) if address.ip().is_unspecified() => {
                    SocketAddrV4::new(Ipv4Addr::LOCALHOST, address.port())
                }
                Some(SocketAddr::V4(address)) => address,
                _ => return Err(WorkerError::EngineListen),
            };
            let mut store_bind = worker.engine_store_bind;
            // Port 0 already gives every listener its own.
            if store_bind.port() != 0 {
                store_bind = offset(store_bind, index).ok_or(WorkerError::EngineListen)?;
            }
            if store_bind.ip().is_unspecified() {
                store_bind.set_ip(IpAddr::V4(Ipv4Addr::LOCALHOST));
            }
            let (store, store_address) =
                bind_internal(store_bind, "worker.engine_store_bind").await?;
            let shard = Shard::new(gsid, engine, control.clone(), worker_id);
            servers.push(Server {
                shard: Arc::new(shard),
                store,
                store_address,
            });
        }

        Ok(Self {
            api,
            servers,
            launch,
            token: token.into(),
            url: config.internal.worker_url.clone(),
            capabilities: capabilities(slots, soj_threshold.is_some()),
        })
    }

    async fn serve(self, shutdown: CancellationToken) -> Result<(), WorkerError> {
        let shards: Arc<[Arc<Shard>]> = self.servers.iter().map(|s| s.shard.clone()).collect();
        // Cancelled last: the stores and reports must work while the engines write final saves.
        let finished = CancellationToken::new();
        let connections = TaskTracker::new();
        let engines = TaskTracker::new();
        let reports = TaskTracker::new();
        for server in self.servers {
            let shard = server.shard;
            tokio::spawn(store::serve(
                server.store,
                shard.clone(),
                finished.clone(),
                connections.clone(),
            ));
            reports.spawn(api::report(
                shard.clone(),
                self.url.clone(),
                self.capabilities.clone(),
                finished.clone(),
            ));
            tokio::spawn(api::count_down(shard.clone(), shutdown.clone()));
            if let Some(launch) = &self.launch {
                engines.spawn(engine::supervise(
                    launch.clone(),
                    shard,
                    server.store_address,
                    shutdown.clone(),
                ));
            }
        }

        let router = api::router(shards.clone(), self.token);
        let served = axum::serve(self.api, router)
            .with_graceful_shutdown(shutdown.clone().cancelled_owned())
            .into_future();
        let stopping = async {
            shutdown.cancelled().await;
            for shard in shards.iter() {
                shard.stop_accepting();
            }
        };
        let (served, ()) = tokio::join!(served, stopping);

        engines.close();
        engines.wait().await;
        let deadline = Instant::now() + STOP_GRACE;
        finished.cancel();
        connections.close();
        if tokio::time::timeout_at(deadline, connections.wait())
            .await
            .is_err()
        {
            tracing::error!("stopped while a save was still waiting for control");
        }
        for shard in shards.iter() {
            // A save that is still waiting for control keeps its lease until it expires.
            if tokio::time::timeout_at(deadline, shard.engine_gone())
                .await
                .is_err()
            {
                tracing::warn!("a character still has an unfinished save");
            }
            shard.releases.close();
        }
        // A report still on its way must reach this run's control: after a restart the next one
        // listens on the same port and refuses this run's token.
        reports.close();
        if tokio::time::timeout_at(deadline, reports.wait())
            .await
            .is_err()
        {
            tracing::warn!("stopped while a report was still on its way");
        }
        for shard in shards.iter() {
            if tokio::time::timeout_at(deadline, shard.releases.wait())
                .await
                .is_err()
            {
                tracing::warn!("stopped before every character was released");
            }
        }
        served.map_err(WorkerError::Serve)
    }
}

/// What the pinned engine accepts according to its source; nothing here was tested with a client.
fn capabilities(slots: u32, dclone: bool) -> EngineCapabilities {
    let mut modes = std::collections::BTreeSet::new();
    for edition in [Edition::Classic, Edition::Expansion] {
        for progression in [Progression::Ladder, Progression::NonLadder] {
            for character_mode in [CharacterMode::Hardcore, CharacterMode::Softcore] {
                modes.insert(ModeCombination {
                    edition,
                    progression,
                    character_mode,
                });
            }
        }
    }
    EngineCapabilities {
        supported_modes: modes,
        supported_difficulties: Difficulty::ALL.iter().copied().collect(),
        max_concurrent_games: slots,
        max_players_per_game: SEATS_PER_GAME,
        dclone_activation: dclone,
        pandemonium_event: false,
    }
}
