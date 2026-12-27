//! The operations of the control role, one per internal endpoint.

use std::num::NonZeroU32;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use realm_config::WorkerConfig;
use realm_domain::{
    AccountId, ActivationRule, CharacterEligibility, CharacterId, CharacterMode, DCloneProgress,
    Difficulty, Edition, EventPayload, GameEvent, GameId, GameRequirements, Gsid, JoinRejection,
    ModeCombination, PayloadVersion, Progression, check_join,
};
use realm_engine_api::{CharacterSave, GameSpec};
use realm_internal_api::{
    AdmitCharacter, ApiError, CommitSave, CreateGame, DCloneStatus, GameDetails, GameQuery,
    GameSpecification, GameSummary, HostGame, JoinGame, JoinGranted, Lease, LevelRange, Player,
    RedeemTicket, RedeemedTicket, Refusal, ReleaseCharacter, Route, SaveCommitted, SetGamePlayers,
    SetPlayers, ShutdownAction, SojSale, SyncConnections, SyncReply, SyncRole, WorkerClient,
    WorkerReport, WorkerReportAccepted, bearer_matches,
};
use realm_persistence::{
    BanRepository, Character, CharacterLeaseRepository, CharacterRepository,
    CharacterSaveRepository, CharacterSummary, CommittedSave, Conflict, FencingToken,
    GameRepository, GameServerRepository, IpBanRepository, NewGame, PersistenceError, PgStore,
    SaveCommit, StoredSave, Worker, WorkerRepository,
};
use realm_tickets::{IssueError, Ticket, TicketBook};
use time::OffsetDateTime;
use tokio::time::Instant;

use crate::directory::{Directory, Game, name_key};
use crate::presence::Presence;
use crate::shutdown::Scope;

