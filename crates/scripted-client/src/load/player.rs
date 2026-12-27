//! One player, doing what the retail client does from the login screen to the game and back.

use std::net::{IpAddr, SocketAddr};

use realm_bnet::bncs::{
    ClientMessage, CreateAccountResult, LogonResult, PRODUCT_D2XP, ServerMessage, VERSION_BYTE_114D,
};
use realm_bnet::mcp::{self, CharCreateResult, CharLogonResult, CreateGameResult, JoinGameResult};
use realm_bnet::statstring::FLAG_EXPANSION;
use realm_scripted_client::game::{Admission, Game};
use realm_scripted_client::{Client, PATIENCE, ScriptError, Wire};
use tokio::time::{Duration, Instant, MissedTickBehavior, interval, sleep_until, timeout};

use crate::report::{Report, Time};

/// The client's number for the class.
const BARBARIAN: u8 = 4;
const CHARACTERS_ASKED: u32 = 8;
const MAX_PLAYERS: u8 = 8;
const ANY_LEVEL: u8 = 0xff;
const FIRST_JOIN: u32 = 5;
const CHANNEL: &str = "Diablo II";
/// The client sends one this often (`D2Client/Game/Msg.cpp`, `SendPing`).
const PING_EVERY: Duration = Duration::from_secs(5);
const WALK_EVERY: Duration = Duration::from_secs(2);
/// Tiles to the other end of the walk; short enough to stay in town.
const WALK_STEP: u16 = 4;

/// Opcodes of the server's packets.
const LOAD_SUCCESS: u8 = 0x02;
const LOAD_COMPLETE: u8 = 0x04;
const GAME_EXIT: u8 = 0x06;
const REASSIGN: u8 = 0x15;
const CREATE_PLAYER: u8 = 0x59;
const PONG: u8 = 0x8f;

pub(crate) struct Target {
    pub(crate) realm: SocketAddr,
    pub(crate) game: SocketAddr,
    pub(crate) password: String,
    pub(crate) vanish_every: u64,
}

struct Session {
    login: Client,
    /// Closed while in a game, as the client does.
    realm: Option<Wire>,
}

pub(crate) struct Player {
    account: String,
    character: String,
    class: u8,
    source: Option<IpAddr>,
    /// Where the account is created from.
    registered: bool,
    has_character: bool,
    session: Option<Session>,
    departures: u64,
    /// Since when something has kept this player from the game.
    disrupted: Option<Instant>,
    vanished: bool,
}

/// What stopped a player, and whether the connections are still of use.
struct Stop {
    reason: String,
    fatal: bool,
}

impl From<ScriptError> for Stop {
    fn from(error: ScriptError) -> Self {
        Self {
            reason: error.to_string(),
            fatal: true,
        }
    }
}

fn refused(what: impl std::fmt::Debug) -> Stop {
    Stop {
        reason: format!("{what:?}"),
        fatal: false,
    }
}

fn unexpected(message: impl std::fmt::Debug) -> Stop {
    Stop {
        reason: format!("unexpected answer {message:?}"),
        fatal: true,
    }
}

impl Player {
    pub(crate) fn new(tag: &str, index: usize, source: Option<IpAddr>) -> Self {
        // Character names take letters only.
        let number: String = [index / 26 % 26, index % 26]
            .into_iter()
            .filter_map(|digit| u8::try_from(digit).ok())
            .map(|digit| char::from(b'a' + digit))
            .collect();
        Self {
            account: format!("lt{tag}{index}"),
            character: format!("L{tag}{number}"),
            class: BARBARIAN,
            source,
            registered: false,
            has_character: false,
            session: None,
            departures: 0,
            disrupted: None,
            vanished: false,
        }
    }

    /// A player whose account and character were made elsewhere.
    pub(crate) fn existing(
        account: &str,
        character: &str,
        class: u8,
        source: Option<IpAddr>,
    ) -> Self {
        Self {
            account: account.to_owned(),
            character: character.to_owned(),
            class,
            registered: true,
            has_character: true,
            ..Self::new("", 0, source)
        }
    }

