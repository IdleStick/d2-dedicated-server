//! Game creation, joining and listing: the client's requests put to the control role, and its
//! refusals put into the codes the client shows.

use std::net::Ipv4Addr;

use realm_bnet::Secret;
use realm_bnet::mcp::{
    CreateGameResult, GAME_FLAG_HELL, GAME_FLAG_NIGHTMARE, GAME_INFO_SLOTS, GAME_UNKNOWN, GameInfo,
    GameListEntry, GamePlayer, JoinGameResult, ServerMessage,
};
use realm_domain::{CharacterMode, Difficulty, Edition, ModeCombination};
use realm_internal_api::{
    ApiError, ControlClient, CreateGame, GameDetails, GameQuery, GameSummary, JoinGame, LevelRange,
    Refusal,
};
use realm_persistence::Character;

/// The client's edit boxes.
const MAX_GAME_NAME: usize = 15;
const MAX_GAME_PASSWORD: usize = 15;
const MAX_DESCRIPTION: usize = 31;
const MAX_PLAYERS: u8 = 8;
/// "No restriction" on the wire.
const ANY_LEVEL: u8 = 0xff;
const HIGHEST_LEVEL: u8 = 99;
const MAX_LISTED_GAMES: usize = 64;
/// Outside the codes the client names, so that it shows "join failed" or "error creating game".
const JOIN_FAILED: u32 = 0x01;
const CREATE_FAILED: u32 = 0x21;

/// The fields of `MCP_CREATEGAME`.
pub(crate) struct Creation {
    pub(crate) flags: u32,
    pub(crate) level_difference: u8,
    pub(crate) max_players: u8,
    pub(crate) name: String,
    pub(crate) password: String,
    pub(crate) description: String,
}

fn fits(text: &str, limit: usize) -> bool {
    text.chars().count() <= limit && !text.chars().any(|c| c.is_ascii_control())
}

pub(crate) async fn create(
    control: &ControlClient,
    creator: &Character,
    request: Creation,
) -> CreateGameResult {
    if request.name.is_empty()
        || !fits(&request.name, MAX_GAME_NAME)
        || !fits(&request.password, MAX_GAME_PASSWORD)
        || !fits(&request.description, MAX_DESCRIPTION)
    {
        return CreateGameResult::InvalidName;
    }
    if creator.summary.dead {
        return CreateGameResult::DeadHardcore;
    }
    if !(1..=MAX_PLAYERS).contains(&request.max_players) {
        return CreateGameResult::Other(CREATE_FAILED);
    }
    let difficulty = if request.flags & GAME_FLAG_HELL != 0 {
        Difficulty::Hell
    } else if request.flags & GAME_FLAG_NIGHTMARE != 0 {
        Difficulty::Nightmare
    } else {
        Difficulty::Normal
    };
    let game = CreateGame {
        name: request.name,
        password: request.password,
        description: request.description,
        modes: creator.modes,
        difficulty,
        max_players: request.max_players,
        level_difference: (request.level_difference != ANY_LEVEL)
            .then_some(request.level_difference),
        creator: creator.id,
    };
    match control.create_game(&game).await {
        Ok(_) => CreateGameResult::Ok,
        Err(ApiError::Refused(refusal)) => match refusal {
            Refusal::GameNameTaken => CreateGameResult::NameExists,
            Refusal::NoCapacity => CreateGameResult::ServersDown,
            Refusal::CharacterDead => CreateGameResult::DeadHardcore,
            Refusal::UnknownGame
            | Refusal::WrongPassword
            | Refusal::GameFull
            | Refusal::ModeMismatch
            | Refusal::DifficultyLocked
            | Refusal::LevelOutOfRange
            | Refusal::CharacterInUse
            | Refusal::UnknownCharacter
            | Refusal::InvalidTicket
            | Refusal::StaleSave
            | Refusal::PlayersCommandOff
            | Refusal::InvalidPlayers
            | Refusal::NotInGame => CreateGameResult::Other(CREATE_FAILED),
        },
        Err(error) => {
            unavailable(&error);
            CreateGameResult::ServersDown
        }
    }
}

/// The reply to a join; `address` is where the client is told to connect.
pub(crate) async fn join(
    control: &ControlClient,
    character: &Character,
    request_id: u16,
    address: Ipv4Addr,
    name: String,
    password: String,
) -> ServerMessage {
    if character.summary.dead {
        return refused(request_id, JoinGameResult::Other(JOIN_FAILED));
    }
    let request = JoinGame {
        name,
        password,
        account_id: character.account_id,
        character_id: character.id,
    };
    let refusal = match control.join_game(&request).await {
        Ok(granted) => {
            return ServerMessage::JoinGame {
                request_id,
                token: Secret(granted.token),
                address: address.octets(),
                game_hash: Secret(granted.hash),
                result: JoinGameResult::Ok,
            };
        }
        Err(ApiError::Refused(refusal)) => refusal,
        Err(error) => {
            unavailable(&error);
            return refused(request_id, JoinGameResult::Other(JOIN_FAILED));
        }
    };
    let result = match refusal {
        Refusal::UnknownGame => JoinGameResult::NoSuchGame,
        Refusal::WrongPassword => JoinGameResult::WrongPassword,
        Refusal::GameFull => JoinGameResult::GameFull,
        Refusal::LevelOutOfRange => JoinGameResult::LevelRestriction,
        // The client has one message per kind of mismatch, so the game has to be looked up.
        Refusal::ModeMismatch | Refusal::DifficultyLocked => {
            let query = GameQuery { name: request.name };
            match control.game_details(&query).await {
                Ok(details) => mismatch(character.modes, &details.summary, refusal),
                Err(error) => {
                    tracing::debug!(%error, "cannot explain a refused join");
                    JoinGameResult::Other(JOIN_FAILED)
                }
            }
        }
        Refusal::GameNameTaken
        | Refusal::NoCapacity
        | Refusal::CharacterDead
        | Refusal::CharacterInUse
        | Refusal::UnknownCharacter
        | Refusal::InvalidTicket
        | Refusal::StaleSave
        | Refusal::PlayersCommandOff
        | Refusal::InvalidPlayers
        | Refusal::NotInGame => JoinGameResult::Other(JOIN_FAILED),
    };
    refused(request_id, result)
}

