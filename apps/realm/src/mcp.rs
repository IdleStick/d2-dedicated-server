//! The realm (MCP) connection of a logged in client.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use realm_bnet::Secret;
use realm_bnet::frame;
use realm_bnet::mcp::{
    CharCreateResult, CharDeleteResult, CharList, CharLogonResult, CharUpgradeResult,
    ClientMessage, CreateGameResult, JoinGameResult, ServerMessage, StartupResult,
};
use realm_persistence::{Character, NewPlayerEvent, PlayerEventKind};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::characters;
use crate::games::{self, Creation};
use crate::limits::Action;
use crate::registry::{Redeemed, Ticket};
use crate::wire::{Inbox, Outbox};
use crate::{Realm, Store, log_failure};

const MAX_MOTD: usize = 512;
/// Any code but 0 and the one for an expired character makes the client say the conversion failed.
const UPGRADE_FAILED: u32 = 0x7a;

/// The client waits until it has any token but 0 or an error. The join that follows brings the
/// ticket it uses.
const CREATED: u16 = 1;

struct Connection<'a, S> {
    realm: &'a Realm<S>,
    out: Outbox,
    local: SocketAddr,
    ip: IpAddr,
    login: Redeemed,
}

pub(crate) async fn serve<S: Store>(
    realm: &Realm<S>,
    mut inbox: Inbox,
    write: OwnedWriteHalf,
    ip: IpAddr,
    local: SocketAddr,
    kill: CancellationToken,
) {
    let (out, writer) = Outbox::start(write, kill.clone());
    session(realm, &mut inbox, out, ip, local, &kill).await;
    if let Err(error) = writer.await {
        tracing::error!(%error, "a writer task failed");
    }
    // Marks the connection as gone for the reports to control.
    kill.cancel();
}

/// The next message, or `None` when the connection is over.
async fn next(inbox: &mut Inbox) -> Option<ClientMessage> {
    loop {
        match inbox.frame(frame::mcp) {
            Ok(Some((id, body))) => return ClientMessage::decode(id, &body).ok(),
            Ok(None) if inbox.fill().await => {}
            _ => return None,
        }
    }
}

async fn session<S: Store>(
    realm: &Realm<S>,
    inbox: &mut Inbox,
    out: Outbox,
    ip: IpAddr,
    local: SocketAddr,
    kill: &CancellationToken,
) {
    let first = tokio::select! {
        () = kill.cancelled() => return,
        first = timeout(realm.limits.opening_deadline, next(inbox)) => first,
    };
    let Ok(Some(ClientMessage::Startup {
        cookie,
        chunk1,
        chunk2,
        ..
    })) = first
    else {
        return;
    };
    let ticket = Ticket {
        cookie,
        chunk1,
        chunk2,
    };
    let Some(login) = realm.registry.redeem(&ticket, kill, ip) else {
        out.mcp(&ServerMessage::Startup(StartupResult::Unavailable));
        return;
    };
    out.mcp(&ServerMessage::Startup(StartupResult::Ok));
    let ended = login.login.clone();
    let connection = Connection {
        realm,
        out,
        local,
        ip,
        login,
    };
    let requests = async {
        while let Some(message) = next(inbox).await {
            connection.handle(message).await;
        }
    };
    tokio::select! {
        () = kill.cancelled() => {}
        () = ended.cancelled() => {}
        () = requests => {}
    }
}

