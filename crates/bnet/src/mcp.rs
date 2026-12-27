//! The realm (MCP) protocol. Layouts follow the client's `D2MCPClient` senders (`ToMCP.cpp`) and
//! receivers (`McpConnect.cpp`).

use crate::frame::{MCP_HEADER, MCP_MAX_FRAME};
use crate::wire::{Reader, Writer, codes};
use crate::{DecodeError, EncodeError, Secret};

/// Status of a game list entry that ends the list. The client also reads -1 as an error.
pub const GAME_LIST_END: u32 = 0xffff_fffe;
/// Game info status for a game the realm does not know.
pub const GAME_UNKNOWN: u32 = 0xffff_ffff;
/// Player slots in the game info reply.
pub const GAME_INFO_SLOTS: usize = 16;
/// Difficulty bits of the create game flags.
pub const GAME_FLAG_NIGHTMARE: u32 = 0x1000;
pub const GAME_FLAG_HELL: u32 = 0x2000;

/// The name field of a ladder entry, its closing zero included. The client takes at most this.
const LADDER_NAME_LEN: usize = 16;
/// Bits of a ladder entry's status word, above the class in the low four.
const LADDER_DIED: u32 = 0x10;
const LADDER_HARDCORE: u32 = 0x20;
const LADDER_EXPANSION: u32 = 0x40;
const LADDER_TITLE_SHIFT: u32 = 8;
const LADDER_LEVEL_SHIFT: u32 = 16;

mod id {
    pub(super) const STARTUP: u8 = 0x01;
    pub(super) const CHAR_CREATE: u8 = 0x02;
    pub(super) const CREATE_GAME: u8 = 0x03;
    pub(super) const JOIN_GAME: u8 = 0x04;
    pub(super) const GAME_LIST: u8 = 0x05;
    pub(super) const GAME_INFO: u8 = 0x06;
    pub(super) const CHAR_LOGON: u8 = 0x07;
    pub(super) const CHAR_DELETE: u8 = 0x0a;
    pub(super) const LADDER: u8 = 0x11;
    pub(super) const MOTD: u8 = 0x12;
    pub(super) const CANCEL_CREATE: u8 = 0x13;
    pub(super) const CREATE_QUEUE: u8 = 0x14;
    pub(super) const CHAR_RANK: u8 = 0x16;
    pub(super) const CHAR_LIST: u8 = 0x17;
    pub(super) const CHAR_UPGRADE: u8 = 0x18;
    pub(super) const CHAR_LIST_2: u8 = 0x19;
}

