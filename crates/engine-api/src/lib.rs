//! Engine-neutral data about game runtimes, games and saves. Save data is opaque.

use std::{collections::BTreeSet, fmt};

use realm_domain::{Difficulty, GameId, Gsid, ModeCombination, text_enum};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineDescriptor {
    pub name: String,
    pub version: String,
    pub client_version: String,
    pub os: String,
}

/// What an engine has been tested to do. The default declares nothing as supported.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineCapabilities {
    pub supported_modes: BTreeSet<ModeCombination>,
    pub supported_difficulties: BTreeSet<Difficulty>,
    pub max_concurrent_games: u32,
    pub max_players_per_game: u8,
    pub dclone_activation: bool,
    pub pandemonium_event: bool,
}

impl EngineCapabilities {
    /// Both must be declared: a game may only be scheduled on an engine tested for it.
    pub fn supports(&self, modes: &ModeCombination, difficulty: Difficulty) -> bool {
        self.supported_modes.contains(modes) && self.supported_difficulties.contains(&difficulty)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameSpec {
    pub game_id: GameId,
    pub gsid: Gsid,
    pub name: String,
    pub modes: ModeCombination,
    pub difficulty: Difficulty,
    pub max_players: u8,
}

/// Names the layout of save bytes. The realm compares it but never interprets the bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SaveFormat(pub String);

impl SaveFormat {
    /// The 1.14d character file, which the realm stores as the client writes it.
    pub const D2S: &str = "d2s";
}

#[derive(Clone, PartialEq, Eq)]
pub struct CharacterSave {
    pub format: SaveFormat,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for CharacterSave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Player data does not belong in logs.
        f.debug_struct("CharacterSave")
            .field("format", &self.format)
            .field("len", &self.bytes.len())
            .finish()
    }
}

text_enum!(
    /// Why a save was produced.
    SaveReason {
        Checkpoint = "checkpoint",
        CleanLeave = "clean_leave",
        Disconnect = "disconnect",
        Shutdown = "shutdown",
    }
);

#[cfg(test)]
mod tests {
    use realm_domain::{CharacterMode, Edition, Progression};

    use super::*;

    #[test]
    fn supports_only_declared_combinations() {
        let declared = ModeCombination {
            edition: Edition::Expansion,
            progression: Progression::NonLadder,
            character_mode: CharacterMode::Softcore,
        };
        let other = ModeCombination {
            character_mode: CharacterMode::Hardcore,
            ..declared
        };
        let mut capabilities = EngineCapabilities::default();
        assert!(!capabilities.supports(&declared, Difficulty::Normal));
        capabilities.supported_modes.insert(declared);
        capabilities
            .supported_difficulties
            .insert(Difficulty::Normal);
        assert!(capabilities.supports(&declared, Difficulty::Normal));
        assert!(!capabilities.supports(&other, Difficulty::Normal));
        assert!(!capabilities.supports(&declared, Difficulty::Hell));
    }
}
