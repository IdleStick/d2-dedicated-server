//! What the worker knows about one logical server and the engine that runs it.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddrV4;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use realm_domain::{AccountId, GameId, Gsid, Progression, WorkerId};
use realm_engine_api::SaveReason;
use realm_internal_api::{
    AdmitCharacter, ApiError, CommitSave, ControlClient, Countdown, GameSpecification,
    HeldCharacter, HostGame, HostedGame, Lease, Player, Refusal, ReleaseCharacter, Route,
    SaveBytes, SaveCommitted, SojSale, WorkerReportAccepted,
};
use tokio::sync::{Notify, RwLock, oneshot, watch};
use tokio::time::Instant;
use tokio_util::task::TaskTracker;
use uuid::Uuid;

use crate::ledger::Ledger;
use crate::wire::{self, Event, Reply};

/// The control client gives up after five seconds; answer before that.
const ENGINE_REPLY: Duration = Duration::from_secs(4);
/// The engine forgets an admitted character that has not connected after 60 seconds. The margin
/// covers the report of a character that connected at the last moment.
const ADMISSION_LIFETIME: Duration = Duration::from_secs(65);
/// How long an unreachable control is retried. The engine waits 90 seconds for a store reply.
const CONTROL_PATIENCE: Duration = Duration::from_secs(60);
const FIRST_RETRY: Duration = Duration::from_millis(250);
const LONGEST_RETRY: Duration = Duration::from_secs(4);
pub(crate) const SEATS_PER_GAME: u8 = 8;
const MAX_GAME_NAME: usize = 15;
const MAX_CHARACTER_NAME: usize = 15;

/// The account key and character name the engine knows a character by.
pub(crate) type CharacterKey = (String, String);

/// Twenty-two characters of the engine's account alphabet; a UUID in hex would be one too long.
pub(crate) fn account_key(account: AccountId) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(Uuid::from(account).as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Denial {
    #[error("refused: {}", .0.as_str())]
    Refused(Refusal),
    #[error("a name the game client cannot have sent")]
    InvalidName,
}

impl From<Refusal> for Denial {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

struct Held {
    lease: Lease,
    player: Player,
    engine_game: u16,
    in_game: bool,
    /// Control took the lease away: nothing of this character may be written any more.
    lost: bool,
    version: i64,
    save: Vec<u8>,
    last_sale: Option<u128>,
    admitted: Instant,
}

struct Pending {
    /// The game to record when a create succeeds.
    create: Option<GameSpecification>,
    reply: oneshot::Sender<Reply>,
}

/// What control wants of this server's engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EngineOrder {
    /// The owner stopped the server: no engine is to run.
    pub(crate) stop: bool,
    /// A number not seen before asks for a fresh engine.
    pub(crate) restart: Option<u64>,
}

#[derive(Default)]
struct State {
    /// The running engine has sent its heartbeat.
    ready: bool,
    /// The id of the running engine process.
    engine_process: Option<u32>,
    stopping: bool,
    /// The engine was asked to end and may still be saving.
    engine_closing: bool,
    /// The newest restart order carried out.
    restarted: Option<u64>,
    countdown: Countdown,
    next_seq: u32,
    queue: VecDeque<(u32, Vec<u8>)>,
    pending: HashMap<u32, Pending>,
    /// By the engine's game id.
    games: HashMap<u16, GameSpecification>,
    characters: HashMap<CharacterKey, Held>,
    ledger: Ledger,
}

impl State {
    fn send(
        &mut self,
        create: Option<GameSpecification>,
        packet: impl FnOnce(u32) -> Vec<u8>,
    ) -> (u32, oneshot::Receiver<Reply>) {
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        let (reply, answer) = oneshot::channel();
        self.pending.insert(seq, Pending { create, reply });
        self.queue.push_back((seq, packet(seq)));
        (seq, answer)
    }

    /// Puts a line into the chat of every game that matches. Nobody waits for the answer.
    fn say(&mut self, line: &str, games: impl Fn(&GameSpecification) -> bool) {
        let ids: Vec<u16> = self
            .games
            .iter()
            .filter(|(_, spec)| games(spec))
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            tracing::info!(game = %self.games[&id].name, line, "telling a game");
            self.send(None, |seq| wire::say(seq, id, line));
        }
    }

    fn engine_game(&self, game: GameId) -> Option<(u16, &GameSpecification)> {
        self.games
            .iter()
            .find(|(_, spec)| spec.game_id == game)
            .map(|(&id, spec)| (id, spec))
    }

    /// Forgets the characters that match and returns the leases to give back.
    fn drop_characters(&mut self, gone: impl Fn(&CharacterKey, &Held) -> bool) -> Vec<Lease> {
        self.characters
            .extract_if(|key, held| gone(key, held))
            .filter(|(_, held)| !held.lost)
            .map(|(_, held)| held.lease)
            .collect()
    }
}

