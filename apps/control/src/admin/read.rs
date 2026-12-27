//! Everything the pages show. Live facts come from the directory and the sync reports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use realm_domain::{AccountId, CharacterId, Difficulty, GameId, Gsid, ModeCombination};
use realm_internal_api::ShutdownAction;
use realm_persistence::{AccountRepository, Page};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::time::Instant;
use uuid::Uuid;

use super::shutdown::Timing;
use super::{Admin, Failure, path_id, problems};
use crate::directory::MEGABYTE;
use crate::shutdown::{Scope, When};

const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 100;

pub(super) fn rfc3339(moment: OffsetDateTime) -> Result<String, Failure> {
    moment.format(&Rfc3339).map_err(Failure::unavailable)
}

/// Which page of which entries.
#[derive(Deserialize)]
pub(super) struct Listing {
    #[serde(default)]
    search: String,
    #[serde(default)]
    active: Option<String>,
    after: Option<String>,
    limit: Option<String>,
    account: Option<String>,
}

impl Listing {
    fn limit(&self) -> Result<u32, Failure> {
        let Some(limit) = &self.limit else {
            return Ok(DEFAULT_LIMIT);
        };
        limit
            .parse()
            .ok()
            .filter(|limit| (1..=MAX_LIMIT).contains(limit))
            .ok_or(Failure::Invalid(Some("limit")))
    }

    /// The account a list is narrowed to.
    fn account(&self) -> Result<Option<Uuid>, Failure> {
        self.account
            .as_deref()
            .map(|id| id.parse().map_err(|_| Failure::Invalid(Some("account"))))
            .transpose()
    }

    /// The `after` of an id-ordered list.
    fn after_id<T: std::str::FromStr>(&self) -> Result<Option<T>, Failure> {
        self.after
            .as_deref()
            .map(|after| after.parse().map_err(|_| Failure::Invalid(Some("after"))))
            .transpose()
    }
}

/// The games that characters are in or expected in.
fn games_of(admin: &Admin) -> HashMap<CharacterId, String> {
    let games = admin.control.directory().games(Instant::now());
    games
        .into_iter()
        .flat_map(|game| {
            let name = game.spec.name;
            game.characters
                .into_iter()
                .map(move |held| (held.lease.character_id, name.clone()))
        })
        .collect()
}

fn id_of(entry: &Value) -> Option<Uuid> {
    entry["id"].as_str()?.parse().ok()
}

fn mark_characters<'a>(admin: &Admin, characters: impl IntoIterator<Item = &'a mut Value>) {
    let games = games_of(admin);
    for character in characters {
        if let Some(game) = id_of(character).and_then(|id| games.get(&id.into())) {
            character["in_game"] = game.as_str().into();
        }
    }
}

fn mark_accounts<'a>(admin: &Admin, accounts: impl IntoIterator<Item = &'a mut Value>) {
    let online = admin.control.presence().online(Instant::now());
    for account in accounts {
        let connected = id_of(account).is_some_and(|id| online.contains(&AccountId::from(id)));
        account["online"] = connected.into();
    }
}

pub(super) async fn accounts(
    State(admin): State<Arc<Admin>>,
    Query(listing): Query<Listing>,
) -> Result<Json<Page>, Failure> {
    let after = listing.after.as_deref().unwrap_or_default();
    let mut page = admin
        .control
        .store
        .account_page(&listing.search, after, listing.limit()?)
        .await?;
    mark_accounts(&admin, &mut page.items);
    Ok(Json(page))
}

