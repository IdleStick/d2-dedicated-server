use std::fmt;
use std::net::{IpAddr, SocketAddrV4};
use std::time::Duration;

use realm_domain::{AccountId, CharacterId, Difficulty, EventId, GameId, Gsid, ModeCombination};
use realm_domain::{WorkerId, text_enum};
use realm_engine_api::{EngineCapabilities, EngineDescriptor, SaveReason};
use serde::{Deserialize, Serialize};

use crate::ShutdownNotice;

text_enum!(
    /// Why a request was refused. The realm turns these into the codes the game client shows.
    Refusal {
        GameNameTaken = "game_name_taken",
        UnknownGame = "unknown_game",
        WrongPassword = "wrong_password",
        GameFull = "game_full",
        ModeMismatch = "mode_mismatch",
        DifficultyLocked = "difficulty_locked",
        LevelOutOfRange = "level_out_of_range",
        CharacterDead = "character_dead",
        CharacterInUse = "character_in_use",
        UnknownCharacter = "unknown_character",
        /// No healthy worker can host this game now.
        NoCapacity = "no_capacity",
        /// Unknown, expired or already used, or for a different character.
        InvalidTicket = "invalid_ticket",
        /// The writer no longer owns the character, or a newer save exists.
        StaleSave = "stale_save",
        /// The owner does not allow `/players`.
        PlayersCommandOff = "players_command_off",
        /// No number of players from 1 to 8 was given.
        InvalidPlayers = "invalid_players",
        /// The character is in no game.
        NotInGame = "not_in_game",
    }
);

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateGame {
    pub name: String,
    /// Empty when the game has none.
    pub password: String,
    pub description: String,
    pub modes: ModeCombination,
    pub difficulty: Difficulty,
    pub max_players: u8,
    /// How far a joining character's level may be from the creator's.
    pub level_difference: Option<u8>,
    pub creator: CharacterId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSummary {
    pub game_id: GameId,
    pub gsid: Gsid,
    pub name: String,
    pub description: String,
    pub modes: ModeCombination,
    pub difficulty: Difficulty,
    pub players: u8,
    pub max_players: u8,
    pub has_password: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameQuery {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameDetails {
    pub summary: GameSummary,
    /// Set when the creator limited levels.
    pub level_range: Option<LevelRange>,
    pub age_seconds: u32,
    pub players: Vec<Player>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelRange {
    pub lowest: u8,
    pub highest: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Player {
    pub character_name: String,
    /// The class number of the game client.
    pub class: u8,
    pub level: u8,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinGame {
    pub name: String,
    pub password: String,
    pub account_id: AccountId,
    pub character_id: CharacterId,
}

/// The one-time ticket that the client carries in its first game packet.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinGranted {
    pub token: u16,
    pub hash: u32,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemTicket {
    pub token: u16,
    pub hash: u32,
    pub character_name: String,
    pub class: u8,
    /// Where the client connects from, so that a banned address is turned away.
    pub address: IpAddr,
}

/// What a redeemed ticket stands for.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemedTicket {
    pub route: Route,
    pub account_id: AccountId,
    pub character_id: CharacterId,
}

/// How often the realm and the ingress tell control who is connected.
pub const SYNC_INTERVAL: Duration = Duration::from_secs(2);

text_enum!(
    /// Who reports connections.
    SyncRole {
        Realm = "realm",
        Ingress = "ingress",
    }
);

/// One client connection that has proven who it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connected {
    pub account_id: AccountId,
    /// Set once a character was chosen.
    pub character_id: Option<CharacterId>,
    pub address: IpAddr,
}

/// Every connection of the role, sent each [`SYNC_INTERVAL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConnections {
    pub role: SyncRole,
    pub connected: Vec<Connected>,
}

/// The reported connections that the role must close now: kicked or banned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncReply {
    pub disconnect: Vec<Connected>,
    /// Every account that is a chat moderator of the realm, for the realm's channels. `None`:
    /// not looked up, so what the role knows stands.
    pub chat_moderators: Option<Vec<AccountId>>,
    /// Lines of the realm itself for everyone in a channel, given to the role once.
    pub notices: Vec<String>,
    /// The planned shutdown the realm's channels are to hear of, and recent cancellations.
    #[serde(default)]
    pub shutdown: Vec<ShutdownNotice>,
}

/// Where the ingress takes an admitted client, and what the engine there expects in its first
/// packet instead of the ticket.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub engine_address: SocketAddrV4,
    pub engine_token: u16,
    pub engine_hash: u32,
}

/// Sent at a fixed interval and after every change. Control keeps nothing else about running
/// games, so after a restart it learns them again from the next report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerReport {
    pub worker_id: WorkerId,
    pub gsid: Gsid,
    pub url: String,
    pub engine: EngineDescriptor,
    pub capabilities: EngineCapabilities,
    /// False while the engine is starting or being restarted.
    pub accepting_games: bool,
    pub games: Vec<HostedGame>,
    /// What this server's engine process holds; `None` when there is none or it cannot be read.
    #[serde(default)]
    pub memory_bytes: Option<u64>,
    /// The newest restart order this server has carried out: its old engine is gone.
    #[serde(default)]
    pub restarted: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedGame {
    pub game: GameSpecification,
    pub characters: Vec<HeldCharacter>,
}

/// A character the worker holds: admitted and expected, or in the game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldCharacter {
    pub lease: Lease,
    pub player: Player,
    pub in_game: bool,
}