    pub(crate) fn in_lobby(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.realm.is_some())
    }

    fn stopped(&mut self, stage: &str, stop: &Stop, report: &Report) {
        // A character of a vanished player may still be held for a moment.
        let after_vanishing = self.vanished && stop.reason.contains("CharacterInUse");
        if !after_vanishing {
            report.fail(stage, &stop.reason);
        }
        if stop.fatal {
            self.session = None;
        }
        self.disrupted.get_or_insert_with(Instant::now);
        report.still_out(&self.account, true);
    }

    fn in_world(&mut self, report: &Report) {
        if let Some(since) = self.disrupted.take() {
            report.time(Time::Recovery, since.elapsed());
            report.still_out(&self.account, false);
        }
        self.vanished = false;
    }

    /// Logs in and reaches the lobby with the character chosen, unless there already.
    pub(crate) async fn arrive(&mut self, target: &Target, report: &Report) {
        if self.session.is_none() {
            match self.log_in(target).await {
                Ok(login) => {
                    report.count(|c| c.logins += 1);
                    self.session = Some(Session { login, realm: None });
                }
                Err(stop) => {
                    report.count(|c| c.logins_failed += 1);
                    return self.stopped("login", &stop, report);
                }
            }
        }
        if let Err(stop) = self.enter_lobby().await {
            self.stopped("lobby", &stop, report);
        }
    }

    async fn log_in(&mut self, target: &Target) -> Result<Client, Stop> {
        let mut login = Client::connect_from(self.source, target.realm).await?;
        if !self.registered {
            let code = login
                .create_account(&self.account, &target.password)
                .await?;
            let fine = [CreateAccountResult::Ok, CreateAccountResult::AlreadyExists];
            if !fine.iter().any(|result| result.code() == code) {
                return Err(refused(("account creation refused with code", code)));
            }
            self.registered = true;
        }
        match login.log_on(&self.account, &target.password).await? {
            LogonResult::Ok => Ok(login),
            other => Err(Stop {
                reason: format!("{other:?}"),
                fatal: true,
            }),
        }
    }

    async fn enter_lobby(&mut self) -> Result<(), Stop> {
        let Some(session) = &mut self.session else {
            return Ok(());
        };
        if session.realm.is_some() {
            return Ok(());
        }
        session.login.send(ClientMessage::QueryRealms2).await?;
        loop {
            match session.login.receive().await? {
                ServerMessage::Realms(_) => break,
                ServerMessage::ChatEvent(_) => {}
                other => return Err(unexpected(other)),
            }
        }
        let ticket = session.login.realm_ticket().await?;
        let (mut realm, status) = session.login.start_realm(&ticket).await?;
        if status != 0 {
            return Err(unexpected(("realm startup", status)));
        }
        let characters = match realm
            .mcp(mcp::ClientMessage::CharList2 {
                count: CHARACTERS_ASKED,
            })
            .await?
        {
            mcp::ServerMessage::CharList2 { characters, .. } => characters,
            other => return Err(unexpected(other)),
        };
        if characters.is_empty() {
            if self.has_character {
                return Err(refused("the character is gone from the list"));
            }
            let created = mcp::ClientMessage::CharCreate {
                class: u32::from(BARBARIAN),
                flags: FLAG_EXPANSION,
                name: self.character.clone(),
            };
            match realm.mcp(created).await? {
                mcp::ServerMessage::CharCreate(CharCreateResult::Ok) => {}
                other => return Err(unexpected(other)),
            }
        } else {
            let name = self.character.clone();
            match realm.mcp(mcp::ClientMessage::CharLogon { name }).await? {
                mcp::ServerMessage::CharLogon(CharLogonResult::Ok) => {}
                other => return Err(unexpected(other)),
            }
        }
        self.has_character = true;
        session
            .login
            .send(ClientMessage::EnterChat {
                username: self.character.clone(),
                statstring: Vec::new(),
            })
            .await?;
        loop {
            match session.login.receive().await? {
                ServerMessage::EnterChat { .. } => break,
                ServerMessage::ChatEvent(_) => {}
                other => return Err(unexpected(other)),
            }
        }
        session
            .login
            .send(ClientMessage::JoinChannel {
                flags: FIRST_JOIN,
                channel: CHANNEL.to_owned(),
            })
            .await?;
        session.realm = Some(realm);
        Ok(())
    }

    /// Whether the game was opened.
    pub(crate) async fn create(&mut self, game: &str, report: &Report) -> bool {
        match self.ask_to_create(game).await {
            Ok(()) => {
                report.count(|c| c.created += 1);
                true
            }
            Err(stop) => {
                report.count(|c| c.create_failed += 1);
                self.stopped("create game", &stop, report);
                false
            }
        }
    }

    async fn ask_to_create(&mut self, game: &str) -> Result<(), Stop> {
        let Some(realm) = self.session.as_mut().and_then(|s| s.realm.as_mut()) else {
            return Err(unexpected("not in the lobby"));
        };
        let request = mcp::ClientMessage::CreateGame {
            request_id: 2,
            flags: 0,
            unknown: 1,
            level_difference: ANY_LEVEL,
            max_players: MAX_PLAYERS,
            name: game.to_owned(),
            password: String::new(),
            description: String::new(),
        };
        match realm.mcp(request).await? {
            mcp::ServerMessage::CreateGame {
                result: CreateGameResult::Ok,
                ..
            } => Ok(()),
            mcp::ServerMessage::CreateGame { result, .. } => Err(refused(result)),
            other => Err(unexpected(other)),
        }
    }

    /// Joins, plays until `end` and goes back to the lobby or vanishes.
    pub(crate) async fn play(
        &mut self,
        name: &str,
        created: Option<Instant>,
        end: Instant,
        target: &Target,
        report: &Report,
    ) {
        if !self.in_lobby() {
            return;
        }
        let started = Instant::now();
        let mut game = match self.enter_game(name, target).await {
            Ok(game) => game,
            Err(stop) => {
                report.count(|c| c.joins_failed += 1);
                return self.stopped("join game", &stop, report);
            }
        };
        report.count(|c| c.joins += 1);
        report.time(Time::JoinToWorld, started.elapsed());
        if let Some(created) = created {
            report.time(Time::CreateToWorld, created.elapsed());
        }
        self.in_world(report);

        if let Err(stop) = self.stay(&mut game, end, report).await {
            report.count(|c| c.disconnects += 1);
            return self.stopped("in the game", &stop, report);
        }
        self.departures += 1;
        if target.vanish_every != 0 && self.departures.is_multiple_of(target.vanish_every) {
            report.count(|c| c.vanished += 1);
            self.vanished = true;
            self.session = None;
            return;
        }
        if let Err(stop) = leave(&mut game.connection).await {
            report.count(|c| c.disconnects += 1);
            return self.stopped("leave game", &stop, report);
        }
        drop(game);
        if let Err(stop) = self.enter_lobby().await {
            self.stopped("back to the lobby", &stop, report);
        }
    }

    async fn enter_game(&mut self, name: &str, target: &Target) -> Result<Playing, Stop> {
        let Some(session) = &mut self.session else {
            return Err(unexpected("not logged in"));
        };
        let Some(realm) = &mut session.realm else {
            return Err(unexpected("not in the lobby"));
        };
        let request = mcp::ClientMessage::JoinGame {
            request_id: 3,
            name: name.to_owned(),
            password: String::new(),
        };
        let (token, hash) = match realm.mcp(request).await? {
            mcp::ServerMessage::JoinGame {
                result: JoinGameResult::Ok,
                token,
                game_hash,
                ..
            } => (token.0, game_hash.0),
            mcp::ServerMessage::JoinGame { result, .. } => return Err(refused(result)),
            other => return Err(unexpected(other)),
        };
        session
            .login
            .send(ClientMessage::NotifyJoin {
                product: PRODUCT_D2XP,
                version_byte: VERSION_BYTE_114D,
                name: name.to_owned(),
                password: String::new(),
            })
            .await?;
        session.login.send(ClientMessage::LeaveChat).await?;
        session.realm = None;

        let admission = Admission {
            token,
            hash,
            class: self.class,
            character: &self.character,
        };
        let connection = Game::join(self.source, target.game, admission).await?;
        let mut playing = Playing {
            connection,
            unit: None,
            position: None,
        };
        let loaded = async {
            loop {
                let packet = playing.connection.packet().await?;
                playing.note(&packet, &self.character);
                match packet.first() {
                    Some(&LOAD_SUCCESS) => playing.connection.enter().await?,
                    Some(&LOAD_COMPLETE) => return Ok::<_, ScriptError>(()),
                    _ => {}
                }
            }
        };
        timeout(PATIENCE, loaded)
            .await
            .map_err(|_| ScriptError::Timeout("load the character into the game"))??;
        Ok(playing)
    }

    async fn stay(
        &mut self,
        game: &mut Playing,
        end: Instant,
        report: &Report,
    ) -> Result<(), Stop> {
        let Some(session) = &mut self.session else {
            return Err(unexpected("not logged in"));
        };
        let entered = Instant::now();
        let mut pings = interval(PING_EVERY);
        let mut walks = interval(WALK_EVERY);
        for timer in [&mut pings, &mut walks] {
            timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
        }
        let (mut sent, mut delay, mut there) = (None::<Instant>, 0, false);
        loop {
            tokio::select! {
                () = sleep_until(end) => return Ok(()),
                packet = game.connection.packet() => {
                    let packet = packet?;
                    game.note(&packet, &self.character);
                    if packet.first() == Some(&PONG)
                        && let Some(at) = sent.take()
                    {
                        report.time(Time::Ping, at.elapsed());
                        delay = u32::try_from(at.elapsed().as_millis() / 2).unwrap_or(u32::MAX);
                    }
                }
                _ = pings.tick() => {
                    if sent.replace(Instant::now()).is_some() {
                        report.count(|c| c.pings_lost += 1);
                    }
                    let tick = u32::try_from(entered.elapsed().as_millis()).unwrap_or(u32::MAX);
                    game.connection.ping(tick, delay).await?;
                }
                _ = walks.tick() => {
                    if let Some((x, y)) = game.position {
                        there = !there;
                        let step = if there { WALK_STEP } else { 0 };
                        game.connection.walk(x.saturating_add(step), y).await?;
                        report.count(|c| c.walks += 1);
                    }
                }
                message = session.login.next() => {
                    message?;
                }
            }
        }
    }
}