impl<S: Store> Connection<'_, S> {
    async fn handle(&self, message: ClientMessage) {
        match message {
            ClientMessage::CharList { .. } => {
                let (list, characters) = self.characters().await;
                let characters = characters.into_iter().map(|(_, entry)| entry).collect();
                self.out.mcp(&ServerMessage::CharList { list, characters });
            }
            ClientMessage::CharList2 { .. } => {
                let (list, characters) = self.characters().await;
                self.out.mcp(&ServerMessage::CharList2 { list, characters });
            }
            ClientMessage::CharCreate { class, flags, name } => {
                self.create_character(class, flags, &name).await;
            }
            ClientMessage::CharLogon { name } => {
                let result = self.select(&name).await;
                self.out.mcp(&ServerMessage::CharLogon(result));
            }
            ClientMessage::CharDelete { request_id, name } => {
                let result = characters::delete(&self.realm.store, self.login.account, &name)
                    .await
                    .unwrap_or_else(|error| {
                        log_failure(&error);
                        CharDeleteResult::Other(1)
                    });
                if result == CharDeleteResult::Ok {
                    self.record(PlayerEventKind::CharacterDeleted, &name, None)
                        .await;
                    let selected = self.realm.registry.selected(self.login.session);
                    if selected
                        .is_some_and(|selected| selected.character.name.eq_ignore_ascii_case(&name))
                    {
                        self.realm.registry.select(self.login.session, None);
                    }
                }
                self.out
                    .mcp(&ServerMessage::CharDelete { request_id, result });
            }
            ClientMessage::CharUpgrade { name } => self.upgrade(&name).await,
            ClientMessage::CreateGame {
                request_id,
                flags,
                level_difference,
                max_players,
                name,
                password,
                description,
                ..
            } => {
                let result = match self.realm.registry.selected(self.login.session) {
                    Some(selected) => {
                        let request = Creation {
                            flags,
                            level_difference,
                            max_players,
                            name,
                            password,
                            description,
                        };
                        self.create_game(&selected.character, request).await
                    }
                    None => CreateGameResult::ServersDown,
                };
                self.out.mcp(&ServerMessage::CreateGame {
                    request_id,
                    token: Secret(CREATED),
                    result,
                });
            }
            ClientMessage::JoinGame {
                request_id,
                name,
                password,
            } => self.join(request_id, name, password).await,
            ClientMessage::GameList { request_id, .. } => {
                if let Some(selected) = self.realm.registry.selected(self.login.session) {
                    let control = &self.realm.control;
                    for entry in games::list(control, &selected.character, request_id).await {
                        self.out.mcp(&ServerMessage::GameList(entry));
                    }
                }
            }
            ClientMessage::GameInfo { request_id, name } => {
                if let Some(selected) = self.realm.registry.selected(self.login.session) {
                    let control = &self.realm.control;
                    let info = games::info(control, &selected.character, request_id, name).await;
                    self.out.mcp(&ServerMessage::GameInfo(info));
                }
            }
            ClientMessage::Ladder { filter, first } => {
                let reply = self.realm.ladders.page(&self.realm.store, filter, first);
                if let Some(reply) = reply.await {
                    self.out.mcp(&reply);
                }
            }
            ClientMessage::CharRank {
                hardcore,
                expansion,
                name,
            } => {
                let ladders = &self.realm.ladders;
                let reply = ladders.search(&self.realm.store, hardcore != 0, expansion != 0, &name);
                if let Some(reply) = reply.await {
                    self.out.mcp(&reply);
                }
            }
            ClientMessage::Motd => {
                let motd = &self.realm.config.realm.motd;
                self.out.mcp(&ServerMessage::Motd {
                    unknown: 0,
                    text: motd.chars().take(MAX_MOTD).collect(),
                });
            }
            // Nothing is queued that a cancel could remove.
            ClientMessage::CancelCreate => {}
            ClientMessage::Startup { .. } => {}
            ClientMessage::Unknown { id } => tracing::debug!(id, "unknown MCP message ignored"),
        }
    }

    async fn create_game(&self, creator: &Character, request: Creation) -> CreateGameResult {
        let gate = &self.realm.gate;
        if !gate.allows(Action::GameCreation, self.ip) {
            tracing::info!(peer = %self.ip, "game creation refused: too many");
            return CreateGameResult::ServersDown;
        }
        // Counted before control answers, or many connections could ask at the same time.
        gate.record(Action::GameCreation, self.ip);
        let game = request.name.clone();
        let result = games::create(&self.realm.control, creator, request).await;
        if result == CreateGameResult::Ok {
            let kind = PlayerEventKind::GameCreated;
            self.record(kind, &creator.name, Some(game)).await;
        }
        result
    }

    /// Writes what this player did to the player history.
    async fn record(&self, kind: PlayerEventKind, character: &str, game: Option<String>) {
        self.realm
            .record(NewPlayerEvent {
                kind,
                account_id: Some(self.login.account),
                character_name: Some(character.to_owned()),
                game_name: game,
                address: self.ip,
            })
            .await;
    }

    fn max_characters(&self) -> u32 {
        self.realm.config.realm.character_limit()
    }

    fn expiry_days(&self) -> Option<std::num::NonZeroU32> {
        self.realm.config.realm.character_expiry_days
    }

    async fn characters(&self) -> (CharList, Vec<(u32, realm_bnet::mcp::CharacterEntry)>) {
        let days = self.expiry_days();
        let characters = characters::list(&self.realm.store, self.login.account, days)
            .await
            .unwrap_or_else(|error| {
                log_failure(&error);
                Vec::new()
            });
        let list = CharList {
            max_allowed: u16::try_from(self.max_characters()).unwrap_or(u16::MAX),
            total: u32::try_from(characters.len()).unwrap_or(u32::MAX),
        };
        (list, characters)
    }

    /// Makes the named character the one this login plays.
    async fn select(&self, name: &str) -> CharLogonResult {
        let login = &self.login;
        let days = self.expiry_days();
        let store = &self.realm.store;
        let found = characters::find(store, login.account, login.product, days, name)
            .await
            .unwrap_or_else(|error| {
                log_failure(&error);
                Err(CharLogonResult::NotFound)
            });
        let (selected, result) = match found {
            Ok(selected) => (Some(selected), CharLogonResult::Ok),
            Err(refusal) => (None, refusal),
        };
        self.realm.registry.select(login.session, selected);
        result
    }

    async fn create_character(&self, class: u32, flags: u16, name: &str) {
        let login = &self.login;
        let mut result = characters::create(
            &self.realm.store,
            login.account,
            login.product,
            self.max_characters(),
            class,
            flags,
            name,
        )
        .await
        .unwrap_or_else(|error| {
            log_failure(&error);
            CharCreateResult::Invalid
        });
        if result == CharCreateResult::Ok {
            self.record(PlayerEventKind::CharacterCreated, name, None)
                .await;
            // The client goes on to the lobby without logging the new character on.
            if self.select(name).await != CharLogonResult::Ok {
                result = CharCreateResult::Invalid;
            }
        }
        self.out.mcp(&ServerMessage::CharCreate(result));
    }

    async fn upgrade(&self, name: &str) {
        let login = &self.login;
        let upgraded = characters::upgrade(&self.realm.store, login.account, login.product, name)
            .await
            .unwrap_or_else(|error| {
                log_failure(&error);
                false
            });
        if upgraded {
            self.record(PlayerEventKind::CharacterConverted, name, None)
                .await;
            // The selection describes the character as it was.
            let selected = self.realm.registry.selected(login.session);
            if selected.is_some_and(|selected| selected.character.name.eq_ignore_ascii_case(name)) {
                self.select(name).await;
            }
        }
        let result = if upgraded {
            CharUpgradeResult::Ok
        } else {
            CharUpgradeResult::Other(UPGRADE_FAILED)
        };
        self.out.mcp(&ServerMessage::CharUpgrade(result));
    }

    async fn join(&self, request_id: u16, name: String, password: String) {
        let address: Option<Ipv4Addr> = self.realm.advertised_game.or(match self.local {
            SocketAddr::V4(local) => Some(*local.ip()),
            SocketAddr::V6(_) => None,
        });
        let selected = self.realm.registry.selected(self.login.session);
        // Control admits an empty password only to a game that has none.
        let open = password.is_empty();
        let reply = match (selected, address) {
            (Some(selected), Some(address)) => {
                let control = &self.realm.control;
                let game = name.clone();
                let character = &selected.character;
                let reply =
                    games::join(control, character, request_id, address, name, password).await;
                let joined = matches!(
                    reply,
                    ServerMessage::JoinGame {
                        result: JoinGameResult::Ok,
                        ..
                    }
                );
                if joined {
                    let session = self.login.session;
                    self.realm.registry.joined_game(session, game.clone(), open);
                    let kind = PlayerEventKind::GameJoined;
                    self.record(kind, &character.name, Some(game)).await;
                }
                reply
            }
            _ => games::refused_without_character(request_id),
        };
        self.out.mcp(&reply);
    }
}
