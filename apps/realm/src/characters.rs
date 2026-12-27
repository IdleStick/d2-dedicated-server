//! The character list of the realm connection, and how a character is drawn.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::time::{SystemTime, UNIX_EPOCH};

use realm_bnet::bncs::PRODUCT_D2XP;
use realm_bnet::mcp::{CharCreateResult, CharDeleteResult, CharLogonResult, CharacterEntry};
use realm_bnet::statstring::{self, APPEARANCE_LEN, NO_APPEARANCE};
use realm_config::MAX_LISTED_CHARACTERS;
use realm_domain::{
    AccountId, CharacterId, CharacterMode, Difficulty, Edition, ModeCombination, Progression,
};
use realm_engine_api::{CharacterSave, SaveFormat};
use realm_persistence::{Character, CharacterSummary, Conflict, NewCharacter, PersistenceError};
use realm_save::{inspect, new_character, to_expansion};

use crate::Store;
use crate::registry::Selected;

/// The layout of the saves the realm creates.
pub(crate) const SAVE_FORMAT: &str = "d2s";
/// Where the colours start in the portrait bytes of a save, after the graphics.
const COLORS_AT: usize = 16;
/// "Unable to delete", shown for every failure but an unknown character.
const DELETE_FAILED: u32 = 1;

pub(crate) fn portrait(selected: &Selected) -> statstring::Character {
    let character = &selected.character;
    let modes = character.modes;
    let mut flags = u16::from(character.summary.title_progression) << statstring::PROGRESSION_SHIFT;
    for (set, flag) in [
        (
            modes.character_mode == CharacterMode::Hardcore,
            statstring::FLAG_HARDCORE,
        ),
        (character.summary.dead, statstring::FLAG_DIED),
        (
            modes.edition == Edition::Expansion,
            statstring::FLAG_EXPANSION,
        ),
        (
            modes.progression == Progression::Ladder,
            statstring::FLAG_LADDER,
        ),
    ] {
        if set {
            flags |= flag;
        }
    }
    let saved = &character.summary.appearance;
    // A zero byte would end the statstring.
    let part = |at: usize| match saved[at] {
        0 => NO_APPEARANCE,
        byte => byte,
    };
    statstring::Character {
        realm_character_count: selected.characters_on_account,
        class: character.class,
        level: character.summary.level,
        flags,
        appearance: std::array::from_fn::<_, APPEARANCE_LEN, _>(part),
        colors: std::array::from_fn(|at| part(COLORS_AT + at)),
        guild_tag: Vec::new(),
    }
}

fn count(characters: &[Character]) -> u16 {
    u16::try_from(characters.len()).unwrap_or(u16::MAX)
}

/// Marks a character that never expires.
const NEVER_EXPIRES: u32 = u32::MAX;

