//! Many scripted players at once against a running server: they log in, make and join games,
//! walk, ping, leave and come back, and at the end one table says how it went.

mod player;
mod report;
mod silent;

use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinSet;
use tokio::time::{Instant, sleep};

use crate::player::{Player, Target};
use crate::report::Report;

const USAGE: &str = "\
Usage: realm-load [options]

  --realm <ip:port>    the realm port (default 127.0.0.1:6112)
  --game <ip:port>     the game port (default 127.0.0.1:4000)
  --players <n>        players (default 8)
  --games <n>          games the players are spread over (default 1)
  --seconds <n>        how long to start new rounds (default 60)
  --stay <n>           seconds in a game before leaving (default 20)
  --pause <ms>         in the lobby between two games, as a person takes (default 3000)
  --per-address <n>    players that share a source address (default 1; loopback targets only)
  --vanish-every <n>   every n-th departure is a vanishing without goodbye (default 0: none)
  --silent <n>         hold n connections that say nothing to each of the two ports
  --silent-spread      give every silent connection an address of its own
  --existing <account> <character> <password> <class>
                       one player with an account and character that exist already (an import; class is the client's number, 0 to 6), instead of --players made up ones

Every game holds --players / --games players. Exit code 1 if anything unexpected happened.";

/// Between two tries of a group that could not open its game.
const RETRY_PAUSE: Duration = Duration::from_secs(1);
/// Passwords the client's edit box takes are at most this long.
const PASSWORD_LENGTH: usize = 12;
const TAG_LENGTH: usize = 4;

struct Options {
    realm: SocketAddr,
    game: SocketAddr,
    players: usize,
    games: usize,
    seconds: u64,
    stay: u64,
    pause: u64,
    per_address: usize,
    vanish_every: u64,
    silent: usize,
    silent_spread: bool,
    /// Account, character, password and class of a player that exists already.
    existing: Option<[String; 4]>,
}

#[derive(Debug, thiserror::Error)]
enum SetupError {
    #[error("unknown or incomplete argument {0:?}; see --help")]
    Argument(String),
    #[error("cannot get random bytes: {0}")]
    Random(getrandom::Error),
    #[error("cannot write the report: {0}")]
    Output(#[from] io::Error),
}

fn parse() -> Result<Option<Options>, SetupError> {
    let mut options = Options {
        realm: (Ipv4Addr::LOCALHOST, 6112).into(),
        game: (Ipv4Addr::LOCALHOST, 4000).into(),
        players: 8,
        games: 1,
        seconds: 60,
        stay: 20,
        pause: 3000,
        per_address: 1,
        vanish_every: 0,
        silent: 0,
        silent_spread: false,
        existing: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--silent-spread" => options.silent_spread = true,
            "--existing" => {
                let mut part = || args.next().ok_or_else(|| SetupError::Argument(arg.clone()));
                options.existing = Some([part()?, part()?, part()?, part()?]);
            }
            name => {
                let wrong = || SetupError::Argument(name.to_owned());
                let value = args.next().ok_or_else(wrong)?;
                let number = || value.parse::<usize>().map_err(|_| wrong());
                match name {
                    "--realm" => options.realm = value.parse().map_err(|_| wrong())?,
                    "--game" => options.game = value.parse().map_err(|_| wrong())?,
                    "--players" => options.players = number()?,
                    "--games" => options.games = number()?.max(1),
                    "--seconds" => options.seconds = number()? as u64,
                    "--stay" => options.stay = number()? as u64,
                    "--pause" => options.pause = number()? as u64,
                    "--per-address" => options.per_address = number()?.max(1),
                    "--vanish-every" => options.vanish_every = number()? as u64,
                    "--silent" => options.silent = number()?,
                    _ => return Err(wrong()),
                }
            }
        }
    }
    Ok(Some(options))
}

/// Random lowercase letters, which every name of the game takes.
fn letters(length: usize) -> Result<String, SetupError> {
    let mut bytes = vec![0; length];
    getrandom::fill(&mut bytes).map_err(SetupError::Random)?;
    Ok(bytes.iter().map(|b| char::from(b'a' + b % 26)).collect())
}

/// A loopback address for the `index`-th user of a `block`, so that the server's limits per
/// address apply as they would to players from different places.
pub(crate) fn address_of(block: u8, index: usize) -> IpAddr {
    const HOSTS: usize = 250;
    let subnet = u8::try_from(index / HOSTS).unwrap_or(u8::MAX);
    let host = u8::try_from(index % HOSTS + 1).unwrap_or(u8::MAX);
    IpAddr::V4(Ipv4Addr::new(127, block, subnet, host))
}

const PLAYER_BLOCK: u8 = 10;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            // Nothing is left to report to if stderr itself fails.
            let _ = writeln!(io::stderr(), "realm-load: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Whether everything went as expected.
async fn run() -> Result<bool, SetupError> {
    let Some(options) = parse()? else {
        writeln!(io::stdout(), "{USAGE}")?;
        return Ok(true);
    };
    let tag = letters(TAG_LENGTH)?;
    let password = match &options.existing {
        Some([_, _, password, _]) => password.clone(),
        None => letters(PASSWORD_LENGTH)?,
    };
    let report = Arc::new(Report::new());
    let target = Arc::new(Target {
        realm: options.realm,
        game: options.game,
        password,
        vanish_every: options.vanish_every,
    });
    let local = options.realm.ip().is_loopback();

    let held = silent::hold(
        &options.realm,
        &options.game,
        options.silent,
        local && options.silent_spread,
    )
    .await;

    let mut groups: Vec<Vec<Player>> = (0..options.games).map(|_| Vec::new()).collect();
    if let Some([account, character, _, class]) = &options.existing {
        let class = class
            .parse()
            .map_err(|_| SetupError::Argument(class.clone()))?;
        let source = local.then(|| address_of(PLAYER_BLOCK, 0));
        groups[0].push(Player::existing(account, character, class, source));
    } else {
        for index in 0..options.players {
            let source = local.then(|| address_of(PLAYER_BLOCK, index / options.per_address));
            groups[index % options.games].push(Player::new(&tag, index, source));
        }
    }

    let deadline = Instant::now() + Duration::from_secs(options.seconds);
    let stay = Duration::from_secs(options.stay);
    let mut running = JoinSet::new();
    for (group, players) in groups.into_iter().enumerate() {
        let (target, report) = (Arc::clone(&target), Arc::clone(&report));
        let name = format!("{tag}{group}");
        let pause = Duration::from_millis(options.pause);
        running.spawn(rounds(name, players, target, report, deadline, stay, pause));
    }
    while let Some(ended) = running.join_next().await {
        if let Err(error) = ended {
            report.fail("load program", &error.to_string());
        }
    }

    let silent = held.finish();
    report.write(&mut io::stdout(), options.players, options.games, silent)
}

/// One game's players, game after game until the time is up.
async fn rounds(
    group: String,
    mut players: Vec<Player>,
    target: Arc<Target>,
    report: Arc<Report>,
    deadline: Instant,
    stay: Duration,
    pause: Duration,
) {
    let mut round = 0_u64;
    while Instant::now() < deadline && !players.is_empty() {
        round += 1;
        let mut arriving = JoinSet::new();
        for mut player in players.drain(..) {
            let (target, report) = (Arc::clone(&target), Arc::clone(&report));
            arriving.spawn(async move {
                player.arrive(&target, &report).await;
                player
            });
        }
        players = collect(arriving, &report).await;

        let game = format!("{group}-{round}");
        let Some(created) = create(&mut players, &game, &report).await else {
            sleep(RETRY_PAUSE).await;
            continue;
        };
        let end = Instant::now() + stay;
        let mut playing = JoinSet::new();
        for (seat, mut player) in players.drain(..).enumerate() {
            let (target, report, game) = (Arc::clone(&target), Arc::clone(&report), game.clone());
            // Only the creator's way into the world is timed from the creation.
            let since = (seat == created.seat).then_some(created.started);
            playing.spawn(async move {
                player.play(&game, since, end, &target, &report).await;
                player
            });
        }
        players = collect(playing, &report).await;
        sleep(pause).await;
    }
}

async fn collect(mut tasks: JoinSet<Player>, report: &Report) -> Vec<Player> {
    let mut players = Vec::new();
    while let Some(ended) = tasks.join_next().await {
        match ended {
            Ok(player) => players.push(player),
            Err(error) => report.fail("load program", &error.to_string()),
        }
    }
    players
}

struct Created {
    seat: usize,
    started: Instant,
}

/// The first player who is in the lobby opens the game.
async fn create(players: &mut [Player], game: &str, report: &Report) -> Option<Created> {
    let (seat, player) = players
        .iter_mut()
        .enumerate()
        .find(|(_, player)| player.in_lobby())?;
    let started = Instant::now();
    player
        .create(game, report)
        .await
        .then_some(Created { seat, started })
}
