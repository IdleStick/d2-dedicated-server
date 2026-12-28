//! The running games, held in memory: what the workers last reported, plus what is being created
//! or joined and no report shows yet.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use realm_domain::{CharacterId, Difficulty, GameId, Gsid, ModeCombination, WorkerId};
use realm_internal_api::{GameSpecification, GameSummary, HeldCharacter, Refusal, WorkerReport};
use tokio::time::Instant;

use crate::shutdown::{Scope, Shutdowns};

/// What one more game is expected to add to its engine's memory while its world is loading. The
/// load drills measured 86 to 89 MB per game with 4 players in each of 8 or 16 games. The engine
/// takes less since, but only games with one player were measured again, so this stays as a margin.
const GAME_MEMORY_ALLOWANCE: u64 = 90 * MEGABYTE;
pub(crate) const MEGABYTE: u64 = 1024 * 1024;

/// A worker is healthy while its report is younger than this. Creations and joins that no report
/// ever confirms are forgotten after the same time, and a new game's world is in its engine's
/// memory by then.
pub(crate) const REPORT_LIFETIME: Duration = Duration::from_secs(15);

struct Reported {
    report: WorkerReport,
    received: Instant,
}

struct Pending {
    gsid: Gsid,
    worker_id: WorkerId,
    url: String,
    game: GameSpecification,
    /// False while the worker has not answered: the name is taken but there is no game yet.
    hosted: bool,
    since: Instant,
}

/// A seat taken by a join that no report shows yet.
struct Seat {
    id: u64,
    game_id: GameId,
    character_id: CharacterId,
    /// Set once the lease exists, so that only a report of this very lease confirms the seat.
    fencing_token: Option<i64>,
    since: Instant,
}

/// One joinable game.
pub(crate) struct Game {
    pub(crate) gsid: Gsid,
    pub(crate) worker_id: WorkerId,
    pub(crate) url: String,
    pub(crate) spec: GameSpecification,
    pub(crate) characters: Vec<HeldCharacter>,
}

impl Game {
    pub(crate) fn summary(&self) -> GameSummary {
        GameSummary {
            game_id: self.spec.game_id,
            gsid: self.gsid,
            name: self.spec.name.clone(),
            description: self.spec.description.clone(),
            modes: self.spec.modes,
            difficulty: self.spec.difficulty,
            players: u8::try_from(self.characters.len()).unwrap_or(u8::MAX),
            max_players: self.spec.max_players,
            has_password: !self.spec.password.is_empty(),
        }
    }
}

/// Where a new game goes.
pub(crate) struct Placement {
    pub(crate) gsid: Gsid,
    pub(crate) worker_id: WorkerId,
    pub(crate) url: String,
    pub(crate) max_players: u8,
}

/// How the engines' memory stands against the limit.
pub(crate) struct GameMemory {
    /// `None` when no engine reports a value.
    pub(crate) used: Option<u64>,
    pub(crate) next_game_fits: bool,
}

/// The form in which game names are compared: they are unique regardless of case.
pub(crate) fn name_key(name: &str) -> String {
    name.to_lowercase()
}

pub(crate) struct Directory {
    memory_limit: u64,
    workers: HashMap<Gsid, Reported>,
    pending: HashMap<GameId, Pending>,
    /// When each new game was made. A report can show a game before its world takes memory.
    loading: HashMap<GameId, Instant>,
    seats: Vec<Seat>,
    next_seat: u64,
    /// Kept with the games: what is planned decides where a game may be opened.
    pub(crate) shutdowns: Shutdowns,
}

impl Directory {
    pub(crate) fn new(memory_limit_mb: u32) -> Self {
        Self {
            memory_limit: u64::from(memory_limit_mb) * MEGABYTE,
            workers: HashMap::new(),
            pending: HashMap::new(),
            loading: HashMap::new(),
            seats: Vec::new(),
            next_seat: 0,
            shutdowns: Shutdowns::default(),
        }
    }

