//! What the pages change about players, servers and the program.

use std::net::IpAddr;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use realm_credentials::{CredentialKey, HASH_LEN, SCHEME};
use realm_domain::{AccountId, CharacterId, Gsid};
use realm_persistence::{AuditRepository, BanTarget, CharacterRepository, Credential, NewBan};
use serde::Deserialize;
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::time::Instant;
use uuid::Uuid;

use super::shutdown::audit_anyway;
use super::{ACTOR, Admin, Failure, Input, audit_entry, done, path_id};
use crate::presence::Kick;

const MAX_REASON_LEN: usize = 500;
/// What the client's password box takes (`SetMaxLength` in `D2Launch/Src/MainMenus.cpp`).
const MAX_GAME_PASSWORD_LEN: usize = 13;
const MAX_SERVER_NAME_LEN: usize = 32;

/// Every action against a player says why.
pub(super) fn reason(text: &str) -> Result<&str, Failure> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_REASON_LEN {
        return Err(Failure::Invalid(Some("reason")));
    }
    Ok(text)
}

async fn account_name(admin: &Admin, id: AccountId) -> Result<String, Failure> {
    let name = admin.control.store.account_name(id).await?;
    name.ok_or(Failure::NotFound)
}

async fn character_name(admin: &Admin, id: CharacterId) -> Result<String, Failure> {
    let name = admin.control.store.character_name(id).await?;
    name.ok_or(Failure::NotFound)
}

#[derive(Deserialize)]
pub(super) struct KickRequest {
    account_id: Option<AccountId>,
    character_id: Option<CharacterId>,
    reason: String,
}