pub(super) async fn account(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, Failure> {
    account_details(&admin, path_id(&id)?).await
}

/// The account of exactly that name, regardless of case.
pub(super) async fn account_by_name(
    State(admin): State<Arc<Admin>>,
    Path(name): Path<String>,
) -> Result<Json<Value>, Failure> {
    let found = admin
        .control
        .store
        .find_account(&name.to_ascii_lowercase())
        .await?;
    account_details(&admin, found.ok_or(Failure::NotFound)?.id.into()).await
}

async fn account_details(admin: &Admin, id: Uuid) -> Result<Json<Value>, Failure> {
    let found = admin.control.store.account_details(id).await?;
    let mut account = found.ok_or(Failure::NotFound)?;
    mark_accounts(admin, [&mut account]);
    if let Some(characters) = account["character_list"].as_array_mut() {
        mark_characters(admin, characters);
    }
    Ok(Json(account))
}

pub(super) async fn characters(
    State(admin): State<Arc<Admin>>,
    Query(listing): Query<Listing>,
) -> Result<Json<Page>, Failure> {
    let after = listing.after.as_deref().unwrap_or_default();
    let mut page = admin
        .control
        .store
        .character_page(&listing.search, after, listing.limit()?)
        .await?;
    mark_characters(&admin, &mut page.items);
    Ok(Json(page))
}

pub(super) async fn character(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, Failure> {
    let found = admin.control.store.character_details(path_id(&id)?).await?;
    let mut character = found.ok_or(Failure::NotFound)?;
    mark_characters(&admin, [&mut character]);
    Ok(Json(character))
}

pub(super) async fn bans(
    State(admin): State<Arc<Admin>>,
    Query(listing): Query<Listing>,
) -> Result<Json<Page>, Failure> {
    let active = listing.active.as_deref() == Some("true");
    let page = admin
        .control
        .store
        .ban_page(active, listing.after_id()?, listing.limit()?)
        .await?;
    Ok(Json(page))
}

pub(super) async fn audit(
    State(admin): State<Arc<Admin>>,
    Query(listing): Query<Listing>,
) -> Result<Json<Page>, Failure> {
    let page = admin
        .control
        .store
        .audit_page(listing.after_id()?, listing.limit()?)
        .await?;
    Ok(Json(page))
}

pub(super) async fn player_history(
    State(admin): State<Arc<Admin>>,
    Query(listing): Query<Listing>,
) -> Result<Json<Page>, Failure> {
    let page = admin
        .control
        .store
        .player_history_page(
            &listing.search,
            listing.account()?,
            listing.after_id()?,
            listing.limit()?,
        )
        .await?;
    Ok(Json(page))
}

#[derive(Serialize)]
struct PlayerEntry {
    character_id: CharacterId,
    character_name: String,
    class: u8,
    level: u8,
}

#[derive(Serialize)]
pub(super) struct GameEntry {
    id: GameId,
    gsid: Gsid,
    name: String,
    description: String,
    modes: ModeCombination,
    difficulty: Difficulty,
    has_password: bool,
    created_at: String,
    max_players: u8,
    players: Vec<PlayerEntry>,
}

pub(super) async fn games(
    State(admin): State<Arc<Admin>>,
) -> Result<Json<Vec<GameEntry>>, Failure> {
    let games = admin.control.directory().games(Instant::now());
    let entries = games.into_iter().map(|game| {
        let spec = game.spec;
        let created_at =
            OffsetDateTime::from_unix_timestamp(spec.created_at).map_err(Failure::unavailable)?;
        Ok(GameEntry {
            id: spec.game_id,
            gsid: game.gsid,
            name: spec.name,
            description: spec.description,
            modes: spec.modes,
            difficulty: spec.difficulty,
            has_password: !spec.password.is_empty(),
            created_at: rfc3339(created_at)?,
            max_players: spec.max_players,
            players: game
                .characters
                .into_iter()
                .filter(|held| held.in_game)
                .map(|held| PlayerEntry {
                    character_id: held.lease.character_id,
                    character_name: held.player.character_name,
                    class: held.player.class,
                    level: held.player.level,
                })
                .collect(),
        })
    });
    entries.collect::<Result<_, Failure>>().map(Json)
}

/// What the workers say about one logical server.
#[derive(Default)]
struct Live {
    healthy: bool,
    accepting_games: bool,
    games: usize,
    game_slots: u32,
    players: usize,
    engine: Option<(String, String)>,
    reported: Option<OffsetDateTime>,
    stopped: bool,
}

/// Every logical server that is configured or has reported.
fn live_servers(admin: &Admin) -> BTreeMap<Gsid, Live> {
    let mut servers: BTreeMap<Gsid, Live> = admin
        .context
        .config
        .worker
        .gsids()
        .into_iter()
        .map(|gsid| (gsid, Live::default()))
        .collect();
    let directory = admin.control.directory();
    for (gsid, (report, age, healthy)) in directory.reports(Instant::now()) {
        let games = healthy.then_some(&report.games);
        servers.insert(
            gsid,
            Live {
                healthy,
                accepting_games: healthy && report.accepting_games,
                games: games.map_or(0, Vec::len),
                game_slots: report.capabilities.max_concurrent_games,
                players: games
                    .into_iter()
                    .flatten()
                    .flat_map(|game| &game.characters)
                    .filter(|held| held.in_game)
                    .count(),
                engine: Some((report.engine.name.clone(), report.engine.version.clone())),
                reported: Some(OffsetDateTime::now_utc() - age),
                stopped: false,
            },
        );
    }
    for (&gsid, server) in &mut servers {
        server.stopped = directory.shutdowns.stopped(gsid);
    }
    servers
}

#[derive(Serialize)]
pub(super) struct Overview {
    version: &'static str,
    started_at: String,
    players_online: usize,
    /// Characters in games right now; players online may be fewer or more (in a channel, or still joining).
    players_in_game: usize,
    games: usize,
    servers_working: usize,
    servers_total: usize,
    /// What the game engines hold; `null` when none reports it.
    game_memory_mb: Option<u64>,
    memory_limit_mb: u32,
    /// Where players connect, to name it when another program holds it.
    realm_port: u16,
    game_port: u16,
    problems: Vec<problems::Problem>,
    /// What is planned to close, all of Sanctuary or single servers.
    shutdowns: Vec<Planned>,
}

#[derive(Serialize)]
pub(super) struct Planned {
    /// `null`: all of Sanctuary.
    gsid: Option<Gsid>,
    action: ShutdownAction,
    /// The version an update installs.
    version: Option<String>,
    when: Timing,
    /// When it happens at the latest.
    at: String,
    /// It has happened, and the server is closing.
    underway: bool,
    /// What still runs there.
    games: usize,
    players: usize,
}

fn planned(admin: &Admin) -> Result<Vec<Planned>, Failure> {
    let directory = admin.control.directory();
    let now = Instant::now();
    directory
        .shutdowns
        .plans()
        .map(|(scope, plan)| {
            let games = directory.games_in(scope, now);
            Ok(Planned {
                gsid: match scope {
                    Scope::All => None,
                    Scope::Server(gsid) => Some(gsid),
                },
                action: plan.action,
                version: (plan.action == ShutdownAction::Update)
                    .then(|| admin.updater.ready())
                    .flatten(),
                when: match plan.when {
                    When::Now => Timing::Now,
                    When::In(_) => Timing::At,
                    When::Wait => Timing::Wait,
                },
                at: rfc3339(OffsetDateTime::now_utc() + plan.left(now))?,
                underway: plan.fired.is_some(),
                players: games
                    .iter()
                    .flat_map(|game| &game.characters)
                    .filter(|held| held.in_game)
                    .count(),
                games: games.len(),
            })
        })
        .collect()
}

pub(super) async fn overview(State(admin): State<Arc<Admin>>) -> Result<Json<Overview>, Failure> {
    let servers = live_servers(&admin);
    let online: HashSet<AccountId> = admin.control.presence().online(Instant::now());
    let (games, players_in_game, memory) = {
        let directory = admin.control.directory();
        let now = Instant::now();
        let games = directory.games(now);
        let seated = games.iter().map(|game| game.characters.len()).sum();
        (games.len(), seated, directory.memory(now))
    };
    let running = || servers.values().filter(|server| !server.stopped);
    let all_stopped = running().next().is_none() && !servers.is_empty();
    // A server stopped on purpose is no fault of its engine.
    let engine_ready = all_stopped || running().any(|server| server.accepting_games);
    let config = admin.context.config.clone();
    let executable = admin.executable.clone();
    let state_dir = admin.context.state_dir().to_owned();
    let closed_ports = admin.context.closed_ports().clone();
    let backups = admin.context.backups().cloned();
    let mut problems = tokio::task::spawn_blocking(move || {
        let mut problems = problems::find(
            &config,
            &executable,
            &state_dir,
            engine_ready,
            &closed_ports,
        );
        // Looked at here because it writes to the disk.
        if backups.is_some_and(|backups| backups.failing()) {
            problems.push(problems::Problem::BackupFailing);
        }
        problems
    })
    .await
    .map_err(Failure::unavailable)?;
    if !memory.next_game_fits {
        problems.push(problems::Problem::MemoryLimitReached);
    }
    if all_stopped {
        problems.push(problems::Problem::AllServersStopped);
    }
    Ok(Json(Overview {
        version: env!("CARGO_PKG_VERSION"),
        started_at: rfc3339(admin.started_at)?,
        players_online: online.len(),
        players_in_game,
        games,
        servers_working: running().filter(|server| server.accepting_games).count(),
        servers_total: running().count(),
        game_memory_mb: memory.used.map(|bytes| bytes / MEGABYTE),
        memory_limit_mb: admin.context.config.worker.memory_limit_mb,
        realm_port: admin.context.config.network.realm_bind.port(),
        game_port: admin.context.config.network.ingress_bind.port(),
        problems,
        shutdowns: planned(&admin)?,
    }))
}

pub(super) async fn servers(State(admin): State<Arc<Admin>>) -> Result<Json<Vec<Value>>, Failure> {
    let store = &admin.control.store;
    let mut names: BTreeMap<Gsid, String> = store.game_server_names().await?.into_iter().collect();
    let mut live = live_servers(&admin);
    for &gsid in names.keys() {
        live.entry(gsid).or_default();
    }
    let mut entries = Vec::new();
    for (gsid, server) in live {
        let progress = store.dclone_progress(gsid).await?;
        let last_activation = store.last_dclone_activation(gsid).await?;
        let name = names
            .remove(&gsid)
            .unwrap_or_else(|| crate::control::default_server_name(gsid));
        entries.push(json!({
            "gsid": gsid,
            "name": name,
            "healthy": server.healthy,
            "accepting_games": server.accepting_games,
            "stopped": server.stopped,
            "games": server.games,
            "game_slots": server.game_slots,
            "players": server.players,
            "engine": server.engine.map(|(name, version)| json!({ "name": name, "version": version })),
            "last_report_at": server.reported.map(rfc3339).transpose()?,
            "dclone": {
                "total_sales": progress.total_sales,
                "sales_since_activation": progress.sales_since_activation,
                "activations": progress.activations,
                "last_activation_at": last_activation.map(rfc3339).transpose()?,
                "threshold": admin.context.config.worker.soj_threshold,
            },
        }));
    }
    Ok(Json(entries))
}