    /// Counts what the reports show and an allowance for every game that may still be loading. The
    /// one place that decides whether another game fits.
    pub(crate) fn memory(&self, now: Instant) -> GameMemory {
        let used = self
            .healthy(now)
            .filter_map(|report| report.memory_bytes)
            .reduce(u64::saturating_add);
        let fresh = |since: &&Instant| now.duration_since(**since) < REPORT_LIFETIME;
        let loading = self.loading.values().filter(fresh).count();
        // One more for the game that is asked about.
        let added = GAME_MEMORY_ALLOWANCE.saturating_mul(loading as u64 + 1);
        GameMemory {
            used,
            next_game_fits: used.unwrap_or(0).saturating_add(added) <= self.memory_limit,
        }
    }

    fn healthy(&self, now: Instant) -> impl Iterator<Item = &WorkerReport> {
        self.workers
            .values()
            .filter(move |worker| now.duration_since(worker.received) < REPORT_LIFETIME)
            .map(|worker| &worker.report)
    }

    fn expire(&mut self, now: Instant) {
        let fresh = |since: Instant| now.duration_since(since) < REPORT_LIFETIME;
        self.pending.retain(|_, pending| fresh(pending.since));
        self.loading.retain(|_, since| fresh(*since));
        self.seats.retain(|seat| fresh(seat.since));
    }

    /// Whether the report of this GSID last came from another worker process, or none did.
    pub(crate) fn is_new_worker(&self, gsid: Gsid, worker_id: WorkerId) -> bool {
        self.workers
            .get(&gsid)
            .is_none_or(|worker| worker.report.worker_id != worker_id)
    }

    /// Takes over a report and returns the games it shows to have ended.
    pub(crate) fn apply(&mut self, report: WorkerReport, now: Instant) -> Vec<GameId> {
        for hosted in &report.games {
            let game_id = hosted.game.game_id;
            self.pending.remove(&game_id);
            self.seats.retain(|seat| {
                seat.game_id != game_id
                    || !hosted.characters.iter().any(|held| {
                        held.lease.character_id == seat.character_id
                            && Some(held.lease.fencing_token) == seat.fencing_token
                    })
            });
        }
        let running: BTreeSet<GameId> = report.games.iter().map(|g| g.game.game_id).collect();
        let previous = self.workers.insert(
            report.gsid,
            Reported {
                report,
                received: now,
            },
        );
        let ended: Vec<GameId> = previous
            .into_iter()
            .flat_map(|previous| previous.report.games)
            .map(|hosted| hosted.game.game_id)
            .filter(|id| !running.contains(id))
            .collect();
        for id in &ended {
            self.loading.remove(id);
        }
        ended
    }

    pub(crate) fn games(&self, now: Instant) -> Vec<Game> {
        let reported = self.healthy(now).flat_map(|report| {
            report.games.iter().map(|hosted| Game {
                gsid: report.gsid,
                worker_id: report.worker_id,
                url: report.url.clone(),
                spec: hosted.game.clone(),
                characters: hosted.characters.clone(),
            })
        });
        let created = self
            .pending
            .values()
            .filter(|p| p.hosted && now.duration_since(p.since) < REPORT_LIFETIME)
            .map(|p| Game {
                gsid: p.gsid,
                worker_id: p.worker_id,
                url: p.url.clone(),
                spec: p.game.clone(),
                characters: Vec::new(),
            });
        let mut games: Vec<Game> = reported.chain(created).collect();
        games.sort_by_key(|game| (game.spec.created_at, game.spec.game_id));
        games
    }

    /// The last report of every logical server, with its age and whether it still counts.
    pub(crate) fn reports(&self, now: Instant) -> BTreeMap<Gsid, (&WorkerReport, Duration, bool)> {
        self.workers
            .iter()
            .map(|(&gsid, worker)| {
                let age = now.duration_since(worker.received);
                (gsid, (&worker.report, age, age < REPORT_LIFETIME))
            })
            .collect()
    }

