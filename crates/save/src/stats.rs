//! The experience of a character, from the stats section behind the header.
//!
//! The client reads the sections in a fixed order with fixed lengths: quests, waypoints, NPC
//! introductions, then the stats (Redivivus, `PlayerSave.cpp`, `PlayerSave2.cpp::ReadStatsLong`).

use crate::header::{HEADER_LEN, MAX_SAVE_LEN};

/// Each section before the stats: its first bytes and its whole length.
const SECTIONS: [(&[u8], usize); 3] = [(b"Woo!", 298), (b"WS", 80), (&[0x01, 0x77], 52)];
const STATS_MAGIC: &[u8] = b"gf";

const STAT_ID_BITS: u32 = 9;
const STATS_END: u32 = 0x1FF;
const EXPERIENCE: u32 = 13;
/// `CSvBits` of `ItemStatCost.txt` for the stats a character saves, ids 0 to 15. None of them
/// has a parameter (table as in libd2's `attributes.zig`).
const VALUE_BITS: [u32; 16] = [10, 10, 10, 10, 10, 8, 21, 21, 21, 21, 21, 21, 7, 32, 25, 25];

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StatsError {
    #[error("the save ends inside its sections")]
    Truncated,
    #[error("a save of {0} bytes is too long")]
    TooLong(usize),
    #[error("a section before the stats is not where it belongs")]
    Section,
    #[error("stat {0} is not one a character saves")]
    UnknownStat(u32),
}

/// The experience in a save from an untrusted source. A character that never entered a game has
/// a save of the header alone, and no experience.
pub fn experience(save: &[u8]) -> Result<u32, StatsError> {
    if save.len() > MAX_SAVE_LEN {
        return Err(StatsError::TooLong(save.len()));
    }
    if save.len() == HEADER_LEN {
        return Ok(0);
    }
    let mut at = HEADER_LEN;
    for (magic, length) in SECTIONS {
        section(save, at, magic)?;
        at += length;
    }
    let mut bits = Bits {
        bytes: section(save, at, STATS_MAGIC)?,
        at: 0,
    };
    // Ends: every round consumes bits of a bounded save.
    loop {
        let id = bits.read(STAT_ID_BITS)?;
        if id == STATS_END {
            // A stat that is zero is not written.
            return Ok(0);
        }
        let width = usize::try_from(id)
            .ok()
            .and_then(|id| VALUE_BITS.get(id))
            .ok_or(StatsError::UnknownStat(id))?;
        let value = bits.read(*width)?;
        if id == EXPERIENCE {
            return Ok(value);
        }
    }
}

/// What follows the magic of the section that starts at `at`.
fn section<'a>(save: &'a [u8], at: usize, magic: &[u8]) -> Result<&'a [u8], StatsError> {
    let rest = save.get(at..).ok_or(StatsError::Truncated)?;
    if rest.len() < magic.len() {
        return Err(StatsError::Truncated);
    }
    rest.strip_prefix(magic).ok_or(StatsError::Section)
}

/// The client's bit buffer: the lowest bit of each byte first.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, width: u32) -> Result<u32, StatsError> {
        let mut value = 0;
        for bit in 0..width {
            let byte = self.bytes.get(self.at / 8).ok_or(StatsError::Truncated)?;
            value |= u32::from((byte >> (self.at % 8)) & 1) << bit;
            self.at += 1;
        }
        Ok(value)
    }
}