/// How a save of the engine ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveAnswer {
    Stored(i64),
    Stale,
    Failed,
}

pub(crate) struct SaveRequest {
    pub(crate) key: CharacterKey,
    pub(crate) expected: i64,
    pub(crate) original: Vec<u8>,
    pub(crate) snapshot: Vec<u8>,
    pub(crate) sale: Option<u128>,
}

pub(crate) struct Shard {
    pub(crate) gsid: Gsid,
    pub(crate) worker_id: WorkerId,
    /// Where the engine of this server takes game connections.
    pub(crate) engine_address: SocketAddrV4,
    pub(crate) control: ControlClient,
    /// True once control told where the Stone of Jordan count stands.
    pub(crate) seeded: watch::Sender<bool>,
    /// Something changed that control should hear about now.
    pub(crate) changed: Notify,
    pub(crate) orders: watch::Sender<EngineOrder>,
    pub(crate) releases: TaskTracker,
    /// Held while a save is being committed, so that its lease is not given back under it.
    saving: RwLock<()>,
    state: Mutex<State>,
}

impl Shard {
    pub(crate) fn new(
        gsid: Gsid,
        engine_address: SocketAddrV4,
        control: ControlClient,
        worker_id: WorkerId,
    ) -> Self {
        Self {
            gsid,
            worker_id,
            engine_address,
            control,
            seeded: watch::Sender::new(false),
            changed: Notify::new(),
            orders: watch::Sender::default(),
            releases: TaskTracker::new(),
            saving: RwLock::default(),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // No code panics while holding the lock, and refusing all further work would be worse
        // than continuing.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn accepting_in(&self, state: &State) -> bool {
        state.ready && !state.stopping && !state.engine_closing && *self.seeded.borrow()
    }

    pub(crate) async fn host(&self, request: HostGame) -> Result<(), Denial> {
        let game = request.game;
        let name = game.name.as_bytes();
        if !(1..=MAX_GAME_NAME).contains(&name.len())
            || !name.iter().all(|byte| (b' '..=b'~').contains(byte))
        {
            return Err(Denial::InvalidName);
        }
        let (seq, answer) = {
            let mut state = self.state();
            if !self.accepting_in(&state) {
                return Err(Refusal::NoCapacity.into());
            }
            if state.engine_game(game.game_id).is_some() {
                return Ok(());
            }
            let mut known = state
                .games
                .values()
                .chain(state.pending.values().filter_map(|p| p.create.as_ref()));
            if known.any(|other| other.name.eq_ignore_ascii_case(&game.name)) {
                return Err(Refusal::GameNameTaken.into());
            }
            state.send(Some(game.clone()), |seq| {
                wire::create_game(seq, &game.name, game.modes, game.difficulty)
            })
        };
        match self.answer(seq, answer).await {
            Some(reply) if reply.result == 0 => Ok(()),
            _ => Err(Refusal::NoCapacity.into()),
        }
    }

    pub(crate) async fn admit(&self, request: AdmitCharacter) -> Result<Route, Denial> {
        let name = &request.player.character_name;
        if !(1..=MAX_CHARACTER_NAME).contains(&name.len())
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return Err(Denial::InvalidName);
        }
        let key = (account_key(request.account_id), name.clone());
        let lease = request.lease;
        let (engine_game, seq, answer) = {
            let mut state = self.state();
            if !self.accepting_in(&state) {
                return Err(Refusal::NoCapacity.into());
            }
            let Some((engine_game, game)) = state.engine_game(request.game_id) else {
                return Err(Refusal::UnknownGame.into());
            };
            let max_players = game.max_players.min(SEATS_PER_GAME);
            if state.characters.get(&key).is_some_and(|held| held.in_game) {
                return Err(Refusal::CharacterInUse.into());
            }
            let others = state
                .characters
                .iter()
                .filter(|(other, held)| held.engine_game == engine_game && **other != key)
                .count();
            if others >= usize::from(max_players) {
                return Err(Refusal::GameFull.into());
            }
            // Before the request: the engine loads the save while it handles the join.
            state.characters.insert(
                key.clone(),
                Held {
                    lease,
                    player: request.player,
                    engine_game,
                    in_game: false,
                    lost: false,
                    version: request.save_version,
                    save: request.save.0,
                    last_sale: None,
                    admitted: Instant::now(),
                },
            );
            let (seq, answer) = state.send(None, |seq| {
                wire::join_game(seq, engine_game, &key.0, &key.1)
            });
            (engine_game, seq, answer)
        };
        match self.answer(seq, answer).await {
            Some(reply) if reply.result == 0 => {
                self.changed.notify_one();
                Ok(Route {
                    engine_address: self.engine_address,
                    // The engine's own ticket: the game id, and no hash.
                    engine_token: engine_game,
                    engine_hash: 0,
                })
            }
            _ => {
                // The caller keeps the lease of a refused admission and gives it back itself.
                let mut state = self.state();
                if state.characters.get(&key).is_some_and(|h| h.lease == lease) {
                    state.characters.remove(&key);
                }
                Err(Refusal::NoCapacity.into())
            }
        }
    }

