//! The login connection (BNCS) and the hand-over to the realm connection.

use std::net::{IpAddr, SocketAddr};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD as STANDARD;
use realm_bnet::Secret;
use realm_bnet::auth::{GAME_VERSION_114D, Hash, login_proof, password_hash, version_answer};
use realm_bnet::bncs::{
    AuthInfo, CdKey, ClientMessage, LogonResult, PLATFORM_IX86, PRODUCT_D2XP, RealmLogon,
    RealmTicket, ServerMessage, VERSION_BYTE_114D,
};
use realm_bnet::frame;
use realm_bnet::mcp;
use tokio::time::timeout;

use crate::{PATIENCE, ScriptError, Wire};

/// Any number does; it only has to be the same in the proof and next to it.
pub const CLIENT_TOKEN: u32 = 77;
/// The first byte of a login or realm connection.
const PROTOCOL_GAME: u8 = 1;

/// A logged in, or about to log in, connection.
pub struct Client {
    pub wire: Wire,
    server_token: u32,
    source: Option<IpAddr>,
    address: SocketAddr,
}

fn unexpected<T>(message: impl std::fmt::Debug) -> Result<T, ScriptError> {
    Err(ScriptError::Unexpected(format!("{message:?}")))
}

impl Client {
    /// Connects and passes the version check.
    pub async fn connect(address: SocketAddr) -> Result<Self, ScriptError> {
        Self::connect_from(None, address).await
    }

    pub async fn connect_from(
        source: Option<IpAddr>,
        address: SocketAddr,
    ) -> Result<Self, ScriptError> {
        let (mut client, salt) = Self::challenged(source, address).await?;
        match client.answer(salt, GAME_VERSION_114D).await? {
            0 => Ok(client),
            code => Err(ScriptError::VersionRefused(code)),
        }
    }

    /// Connects and passes the version check with these CD keys.
    pub async fn connect_with_keys(
        address: SocketAddr,
        keys: &[CdKey],
    ) -> Result<Self, ScriptError> {
        let (mut client, salt) = Self::challenged(None, address).await?;
        match client.answer_with(salt, GAME_VERSION_114D, keys).await? {
            0 => Ok(client),
            code => Err(ScriptError::VersionRefused(code)),
        }
    }

    /// Connects and receives the version check's salt.
    pub async fn challenged(
        source: Option<IpAddr>,
        address: SocketAddr,
    ) -> Result<(Self, [u8; 4]), ScriptError> {
        let wire = Wire::open_from(source, address, &[PROTOCOL_GAME]).await?;
        let mut client = Self {
            wire,
            server_token: 0,
            source,
            address,
        };
        client
            .send(ClientMessage::AuthInfo(AuthInfo {
                platform: PLATFORM_IX86,
                product: PRODUCT_D2XP,
                version_byte: VERSION_BYTE_114D,
                language: 0,
                local_ip: [127, 0, 0, 1],
                time_zone_bias: 0,
                locale_id: 0,
                language_id: 0,
                country_code: 0,
                country_name: String::new(),
            }))
            .await?;
        match client.receive().await? {
            ServerMessage::AuthInfo {
                server_token,
                challenge,
                ..
            } => {
                client.server_token = server_token;
                Ok((client, base64_salt(&challenge)?))
            }
            other => unexpected(other),
        }
    }

    /// Answers the version check as a game of `version` without CD keys would; returns the verdict.
    pub async fn answer(&mut self, salt: [u8; 4], version: &str) -> Result<u32, ScriptError> {
        // Two empty blocks, which hold no key.
        let none = CdKey {
            length: 0,
            product: 0,
            public: 0,
        };
        self.answer_with(salt, version, &[none; 2]).await
    }

    async fn answer_with(
        &mut self,
        salt: [u8; 4],
        version: &str,
        keys: &[CdKey],
    ) -> Result<u32, ScriptError> {
        let answer = version_answer(salt, version, true);
        self.send(ClientMessage::AuthCheck {
            client_token: CLIENT_TOKEN,
            exe_version: answer.exe_version,
            exe_hash: answer.exe_hash,
            keys: keys.to_vec(),
            spawn: 0,
            exe_info: answer.exe_info,
        })
        .await?;
        match self.receive().await? {
            ServerMessage::AuthCheck { result, .. } => Ok(result.code()),
            other => unexpected(other),
        }
    }

