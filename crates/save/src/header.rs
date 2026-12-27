use std::ops::Range;
use std::time::{SystemTime, UNIX_EPOCH};

use realm_domain::{CharacterMode, Difficulty, Edition, ModeCombination, Progression};

/// A character that never entered a game is exactly this long.
pub const HEADER_LEN: usize = 0x14F;
/// Realm policy rather than a client limit: far above any real save, small enough to buffer.
pub const MAX_SAVE_LEN: usize = 64 * 1024;
/// The portrait bytes of character selection.
pub const APPEARANCE_LEN: usize = 32;

const MAGIC: u32 = 0xAA55_AA55;
/// The layout version 1.10 and later write.
const VERSION: u32 = 0x60;

const MAGIC_AT: usize = 0x00;
const VERSION_AT: usize = 0x04;
const SIZE_AT: usize = 0x08;
const CHECKSUM_AT: usize = 0x0C;
const NAME: Range<usize> = 0x14..0x24;
const STATUS_AT: usize = 0x24;
const CLASS_AT: usize = 0x28;
const STAT_COUNT_AT: usize = 0x29;
const SKILL_COUNT_AT: usize = 0x2A;
const LEVEL_AT: usize = 0x2B;
const CREATED_AT: usize = 0x2C;
const PLAYED_AT: usize = 0x30;
const APPEARANCE: Range<usize> = 0x88..0x88 + APPEARANCE_LEN;

/// What the client puts at the two counts of a new character.
const STAT_COUNT: u8 = 16;
const SKILL_COUNT: u8 = 30;
/// The client's portrait of a character with nothing equipped; the second half is all 0xFF.
const NEW_APPEARANCE: [u8; 16] = [
    1, 1, 1, 1, 1, 0xFF, 0xFF, 0xFF, 1, 1, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];

const STATUS_NEW: u16 = 0x01;
const STATUS_HARDCORE: u16 = 0x04;
const STATUS_DIED: u16 = 0x08;
const STATUS_EXPANSION: u16 = 0x20;
const STATUS_LADDER: u16 = 0x40;
const PROGRESSION_SHIFT: u16 = 8;
const PROGRESSION_MASK: u16 = 0x1F;

const HIGHEST_CLASS: u8 = 6;
/// Druid and Assassin exist only in Lord of Destruction.
const FIRST_EXPANSION_CLASS: u8 = 5;
const HIGHEST_LEVEL: u8 = 99;

const MIN_NAME_LEN: usize = 2;
const MAX_NAME_LEN: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("a character name has 2 to 15 characters")]
    Length,
    #[error("a character name has letters and at most one '-' or '_'")]
    Characters,
    #[error("a character name cannot start or end with '-' or '_'")]
    SeparatorAtEnd,
}

