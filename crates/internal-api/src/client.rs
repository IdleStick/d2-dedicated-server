use std::convert::Infallible;
use std::time::Duration;

use reqwest::{Client, RequestBuilder};
use serde::de::DeserializeOwned;
use tokio::time::{MissedTickBehavior, interval};

use crate::messages::*;
use crate::{REFUSED_STATUS, control_paths, worker_paths};

/// A client waits a few seconds for a join before it gives up, so a slow answer is a failure.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("refused: {}", .0.as_str())]
    Refused(Refusal),
    #[error("the internal service did not answer properly: {0}")]
    Unavailable(#[from] reqwest::Error),
}

#[derive(Clone)]
struct Endpoint {
    http: Client,
    url: String,
    token: String,
}

impl Endpoint {
    fn new(url: &str, token: &str) -> Result<Self, ApiError> {
        Ok(Self {
            // A proxy from the environment must never see internal traffic.
            http: Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .no_proxy()
                .build()?,
            url: url.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
        })
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Result<T, ApiError> {
        self.send(self.http.post(format!("{}{path}", self.url)).json(body))
            .await
    }

    async fn send<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, ApiError> {
        let response = request.bearer_auth(&self.token).send().await?;
        if response.status().as_u16() == REFUSED_STATUS {
            return Err(ApiError::Refused(response.json().await?));
        }
        Ok(response.error_for_status()?.json().await?)
    }
}

#[derive(Clone)]
pub struct ControlClient(Endpoint);

impl ControlClient {
    pub fn new(url: &str, token: &str) -> Result<Self, ApiError> {
        Endpoint::new(url, token).map(Self)
    }

    pub async fn games(&self) -> Result<Vec<GameSummary>, ApiError> {
        let url = format!("{}{}", self.0.url, control_paths::GAMES);
        self.0.send(self.0.http.get(url)).await
    }

    pub async fn create_game(&self, request: &CreateGame) -> Result<GameSummary, ApiError> {
        self.0.post(control_paths::GAMES, request).await
    }

    pub async fn game_details(&self, request: &GameQuery) -> Result<GameDetails, ApiError> {
        self.0.post(control_paths::GAME_DETAILS, request).await
    }

    pub async fn join_game(&self, request: &JoinGame) -> Result<JoinGranted, ApiError> {
        self.0.post(control_paths::JOIN, request).await
    }

    pub async fn set_players(&self, request: &SetPlayers) -> Result<(), ApiError> {
        self.0.post(control_paths::PLAYERS, request).await
    }

    pub async fn redeem_ticket(&self, request: &RedeemTicket) -> Result<RedeemedTicket, ApiError> {
        self.0.post(control_paths::REDEEM_TICKET, request).await
    }

    pub async fn sync(&self, request: &SyncConnections) -> Result<SyncReply, ApiError> {
        self.0.post(control_paths::SYNC, request).await
    }

    pub async fn report_worker(
        &self,
        request: &WorkerReport,
    ) -> Result<WorkerReportAccepted, ApiError> {
        self.0.post(control_paths::WORKER_REPORT, request).await
    }

    pub async fn commit_save(&self, request: &CommitSave) -> Result<SaveCommitted, ApiError> {
        self.0.post(control_paths::COMMIT_SAVE, request).await
    }

    pub async fn release_character(&self, request: &ReleaseCharacter) -> Result<(), ApiError> {
        self.0.post(control_paths::RELEASE_CHARACTER, request).await
    }
}

#[derive(Clone)]
pub struct WorkerClient(Endpoint);

impl WorkerClient {
    pub fn new(url: &str, token: &str) -> Result<Self, ApiError> {
        Endpoint::new(url, token).map(Self)
    }

    pub async fn host_game(&self, request: &HostGame) -> Result<(), ApiError> {
        self.0.post(worker_paths::HOST_GAME, request).await
    }

    pub async fn admit(&self, request: &AdmitCharacter) -> Result<Route, ApiError> {
        self.0.post(worker_paths::ADMIT, request).await
    }

    pub async fn set_players(&self, request: &SetGamePlayers) -> Result<(), ApiError> {
        self.0.post(worker_paths::PLAYERS, request).await
    }
}

/// Tells control who is connected every [`SYNC_INTERVAL`] and hands each answer to `answered`,
/// whose role closes what it names. An error must close nothing: control may be away for a moment.
/// Runs until dropped.
pub async fn report_connections(
    control: &ControlClient,
    role: SyncRole,
    connected: impl Fn() -> Vec<Connected> + Send,
    answered: impl Fn(Result<SyncReply, ApiError>) + Send,
) -> Infallible {
    let mut ticks = interval(SYNC_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let report = SyncConnections {
            role,
            connected: connected(),
        };
        answered(control.sync(&report).await);
    }
}