    pub(crate) async fn set_players(&self, game: GameId, players: u8) -> Result<(), Denial> {
        let (seq, answer) = {
            let mut state = self.state();
            let Some((engine_game, _)) = state.engine_game(game) else {
                return Err(Refusal::UnknownGame.into());
            };
            state.send(None, |seq| wire::set_players(seq, engine_game, players))
        };
        match self.answer(seq, answer).await {
            Some(reply) if reply.result == 0 => Ok(()),
            // The engine refuses only a game it no longer has.
            Some(_) => Err(Refusal::UnknownGame.into()),
            None => Err(Refusal::NoCapacity.into()),
        }
    }

    async fn answer(&self, seq: u32, mut answer: oneshot::Receiver<Reply>) -> Option<Reply> {
        if let Ok(reply) = tokio::time::timeout(ENGINE_REPLY, &mut answer).await {
            return reply.ok();
        }
        let mut state = self.state();
        state.queue.retain(|(queued, _)| *queued != seq);
        // Gone already: the reply arrived between the timeout and the lock.
        match state.pending.remove(&seq) {
            Some(_) => None,
            None => answer.try_recv().ok(),
        }
    }

    pub(crate) fn next_request(&self) -> Option<Vec<u8>> {
        self.state().queue.pop_front().map(|(_, packet)| packet)
    }

    pub(crate) fn engine_started(&self, process: Option<u32>) {
        self.state().engine_process = process;
    }

    pub(crate) fn engine_process(&self) -> Option<u32> {
        self.state().engine_process
    }

    pub(crate) fn heartbeat(&self) {
        let mut state = self.state();
        if !state.ready {
            state.ready = true;
            tracing::info!(gsid = %self.gsid, "game engine is ready");
            self.changed.notify_one();
        }
    }

    pub(crate) fn reply(&self, reply: Reply) {
        let mut state = self.state();
        let Some(pending) = state.pending.remove(&reply.seq) else {
            return;
        };
        // Recorded here so that no later event of the engine can arrive before the game exists.
        if let Some(spec) = pending.create
            && reply.result == 0
        {
            state.games.insert(reply.game, spec);
            self.changed.notify_one();
        }
        // The requester may have given up.
        let _ = pending.reply.send(reply);
    }