/// The rules the client's creation screen enforces; the server must enforce them itself.
pub fn validate_name(name: &str) -> Result<(), NameError> {
    let bytes = name.as_bytes();
    if !(MIN_NAME_LEN..=MAX_NAME_LEN).contains(&bytes.len()) {
        return Err(NameError::Length);
    }
    let is_separator = |byte: &u8| matches!(byte, b'-' | b'_');
    if !bytes
        .iter()
        .all(|byte| byte.is_ascii_alphabetic() || is_separator(byte))
        || bytes.iter().filter(|byte| is_separator(byte)).count() > 1
    {
        return Err(NameError::Characters);
    }
    if bytes.first().is_some_and(is_separator) || bytes.last().is_some_and(is_separator) {
        return Err(NameError::SeparatorAtEnd);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NewCharacterError {
    #[error(transparent)]
    Name(#[from] NameError),
    #[error("class {0} does not exist")]
    Class(u8),
    #[error("class {0} needs an expansion character")]
    ExpansionClass(u8),
}

/// The save the 1.14d client writes for a character it has just created. `class` is the client's
/// numbering, 0 (Amazon) to 6 (Assassin).
pub fn new_character(
    name: &str,
    class: u8,
    hardcore: bool,
    expansion: bool,
    ladder: bool,
) -> Result<Vec<u8>, NewCharacterError> {
    validate_name(name)?;
    if class > HIGHEST_CLASS {
        return Err(NewCharacterError::Class(class));
    }
    if class >= FIRST_EXPANSION_CLASS && !expansion {
        return Err(NewCharacterError::ExpansionClass(class));
    }

    let mut status = STATUS_NEW;
    for (set, flag) in [
        (hardcore, STATUS_HARDCORE),
        (expansion, STATUS_EXPANSION),
        (ladder, STATUS_LADDER),
    ] {
        if set {
            status |= flag;
        }
    }
    // The field is 32 bits of Unix time; a clock outside its range leaves the stamp empty.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u32::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0);

    let mut save = vec![0; HEADER_LEN];
    let mut put = |at: usize, bytes: &[u8]| save[at..at + bytes.len()].copy_from_slice(bytes);
    put(MAGIC_AT, &MAGIC.to_le_bytes());
    put(VERSION_AT, &VERSION.to_le_bytes());
    put(SIZE_AT, &(HEADER_LEN as u32).to_le_bytes());
    put(NAME.start, name.as_bytes());
    put(STATUS_AT, &u32::from(status).to_le_bytes());
    put(CLASS_AT, &[class]);
    put(STAT_COUNT_AT, &[STAT_COUNT]);
    put(SKILL_COUNT_AT, &[SKILL_COUNT]);
    put(LEVEL_AT, &[1]);
    put(CREATED_AT, &now.to_le_bytes());
    put(PLAYED_AT, &now.to_le_bytes());
    put(APPEARANCE.start, &NEW_APPEARANCE);
    put(APPEARANCE.start + NEW_APPEARANCE.len(), &[0xFF; 16]);
    let checksum = checksum(&save);
    save[CHECKSUM_AT..CHECKSUM_AT + 4].copy_from_slice(&checksum.to_le_bytes());
    Ok(save)
}

/// The status word of the header, which also carries the progression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status(pub u16);

impl Status {
    /// Set until the character first enters a game.
    pub fn is_new(self) -> bool {
        self.0 & STATUS_NEW != 0
    }

    pub fn hardcore(self) -> bool {
        self.0 & STATUS_HARDCORE != 0
    }

    pub fn died(self) -> bool {
        self.0 & STATUS_DIED != 0
    }

    pub fn expansion(self) -> bool {
        self.0 & STATUS_EXPANSION != 0
    }

    pub fn ladder(self) -> bool {
        self.0 & STATUS_LADDER != 0
    }

    /// The title progression: acts completed over all difficulties.
    pub fn progression(self) -> u8 {
        ((self.0 >> PROGRESSION_SHIFT) & PROGRESSION_MASK) as u8
    }

    /// The modes the header says the character plays in.
    pub fn modes(self) -> ModeCombination {
        ModeCombination {
            edition: if self.expansion() {
                Edition::Expansion
            } else {
                Edition::Classic
            },
            progression: if self.ladder() {
                Progression::Ladder
            } else {
                Progression::NonLadder
            },
            character_mode: if self.hardcore() {
                CharacterMode::Hardcore
            } else {
                CharacterMode::Softcore
            },
        }
    }

    /// A hardcore character that died cannot be played again.
    pub fn dead(self) -> bool {
        self.hardcore() && self.died()
    }

    /// As the client offers it on its difficulty screen.
    pub fn highest_difficulty(self) -> Difficulty {
        let (nightmare, hell) = if self.expansion() { (5, 10) } else { (4, 8) };
        match self.progression() {
            done if done >= hell => Difficulty::Hell,
            done if done >= nightmare => Difficulty::Nightmare,
            _ => Difficulty::Normal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Length of the whole save in bytes.
    pub size: usize,
    pub name: String,
    pub class: u8,
    pub level: u8,
    pub status: Status,
    pub appearance: [u8; APPEARANCE_LEN],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SaveError {
    #[error("a save of {0} bytes is shorter than its header")]
    TooShort(usize),
    #[error("a save of {0} bytes is too long")]
    TooLong(usize),
    #[error("not a character save")]
    BadMagic,
    #[error("save version {0} is not supported")]
    UnsupportedVersion(u32),
    #[error("the save declares {declared} bytes and has {actual}")]
    SizeMismatch { declared: u32, actual: usize },
    #[error("the save checksum is wrong")]
    BadChecksum,
    #[error("the save holds an unusable character name")]
    BadName,
    #[error("class {0} does not exist")]
    BadClass(u8),
    #[error("level {0} is out of range")]
    BadLevel(u8),
}

/// Checks a save from an untrusted source and reads what the realm needs from its header. The
/// checksum only detects damage: it authenticates nothing.
pub fn inspect(save: &[u8]) -> Result<Summary, SaveError> {
    if save.len() > MAX_SAVE_LEN {
        return Err(SaveError::TooLong(save.len()));
    }
    let header: &[u8; HEADER_LEN] = save.first_chunk().ok_or(SaveError::TooShort(save.len()))?;
    let word = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    if word(MAGIC_AT) != MAGIC {
        return Err(SaveError::BadMagic);
    }
    if word(VERSION_AT) != VERSION {
        return Err(SaveError::UnsupportedVersion(word(VERSION_AT)));
    }
    let declared = word(SIZE_AT);
    if usize::try_from(declared) != Ok(save.len()) {
        return Err(SaveError::SizeMismatch {
            declared,
            actual: save.len(),
        });
    }
    if word(CHECKSUM_AT) != checksum(save) {
        return Err(SaveError::BadChecksum);
    }

    let field = &header[NAME];
    let end = field
        .iter()
        .position(|&byte| byte == 0)
        .ok_or(SaveError::BadName)?;
    let name = std::str::from_utf8(&field[..end]).map_err(|_| SaveError::BadName)?;
    validate_name(name).map_err(|_| SaveError::BadName)?;
    let class = header[CLASS_AT];
    let expansion = header[STATUS_AT] & (STATUS_EXPANSION as u8) != 0;
    if class > HIGHEST_CLASS || (class >= FIRST_EXPANSION_CLASS && !expansion) {
        return Err(SaveError::BadClass(class));
    }
    let level = header[LEVEL_AT];
    if !(1..=HIGHEST_LEVEL).contains(&level) {
        return Err(SaveError::BadLevel(level));
    }
    let mut appearance = [0; APPEARANCE_LEN];
    appearance.copy_from_slice(&header[APPEARANCE]);

    Ok(Summary {
        size: save.len(),
        name: name.to_owned(),
        class,
        level,
        // The upper half of the field is not used.
        status: Status(u16::from_le_bytes([
            header[STATUS_AT],
            header[STATUS_AT + 1],
        ])),
        appearance,
    })
}

/// The Expansion form of a Classic save, made as the client converts its own single player saves:
/// the status bit and the checksum, nothing else. The sections an Expansion save adds after the
/// corpse are optional to the game, which writes them at its next save.
pub fn to_expansion(save: &[u8]) -> Result<Vec<u8>, SaveError> {
    with_status(save, |status| status | STATUS_EXPANSION)
}

/// The save of a ladder character whose season ended: without the ladder bit, which the engine
/// compares with the game's. A save that never had it comes back as it was.
pub fn to_non_ladder(save: &[u8]) -> Result<Vec<u8>, SaveError> {
    with_status(save, |status| status & !STATUS_LADDER)
}

/// The save with another status word and the checksum that goes with it.
fn with_status(save: &[u8], change: impl FnOnce(u16) -> u16) -> Result<Vec<u8>, SaveError> {
    let status = change(inspect(save)?.status.0);
    let mut changed = save.to_vec();
    changed[STATUS_AT..STATUS_AT + 2].copy_from_slice(&status.to_le_bytes());
    Ok(sealed(changed))
}

/// The save with the checksum that goes with its bytes, for a save that was changed.
pub fn sealed(mut save: Vec<u8>) -> Vec<u8> {
    let sum = checksum(&save);
    if let Some(field) = save.get_mut(CHECKSUM_AT..CHECKSUM_AT + 4) {
        field.copy_from_slice(&sum.to_le_bytes());
    }
    save
}

/// The client's rotate-and-add checksum, taken with its own field as zero.
pub(crate) fn checksum(save: &[u8]) -> u32 {
    save.iter().enumerate().fold(0, |sum: u32, (at, &byte)| {
        let in_checksum = (CHECKSUM_AT..CHECKSUM_AT + 4).contains(&at);
        let byte = if in_checksum { 0 } else { byte };
        sum.rotate_left(1).wrapping_add(byte.into())
    })
}