/// Renewed by every worker report, so it only runs out when the worker is gone.
const LEASE_TTL: Duration = Duration::from_secs(60);
/// The client connects to the game right after the join reply.
const TICKET_TTL: Duration = Duration::from_secs(30);
/// The client's game screen offers no more.
const MAX_PLAYERS: u8 = 8;
const LOWEST_LEVEL: u8 = 1;
const HIGHEST_LEVEL: u8 = 99;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Failure {
    #[error("refused: {}", .0.as_str())]
    Refused(Refusal),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Ticket(#[from] IssueError),
}

impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<JoinRejection> for Failure {
    fn from(rejection: JoinRejection) -> Self {
        Self::Refused(match rejection {
            JoinRejection::EditionMismatch { .. }
            | JoinRejection::ProgressionMismatch { .. }
            | JoinRejection::CharacterModeMismatch { .. } => Refusal::ModeMismatch,
            JoinRejection::DifficultyLocked { .. } => Refusal::DifficultyLocked,
        })
    }
}

/// What a ticket stands for.
struct Admission {
    account_id: AccountId,
    character_id: CharacterId,
    character_name: String,
    class: u8,
    route: Route,
}

/// The owner's trigger; without one, sales are counted and nothing activates.
struct Threshold(Option<NonZeroU32>);

impl ActivationRule for Threshold {
    fn should_activate(&self, progress: &DCloneProgress) -> bool {
        self.0
            .is_some_and(|sales| progress.sales_since_activation >= u64::from(sales.get()))
    }
}

pub(crate) struct Control {
    pub(crate) store: PgStore,
    internal_token: String,
    threshold: Threshold,
    players_command: bool,
    directory: Mutex<Directory>,
    presence: Mutex<Presence>,
    tickets: TicketBook<Admission>,
}

impl Control {
    pub(crate) fn new(store: PgStore, internal_token: &str, worker: &WorkerConfig) -> Self {
        Self {
            store,
            internal_token: internal_token.to_owned(),
            threshold: Threshold(worker.soj_threshold),
            players_command: worker.players_command,
            directory: Mutex::new(Directory::new(worker.memory_limit_mb)),
            presence: Mutex::default(),
            tickets: TicketBook::default(),
        }
    }

    pub(crate) fn authorizes(&self, authorization: &[u8]) -> bool {
        bearer_matches(authorization, &self.internal_token)
    }

    // Every change to the directory is complete before the lock is released.
    pub(crate) fn directory(&self) -> MutexGuard<'_, Directory> {
        self.directory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    // Likewise complete before the lock is released.
    pub(crate) fn presence(&self) -> MutexGuard<'_, Presence> {
        self.presence.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) async fn sync(&self, request: SyncConnections) -> Result<SyncReply, Failure> {
        let banned = match request.connected.as_slice() {
            [] => Vec::new(),
            connected => {
                let connected: Vec<_> = connected
                    .iter()
                    .map(|c| (c.account_id, c.character_id, c.address))
                    .collect();
                self.store.banned_connections(&connected).await?
            }
        };
        let chat_moderators = match request.role {
            SyncRole::Realm if !request.connected.is_empty() => {
                Some(self.store.chat_moderators().await?)
            }
            _ => None,
        };
        let shutdown = match request.role {
            SyncRole::Realm => {
                let now = Instant::now();
                let directory = self.directory();
                let taking = directory.taking_games(now);
                directory.shutdowns.for_lobby(&taking, now)
            }
            SyncRole::Ingress => Vec::new(),
        };
        let reply = self.presence().report(request, &banned, Instant::now());
        Ok(SyncReply {
            chat_moderators,
            shutdown,
            ..reply
        })
    }

    /// Takes over which logical servers the owner stopped before this start.
    pub(crate) async fn load_stopped_servers(&self) -> Result<(), PersistenceError> {
        for gsid in self.store.stopped_game_servers().await? {
            self.directory().shutdowns.stopped_earlier(gsid);
        }
        Ok(())
    }

    /// The planned shutdowns whose time has come.
    pub(crate) fn due_shutdowns(&self, now: Instant) -> Vec<(Scope, ShutdownAction)> {
        let mut directory = self.directory();
        // Counted first: the plans are part of the directory.
        let games: Vec<Gsid> = directory.games(now).iter().map(|game| game.gsid).collect();
        directory.shutdowns.due(now, |scope| match scope {
            Scope::All => games.len(),
            Scope::Server(gsid) => games.iter().filter(|&&on| on == gsid).count(),
        })
    }

    /// Tells the lobby and the running ladder games about the season.
    pub(crate) fn announce_season(&self, line: &str) {
        let servers: Vec<Gsid> = {
            let directory = self.directory();
            directory.reports(Instant::now()).into_keys().collect()
        };
        let mut presence = self.presence();
        presence.announce(line.to_owned());
        presence.announce_in_ladder_games(line, &servers);
    }

    pub(crate) fn games(&self) -> Vec<GameSummary> {
        let games = self.directory().games(Instant::now());
        games.iter().map(Game::summary).collect()
    }

    pub(crate) async fn game_details(&self, query: GameQuery) -> Result<GameDetails, Failure> {
        let game = self
            .directory()
            .game(&query.name, Instant::now())
            .ok_or(Refusal::UnknownGame)?;
        let age = OffsetDateTime::now_utc().unix_timestamp() - game.spec.created_at;
        Ok(GameDetails {
            summary: game.summary(),
            level_range: game.spec.level_range,
            age_seconds: u32::try_from(age).unwrap_or(0),
            players: game.characters.into_iter().map(|c| c.player).collect(),
        })
    }

    pub(crate) async fn create_game(&self, request: CreateGame) -> Result<GameSummary, Failure> {
        let creator = self
            .store
            .find_character(request.creator)
            .await?
            .ok_or(Refusal::UnknownCharacter)?;
        check_character(&creator, request.modes, request.difficulty)?;
        // A game made now would hold the season that is ending; nobody could join it.
        if request.modes.progression == Progression::Ladder && self.store.season().await?.closed {
            return Err(Refusal::NoCapacity.into());
        }
        let level = creator.summary.level;
        let mut spec = GameSpecification {
            game_id: GameId::new(),
            name: request.name,
            password: request.password,
            description: request.description,
            modes: request.modes,
            difficulty: request.difficulty,
            max_players: request.max_players.min(MAX_PLAYERS),
            level_range: request.level_difference.map(|difference| LevelRange {
                lowest: level.saturating_sub(difference).max(LOWEST_LEVEL),
                highest: level.saturating_add(difference).min(HIGHEST_LEVEL),
            }),
            created_at: OffsetDateTime::now_utc().unix_timestamp(),
        };
        let placement = self.directory().reserve_game(&spec, Instant::now())?;
        spec.max_players = placement.max_players;

        let game_id = spec.game_id;
        if let Err(failure) = self
            .record_game(&spec, placement.gsid, placement.worker_id)
            .await
        {
            self.directory().drop_game(game_id);
            return Err(failure);
        }
        let host = HostGame {
            gsid: placement.gsid,
            game: spec.clone(),
        };
        if let Err(error) = host_on(&placement.url, &self.internal_token, &host).await {
            self.directory().drop_game(game_id);
            self.end_game(game_id).await?;
            return Err(worker_failure(error));
        }
        self.directory().confirm_game(game_id, Instant::now());
        let game = Game {
            gsid: placement.gsid,
            worker_id: placement.worker_id,
            url: placement.url,
            spec,
            characters: Vec::new(),
        };
        Ok(game.summary())
    }

    /// The row the leases of the game refer to.
    async fn record_game(
        &self,
        spec: &GameSpecification,
        gsid: Gsid,
        worker_id: realm_domain::WorkerId,
    ) -> Result<(), Failure> {
        let key = name_key(&spec.name);
        self.store.end_games_named(&key).await?;
        let game = NewGame {
            spec: GameSpec {
                game_id: spec.game_id,
                gsid,
                name: spec.name.clone(),
                modes: spec.modes,
                difficulty: spec.difficulty,
                max_players: spec.max_players,
            },
            worker_id,
            name_key: key,
        };
        match self.store.create_game(&game).await {
            Err(PersistenceError::Conflict(Conflict::OpenGameName)) => {
                Err(Refusal::GameNameTaken.into())
            }
            result => Ok(result?),
        }
    }

    async fn end_game(&self, id: GameId) -> Result<(), Failure> {
        match self.store.end_game(id).await {
            // Already ended, or from a database this one replaced.
            Err(PersistenceError::NotFound) => Ok(()),
            result => Ok(result?),
        }
    }

    pub(crate) async fn join_game(&self, request: JoinGame) -> Result<JoinGranted, Failure> {
        let (game, seat) = self.directory().reserve_seat(
            &request.name,
            &request.password,
            request.character_id,
            Instant::now(),
        )?;
        let joined = self.admit(&game, seat, &request).await;
        if joined.is_err() {
            self.directory().drop_seat(seat);
        }
        joined
    }

    async fn admit(
        &self,
        game: &Game,
        seat: u64,
        request: &JoinGame,
    ) -> Result<JoinGranted, Failure> {
        let character = self
            .store
            .find_character(request.character_id)
            .await?
            .filter(|character| character.account_id == request.account_id)
            .ok_or(Refusal::UnknownCharacter)?;
        // The client has no join result for a ban, so a banned character is not found.
        if self
            .store
            .is_banned(request.account_id, request.character_id)
            .await?
        {
            return Err(Refusal::UnknownCharacter.into());
        }
        check_character(&character, game.spec.modes, game.spec.difficulty)?;
        let level = character.summary.level;
        if let Some(range) = game.spec.level_range
            && !(range.lowest..=range.highest).contains(&level)
        {
            return Err(Refusal::LevelOutOfRange.into());
        }

        let lease = match self
            .store
            .acquire_lease(
                character.id,
                game.worker_id,
                Some(game.spec.game_id),
                LEASE_TTL,
            )
            .await
        {
            Err(PersistenceError::LeaseHeld) => return Err(Refusal::CharacterInUse.into()),
            Err(PersistenceError::NotFound) => return Err(Refusal::UnknownCharacter.into()),
            // A reset under way, or a game left from the season before.
            Err(PersistenceError::LadderClosed) => return Err(Refusal::NoCapacity.into()),
            result => result?,
        };
        self.directory().lease_seat(seat, lease.fencing_token.0);
        let granted = self.hand_over(game, &character, lease.fencing_token).await;
        if granted.is_err() {
            self.release(character.id, lease.fencing_token).await?;
        }
        granted
    }

    /// Sends the leased character to the worker and issues the ticket that leads to it.
    async fn hand_over(
        &self,
        game: &Game,
        character: &Character,
        token: FencingToken,
    ) -> Result<JoinGranted, Failure> {
        let stored = self.latest_save(character.id).await?;
        let admit = AdmitCharacter {
            gsid: game.gsid,
            game_id: game.spec.game_id,
            account_id: character.account_id,
            lease: Lease {
                character_id: character.id,
                fencing_token: token.0,
            },
            player: Player {
                character_name: character.name.clone(),
                class: character.class,
                level: character.summary.level,
            },
            save_version: stored.version,
            save: realm_internal_api::SaveBytes(stored.save.bytes),
        };
        let route = admit_to(&game.url, &self.internal_token, &admit)
            .await
            .map_err(worker_failure)?;
        let ticket = self.tickets.issue(
            Admission {
                account_id: character.account_id,
                character_id: character.id,
                character_name: character.name.clone(),
                class: character.class,
                route,
            },
            TICKET_TTL,
        )?;
        Ok(JoinGranted {
            token: ticket.token(),
            hash: ticket.hash(),
        })
    }

    async fn latest_save(&self, id: realm_domain::CharacterId) -> Result<StoredSave, Failure> {
        // Every character is stored together with its first save.
        Ok(self
            .store
            .latest_save(id)
            .await?
            .ok_or(PersistenceError::NotFound)?)
    }

    pub(crate) async fn set_players(&self, request: SetPlayers) -> Result<(), Failure> {
        if !self.players_command {
            return Err(Refusal::PlayersCommandOff.into());
        }
        let players = request
            .players
            .filter(|players| (1..=MAX_PLAYERS).contains(players))
            .ok_or(Refusal::InvalidPlayers)?;
        let playing = |game: &Game| {
            game.characters
                .iter()
                .any(|held| held.in_game && held.lease.character_id == request.character_id)
        };
        let game = self
            .directory()
            .games(Instant::now())
            .into_iter()
            .find(playing)
            .ok_or(Refusal::NotInGame)?;
        let set = SetGamePlayers {
            gsid: game.gsid,
            game_id: game.spec.game_id,
            players,
        };
        WorkerClient::new(&game.url, &self.internal_token)
            .map_err(worker_failure)?
            .set_players(&set)
            .await
            .map_err(worker_failure)
    }

    pub(crate) async fn redeem_ticket(
        &self,
        request: RedeemTicket,
    ) -> Result<RedeemedTicket, Failure> {
        let admission = Ticket::new(request.token, request.hash)
            .and_then(|ticket| self.tickets.redeem(ticket))
            .filter(|admission| {
                admission
                    .character_name
                    .eq_ignore_ascii_case(&request.character_name)
                    && admission.class == request.class
            })
            .ok_or(Refusal::InvalidTicket)?;
        // A ban can be newer than the ticket.
        let (account_id, character_id) = (admission.account_id, admission.character_id);
        if self.store.is_ip_banned(request.address).await?
            || self.store.is_banned(account_id, character_id).await?
        {
            return Err(Refusal::InvalidTicket.into());
        }
        Ok(RedeemedTicket {
            route: admission.route,
            account_id,
            character_id,
        })
    }

    pub(crate) async fn report_worker(
        &self,
        report: WorkerReport,
    ) -> Result<WorkerReportAccepted, Failure> {
        // Before the report counts: games and leases refer to these rows.
        if self
            .directory()
            .is_new_worker(report.gsid, report.worker_id)
        {
            self.register(&report).await?;
        }
        let mut lost_leases = Vec::new();
        for held in report.games.iter().flat_map(|game| &game.characters) {
            let lease = held.lease;
            let token = FencingToken(lease.fencing_token);
            match self
                .store
                .renew_lease(lease.character_id, token, LEASE_TTL)
                .await
            {
                Ok(_) => {}
                Err(PersistenceError::StaleFencingToken) => lost_leases.push(lease),
                Err(error) => return Err(error.into()),
            }
        }
        let gsid = report.gsid;
        let restarted = report.restarted;
        let ended = self.directory().apply(report, Instant::now());
        for id in ended {
            self.end_game(id).await?;
        }
        let dclone = self.dclone_status(gsid).await?;
        let (shutdown, stop, restart) = {
            let mut directory = self.directory();
            let now = Instant::now();
            if let Some(order) = restarted {
                directory.shutdowns.confirmed(gsid, order);
            }
            let shutdowns = &directory.shutdowns;
            (
                shutdowns.for_server(gsid, now),
                shutdowns.engine_off(gsid),
                shutdowns.order(gsid),
            )
        };
        Ok(WorkerReportAccepted {
            lost_leases,
            dclone,
            shutdown,
            stop,
            restart,
            ladder_notices: self.presence().take_game_notices(gsid),
        })
    }

    async fn register(&self, report: &WorkerReport) -> Result<(), Failure> {
        let gsid = report.gsid;
        if self.store.find_game_server(gsid).await?.is_none() {
            let name = default_server_name(gsid);
            ignore_existing(self.store.create_game_server(gsid, &name).await)?;
        }
        let worker = Worker {
            id: report.worker_id,
            engine: report.engine.clone(),
            capabilities: report.capabilities.clone(),
        };
        ignore_existing(self.store.register_worker(&worker).await)?;
        self.store.assign_gsid(report.worker_id, gsid).await?;
        self.store
            .end_games_of_other_workers(gsid, report.worker_id)
            .await?;
        Ok(())
    }

    async fn dclone_status(&self, gsid: Gsid) -> Result<DCloneStatus, Failure> {
        let progress = self.store.dclone_progress(gsid).await?;
        Ok(DCloneStatus {
            total_sales: progress.total_sales,
            activations: progress.activations,
        })
    }

    pub(crate) async fn commit_save(&self, request: CommitSave) -> Result<SaveCommitted, Failure> {
        let id = request.lease.character_id;
        let character = self
            .store
            .find_character(id)
            .await?
            .ok_or(Refusal::UnknownCharacter)?;
        let summary = summary_of(&character, &request.save.0)?;
        let save = CharacterSave {
            format: self.latest_save(id).await?.save.format,
            bytes: request.save.0,
        };
        let event = request.sale.map(sale_event);
        let token = FencingToken(request.lease.fencing_token);
        let commit = SaveCommit {
            character: id,
            expected_version: request.expected_version,
            token,
            save: &save,
            reason: request.reason,
            summary,
            sale: event.as_ref().map(|event| realm_persistence::SojSale {
                event,
                rule: &self.threshold,
            }),
        };
        let version = match self.store.commit_save(&commit).await {
            Ok(CommittedSave { version, .. }) => version,
            Err(
                error @ (PersistenceError::StaleFencingToken
                | PersistenceError::VersionConflict { .. }),
            ) => {
                // The worker repeats a commit whose reply it lost: answer as the first time.
                let newest = self.latest_save(id).await?;
                let repeated = newest.version == request.expected_version + 1
                    && newest.fencing_token == token
                    && newest.save.bytes == save.bytes;
                if !repeated {
                    tracing::warn!(character = %id, %error, "stale save refused");
                    return Err(Refusal::StaleSave.into());
                }
                newest.version
            }
            Err(error) => return Err(error.into()),
        };
        let dclone = match request.sale {
            Some(sale) => Some(self.dclone_status(sale.gsid).await?),
            None => None,
        };
        Ok(SaveCommitted { version, dclone })
    }

    pub(crate) async fn release_character(&self, request: ReleaseCharacter) -> Result<(), Failure> {
        let lease = request.lease;
        self.release(lease.character_id, FencingToken(lease.fencing_token))
            .await
    }

    async fn release(
        &self,
        id: realm_domain::CharacterId,
        token: FencingToken,
    ) -> Result<(), Failure> {
        match self.store.release_lease(id, token).await {
            // Already released or taken over: the caller holds nothing either way.
            Err(PersistenceError::StaleFencingToken) => Ok(()),
            result => Ok(result?),
        }
    }
}