pub(super) async fn kick(
    State(admin): State<Arc<Admin>>,
    Input(request): Input<KickRequest>,
) -> Result<Json<Value>, Failure> {
    let reason = reason(&request.reason)?;
    let (kick, kind, id, name) = match (request.account_id, request.character_id) {
        (Some(id), None) => {
            let name = account_name(&admin, id).await?;
            (Kick::Account(id), "account", Uuid::from(id), name)
        }
        (None, Some(id)) => {
            let name = character_name(&admin, id).await?;
            (Kick::Character(id), "character", Uuid::from(id), name)
        }
        _ => return Err(Failure::Invalid(None)),
    };
    let audit = audit_entry("kick", kind, id, Some(&name), Some(reason));
    admin.control.store.append_audit(&audit).await?;
    admin.control.presence().kick(kick, Instant::now());
    Ok(done())
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(super) enum Target {
    Account { id: AccountId },
    Character { id: CharacterId },
    Ip { network: String },
}

#[derive(Deserialize)]
pub(super) struct BanRequest {
    target: Target,
    reason: String,
    expires_at: Option<String>,
    /// For an account: ban the CD keys it has logged in with too.
    #[serde(default)]
    cd_keys: bool,
}

/// An address or a network in CIDR notation. A network of everything is refused.
fn network(text: &str) -> Result<&str, Failure> {
    let (address, prefix) = match text.split_once('/') {
        Some((address, prefix)) => (address, Some(prefix)),
        None => (text, None),
    };
    let invalid = Failure::Invalid(Some("network"));
    let address: IpAddr = address.parse().map_err(|_| invalid)?;
    let longest = if address.is_ipv4() { 32 } else { 128 };
    if let Some(prefix) = prefix
        && !prefix
            .parse()
            .is_ok_and(|bits| (1..=longest).contains(&bits))
    {
        return Err(invalid);
    }
    Ok(text)
}

pub(super) async fn ban(
    State(admin): State<Arc<Admin>>,
    Input(request): Input<BanRequest>,
) -> Result<Json<Value>, Failure> {
    let reason = reason(&request.reason)?;
    let expires_at = request
        .expires_at
        .map(|text| {
            OffsetDateTime::parse(&text, &Rfc3339)
                .ok()
                .filter(|moment| *moment > OffsetDateTime::now_utc())
                .ok_or(Failure::Invalid(Some("expires_at")))
        })
        .transpose()?;
    let (target, kind, id, name) = match request.target {
        Target::Account { id } => {
            let name = account_name(&admin, id).await?;
            (
                BanTarget::Account(id),
                "account",
                id.to_string(),
                Some(name),
            )
        }
        Target::Character { id } => {
            let name = character_name(&admin, id).await?;
            (
                BanTarget::Character(id),
                "character",
                id.to_string(),
                Some(name),
            )
        }
        Target::Ip { network: text } => {
            let text = network(&text)?.to_owned();
            (BanTarget::IpNetwork(text.clone()), "ip", text, None)
        }
    };
    if request.cd_keys && !matches!(target, BanTarget::Account(_)) {
        return Err(Failure::Invalid(Some("cd_keys")));
    }
    let mut audit = audit_entry("ban", kind, id, name.as_deref(), Some(reason));
    audit.expires_at = expires_at;
    let ban = NewBan {
        target,
        reason: reason.to_owned(),
        created_by: ACTOR.to_owned(),
        expires_at,
        cd_keys: request.cd_keys,
    };
    // The next sync of the realm and the ingress closes the connections it covers.
    admin.control.store.ban(&ban, &audit).await?;
    Ok(done())
}

#[derive(Deserialize)]
pub(super) struct Reason {
    reason: String,
}

pub(super) async fn lift_ban(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
    Input(request): Input<Reason>,
) -> Result<Json<Value>, Failure> {
    let id: Uuid = path_id(&id)?;
    let reason = reason(&request.reason)?;
    let audit = audit_entry("lift_ban", "ban", id, None, Some(reason));
    admin.control.store.lift_ban_audited(id, &audit).await?;
    Ok(done())
}

/// The credential of an account with that password hash, sealed as the realm seals it.
pub(super) fn sealed_credential(
    admin: &Admin,
    id: AccountId,
    hash: &[u8; HASH_LEN],
) -> Result<Credential, Failure> {
    let key_file = admin
        .context
        .config
        .credential_key_path(admin.context.state_dir());
    let key = CredentialKey::load_or_create(&key_file).map_err(Failure::unavailable)?;
    Ok(Credential {
        scheme: SCHEME.to_owned(),
        bytes: key.seal(id, hash).map_err(Failure::unavailable)?,
    })
}

#[derive(Deserialize)]
pub(super) struct NewPassword {
    password: String,
    reason: String,
}

pub(super) async fn set_password(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
    Input(request): Input<NewPassword>,
) -> Result<Json<Value>, Failure> {
    let id: AccountId = AccountId::from(path_id::<Uuid>(&id)?);
    let reason = reason(&request.reason)?;
    let password = request.password.as_bytes();
    let typeable = (1..=MAX_GAME_PASSWORD_LEN).contains(&password.len())
        && password.iter().all(|byte| (b' '..=b'~').contains(byte));
    if !typeable {
        return Err(Failure::Invalid(Some("password")));
    }
    let name = account_name(&admin, id).await?;
    let hash = realm_bnet::auth::password_hash(password);
    let credential = sealed_credential(&admin, id, &hash.0)?;
    let audit = audit_entry("set_password", "account", id, Some(&name), Some(reason));
    admin
        .control
        .store
        .set_credential(id, &credential, &audit)
        .await?;
    Ok(done())
}

#[derive(Deserialize)]
pub(super) struct ChatModerator {
    moderator: bool,
}

/// The realm hears of it with its next sync.
pub(super) async fn set_chat_moderator(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
    Input(request): Input<ChatModerator>,
) -> Result<Json<Value>, Failure> {
    let id = AccountId::from(path_id::<Uuid>(&id)?);
    let name = account_name(&admin, id).await?;
    let action = if request.moderator {
        "add_chat_moderator"
    } else {
        "remove_chat_moderator"
    };
    let audit = audit_entry(action, "account", id, Some(&name), None);
    admin
        .control
        .store
        .set_chat_moderator(id, request.moderator, &audit)
        .await?;
    Ok(done())
}

#[derive(Deserialize)]
pub(super) struct Restore {
    version: i64,
    reason: String,
}

pub(super) async fn restore(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
    Input(request): Input<Restore>,
) -> Result<Json<Value>, Failure> {
    let id = CharacterId::from(path_id::<Uuid>(&id)?);
    let reason = reason(&request.reason)?;
    let store = &admin.control.store;
    let character = store.find_character(id).await?.ok_or(Failure::NotFound)?;
    let save = store
        .save_at(id, request.version)
        .await?
        .ok_or(Failure::NotFound)?;
    // A stored save that no longer reads as this character's is not to be spread further.
    let summary =
        crate::control::summary_of(&character, &save.bytes).map_err(Failure::unavailable)?;
    let mut audit = audit_entry(
        "restore_save",
        "character",
        id,
        Some(&character.name),
        Some(reason),
    );
    audit.metadata["version"] = request.version.into();
    store.restore_save(id, &save, summary, &audit).await?;
    Ok(done())
}

#[derive(Deserialize)]
pub(super) struct Rename {
    name: String,
}

/// Refuses a GSID that is neither configured nor was ever set up.
pub(super) async fn known_server(admin: &Admin, gsid: Gsid) -> Result<(), Failure> {
    let known = admin.context.config.worker.gsids().contains(&gsid)
        || admin
            .control
            .store
            .game_server_names()
            .await?
            .iter()
            .any(|(other, _)| *other == gsid);
    match known {
        true => Ok(()),
        false => Err(Failure::NotFound),
    }
}

pub(super) async fn rename_server(
    State(admin): State<Arc<Admin>>,
    Path(gsid): Path<String>,
    Input(request): Input<Rename>,
) -> Result<Json<Value>, Failure> {
    let gsid = Gsid::new(path_id(&gsid)?).map_err(|_| Failure::NotFound)?;
    let name = request.name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_SERVER_NAME_LEN
        || name.chars().any(char::is_control)
    {
        return Err(Failure::Invalid(Some("name")));
    }
    known_server(&admin, gsid).await?;
    let audit = audit_entry("rename_server", "server", gsid, Some(name), None);
    admin
        .control
        .store
        .name_game_server(gsid, name, &audit)
        .await?;
    Ok(done())
}

/// Records the wish to restart or stop, then passes it to the program at once.
async fn ask_program(
    admin: &Admin,
    action: &str,
    ask: fn(&realm_service::AppContext),
) -> Result<Json<Value>, Failure> {
    let audit = audit_entry(action, "program", "sanctuary", None, None);
    audit_anyway(admin, &audit).await;
    ask(&admin.context);
    Ok(done())
}

pub(super) async fn restart(State(admin): State<Arc<Admin>>) -> Result<Json<Value>, Failure> {
    ask_program(&admin, "restart", realm_service::AppContext::restart).await
}

pub(super) async fn stop(State(admin): State<Arc<Admin>>) -> Result<Json<Value>, Failure> {
    ask_program(&admin, "stop", realm_service::AppContext::stop).await
}
