//! The removed characters of an account, and bringing one back.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use realm_domain::{AccountId, CharacterId, ModeCombination};
use realm_persistence::{Conflict, PersistenceError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use super::change::reason;
use super::{Admin, Failure, Input, audit_entry, done, path_id};

/// The most recently removed that an account's page shows.
const LISTED: u32 = 100;

#[derive(Serialize)]
pub(super) struct Removed {
    id: CharacterId,
    name: String,
    class: u8,
    level: u8,
    modes: ModeCombination,
    dead: bool,
    #[serde(with = "time::serde::rfc3339")]
    removed_at: OffsetDateTime,
    expired: bool,
    name_taken: bool,
}

pub(super) async fn list(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<Removed>>, Failure> {
    let id = AccountId::from(path_id::<Uuid>(&id)?);
    let removed = admin.control.store.removed_characters(id, LISTED).await?;
    Ok(Json(
        removed
            .into_iter()
            .map(|c| Removed {
                id: c.id,
                name: c.name,
                class: c.class,
                level: c.level,
                modes: c.modes,
                dead: c.dead,
                removed_at: c.removed_at,
                expired: c.expired,
                name_taken: c.name_taken,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub(super) struct BringBack {
    reason: String,
}

pub(super) async fn bring_back(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
    Input(request): Input<BringBack>,
) -> Result<Json<Value>, Failure> {
    let id = CharacterId::from(path_id::<Uuid>(&id)?);
    let reason = reason(&request.reason)?;
    let store = &admin.control.store;
    let name = store.removed_character_name(id).await?;
    let name = name.ok_or(Failure::NotFound)?;
    let audit = audit_entry(
        "bring_back_character",
        "character",
        id,
        Some(&name),
        Some(reason),
    );
    let limit = admin.context.config.realm.character_limit();
    store
        .bring_back_character(id, limit, &audit)
        .await
        .map_err(|error| match error {
            PersistenceError::Conflict(Conflict::CharacterName) => Failure::Conflict("name_taken"),
            PersistenceError::CharacterLimit { .. } => Failure::Conflict("character_limit"),
            error => error.into(),
        })?;
    Ok(done())
}