pub(crate) fn refused(request_id: u16, result: JoinGameResult) -> ServerMessage {
    ServerMessage::JoinGame {
        request_id,
        token: Secret(0),
        address: [0; 4],
        game_hash: Secret(0),
        result,
    }
}

/// The reply when no character is logged on.
pub(crate) fn refused_without_character(request_id: u16) -> ServerMessage {
    refused(request_id, JoinGameResult::Other(JOIN_FAILED))
}

fn mismatch(own: ModeCombination, game: &GameSummary, refusal: Refusal) -> JoinGameResult {
    if refusal == Refusal::DifficultyLocked {
        return match game.difficulty {
            Difficulty::Hell => JoinGameResult::NeedsHell,
            _ => JoinGameResult::NeedsNightmare,
        };
    }
    if own.edition != game.modes.edition {
        return match own.edition {
            Edition::Classic => JoinGameResult::ClassicIntoExpansion,
            Edition::Expansion => JoinGameResult::ExpansionIntoClassic,
        };
    }
    if own.progression != game.modes.progression {
        return JoinGameResult::LadderMismatch;
    }
    if own.character_mode != game.modes.character_mode {
        return JoinGameResult::HardcoreMismatch;
    }
    JoinGameResult::Other(JOIN_FAILED)
}

/// The entries of a game list, its end included. Listed are the open games this character could
/// enter; a game with a password is joined by its name.
pub(crate) async fn list(
    control: &ControlClient,
    character: &Character,
    request_id: u16,
) -> Vec<GameListEntry> {
    let games = control.games().await.unwrap_or_else(|error| {
        unavailable(&error);
        Vec::new()
    });
    let open = games.into_iter().filter(|game| {
        !game.has_password
            && game.modes == character.modes
            && game.difficulty <= character.summary.highest_difficulty
            && !(character.modes.character_mode == CharacterMode::Hardcore
                && character.summary.dead)
    });
    let mut entries: Vec<_> = (1..)
        .zip(open.take(MAX_LISTED_GAMES))
        .map(|(index, game)| GameListEntry {
            request_id,
            // The client tells entries apart by this number and takes any status but the two
            // markers for a game.
            index,
            status: index,
            players: game.players,
            name: game.name,
            description: game.description,
        })
        .collect();
    entries.push(GameListEntry::end(request_id));
    entries
}

pub(crate) async fn info(
    control: &ControlClient,
    character: &Character,
    request_id: u16,
    name: String,
) -> GameInfo {
    let details = match control.game_details(&GameQuery { name }).await {
        Ok(details) if details.summary.modes == character.modes => Some(details),
        Ok(_) | Err(ApiError::Refused(_)) => None,
        Err(error) => {
            unavailable(&error);
            None
        }
    };
    match details {
        Some(details) => describe(request_id, details),
        None => GameInfo {
            request_id,
            status: GAME_UNKNOWN,
            uptime_seconds: 0,
            level: 0,
            level_difference: 0,
            max_players: 0,
            description: String::new(),
            players: Vec::new(),
        },
    }
}

fn describe(request_id: u16, details: GameDetails) -> GameInfo {
    let (level, level_difference) = details.level_range.map_or((0, ANY_LEVEL), shown_range);
    GameInfo {
        request_id,
        // Anything but the two markers.
        status: 0,
        uptime_seconds: details.age_seconds,
        level,
        level_difference,
        max_players: details.summary.max_players,
        description: details.summary.description,
        players: details
            .players
            .into_iter()
            .take(GAME_INFO_SLOTS)
            .map(|player| GamePlayer {
                class: player.class,
                level: player.level,
                name: player.character_name,
            })
            .collect(),
    }
}

/// The client shows `level - difference` to `level + difference`, cut to 1 and 99.
fn shown_range(range: LevelRange) -> (u8, u8) {
    let LevelRange { lowest, highest } = range;
    if lowest <= 1 {
        (1, highest.saturating_sub(1))
    } else if highest >= HIGHEST_LEVEL {
        (HIGHEST_LEVEL, HIGHEST_LEVEL.saturating_sub(lowest))
    } else {
        (
            u8::midpoint(lowest, highest),
            highest.saturating_sub(lowest) / 2,
        )
    }
}

fn unavailable(error: &ApiError) {
    tracing::warn!(error = %realm_service::with_causes(error), "the control role did not answer");
}