    pub(crate) fn event(&self, event: Event) {
        let mut state = self.state();
        let leases = match event {
            Event::Present {
                game,
                account,
                character,
                level,
            } => {
                if let Some(held) = state.characters.get_mut(&(account, character))
                    && held.engine_game == game
                {
                    held.in_game = true;
                    held.player.level = level;
                }
                Vec::new()
            }
            // The engine saves before it reports a leave, so the last save is done.
            Event::Left {
                game,
                account,
                character,
            } => {
                let key = (account, character);
                state.drop_characters(|other, held| held.engine_game == game && *other == key)
            }
            Event::Closed { game } => {
                state.games.remove(&game);
                state.drop_characters(|_, held| held.engine_game == game)
            }
            Event::Population => return,
        };
        drop(state);
        self.release(leases);
        self.changed.notify_one();
    }

    /// The character as the engine loads it: version and save.
    pub(crate) fn load(&self, key: &CharacterKey) -> Option<(i64, Vec<u8>)> {
        let state = self.state();
        let held = state.characters.get(key).filter(|held| !held.lost)?;
        Some((held.version, held.save.clone()))
    }

    /// Answers only after control committed, so that the engine never believes in a save that
    /// does not exist.
    pub(crate) async fn save(&self, request: SaveRequest) -> SaveAnswer {
        let _saving = self.saving.read().await;
        let (commit, next) = {
            let state = self.state();
            let Some(held) = state.characters.get(&request.key).filter(|held| !held.lost) else {
                return SaveAnswer::Stale;
            };
            let Some(next) = request.expected.checked_add(1) else {
                return SaveAnswer::Stale;
            };
            // A sale repeated because its answer was lost.
            if request.sale.is_some()
                && held.last_sale == request.sale
                && held.version == next
                && held.save == request.snapshot
            {
                return SaveAnswer::Stored(next);
            }
            if held.version != request.expected || held.save != request.original {
                return SaveAnswer::Stale;
            }
            let sale = match request.sale {
                None => None,
                Some(id) => {
                    let Some(game) = state.games.get(&held.engine_game) else {
                        return SaveAnswer::Stale;
                    };
                    Some(SojSale {
                        event_id: Uuid::from_u128(id).into(),
                        gsid: self.gsid,
                        game_id: game.game_id,
                        worker_id: self.worker_id,
                    })
                }
            };
            let reason = if state.stopping {
                SaveReason::Shutdown
            } else {
                SaveReason::Checkpoint
            };
            let commit = CommitSave {
                lease: held.lease,
                expected_version: request.expected,
                save: SaveBytes(request.snapshot),
                reason,
                sale,
            };
            (commit, next)
        };
        let committed: SaveCommitted = match patiently(|| self.control.commit_save(&commit)).await {
            Ok(committed) if committed.version == next => committed,
            Ok(committed) => {
                tracing::error!(
                    gsid = %self.gsid,
                    expected = next,
                    got = committed.version,
                    "control numbered a save unexpectedly"
                );
                return SaveAnswer::Failed;
            }
            Err(ApiError::Refused(Refusal::StaleSave)) => return SaveAnswer::Stale,
            Err(error) => {
                tracing::error!(
                    gsid = %self.gsid,
                    character = %request.key.1,
                    %error,
                    "a character save could not be committed and is lost"
                );
                return SaveAnswer::Failed;
            }
        };
        let mut state = self.state();
        if let Some(status) = committed.dclone {
            state.ledger.observe(status);
        }
        if let Some(held) = state.characters.get_mut(&request.key)
            && held.lease == commit.lease
        {
            held.version = next;
            held.save = commit.save.0;
            held.last_sale = request.sale.or(held.last_sale);
        }
        SaveAnswer::Stored(next)
    }

    pub(crate) fn sale_head(&self) -> Option<(u64, u64)> {
        self.state().ledger.head()
    }

    pub(crate) fn walks_at(&self, sale: u64) -> Option<u64> {
        self.state().ledger.walks_at(sale)
    }