    /// The games a plan for `scope` ends.
    pub(crate) fn games_in(&self, scope: Scope, now: Instant) -> Vec<Game> {
        let mut games = self.games(now);
        if let Scope::Server(gsid) = scope {
            games.retain(|game| game.gsid == gsid);
        }
        games
    }

    /// The servers whose engines take games.
    pub(crate) fn taking_games(&self, now: Instant) -> Vec<Gsid> {
        self.healthy(now)
            .filter(|report| report.accepting_games)
            .map(|report| report.gsid)
            .collect()
    }

    pub(crate) fn game(&self, name: &str, now: Instant) -> Option<Game> {
        let key = name_key(name);
        self.games(now)
            .into_iter()
            .find(|game| name_key(&game.spec.name) == key)
    }

    fn name_taken(&self, name: &str, now: Instant) -> bool {
        let key = name_key(name);
        self.game(name, now).is_some()
            || self.pending.values().any(|p| name_key(&p.game.name) == key)
    }

    /// Every logical server has an engine of its own, so its games do not count for the others of
    /// the same worker.
    fn games_on(&self, report: &WorkerReport) -> usize {
        let pending = self.pending.values().filter(|p| p.gsid == report.gsid);
        report.games.len() + pending.count()
    }

    /// Takes the name for `game` and picks the least loaded logical server able to host it.
    pub(crate) fn reserve_game(
        &mut self,
        game: &GameSpecification,
        now: Instant,
    ) -> Result<Placement, Refusal> {
        self.expire(now);
        if self.name_taken(&game.name, now) {
            return Err(Refusal::GameNameTaken);
        }
        if !self.memory(now).next_game_fits {
            return Err(Refusal::NoCapacity);
        }
        let (modes, difficulty): (&ModeCombination, Difficulty) = (&game.modes, game.difficulty);
        let (_, report) = self
            .healthy(now)
            .filter(|r| r.accepting_games && r.capabilities.supports(modes, difficulty))
            .filter(|r| !self.shutdowns.closed(r.gsid, now))
            .map(|r| (self.games_on(r), r))
            .filter(|(used, r)| *used < r.capabilities.max_concurrent_games as usize)
            .min_by_key(|(used, r)| (*used, r.gsid))
            .ok_or(Refusal::NoCapacity)?;
        let placement = Placement {
            gsid: report.gsid,
            worker_id: report.worker_id,
            url: report.url.clone(),
            max_players: game
                .max_players
                .min(report.capabilities.max_players_per_game)
                .max(1),
        };
        self.loading.insert(game.game_id, now);
        let mut game = game.clone();
        game.max_players = placement.max_players;
        self.pending.insert(
            game.game_id,
            Pending {
                gsid: placement.gsid,
                worker_id: placement.worker_id,
                url: placement.url.clone(),
                game,
                hosted: false,
                since: now,
            },
        );
        Ok(placement)
    }

    /// The worker accepted the game. Nothing to do if its report came first.
    pub(crate) fn confirm_game(&mut self, game_id: GameId, now: Instant) {
        if let Some(pending) = self.pending.get_mut(&game_id) {
            pending.hosted = true;
            pending.since = now;
            self.loading.insert(game_id, now);
        }
    }

    pub(crate) fn drop_game(&mut self, game_id: GameId) {
        self.pending.remove(&game_id);
        self.loading.remove(&game_id);
    }

    /// Takes a seat for a join, so that two joins cannot both get the last one.
    pub(crate) fn reserve_seat(
        &mut self,
        name: &str,
        password: &str,
        character_id: CharacterId,
        now: Instant,
    ) -> Result<(Game, u64), Refusal> {
        self.expire(now);
        let game = self.game(name, now).ok_or(Refusal::UnknownGame)?;
        if game.spec.password != password {
            return Err(Refusal::WrongPassword);
        }
        let game_id = game.spec.game_id;
        let held: BTreeSet<CharacterId> = self
            .healthy(now)
            .flat_map(|report| &report.games)
            .filter(|hosted| hosted.game.game_id == game_id)
            .flat_map(|hosted| &hosted.characters)
            .map(|held| held.lease.character_id)
            .chain(
                self.seats
                    .iter()
                    .filter(|seat| seat.game_id == game_id)
                    .map(|seat| seat.character_id),
            )
            .collect();
        if held.len() >= usize::from(game.spec.max_players) {
            return Err(Refusal::GameFull);
        }
        self.next_seat += 1;
        self.seats.push(Seat {
            id: self.next_seat,
            game_id,
            character_id,
            fencing_token: None,
            since: now,
        });
        Ok((game, self.next_seat))
    }