    pub async fn send(&mut self, message: ClientMessage) -> Result<(), ScriptError> {
        self.wire.write(&message.encode()?).await
    }

    /// The next message. Pings are echoed, as the client does, and not returned.
    pub async fn receive(&mut self) -> Result<ServerMessage, ScriptError> {
        timeout(PATIENCE, self.next())
            .await
            .map_err(|_| ScriptError::Timeout("answer on the login connection"))?
    }

    /// Like [`Self::receive`], but waits for as long as it takes.
    pub async fn next(&mut self) -> Result<ServerMessage, ScriptError> {
        loop {
            let (id, body) = self.wire.frame(frame::bncs).await?;
            match ServerMessage::decode(id, &body)? {
                ServerMessage::Ping(value) => self.send(ClientMessage::Ping(value)).await?,
                message => return Ok(message),
            }
        }
    }

    pub async fn create_account(&mut self, name: &str, password: &str) -> Result<u32, ScriptError> {
        self.send(ClientMessage::CreateAccount2 {
            password_hash: password_hash(password.as_bytes()),
            username: name.to_owned(),
        })
        .await?;
        match self.receive().await? {
            ServerMessage::CreateAccount(result) => Ok(result.code()),
            other => unexpected(other),
        }
    }

    pub async fn log_on(&mut self, name: &str, password: &str) -> Result<LogonResult, ScriptError> {
        let hash: Hash = password_hash(password.as_bytes());
        self.send(ClientMessage::LogonResponse2 {
            client_token: CLIENT_TOKEN,
            server_token: self.server_token,
            proof: login_proof(CLIENT_TOKEN, self.server_token, &hash),
            username: name.to_owned(),
        })
        .await?;
        match self.receive().await? {
            ServerMessage::Logon { result, .. } => Ok(result),
            other => unexpected(other),
        }
    }

    /// Returns the verdict: 1 when changed.
    pub async fn change_password(
        &mut self,
        name: &str,
        old: &str,
        new: &str,
    ) -> Result<u32, ScriptError> {
        self.send(ClientMessage::ChangePassword {
            client_token: CLIENT_TOKEN,
            server_token: self.server_token,
            old_proof: login_proof(
                CLIENT_TOKEN,
                self.server_token,
                &password_hash(old.as_bytes()),
            ),
            new_hash: password_hash(new.as_bytes()),
            username: name.to_owned(),
        })
        .await?;
        match self.receive().await? {
            ServerMessage::ChangePassword(result) => Ok(result.code()),
            other => unexpected(other),
        }
    }

    pub async fn realm_ticket(&mut self) -> Result<RealmTicket, ScriptError> {
        self.send(ClientMessage::LogonRealmEx {
            client_token: CLIENT_TOKEN,
            proof: Secret([0; 20]),
            realm: "Sanctuary".to_owned(),
        })
        .await?;
        loop {
            match self.receive().await? {
                ServerMessage::RealmLogon(RealmLogon::Ok(ticket)) => return Ok(*ticket),
                // The lobby's channel may still be talking.
                ServerMessage::ChatEvent(_) => {}
                other => return unexpected(other),
            }
        }
    }

    /// Opens the realm connection for the ticket and returns its verdict. It goes to the address
    /// this connection went to, not to the one in the ticket, so that a forwarded port works.
    pub async fn start_realm(&self, ticket: &RealmTicket) -> Result<(Wire, u32), ScriptError> {
        let mut wire = Wire::open_from(self.source, self.address, &[PROTOCOL_GAME]).await?;
        let reply = wire
            .mcp(mcp::ClientMessage::Startup {
                cookie: ticket.cookie,
                status: ticket.status,
                chunk1: ticket.chunk1,
                chunk2: ticket.chunk2,
                unique_name: ticket.unique_name.clone(),
            })
            .await?;
        match reply {
            mcp::ServerMessage::Startup(result) => Ok((wire, result.code())),
            other => unexpected(other),
        }
    }
}

/// The salt of a `CheckRevision.mpq` challenge: four bytes in base64.
fn base64_salt(challenge: &str) -> Result<[u8; 4], ScriptError> {
    let salt = STANDARD.decode(challenge).ok();
    match salt.and_then(|bytes| <[u8; 4]>::try_from(bytes).ok()) {
        Some(salt) => Ok(salt),
        None => unexpected(challenge),
    }
}