    /// The games for a report, and whether new ones are welcome.
    pub(crate) fn snapshot(&self) -> (bool, Vec<HostedGame>) {
        let state = self.state();
        let games = state
            .games
            .iter()
            .map(|(&id, spec)| HostedGame {
                game: spec.clone(),
                characters: state
                    .characters
                    .values()
                    .filter(|held| held.engine_game == id && !held.lost)
                    .map(|held| HeldCharacter {
                        lease: held.lease,
                        player: held.player.clone(),
                        in_game: held.in_game,
                    })
                    .collect(),
            })
            .collect();
        (self.accepting_in(&state), games)
    }

    pub(crate) fn report_accepted(&self, accepted: &WorkerReportAccepted) {
        let lost = &accepted.lost_leases;
        let mut state = self.state();
        state.ledger.observe(accepted.dclone);
        state.countdown.heard(&accepted.shutdown, Instant::now());
        for line in &accepted.ladder_notices {
            state.say(line, |game| game.modes.progression == Progression::Ladder);
        }
        for held in state.characters.values_mut() {
            // By token too: the character may hold a newer lease than the report named.
            if lost.contains(&held.lease) && !held.lost {
                held.lost = true;
                tracing::warn!(gsid = %self.gsid, character = %held.player.character_name,
                    "lost the lease of a character; its saves are refused from now on");
            }
        }
        drop(state);
        // Before the engine may start for the first time: a stopped server starts none.
        let order = EngineOrder {
            stop: accepted.stop,
            restart: accepted.restart,
        };
        self.orders
            .send_if_modified(|held| std::mem::replace(held, order) != order);
        self.seeded
            .send_if_modified(|seeded| !std::mem::replace(seeded, true));
    }

    /// Drops admissions whose client never connected.
    pub(crate) fn expire_admissions(&self) {
        let leases = self.state().drop_characters(|_, held| {
            !held.in_game && held.admitted.elapsed() >= ADMISSION_LIFETIME
        });
        self.release(leases);
    }

    /// Says the warnings that are due in every game.
    pub(crate) fn count_down(&self) {
        let mut state = self.state();
        for line in state.countdown.due(Instant::now()) {
            state.say(&line, |_| true);
        }
    }

    /// Whether a shutdown is being counted down.
    pub(crate) fn planned(&self) -> bool {
        self.state().countdown.planned()
    }

    /// The newest restart order carried out, for the reports.
    pub(crate) fn restarted(&self) -> Option<u64> {
        self.state().restarted
    }

    /// The engine that ran when `order` came is gone.
    pub(crate) fn carried_out(&self, order: u64) {
        self.state().restarted = Some(order);
        self.changed.notify_one();
    }

    /// The engine is about to be asked to end: nothing new goes to it.
    pub(crate) fn engine_closing(&self) {
        self.state().engine_closing = true;
        self.changed.notify_one();
    }

    pub(crate) fn stop_accepting(&self) {
        self.state().stopping = true;
        self.changed.notify_one();
    }

    /// The engine is gone, and with it every game and player.
    pub(crate) async fn engine_gone(&self) {
        let _all_saved = self.saving.write().await;
        let leases = {
            let mut state = self.state();
            state.ready = false;
            state.engine_closing = false;
            state.engine_process = None;
            state.queue.clear();
            state.pending.clear();
            state.games.clear();
            state.drop_characters(|_, _| true)
        };
        self.release(leases);
        self.changed.notify_one();
    }

    fn release(&self, leases: Vec<Lease>) {
        for lease in leases {
            let control = self.control.clone();
            self.releases.spawn(async move {
                let request = ReleaseCharacter { lease };
                if let Err(error) = patiently(|| control.release_character(&request)).await {
                    tracing::warn!(character = %lease.character_id, %error,
                        "could not release a character; its lease has to expire");
                }
            });
        }
    }
}

/// Repeats a request while control cannot be reached. Only for requests control may get twice.
async fn patiently<T, F>(mut request: impl FnMut() -> F) -> Result<T, ApiError>
where
    F: Future<Output = Result<T, ApiError>>,
{
    let deadline = Instant::now() + CONTROL_PATIENCE;
    let mut delay = FIRST_RETRY;
    loop {
        match request().await {
            Err(ApiError::Unavailable(error)) if Instant::now() + delay < deadline => {
                tracing::warn!(%error, "control is not answering, trying again");
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(LONGEST_RETRY);
            }
            result => return result,
        }
    }
}