    pub(crate) fn lease_seat(&mut self, id: u64, fencing_token: i64) {
        if let Some(seat) = self.seats.iter_mut().find(|seat| seat.id == id) {
            seat.fencing_token = Some(fencing_token);
        }
    }

    pub(crate) fn drop_seat(&mut self, id: u64) {
        self.seats.retain(|seat| seat.id != id);
    }
}

#[cfg(test)]
mod tests {
    use realm_domain::{CharacterMode, Edition, Progression};
    use realm_engine_api::{EngineCapabilities, EngineDescriptor};
    use realm_internal_api::{HeldCharacter, HostedGame, Lease, Player};

    use super::*;

    const MODES: ModeCombination = ModeCombination {
        edition: Edition::Expansion,
        progression: Progression::NonLadder,
        character_mode: CharacterMode::Softcore,
    };

    const PLENTY_MB: u32 = 1 << 20;

    fn game(name: &str) -> GameSpecification {
        GameSpecification {
            game_id: GameId::new(),
            name: name.to_owned(),
            password: String::new(),
            description: String::new(),
            modes: MODES,
            difficulty: Difficulty::Normal,
            max_players: 2,
            level_range: None,
            created_at: 0,
        }
    }

    fn report(gsid: i64, slots: u32, games: Vec<HostedGame>) -> WorkerReport {
        let mut capabilities = EngineCapabilities {
            max_concurrent_games: slots,
            max_players_per_game: 8,
            ..Default::default()
        };
        capabilities.supported_modes.insert(MODES);
        capabilities
            .supported_difficulties
            .insert(Difficulty::Normal);
        WorkerReport {
            worker_id: WorkerId::new(),
            gsid: Gsid::new(gsid).unwrap(),
            url: String::new(),
            engine: EngineDescriptor {
                name: String::new(),
                version: String::new(),
                client_version: String::new(),
                os: String::new(),
            },
            capabilities,
            accepting_games: true,
            games,
            memory_bytes: None,
            restarted: None,
        }
    }

    fn held(character_id: CharacterId, fencing_token: i64) -> HeldCharacter {
        HeldCharacter {
            lease: Lease {
                character_id,
                fencing_token,
            },
            player: Player {
                character_name: "Hero".to_owned(),
                class: 0,
                level: 1,
            },
            in_game: true,
        }
    }

    fn hosting(spec: &GameSpecification, characters: Vec<HeldCharacter>) -> HostedGame {
        HostedGame {
            game: spec.clone(),
            characters,
        }
    }

    #[test]
    fn places_games_on_the_least_loaded_capable_worker() {
        let now = Instant::now();
        let mut directory = Directory::new(PLENTY_MB);
        assert_eq!(
            directory.reserve_game(&game("a"), now).err(),
            Some(Refusal::NoCapacity)
        );
        directory.apply(report(1, 2, vec![hosting(&game("old"), Vec::new())]), now);
        directory.apply(report(2, 1, Vec::new()), now);

        let gsid = |d: &mut Directory, name| d.reserve_game(&game(name), now).map(|p| p.gsid.get());
        assert_eq!(gsid(&mut directory, "a"), Ok(2));
        assert_eq!(gsid(&mut directory, "A"), Err(Refusal::GameNameTaken));
        assert_eq!(gsid(&mut directory, "OLD"), Err(Refusal::GameNameTaken));
        assert_eq!(gsid(&mut directory, "b"), Ok(1));
        assert_eq!(gsid(&mut directory, "c"), Err(Refusal::NoCapacity));

        let mut hell = game("d");
        hell.difficulty = Difficulty::Hell;
        directory.apply(report(3, 8, Vec::new()), now);
        assert_eq!(
            directory.reserve_game(&hell, now).err(),
            Some(Refusal::NoCapacity)
        );
    }