fn check_character(
    character: &Character,
    modes: ModeCombination,
    difficulty: Difficulty,
) -> Result<(), Failure> {
    if character.summary.dead {
        return Err(Refusal::CharacterDead.into());
    }
    check_join(
        &CharacterEligibility {
            modes: character.modes,
            highest_unlocked_difficulty: character.summary.highest_difficulty,
        },
        &GameRequirements { modes, difficulty },
    )?;
    Ok(())
}

/// Reads the listing columns out of a save, after checking that it is this character's. The
/// ladder bit is ignored: the engine sets it in every multiplayer save.
pub(crate) fn summary_of(character: &Character, save: &[u8]) -> Result<CharacterSummary, Failure> {
    let refuse = |refusal: Refusal, problem: &str| {
        tracing::error!(character = %character.id, problem, "save refused");
        Failure::Refused(refusal)
    };
    let header = realm_save::inspect(save)
        .map_err(|error| refuse(Refusal::UnknownCharacter, &error.to_string()))?;
    if !header.name.eq_ignore_ascii_case(&character.name) || header.class != character.class {
        return Err(refuse(
            Refusal::UnknownCharacter,
            "it is another character's save",
        ));
    }
    let hardcore = character.modes.character_mode == CharacterMode::Hardcore;
    let expansion = character.modes.edition == Edition::Expansion;
    if header.status.hardcore() != hardcore || header.status.expansion() != expansion {
        return Err(refuse(Refusal::ModeMismatch, "its modes differ"));
    }
    Ok(CharacterSummary {
        level: header.level,
        highest_difficulty: header.status.highest_difficulty(),
        dead: header.status.dead(),
        appearance: header.appearance,
        // Only the ladder reads it: a save the realm cannot follow that far is still the
        // player's progress, so it is stored and the experience stays as it was.
        experience: realm_save::experience(save).unwrap_or_else(|error| {
            tracing::warn!(character = %character.id, %error, "experience unreadable");
            character.summary.experience
        }),
        title_progression: header.status.progression(),
    })
}