async fn leave(game: &mut Game) -> Result<(), Stop> {
    game.leave().await?;
    let gone = async {
        loop {
            match game.packet().await {
                Ok(packet) if packet.first() == Some(&GAME_EXIT) => return Ok(()),
                Ok(_) => {}
                Err(ScriptError::Closed) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
    };
    timeout(PATIENCE, gone)
        .await
        .map_err(|_| ScriptError::Timeout("let the player leave"))??;
    Ok(())
}

struct Playing {
    connection: Game,
    unit: Option<[u8; 4]>,
    /// Where the server put the player: the start of the walk.
    position: Option<(u16, u16)>,
}

impl Playing {
    fn note(&mut self, packet: &[u8], character: &str) {
        let at = |x: usize| {
            let x = packet.get(x..x + 4)?;
            let pair = (
                u16::from_le_bytes([x[0], x[1]]),
                u16::from_le_bytes([x[2], x[3]]),
            );
            (pair != (0, 0)).then_some(pair)
        };
        match packet {
            // Unit id, class, name, position.
            [CREATE_PLAYER, a, b, c, d, _, name @ ..]
                if name.starts_with(character.as_bytes())
                    && name.get(character.len()) == Some(&0) =>
            {
                self.unit = Some([*a, *b, *c, *d]);
                self.position = self.position.or_else(|| at(22));
            }
            [REASSIGN, _, a, b, c, d, ..] if self.unit == Some([*a, *b, *c, *d]) => {
                self.position = self.position.or_else(|| at(6));
            }
            _ => {}
        }
    }
}