/// When each character of the account expires, as the client reads it: Unix time.
async fn expiries<S: Store>(
    store: &S,
    account: AccountId,
    days: Option<NonZeroU32>,
) -> Result<HashMap<CharacterId, u32>, PersistenceError> {
    let Some(days) = days else {
        return Ok(HashMap::new());
    };
    let times = store.expiry_times(account, days.get()).await?;
    Ok(times
        .into_iter()
        .map(|(id, at)| {
            let at = u32::try_from(at.unix_timestamp()).unwrap_or(NEVER_EXPIRES);
            (id, at)
        })
        .collect())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The account's characters as list entries, each with its expiry.
pub(crate) async fn list<S: Store>(
    store: &S,
    account: AccountId,
    expiry_days: Option<NonZeroU32>,
) -> Result<Vec<(u32, CharacterEntry)>, PersistenceError> {
    let expiries = expiries(store, account, expiry_days).await?;
    let characters = store.list_characters(account).await?;
    let total = count(&characters);
    let mut entries = Vec::new();
    for character in characters.into_iter().take(MAX_LISTED_CHARACTERS as usize) {
        let selected = Selected {
            characters_on_account: total,
            character,
        };
        match statstring::character(&portrait(&selected)) {
            Ok(statstring) => entries.push((
                expiries
                    .get(&selected.character.id)
                    .copied()
                    .unwrap_or(NEVER_EXPIRES),
                CharacterEntry {
                    name: selected.character.name,
                    statstring,
                },
            )),
            Err(error) => {
                tracing::warn!(character = %selected.character.id, %error, "cannot list a character");
            }
        }
    }
    Ok(entries)
}

/// The account's character of that name, ready to be played, or what the client is told instead.
/// A classic client cannot play an expansion character.
pub(crate) async fn find<S: Store>(
    store: &S,
    account: AccountId,
    product: u32,
    expiry_days: Option<NonZeroU32>,
    name: &str,
) -> Result<Result<Selected, CharLogonResult>, PersistenceError> {
    let characters = store.list_characters(account).await?;
    let characters_on_account = count(&characters);
    let Some(character) = characters.into_iter().find(|character| {
        character.name.eq_ignore_ascii_case(name)
            && (product == PRODUCT_D2XP || character.modes.edition == Edition::Classic)
    }) else {
        return Ok(Err(CharLogonResult::NotFound));
    };
    if store.is_banned(account, character.id).await? {
        return Ok(Err(CharLogonResult::NotFound));
    }
    // Its season is being ended: it is not to be played as what it was.
    if character.modes.progression == Progression::Ladder && store.ladder_closed().await? {
        return Ok(Err(CharLogonResult::NotFound));
    }
    let expiry = expiries(store, account, expiry_days).await?;
    if expiry
        .get(&character.id)
        .is_some_and(|&at| u64::from(at) <= now())
    {
        return Ok(Err(CharLogonResult::Expired));
    }
    Ok(Ok(Selected {
        characters_on_account,
        character,
    }))
}

/// Creates a character; `flags` are the client's status bits.
pub(crate) async fn create<S: Store>(
    store: &S,
    account: AccountId,
    product: u32,
    limit: u32,
    class: u32,
    flags: u16,
    name: &str,
) -> Result<CharCreateResult, PersistenceError> {
    let set = |flag| flags & flag != 0;
    let modes = ModeCombination {
        edition: if set(statstring::FLAG_EXPANSION) {
            Edition::Expansion
        } else {
            Edition::Classic
        },
        progression: if set(statstring::FLAG_LADDER) {
            Progression::Ladder
        } else {
            Progression::NonLadder
        },
        character_mode: if set(statstring::FLAG_HARDCORE) {
            CharacterMode::Hardcore
        } else {
            CharacterMode::Softcore
        },
    };
    let expansion = modes.edition == Edition::Expansion;
    let Ok(class) = u8::try_from(class) else {
        return Ok(CharCreateResult::Invalid);
    };
    if expansion && product != PRODUCT_D2XP {
        return Ok(CharCreateResult::Invalid);
    }
    let save = new_character(
        name,
        class,
        modes.character_mode == CharacterMode::Hardcore,
        expansion,
        modes.progression == Progression::Ladder,
    );
    let Ok(bytes) = save else {
        return Ok(CharCreateResult::Invalid);
    };
    let summary = match inspect(&bytes) {
        Ok(summary) => summary,
        Err(error) => {
            tracing::error!(%error, "a new save does not read back");
            return Ok(CharCreateResult::Invalid);
        }
    };
    let character = NewCharacter {
        id: CharacterId::new(),
        account_id: account,
        name: name.to_owned(),
        name_key: name.to_ascii_lowercase(),
        class,
        modes,
        summary: CharacterSummary {
            level: summary.level,
            highest_difficulty: Difficulty::Normal,
            dead: false,
            appearance: summary.appearance,
            experience: 0,
            title_progression: summary.status.progression(),
        },
    };
    let first_save = CharacterSave {
        format: SaveFormat(SAVE_FORMAT.to_owned()),
        bytes,
    };
    match store.create_character(&character, &first_save, limit).await {
        Ok(()) => Ok(CharCreateResult::Ok),
        Err(PersistenceError::Conflict(Conflict::CharacterName)) => {
            Ok(CharCreateResult::NameExists)
        }
        Err(PersistenceError::CharacterLimit { .. } | PersistenceError::LadderClosed) => {
            Ok(CharCreateResult::Invalid)
        }
        Err(error) => Err(error),
    }
}

/// Makes one of the account's Classic characters an Expansion one; false when that is not
/// possible: not an expansion client, no such character, banned, or in a game.
pub(crate) async fn upgrade<S: Store>(
    store: &S,
    account: AccountId,
    product: u32,
    name: &str,
) -> Result<bool, PersistenceError> {
    if product != PRODUCT_D2XP {
        return Ok(false);
    }
    let characters = store.list_characters(account).await?;
    let Some(character) = characters.into_iter().find(|character| {
        character.name.eq_ignore_ascii_case(name) && character.modes.edition == Edition::Classic
    }) else {
        return Ok(false);
    };
    if store.is_banned(account, character.id).await? {
        return Ok(false);
    }
    let Some(stored) = store.latest_save(character.id).await? else {
        return Ok(false);
    };
    let converted = to_expansion(&stored.save.bytes)
        .and_then(|bytes| inspect(&bytes).map(|summary| (bytes, summary)));
    let (bytes, summary) = match converted {
        Ok(converted) => converted,
        Err(error) => {
            tracing::warn!(character = %character.id, %error, "unreadable save");
            return Ok(false);
        }
    };
    let save = CharacterSave {
        format: stored.save.format,
        bytes,
    };
    // Expansion acts count differently, so what is unlocked changes with the edition.
    let summary = CharacterSummary {
        highest_difficulty: summary.status.highest_difficulty(),
        ..character.summary
    };
    match store
        .convert_to_expansion(account, character.id, stored.version, &save, summary)
        .await
    {
        Ok(()) => Ok(true),
        Err(
            PersistenceError::NotFound
            | PersistenceError::LeaseHeld
            | PersistenceError::VersionConflict { .. },
        ) => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) async fn delete<S: Store>(
    store: &S,
    account: AccountId,
    name: &str,
) -> Result<CharDeleteResult, PersistenceError> {
    let characters = store.list_characters(account).await?;
    let Some(character) = characters
        .iter()
        .find(|character| character.name.eq_ignore_ascii_case(name))
    else {
        return Ok(CharDeleteResult::NotFound);
    };
    match store.delete_character(account, character.id).await {
        Ok(()) => Ok(CharDeleteResult::Ok),
        Err(PersistenceError::NotFound) => Ok(CharDeleteResult::NotFound),
        // Still in a game.
        Err(PersistenceError::LeaseHeld) => Ok(CharDeleteResult::Other(DELETE_FAILED)),
        Err(error) => Err(error),
    }
}
