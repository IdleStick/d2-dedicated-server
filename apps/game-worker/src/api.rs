//! The worker's side of the internal API: the endpoints control calls, and the reports to it.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use realm_domain::Gsid;
use realm_engine_api::{EngineCapabilities, EngineDescriptor};
use realm_internal_api::{
    AdmitCharacter, COUNTDOWN_TICK, HostGame, REFUSED_STATUS, Refusal, Route, SYNC_INTERVAL,
    SetGamePlayers, WorkerReport, bearer_matches, worker_paths,
};
use realm_platform::memory;
use tokio_util::sync::CancellationToken;

use crate::shard::{Denial, Shard};

const REPORT_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Api {
    shards: Arc<[Arc<Shard>]>,
    token: Arc<str>,
}

impl Api {
    fn shard(&self, gsid: Gsid) -> Result<&Shard, Failure> {
        self.shards
            .iter()
            .find(|shard| shard.gsid == gsid)
            .map(Arc::as_ref)
            .ok_or(Failure(Refusal::NoCapacity.into()))
    }
}

struct Failure(Denial);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self.0 {
            Denial::Refused(refusal) => match StatusCode::from_u16(REFUSED_STATUS) {
                Ok(status) => (status, Json(refusal)).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            },
            Denial::InvalidName => StatusCode::BAD_REQUEST.into_response(),
        }
    }
}

pub(crate) fn router(shards: Arc<[Arc<Shard>]>, token: Arc<str>) -> Router {
    let api = Api { shards, token };
    Router::new()
        .route(worker_paths::HOST_GAME, post(host_game))
        .route(worker_paths::ADMIT, post(admit))
        .route(worker_paths::PLAYERS, post(set_players))
        .layer(middleware::from_fn_with_state(api.clone(), authorize))
        .with_state(api)
}

async fn authorize(State(api): State<Api>, request: Request, next: Next) -> Response {
    let authorized = request
        .headers()
        .get(header::AUTHORIZATION)
        .is_some_and(|value| bearer_matches(value.as_bytes(), &api.token));
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

async fn host_game(
    State(api): State<Api>,
    Json(request): Json<HostGame>,
) -> Result<Json<()>, Failure> {
    let shard = api.shard(request.gsid)?;
    shard.host(request).await.map(Json).map_err(Failure)
}

async fn admit(
    State(api): State<Api>,
    Json(request): Json<AdmitCharacter>,
) -> Result<Json<Route>, Failure> {
    let shard = api.shard(request.gsid)?;
    shard.admit(request).await.map(Json).map_err(Failure)
}

async fn set_players(
    State(api): State<Api>,
    Json(request): Json<SetGamePlayers>,
) -> Result<Json<()>, Failure> {
    let shard = api.shard(request.gsid)?;
    let set = shard.set_players(request.game_id, request.players).await;
    set.map(Json).map_err(Failure)
}

/// Says the shutdown warnings in one server's games on time, until stopped.
pub(crate) async fn count_down(shard: Arc<Shard>, stop: CancellationToken) {
    let mut ticks = tokio::time::interval(COUNTDOWN_TICK);
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            _ = ticks.tick() => shard.count_down(),
        }
    }
}

/// Reports one server at a fixed interval and after every change, until stopped.
pub(crate) async fn report(
    shard: Arc<Shard>,
    url: String,
    capabilities: EngineCapabilities,
    stop: CancellationToken,
) {
    let engine = EngineDescriptor {
        name: "d2-server".to_owned(),
        // The only commit whose store protocol the worker speaks.
        version: "42cb37c".to_owned(),
        client_version: "1.14d".to_owned(),
        os: std::env::consts::OS.to_owned(),
    };
    let mut interval = tokio::time::interval(REPORT_INTERVAL);
    let mut reachable = true;
    let mut measurable = true;
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            _ = interval.tick() => {}
            () = shard.changed.notified() => {}
            // A cancellation must be heard of soon.
            () = tokio::time::sleep(SYNC_INTERVAL), if shard.planned() => {}
        }
        shard.expire_admissions();
        let (accepting_games, games) = shard.snapshot();
        let memory_bytes = shard.engine_process().and_then(|process| {
            let bytes = memory::of_process(process);
            if bytes.is_none() && std::mem::replace(&mut measurable, false) {
                tracing::warn!(gsid = %shard.gsid,
                    "cannot read the engine's memory: the memory limit for games does not count it");
            }
            bytes
        });
        let report = WorkerReport {
            worker_id: shard.worker_id,
            gsid: shard.gsid,
            url: url.clone(),
            engine: engine.clone(),
            capabilities: capabilities.clone(),
            accepting_games,
            games,
            memory_bytes,
            restarted: shard.restarted(),
        };
        match shard.control.report_worker(&report).await {
            Ok(accepted) => {
                reachable = true;
                shard.report_accepted(&accepted);
            }
            Err(error) => {
                if std::mem::replace(&mut reachable, false) {
                    tracing::warn!(gsid = %shard.gsid, %error, "cannot report to control");
                }
            }
        }
    }
}
