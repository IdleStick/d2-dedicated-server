//! The header of a 1.14d `.d2s` character save, and the experience behind it. Items, quests and
//! skills are never read.
//!
//! Layout: `D2SaveFileHeaderStrc` of the client (Redivivus, `Fog.h`), checked against a new and a
//! played save written by the real client.

mod header;
mod stats;

pub use header::{
    APPEARANCE_LEN, HEADER_LEN, MAX_SAVE_LEN, NameError, NewCharacterError, SaveError, Status,
    Summary, inspect, new_character, sealed, to_expansion, to_non_ladder, validate_name,
};
pub use stats::{StatsError, experience};

#[cfg(test)]
mod tests;