/// The fencing token proves which holder is writing: a later lease has a higher one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub character_id: CharacterId,
    pub fencing_token: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerReportAccepted {
    /// Leases that control could not renew. Their saves will be refused.
    pub lost_leases: Vec<Lease>,
    /// Where this logical server's Stone of Jordan count stands.
    pub dclone: DCloneStatus,
    /// The planned shutdown the games of this server are to hear of, and recent cancellations.
    #[serde(default)]
    pub shutdown: Vec<ShutdownNotice>,
    /// The owner stopped this logical server: no engine is to run.
    #[serde(default)]
    pub stop: bool,
    /// A number not seen before asks for a fresh engine.
    #[serde(default)]
    pub restart: Option<u64>,
    /// Lines of the realm itself for everyone in this server's ladder games, given once.
    #[serde(default)]
    pub ladder_notices: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DCloneStatus {
    pub total_sales: u64,
    pub activations: u64,
}

/// Everything about a game that outlives its creation request.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSpecification {
    pub game_id: GameId,
    pub name: String,
    pub password: String,
    pub description: String,
    pub modes: ModeCombination,
    pub difficulty: Difficulty,
    pub max_players: u8,
    pub level_range: Option<LevelRange>,
    /// Unix time in seconds.
    pub created_at: i64,
}

/// A player's `/players`: set the number the character's game is scaled for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPlayers {
    pub character_id: CharacterId,
    /// `None` when the player gave no number. Control judges it, so that a realm that does not
    /// allow the command answers every form of it the same way.
    pub players: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetGamePlayers {
    pub gsid: Gsid,
    pub game_id: GameId,
    pub players: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostGame {
    pub gsid: Gsid,
    pub game: GameSpecification,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmitCharacter {
    pub gsid: Gsid,
    pub game_id: GameId,
    pub account_id: AccountId,
    pub lease: Lease,
    pub player: Player,
    pub save_version: i64,
    pub save: SaveBytes,
}

/// Committing is idempotent: a request that repeats the newest committed save (same lease, and
/// version `expected_version + 1` holds these bytes) is answered with that version. A worker
/// repeats a request whose reply it did not get.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSave {
    pub lease: Lease,
    pub expected_version: i64,
    pub save: SaveBytes,
    pub reason: SaveReason,
    /// A Stone of Jordan sale that must be committed together with the seller's save.
    pub sale: Option<SojSale>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SojSale {
    /// Stable across retries, so that a repeated delivery counts once.
    pub event_id: EventId,
    pub gsid: Gsid,
    pub game_id: GameId,
    pub worker_id: WorkerId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveCommitted {
    pub version: i64,
    /// Present when the request carried a sale.
    pub dclone: Option<DCloneStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseCharacter {
    pub lease: Lease,
}

/// A character save. Travels as base64 and never appears in logs.
#[derive(Clone, PartialEq, Eq)]
pub struct SaveBytes(pub Vec<u8>);

impl fmt::Debug for SaveBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SaveBytes({} bytes)", self.0.len())
    }
}

impl Serialize for SaveBytes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use base64::Engine;
        serializer.serialize_str(&base64::prelude::BASE64_STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for SaveBytes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use base64::Engine;
        let text = String::deserialize(deserializer)?;
        base64::prelude::BASE64_STANDARD
            .decode(text)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

/// `Debug` for messages that hold a password or a ticket: it names the message only.
macro_rules! opaque_debug {
    ($($name:ident),+ $(,)?) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    )+};
}

opaque_debug!(
    CreateGame,
    JoinGame,
    JoinGranted,
    RedeemTicket,
    RedeemedTicket,
    Route,
    GameSpecification
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_do_not_appear_in_debug_output() {
        let ticket = JoinGranted {
            token: 0x1234,
            hash: 0xDEAD_BEEF,
        };
        assert_eq!(format!("{ticket:?}"), "JoinGranted { .. }");
        let save = SaveBytes(vec![1, 2, 3]);
        assert_eq!(format!("{save:?}"), "SaveBytes(3 bytes)");
        let text = serde_json::to_string(&save).unwrap();
        assert_eq!(serde_json::from_str::<SaveBytes>(&text).unwrap(), save);
    }
}