/// What a logical server is called until the owner names it.
pub(crate) fn default_server_name(gsid: Gsid) -> String {
    format!("GSID {gsid}")
}

fn sale_event(sale: SojSale) -> GameEvent {
    GameEvent {
        event_id: sale.event_id,
        occurred_at: OffsetDateTime::now_utc(),
        gsid: sale.gsid,
        game_id: sale.game_id,
        worker_id: sale.worker_id,
        payload_version: PayloadVersion::CURRENT,
        payload: EventPayload::SojSold {},
    }
}

async fn host_on(url: &str, token: &str, request: &HostGame) -> Result<(), ApiError> {
    WorkerClient::new(url, token)?.host_game(request).await
}

async fn admit_to(url: &str, token: &str, request: &AdmitCharacter) -> Result<Route, ApiError> {
    WorkerClient::new(url, token)?.admit(request).await
}

/// A worker that does not answer is, to the player, no capacity.
fn worker_failure(error: ApiError) -> Failure {
    match error {
        ApiError::Refused(refusal) => refusal.into(),
        ApiError::Unavailable(_) => {
            tracing::warn!(error = %realm_service::with_causes(&error), "worker did not answer");
            Refusal::NoCapacity.into()
        }
    }
}

/// Rows of workers and logical servers outlive restarts of control.
fn ignore_existing(result: Result<(), PersistenceError>) -> Result<(), PersistenceError> {
    match result {
        Err(PersistenceError::Conflict(Conflict::Worker | Conflict::GameServer)) => Ok(()),
        result => result,
    }
}