codes!(
    /// Any non-zero value stops the client before it asks for the character list.
    StartupResult {
        Ok = 0x00,
        /// "Unable to connect to the realm".
        Unavailable = 0x02,
        CdKeyBanned = 0x7e,
        TemporarilyBanned = 0x7f,
    }
);
codes!(
    /// The client names only `NameExists`; every other failure gets one generic popup.
    CharCreateResult {
        Ok = 0x00,
        NameExists = 0x14,
        Invalid = 0x15,
    }
);
codes!(CharLogonResult {
    Ok = 0x00,
    /// Returns to character select, keeping the realm connection.
    NotFound = 0x46,
    Failed = 0x7a,
    /// The character expired; the client drops the realm connection.
    Expired = 0x7b,
});
codes!(CharDeleteResult {
    Ok = 0x00,
    NotFound = 0x49,
});
codes!(CharUpgradeResult {
    Ok = 0x00,
});
codes!(CreateGameResult {
    Ok = 0x00,
    InvalidName = 0x1e,
    NameExists = 0x1f,
    ServersDown = 0x20,
    DeadHardcore = 0x6e,
});
codes!(JoinGameResult {
    Ok = 0x00,
    WrongPassword = 0x29,
    NoSuchGame = 0x2a,
    GameFull = 0x2b,
    LevelRestriction = 0x2c,
    HardcoreMismatch = 0x71,
    NeedsNightmare = 0x73,
    NeedsHell = 0x74,
    ClassicIntoExpansion = 0x78,
    ExpansionIntoClassic = 0x79,
    LadderMismatch = 0x7d,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientMessage {
    /// The ticket of `SID_LOGONREALMEX`, echoed back.
    Startup {
        cookie: Secret<u32>,
        status: u32,
        chunk1: Secret<[u32; 2]>,
        chunk2: Secret<[u32; 12]>,
        unique_name: String,
    },
    CharCreate {
        class: u32,
        flags: u16,
        name: String,
    },
    CreateGame {
        request_id: u16,
        flags: u32,
        /// The client always sends 1.
        unknown: u8,
        /// 0xff: no restriction.
        level_difference: u8,
        max_players: u8,
        name: String,
        password: String,
        description: String,
    },
    JoinGame {
        request_id: u16,
        name: String,
        password: String,
    },
    GameList {
        request_id: u16,
        filter: u32,
        search: String,
    },
    GameInfo {
        request_id: u16,
        name: String,
    },
    CharLogon {
        name: String,
    },
    CharDelete {
        request_id: u16,
        name: String,
    },
    /// Asks for the rows of one board from `first`, counted from 0.
    Ladder {
        filter: u8,
        first: u16,
    },
    Motd,
    CancelCreate,
    /// Asks where a character stands. The answer is a ladder table.
    CharRank {
        hardcore: u32,
        expansion: u32,
        name: String,
    },
    CharList {
        count: u32,
    },
    CharUpgrade {
        name: String,
    },
    CharList2 {
        count: u32,
    },
    Unknown {
        id: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameListEntry {
    pub request_id: u16,
    pub index: u32,
    pub players: u8,
    pub status: u32,
    pub name: String,
    pub description: String,
}

impl GameListEntry {
    /// The entry that closes a game list.
    pub fn end(request_id: u16) -> Self {
        Self {
            request_id,
            index: 0,
            players: 0,
            status: GAME_LIST_END,
            name: String::new(),
            description: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GamePlayer {
    pub class: u8,
    pub level: u8,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfo {
    pub request_id: u16,
    pub status: u32,
    pub uptime_seconds: u32,
    pub level: u8,
    pub level_difference: u8,
    pub max_players: u8,
    pub description: String,
    pub players: Vec<GamePlayer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterEntry {
    pub name: String,
    /// From [`crate::statstring::character`].
    pub statstring: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharList {
    /// The client offers "create" only while it has fewer characters than this.
    pub max_allowed: u16,
    /// Characters on the account, below 256.
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMessage {
    Startup(StartupResult),
    CharCreate(CharCreateResult),
    CreateGame {
        request_id: u16,
        token: Secret<u16>,
        result: CreateGameResult,
    },
    JoinGame {
        request_id: u16,
        token: Secret<u16>,
        /// Address octets in network order. All zero means the join failed.
        address: [u8; 4],
        game_hash: Secret<u32>,
        result: JoinGameResult,
    },
    GameList(GameListEntry),
    GameInfo(GameInfo),
    CharLogon(CharLogonResult),
    CharDelete {
        request_id: u16,
        result: CharDeleteResult,
    },
    /// One piece of a ladder table. All zeroes makes the client say that the player it searched
    /// for is not on the ladder.
    Ladder {
        filter: u8,
        total: u16,
        offset: u16,
        data: Vec<u8>,
    },
    Motd {
        unknown: u8,
        text: String,
    },
    /// Position in the game creation queue.
    CreateQueue(u32),
    CharList {
        list: CharList,
        characters: Vec<CharacterEntry>,
    },
    CharUpgrade(CharUpgradeResult),
    /// Character list with the expiry time of each character.
    CharList2 {
        list: CharList,
        characters: Vec<(u32, CharacterEntry)>,
    },
    Unknown {
        id: u8,
    },
}

impl ClientMessage {
    pub fn decode(id: u8, body: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(body);
        Ok(match id {
            id::STARTUP => Self::Startup {
                cookie: Secret(r.u32()?),
                status: r.u32()?,
                chunk1: Secret(r.words()?),
                chunk2: Secret(r.words()?),
                unique_name: r.text()?,
            },
            id::CHAR_CREATE => Self::CharCreate {
                class: r.u32()?,
                flags: r.u16()?,
                name: r.text()?,
            },
            id::CREATE_GAME => Self::CreateGame {
                request_id: r.u16()?,
                flags: r.u32()?,
                unknown: r.u8()?,
                level_difference: r.u8()?,
                max_players: r.u8()?,
                name: r.text()?,
                password: r.text()?,
                description: r.text()?,
            },
            id::JOIN_GAME => Self::JoinGame {
                request_id: r.u16()?,
                name: r.text()?,
                password: r.text()?,
            },
            id::GAME_LIST => Self::GameList {
                request_id: r.u16()?,
                filter: r.u32()?,
                search: r.text()?,
            },
            id::GAME_INFO => Self::GameInfo {
                request_id: r.u16()?,
                name: r.text()?,
            },
            id::CHAR_LOGON => Self::CharLogon { name: r.text()? },
            id::CHAR_DELETE => Self::CharDelete {
                request_id: r.u16()?,
                name: r.text()?,
            },
            id::LADDER => Self::Ladder {
                filter: r.u8()?,
                first: r.u16()?,
            },
            id::MOTD => Self::Motd,
            id::CANCEL_CREATE => Self::CancelCreate,
            id::CHAR_RANK => Self::CharRank {
                hardcore: r.u32()?,
                expansion: r.u32()?,
                name: r.text()?,
            },
            id::CHAR_LIST => Self::CharList { count: r.u32()? },
            id::CHAR_UPGRADE => Self::CharUpgrade { name: r.text()? },
            id::CHAR_LIST_2 => Self::CharList2 { count: r.u32()? },
            id => Self::Unknown { id },
        })
    }

    pub fn id(&self) -> u8 {
        match self {
            Self::Startup { .. } => id::STARTUP,
            Self::CharCreate { .. } => id::CHAR_CREATE,
            Self::CreateGame { .. } => id::CREATE_GAME,
            Self::JoinGame { .. } => id::JOIN_GAME,
            Self::GameList { .. } => id::GAME_LIST,
            Self::GameInfo { .. } => id::GAME_INFO,
            Self::CharLogon { .. } => id::CHAR_LOGON,
            Self::CharDelete { .. } => id::CHAR_DELETE,
            Self::Ladder { .. } => id::LADDER,
            Self::Motd => id::MOTD,
            Self::CancelCreate => id::CANCEL_CREATE,
            Self::CharRank { .. } => id::CHAR_RANK,
            Self::CharList { .. } => id::CHAR_LIST,
            Self::CharUpgrade { .. } => id::CHAR_UPGRADE,
            Self::CharList2 { .. } => id::CHAR_LIST_2,
            Self::Unknown { id } => *id,
        }
    }

    /// The whole frame.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::with_header(&[0; MCP_HEADER]);
        match self {
            Self::Startup {
                cookie,
                status,
                chunk1,
                chunk2,
                unique_name,
            } => {
                w.u32(cookie.0);
                w.u32(*status);
                w.words(&chunk1.0);
                w.words(&chunk2.0);
                w.text(unique_name);
            }
            Self::CharCreate { class, flags, name } => {
                w.u32(*class);
                w.u16(*flags);
                w.text(name);
            }
            Self::CreateGame {
                request_id,
                flags,
                unknown,
                level_difference,
                max_players,
                name,
                password,
                description,
            } => {
                w.u16(*request_id);
                w.u32(*flags);
                w.u8(*unknown);
                w.u8(*level_difference);
                w.u8(*max_players);
                w.text(name);
                w.text(password);
                w.text(description);
            }
            Self::JoinGame {
                request_id,
                name,
                password,
            } => {
                w.u16(*request_id);
                w.text(name);
                w.text(password);
            }
            Self::GameList {
                request_id,
                filter,
                search,
            } => {
                w.u16(*request_id);
                w.u32(*filter);
                w.text(search);
            }
            Self::GameInfo { request_id, name } | Self::CharDelete { request_id, name } => {
                w.u16(*request_id);
                w.text(name);
            }
            Self::CharLogon { name } | Self::CharUpgrade { name } => w.text(name),
            Self::Ladder { filter, first } => {
                w.u8(*filter);
                w.u16(*first);
            }
            Self::CharRank {
                hardcore,
                expansion,
                name,
            } => {
                w.u32(*hardcore);
                w.u32(*expansion);
                w.text(name);
            }
            Self::CharList { count } | Self::CharList2 { count } => w.u32(*count),
            Self::Motd | Self::CancelCreate | Self::Unknown { .. } => {}
        }
        seal(w, self.id())
    }
}

impl ServerMessage {
    pub fn decode(id: u8, body: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(body);
        Ok(match id {
            id::STARTUP => Self::Startup(r.u32()?.into()),
            id::CHAR_CREATE => Self::CharCreate(r.u32()?.into()),
            id::CREATE_GAME => {
                let request_id = r.u16()?;
                let token = Secret(r.u16()?);
                r.u16()?;
                Self::CreateGame {
                    request_id,
                    token,
                    result: r.u32()?.into(),
                }
            }
            id::JOIN_GAME => {
                let request_id = r.u16()?;
                let token = Secret(r.u16()?);
                r.u16()?;
                Self::JoinGame {
                    request_id,
                    token,
                    address: r.array()?,
                    game_hash: Secret(r.u32()?),
                    result: r.u32()?.into(),
                }
            }
            id::GAME_LIST => Self::GameList(GameListEntry {
                request_id: r.u16()?,
                index: r.u32()?,
                players: r.u8()?,
                status: r.u32()?,
                name: r.text()?,
                description: r.text()?,
            }),
            id::GAME_INFO => Self::GameInfo(decode_game_info(&mut r)?),
            id::CHAR_LOGON => Self::CharLogon(r.u32()?.into()),
            id::CHAR_DELETE => Self::CharDelete {
                request_id: r.u16()?,
                result: r.u32()?.into(),
            },
            id::LADDER => {
                let filter = r.u8()?;
                let total = r.u16()?;
                let length = r.u16()?;
                Self::Ladder {
                    filter,
                    total,
                    offset: r.u16()?,
                    data: r.take(length.into())?.to_vec(),
                }
            }
            id::MOTD => Self::Motd {
                unknown: r.u8()?,
                text: r.text()?,
            },
            id::CREATE_QUEUE => Self::CreateQueue(r.u32()?),
            id::CHAR_LIST => {
                let (list, count) = decode_list_header(&mut r)?;
                Self::CharList {
                    list,
                    characters: (0..count)
                        .map(|_| decode_character(&mut r))
                        .collect::<Result<_, _>>()?,
                }
            }
            id::CHAR_UPGRADE => Self::CharUpgrade(r.u32()?.into()),
            id::CHAR_LIST_2 => {
                let (list, count) = decode_list_header(&mut r)?;
                Self::CharList2 {
                    list,
                    characters: (0..count)
                        .map(|_| Ok((r.u32()?, decode_character(&mut r)?)))
                        .collect::<Result<_, DecodeError>>()?,
                }
            }
            id => Self::Unknown { id },
        })
    }

    pub fn id(&self) -> u8 {
        match self {
            Self::Startup(_) => id::STARTUP,
            Self::CharCreate(_) => id::CHAR_CREATE,
            Self::CreateGame { .. } => id::CREATE_GAME,
            Self::JoinGame { .. } => id::JOIN_GAME,
            Self::GameList(_) => id::GAME_LIST,
            Self::GameInfo(_) => id::GAME_INFO,
            Self::CharLogon(_) => id::CHAR_LOGON,
            Self::CharDelete { .. } => id::CHAR_DELETE,
            Self::Ladder { .. } => id::LADDER,
            Self::Motd { .. } => id::MOTD,
            Self::CreateQueue(_) => id::CREATE_QUEUE,
            Self::CharList { .. } => id::CHAR_LIST,
            Self::CharUpgrade(_) => id::CHAR_UPGRADE,
            Self::CharList2 { .. } => id::CHAR_LIST_2,
            Self::Unknown { id } => *id,
        }
    }

    /// The whole frame.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::with_header(&[0; MCP_HEADER]);
        match self {
            Self::Startup(result) => w.u32(result.code()),
            Self::CharCreate(result) => w.u32(result.code()),
            Self::CharLogon(result) => w.u32(result.code()),
            Self::CharUpgrade(result) => w.u32(result.code()),
            Self::CreateGame {
                request_id,
                token,
                result,
            } => {
                w.u16(*request_id);
                w.u16(token.0);
                w.u16(0);
                w.u32(result.code());
            }
            Self::JoinGame {
                request_id,
                token,
                address,
                game_hash,
                result,
            } => {
                w.u16(*request_id);
                w.u16(token.0);
                w.u16(0);
                w.raw(address);
                w.u32(game_hash.0);
                w.u32(result.code());
            }
            Self::GameList(entry) => {
                w.u16(entry.request_id);
                w.u32(entry.index);
                w.u8(entry.players);
                w.u32(entry.status);
                w.text(&entry.name);
                w.text(&entry.description);
            }
            Self::GameInfo(info) => encode_game_info(&mut w, info),
            Self::CharDelete { request_id, result } => {
                w.u16(*request_id);
                w.u32(result.code());
            }
            Self::Ladder {
                filter,
                total,
                offset,
                data,
            } => {
                w.u8(*filter);
                w.u16(*total);
                let length = w.count(data.len());
                w.u16(length);
                w.u16(*offset);
                w.raw(data);
            }
            Self::Motd { unknown, text } => {
                w.u8(*unknown);
                w.text(text);
            }
            Self::CreateQueue(position) => w.u32(*position),
            Self::CharList { list, characters } => {
                encode_list_header(&mut w, list, characters.len());
                for entry in characters {
                    encode_character(&mut w, entry);
                }
            }
            Self::CharList2 { list, characters } => {
                encode_list_header(&mut w, list, characters.len());
                for (expires, entry) in characters {
                    w.u32(*expires);
                    encode_character(&mut w, entry);
                }
            }
            Self::Unknown { .. } => {}
        }
        seal(w, self.id())
    }
}

fn seal(w: Writer, id: u8) -> Result<Vec<u8>, EncodeError> {
    let mut frame = w.finish(MCP_MAX_FRAME)?;
    let length = u16::try_from(frame.len()).map_err(|_| EncodeError::TooLarge)?;
    frame[..2].copy_from_slice(&length.to_le_bytes());
    frame[2] = id;
    Ok(frame)
}

fn encode_list_header(w: &mut Writer, list: &CharList, returned: usize) {
    w.u16(list.max_allowed);
    w.u32(list.total);
    let returned = w.count(returned);
    w.u16(returned);
}

fn decode_list_header(r: &mut Reader<'_>) -> Result<(CharList, u16), DecodeError> {
    let list = CharList {
        max_allowed: r.u16()?,
        total: r.u32()?,
    };
    Ok((list, r.u16()?))
}

fn encode_character(w: &mut Writer, entry: &CharacterEntry) {
    w.text(&entry.name);
    w.bytes_z(&entry.statstring);
}

fn decode_character(r: &mut Reader<'_>) -> Result<CharacterEntry, DecodeError> {
    Ok(CharacterEntry {
        name: r.text()?,
        statstring: r.bytes_z()?,
    })
}

/// One character of a ladder table.
#[derive(Debug, Clone, Copy)]
pub struct LadderRow<'a> {
    /// Cut to what the field holds.
    pub name: &'a str,
    /// 0..=6.
    pub class: u8,
    pub level: u8,
    pub experience: u32,
    /// Acts completed, which gives the title.
    pub title_progression: u8,
    pub hardcore: bool,
    pub expansion: bool,
    /// Drawn greyed.
    pub died: bool,
}

/// The data of a ladder reply: one table whose first row has rank `first`, counted from 0. Laid
/// out as the client's `ReceiveLadderData` and `HandleChatListClick` read it.
pub fn ladder_table(first: u32, rows: &[LadderRow<'_>]) -> Vec<u8> {
    let mut data = Vec::new();
    let count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    for word in [first, count, LADDER_NAME_LEN as u32] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    for row in rows {
        let mut status = u32::from(row.class)
            | u32::from(row.title_progression) << LADDER_TITLE_SHIFT
            | u32::from(row.level) << LADDER_LEVEL_SHIFT;
        for (set, flag) in [
            (row.died, LADDER_DIED),
            (row.hardcore, LADDER_HARDCORE),
            (row.expansion, LADDER_EXPANSION),
        ] {
            if set {
                status |= flag;
            }
        }
        data.extend_from_slice(&u64::from(row.experience).to_le_bytes());
        data.extend_from_slice(&status.to_le_bytes());
        let mut name = [0; LADDER_NAME_LEN];
        let kept = row.name.len().min(LADDER_NAME_LEN - 1);
        name[..kept].copy_from_slice(&row.name.as_bytes()[..kept]);
        data.extend_from_slice(&name);
    }
    data
}

fn encode_game_info(w: &mut Writer, info: &GameInfo) {
    w.u16(info.request_id);
    w.u32(info.status);
    w.u32(info.uptime_seconds);
    w.u8(info.level);
    w.u8(info.level_difference);
    w.u8(info.max_players);
    if info.players.len() > GAME_INFO_SLOTS {
        w.fail(EncodeError::Invalid("player count"));
        return;
    }
    let count = w.count(info.players.len());
    w.u8(count);
    let mut classes = [0; GAME_INFO_SLOTS];
    let mut levels = [0; GAME_INFO_SLOTS];
    for ((class, level), player) in classes.iter_mut().zip(&mut levels).zip(&info.players) {
        *class = player.class;
        *level = player.level;
    }
    w.raw(&classes);
    w.raw(&levels);
    w.text(&info.description);
    for player in &info.players {
        w.text(&player.name);
    }
}

fn decode_game_info(r: &mut Reader<'_>) -> Result<GameInfo, DecodeError> {
    let request_id = r.u16()?;
    let status = r.u32()?;
    let uptime_seconds = r.u32()?;
    let level = r.u8()?;
    let level_difference = r.u8()?;
    let max_players = r.u8()?;
    let count = usize::from(r.u8()?);
    if count > GAME_INFO_SLOTS {
        return Err(DecodeError::Invalid("player count"));
    }
    let classes: [u8; GAME_INFO_SLOTS] = r.array()?;
    let levels: [u8; GAME_INFO_SLOTS] = r.array()?;
    let description = r.text()?;
    let players = classes
        .iter()
        .zip(&levels)
        .take(count)
        .map(|(&class, &level)| {
            Ok(GamePlayer {
                class,
                level,
                name: r.text()?,
            })
        })
        .collect::<Result<_, DecodeError>>()?;
    Ok(GameInfo {
        request_id,
        status,
        uptime_seconds,
        level,
        level_difference,
        max_players,
        description,
        players,
    })
}