    #[test]
    fn a_silent_worker_loses_its_games_until_it_reports_again() {
        let now = Instant::now();
        let mut directory = Directory::new(PLENTY_MB);
        let spec = game("a");
        let report = report(1, 8, vec![hosting(&spec, Vec::new())]);
        directory.apply(report.clone(), now);

        let later = now + REPORT_LIFETIME;
        assert!(directory.game("a", later).is_none());
        assert_eq!(
            directory.reserve_game(&game("b"), later).err(),
            Some(Refusal::NoCapacity)
        );
        directory.apply(report.clone(), later);
        assert!(directory.game("A", later).is_some());
        let mut empty = report;
        empty.games.clear();
        assert_eq!(directory.apply(empty, later), [spec.game_id]);
        assert!(directory.game("a", later).is_none());
    }

    #[test]
    fn seats_count_until_a_report_shows_the_character() {
        let now = Instant::now();
        let mut directory = Directory::new(PLENTY_MB);
        let spec = game("a");
        let worker = report(1, 8, vec![hosting(&spec, Vec::new())]);
        directory.apply(worker.clone(), now);
        let (first, second, third) = (CharacterId::new(), CharacterId::new(), CharacterId::new());

        let (_, seat) = directory.reserve_seat("a", "", first, now).unwrap();
        directory.reserve_seat("a", "", second, now).unwrap();
        let full = |d: &mut Directory| d.reserve_seat("a", "", third, now).err();
        assert_eq!(full(&mut directory), Some(Refusal::GameFull));

        directory.lease_seat(seat, 7);
        let mut shown = worker.clone();
        shown.games = vec![hosting(&spec, vec![held(first, 7)])];
        directory.apply(shown, now);
        assert_eq!(full(&mut directory), Some(Refusal::GameFull));
        // The first player left: only the unconfirmed seat remains.
        directory.apply(worker, now);
        assert_eq!(full(&mut directory), None);
    }

    #[test]
    fn no_game_is_opened_that_would_not_fit_in_memory() {
        let now = Instant::now();
        let mut directory = Directory::new(430);
        let spec = game("old");
        let mut full = report(1, 8, vec![hosting(&spec, Vec::new())]);
        full.memory_bytes = Some(200 * MEGABYTE);
        let mut other = report(2, 8, Vec::new());
        other.memory_bytes = Some(50 * MEGABYTE);
        directory.apply(full.clone(), now);
        directory.apply(other.clone(), now);

        // 250 used: two more games of 90 fill the limit of 430 exactly.
        let first = game("a");
        let placed = directory.reserve_game(&first, now).unwrap();
        let second = game("b");
        directory.reserve_game(&second, now).unwrap();
        assert_eq!(
            directory.reserve_game(&game("c"), now).err(),
            Some(Refusal::NoCapacity)
        );
        assert!(!directory.memory(now).next_game_fits);
        assert_eq!(placed.gsid.get(), 2);
        // A report that shows the first one early changes nothing: its world still has to load.
        other.games = vec![hosting(&first, Vec::new())];
        directory.apply(other.clone(), now);
        assert!(!directory.memory(now).next_game_fits);
        // Joining a running game is still possible.
        directory
            .reserve_seat("old", "", CharacterId::new(), now)
            .unwrap();

        directory.drop_game(second.game_id);
        assert!(directory.memory(now).next_game_fits);
        other.games.clear();
        directory.apply(other, now);
        full.memory_bytes = Some(300 * MEGABYTE);
        directory.apply(full, now);
        assert_eq!(
            directory.reserve_game(&game("d"), now).err(),
            Some(Refusal::NoCapacity)
        );
        assert_eq!(directory.games(now).len(), 1, "running games stay");
    }
}
