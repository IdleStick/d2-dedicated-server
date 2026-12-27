use crate::{CharacterMode, Difficulty, Edition, ModeCombination, Progression};

/// What a character brings to a join check.
///
/// How a character unlocks a difficulty is decided elsewhere, from save data; the thresholds are
/// still under research.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharacterEligibility {
    pub modes: ModeCombination,
    pub highest_unlocked_difficulty: Difficulty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameRequirements {
    pub modes: ModeCombination,
    pub difficulty: Difficulty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum JoinRejection {
    #[error("{character:?} character cannot join a {game:?} game")]
    EditionMismatch { character: Edition, game: Edition },
    #[error("{character:?} character cannot join a {game:?} game")]
    ProgressionMismatch {
        character: Progression,
        game: Progression,
    },
    #[error("{character:?} character cannot join a {game:?} game")]
    CharacterModeMismatch {
        character: CharacterMode,
        game: CharacterMode,
    },
    #[error("character has unlocked up to {highest_unlocked:?}, game is {requested:?}")]
    DifficultyLocked {
        highest_unlocked: Difficulty,
        requested: Difficulty,
    },
}

pub fn check_join(
    character: &CharacterEligibility,
    game: &GameRequirements,
) -> Result<(), JoinRejection> {
    let (own, required) = (character.modes, game.modes);
    if own.edition != required.edition {
        return Err(JoinRejection::EditionMismatch {
            character: own.edition,
            game: required.edition,
        });
    }
    if own.progression != required.progression {
        return Err(JoinRejection::ProgressionMismatch {
            character: own.progression,
            game: required.progression,
        });
    }
    if own.character_mode != required.character_mode {
        return Err(JoinRejection::CharacterModeMismatch {
            character: own.character_mode,
            game: required.character_mode,
        });
    }
    if game.difficulty > character.highest_unlocked_difficulty {
        return Err(JoinRejection::DifficultyLocked {
            highest_unlocked: character.highest_unlocked_difficulty,
            requested: game.difficulty,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_combinations() -> Vec<ModeCombination> {
        let mut all = Vec::new();
        for &edition in Edition::ALL {
            for &progression in Progression::ALL {
                for &character_mode in CharacterMode::ALL {
                    all.push(ModeCombination {
                        edition,
                        progression,
                        character_mode,
                    });
                }
            }
        }
        all
    }

    #[test]
    fn joins_only_when_all_modes_are_equal() {
        let all = all_combinations();
        assert_eq!(all.len(), 8);
        for &own in &all {
            for &required in &all {
                let result = check_join(
                    &CharacterEligibility {
                        modes: own,
                        highest_unlocked_difficulty: Difficulty::Hell,
                    },
                    &GameRequirements {
                        modes: required,
                        difficulty: Difficulty::Normal,
                    },
                );
                assert_eq!(result.is_ok(), own == required, "{own:?} -> {required:?}");
            }
        }
    }

    #[test]
    fn difficulty_must_be_unlocked() {
        let modes = all_combinations()[0];
        for &unlocked in Difficulty::ALL {
            for &requested in Difficulty::ALL {
                let result = check_join(
                    &CharacterEligibility {
                        modes,
                        highest_unlocked_difficulty: unlocked,
                    },
                    &GameRequirements {
                        modes,
                        difficulty: requested,
                    },
                );
                let expected = if requested <= unlocked {
                    Ok(())
                } else {
                    Err(JoinRejection::DifficultyLocked {
                        highest_unlocked: unlocked,
                        requested,
                    })
                };
                assert_eq!(result, expected);
            }
        }
    }
}
