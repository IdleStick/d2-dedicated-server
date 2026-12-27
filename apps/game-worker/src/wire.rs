//! The packets the engine exchanges through its store: a little-endian header of size (u16),
//! type (u16) and sequence number (u32), then the body.

use realm_domain::{CharacterMode, Difficulty, Edition, ModeCombination, Progression};

const HEADER_LEN: usize = 8;
const CREATE_GAME: u16 = 0x20;
const JOIN_GAME: u16 = 0x21;
const UPDATE_GAME_INFO: u16 = 0x22;
const CLOSE_GAME: u16 = 0x23;
/// A request our patch adds to the engine (`tools/engine/d2-server.patch`).
const SET_PLAYERS: u16 = 0x40;
/// Likewise ours: one line of the realm for everyone in a game.
const SAY: u16 = 0x41;
/// The most the engine takes for one line.
const MAX_LINE: usize = 200;
const PRESENCE_ENTER: u32 = 1;
const PRESENCE_LEAVE: u32 = 2;
const PRESENCE_PRESENT: u32 = 3;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) seq: u32,
    /// Zero is success.
    pub(crate) result: u32,
    pub(crate) game: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// A character entered the game or is still in it.
    Present {
        game: u16,
        account: String,
        character: String,
        level: u8,
    },
    Left {
        game: u16,
        account: String,
        character: String,
    },
    Closed {
        game: u16,
    },
    /// A player count without a name: nothing to do.
    Population,
}

fn packet(kind: u16, seq: u32, body: &[u8]) -> Vec<u8> {
    let size = (HEADER_LEN + body.len()) as u16;
    [
        &size.to_le_bytes()[..],
        &kind.to_le_bytes(),
        &seq.to_le_bytes(),
        body,
    ]
    .concat()
}

pub(crate) fn create_game(
    seq: u32,
    name: &str,
    modes: ModeCombination,
    difficulty: Difficulty,
) -> Vec<u8> {
    let difficulty = match difficulty {
        Difficulty::Normal => 0,
        Difficulty::Nightmare => 1,
        Difficulty::Hell => 2,
    };
    let mut body = vec![
        u8::from(modes.progression == Progression::Ladder),
        u8::from(modes.edition == Edition::Expansion),
        difficulty,
        u8::from(modes.character_mode == CharacterMode::Hardcore),
    ];
    body.extend_from_slice(name.as_bytes());
    // The end of the name, then an empty password and description: the realm checks passwords
    // and shows descriptions itself, and the engine uses neither to play the game.
    body.extend_from_slice(&[0, 0, 0]);
    packet(CREATE_GAME, seq, &body)
}

/// The engine accepts a join only when the token equals the game id.
pub(crate) fn join_game(seq: u32, game: u16, account: &str, character: &str) -> Vec<u8> {
    let id = u32::from(game).to_le_bytes();
    let mut body = [id, id].concat();
    for text in [character, account] {
        body.extend_from_slice(text.as_bytes());
        body.push(0);
    }
    // No guild tag.
    body.push(0);
    packet(JOIN_GAME, seq, &body)
}

pub(crate) fn set_players(seq: u32, game: u16, players: u8) -> Vec<u8> {
    let body = [u32::from(game), u32::from(players)].map(u32::to_le_bytes);
    packet(SET_PLAYERS, seq, body.as_flattened())
}

/// Only printable ASCII reaches the game's chat.
pub(crate) fn say(seq: u32, game: u16, line: &str) -> Vec<u8> {
    let mut body = u32::from(game).to_le_bytes().to_vec();
    let printable = line.bytes().filter(|byte| (b' '..=b'~').contains(byte));
    body.extend(printable.take(MAX_LINE));
    body.push(0);
    packet(SAY, seq, &body)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> Option<u32> {
        let (head, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*head))
    }

    fn game(&mut self) -> Option<u16> {
        self.u32()?.try_into().ok()
    }

    fn text(&mut self) -> Option<String> {
        let end = self.0.iter().position(|&byte| byte == 0)?;
        let text = std::str::from_utf8(&self.0[..end]).ok()?.to_owned();
        self.0 = &self.0[end + 1..];
        Some(text)
    }
}

fn open(frame: &[u8]) -> Option<(u16, u32, Reader<'_>)> {
    let (header, body) = frame.split_first_chunk::<HEADER_LEN>()?;
    let [s0, s1, k0, k1, q0, q1, q2, q3] = *header;
    (usize::from(u16::from_le_bytes([s0, s1])) == frame.len()).then_some((
        u16::from_le_bytes([k0, k1]),
        u32::from_le_bytes([q0, q1, q2, q3]),
        Reader(body),
    ))
}

pub(crate) fn reply(frame: &[u8]) -> Option<Reply> {
    let (kind, seq, mut body) = open(frame)?;
    if ![CREATE_GAME, JOIN_GAME, SET_PLAYERS, SAY].contains(&kind) {
        return None;
    }
    Some(Reply {
        seq,
        result: body.u32()?,
        game: body.game()?,
    })
}

pub(crate) fn event(frame: &[u8]) -> Option<Event> {
    let (kind, _, mut body) = open(frame)?;
    match kind {
        CLOSE_GAME => {
            body.u32()?;
            Some(Event::Closed { game: body.game()? })
        }
        UPDATE_GAME_INFO => {
            let flag = body.u32()?;
            let game = body.game()?;
            let _players = body.u32()?;
            let level = u8::try_from(body.u32()?).unwrap_or(u8::MAX);
            let _class = body.u32()?;
            match flag {
                PRESENCE_ENTER | PRESENCE_PRESENT => Some(Event::Present {
                    game,
                    character: body.text()?,
                    account: body.text()?,
                    level,
                }),
                PRESENCE_LEAVE => Some(Event::Left {
                    game,
                    character: body.text()?,
                    account: body.text()?,
                }),
                _ => Some(Event::Population),
            }
        }
        _ => None,
    }
}
