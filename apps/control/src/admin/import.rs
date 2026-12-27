//! Loads accounts and `.d2s` characters the owner already has.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use realm_credentials::HASH_LEN;
use realm_domain::{AccountId, CharacterId, validate_account_name};
use realm_engine_api::{CharacterSave, SaveFormat};
use realm_persistence::{
    AccountRepository, CharacterSummary, Conflict, NewAccount, NewCharacter, PersistenceError,
};
use realm_save::{SaveError, inspect};
use serde::Deserialize;
use serde_json::{Value, json};

use super::change::sealed_credential;
use super::item_check;
use super::{Admin, Failure, Input, audit_entry};

/// Two hex digits per byte.
const HASH_HEX_LEN: usize = HASH_LEN * 2;

#[derive(Deserialize)]
pub(super) struct ImportAccount {
    name: String,
    /// What the realm stores for the password the player types. Never logged or audited.
    password_hash: String,
}

fn parse_hash(text: &str) -> Option<[u8; HASH_LEN]> {
    if text.len() != HASH_HEX_LEN || !text.is_ascii() {
        return None;
    }
    let mut hash = [0; HASH_LEN];
    for (byte, digits) in hash.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
    }
    Some(hash)
}

pub(super) async fn account(
    State(admin): State<Arc<Admin>>,
    Input(request): Input<ImportAccount>,
) -> Result<Json<Value>, Failure> {
    validate_account_name(&request.name).map_err(|_| Failure::Invalid(Some("name")))?;
    let hash = parse_hash(&request.password_hash).ok_or(Failure::Invalid(Some("password_hash")))?;
    let id = AccountId::new();
    let account = NewAccount {
        id,
        name_key: request.name.to_ascii_lowercase(),
        credential: sealed_credential(&admin, id, &hash)?,
        name: request.name,
    };
    let audit = audit_entry("import_account", "account", id, Some(&account.name), None);
    match admin
        .control
        .store
        .create_account_audited(&account, &audit)
        .await
    {
        Ok(()) => Ok(Json(json!({ "id": id, "name": account.name }))),
        Err(PersistenceError::Conflict(Conflict::AccountName)) => {
            Err(Failure::Conflict("account_exists"))
        }
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
pub(super) struct ImportCharacter {
    account: String,
    /// The `.d2s` file, base64.
    save: String,
}

/// The check of the save that failed.
fn invalid_field(error: SaveError) -> &'static str {
    match error {
        SaveError::TooShort(_) | SaveError::TooLong(_) | SaveError::SizeMismatch { .. } => "size",
        SaveError::BadMagic => "signature",
        SaveError::UnsupportedVersion(_) => "version",
        SaveError::BadChecksum => "checksum",
        SaveError::BadName => "name",
        SaveError::BadClass(_) => "class",
        SaveError::BadLevel(_) => "level",
    }
}

/// The save is stored as given: only its header and experience are read, for the listings. The
/// engine is asked about the items only to warn: whatever it says, the save is imported.
pub(super) async fn character(
    State(admin): State<Arc<Admin>>,
    Input(request): Input<ImportCharacter>,
) -> Result<Json<Value>, Failure> {
    let bytes = BASE64_STANDARD
        .decode(&request.save)
        .map_err(|_| Failure::Invalid(Some("save")))?;
    let header = inspect(&bytes).map_err(|error| Failure::InvalidSave(invalid_field(error)))?;
    let store = &admin.control.store;
    let account = store
        .find_account(&request.account.to_ascii_lowercase())
        .await?
        .ok_or(Failure::NotFound)?;
    // The ladder reads it; a save whose stats the realm cannot follow is still imported whole.
    let experience = realm_save::experience(&bytes).unwrap_or_else(|error| {
        tracing::warn!(%error, "experience of an imported character unreadable; stored as 0");
        0
    });
    let warnings = item_check::warnings(
        admin.context.config.game_path(&admin.executable).as_deref(),
        &admin.context.config.worker.engine_path(&admin.executable),
        &bytes,
    )
    .await;
    let id = CharacterId::new();
    let character = NewCharacter {
        id,
        account_id: account.id,
        name_key: header.name.to_ascii_lowercase(),
        name: header.name.clone(),
        class: header.class,
        modes: header.status.modes(),
        summary: CharacterSummary::from_header(&header, experience),
    };
    let first_save = CharacterSave {
        format: SaveFormat(SaveFormat::D2S.to_owned()),
        bytes,
    };
    let reason = format!("imported into account {}", account.name);
    let audit = audit_entry(
        "import_character",
        "character",
        id,
        Some(&character.name),
        Some(&reason),
    );
    let limit = admin.context.config.realm.max_characters_per_account.get();
    match store
        .create_character_audited(&character, &first_save, limit, &audit)
        .await
    {
        Ok(()) => Ok(Json(json!({
            "id": id,
            "name": character.name,
            "class": header.class,
            "level": header.level,
            "warnings": warnings,
        }))),
        Err(PersistenceError::Conflict(Conflict::CharacterName)) => {
            Err(Failure::Conflict("name_taken"))
        }
        Err(PersistenceError::CharacterLimit { .. }) => {
            Err(Failure::Conflict("too_many_characters"))
        }
        Err(PersistenceError::LadderClosed) => Err(Failure::Conflict("ladder_closed")),
        Err(error) => Err(error.into()),
    }
}
