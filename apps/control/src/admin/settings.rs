//! The settings the pages can change, read from and written to the configuration file.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use realm_config::{
    AdvertisedAddress, ConfigError, ConfigSource, MAX_EXPIRY_DAYS, MAX_SEASON_MONTHS,
    MIN_MEMORY_LIMIT_MB, RealmConfig,
};
use realm_service::{StartupError, set_start_with_computer, start_with_computer};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use toml_edit::{DocumentMut, Item, Table};

use super::{Admin, Failure, Input, audit_entry, problems};
use realm_persistence::AuditRepository;

const MAX_NAME_LEN: usize = 64;
const MAX_DESCRIPTION_LEN: usize = 255;
const MAX_MOTD_LEN: usize = 1024;

/// Each field of [`Settings`] with the configuration keys it stands for.
const KEYS: [(&str, &[(&str, &str)]); 23] = [
    ("realm_name", &[("realm", "name")]),
    ("realm_description", &[("realm", "description")]),
    ("motd", &[("realm", "motd")]),
    (
        "allow_account_creation",
        &[("realm", "allow_account_creation")],
    ),
    (
        "max_characters_per_account",
        &[("realm", "max_characters_per_account")],
    ),
    ("player_history_days", &[("realm", "player_history_days")]),
    ("ladder_season_months", &[("realm", "ladder_season_months")]),
    (
        "ladder_reset_without_backup",
        &[("realm", "ladder_reset_without_backup")],
    ),
    (
        "character_expiry_days",
        &[("realm", "character_expiry_days")],
    ),
    ("game_dir", &[("worker", "game_dir")]),
    ("version_check_dir", &[("realm", "version_check_dir")]),
    ("check_game_version", &[("realm", "check_game_version")]),
    ("check_cd_keys", &[("realm", "check_cd_keys")]),
    (
        "advertised_address",
        &[
            ("network", "advertised_realm"),
            ("network", "advertised_ingress"),
        ],
    ),
    // Only the port of each address; see `change_file`.
    ("realm_port", &[("network", "realm_bind")]),
    ("game_port", &[("network", "ingress_bind")]),
    ("gsids", &[("worker", "gsids")]),
    ("game_slots", &[("worker", "game_slots")]),
    ("soj_threshold", &[("worker", "soj_threshold")]),
    ("players_command", &[("worker", "players_command")]),
    ("memory_limit_mb", &[("worker", "memory_limit_mb")]),
    ("backup_folder", &[("backup", "folder")]),
    ("backup_keep", &[("backup", "keep")]),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Settings {
    realm_name: String,
    realm_description: String,
    motd: String,
    allow_account_creation: bool,
    max_characters_per_account: u32,
    player_history_days: u32,
    ladder_season_months: Option<u32>,
    ladder_reset_without_backup: bool,
    character_expiry_days: Option<u32>,
    game_dir: Option<String>,
    version_check_dir: Option<String>,
    check_game_version: bool,
    check_cd_keys: bool,
    advertised_address: Option<String>,
    realm_port: u16,
    game_port: u16,
    gsids: Vec<i64>,
    game_slots: u32,
    soj_threshold: Option<u32>,
    players_command: bool,
    memory_limit_mb: u32,
    backup_folder: Option<String>,
    backup_keep: u32,
}

impl From<&RealmConfig> for Settings {
    fn from(config: &RealmConfig) -> Self {
        let folder = |path: &Option<PathBuf>| path.as_ref().map(|p| p.display().to_string());
        Self {
            realm_name: config.realm.name.clone(),
            realm_description: config.realm.description.clone(),
            motd: config.realm.motd.clone(),
            allow_account_creation: config.realm.allow_account_creation,
            max_characters_per_account: config.realm.max_characters_per_account.get(),
            player_history_days: config.realm.player_history_days.get(),
            ladder_season_months: config.realm.ladder_season_months.map(NonZeroU32::get),
            ladder_reset_without_backup: config.realm.ladder_reset_without_backup,
            character_expiry_days: config.realm.character_expiry_days.map(NonZeroU32::get),
            game_dir: folder(&config.worker.game_dir),
            version_check_dir: folder(&config.realm.version_check_dir),
            check_game_version: config.realm.check_game_version,
            check_cd_keys: config.realm.check_cd_keys,
            advertised_address: match config.network.advertised_ingress {
                AdvertisedAddress::Auto => None,
                AdvertisedAddress::Ip(address) => Some(address.to_string()),
            },
            realm_port: config.network.realm_bind.port(),
            game_port: config.network.ingress_bind.port(),
            gsids: config
                .worker
                .gsids
                .iter()
                .map(|gsid| gsid.get().into())
                .collect(),
            game_slots: config.worker.game_slots.get(),
            soj_threshold: config.worker.soj_threshold.map(NonZeroU32::get),
            players_command: config.worker.players_command,
            memory_limit_mb: config.worker.memory_limit_mb,
            backup_folder: folder(&config.backup.folder),
            backup_keep: config.backup.keep.get(),
        }
    }
}

/// Whether the text is an IPv4 address players can be given.
pub(super) fn is_player_address(text: &str) -> bool {
    matches!(text.parse::<Ipv4Addr>(), Ok(address) if address != Ipv4Addr::UNSPECIFIED)
}

impl Settings {
    /// Names the first field that cannot be stored. `config` says which ports are Sanctuary's own.
    fn check(&self, config: &RealmConfig) -> Result<(), Failure> {
        let folder_ok =
            |folder: &Option<String>| folder.as_ref().is_none_or(|path| !path.trim().is_empty());
        let address_ok = self
            .advertised_address
            .as_deref()
            .is_none_or(is_player_address);
        let mut gsids = self.gsids.clone();
        gsids.sort_unstable();
        gsids.dedup();
        let gsids_ok = !gsids.is_empty()
            && gsids.len() == self.gsids.len()
            && gsids
                .iter()
                .all(|&gsid| (1..=i64::from(i32::MAX)).contains(&gsid));
        let own = own_ports(config, self.gsids.len());
        let port_ok = |port: u16| port != 0 && !own.contains(&port);
        let empty_or_up_to = |value: Option<u32>, most| value.is_none_or(|v| v > 0 && v <= most);
        let checks = [
            (
                "realm_name",
                !self.realm_name.trim().is_empty() && self.realm_name.len() <= MAX_NAME_LEN,
            ),
            (
                "realm_description",
                self.realm_description.len() <= MAX_DESCRIPTION_LEN,
            ),
            ("motd", self.motd.len() <= MAX_MOTD_LEN),
            (
                "max_characters_per_account",
                self.max_characters_per_account > 0,
            ),
            ("player_history_days", self.player_history_days > 0),
            (
                "ladder_season_months",
                empty_or_up_to(self.ladder_season_months, MAX_SEASON_MONTHS),
            ),
            (
                "character_expiry_days",
                empty_or_up_to(self.character_expiry_days, MAX_EXPIRY_DAYS),
            ),
            ("game_dir", folder_ok(&self.game_dir)),
            ("version_check_dir", folder_ok(&self.version_check_dir)),
            ("advertised_address", address_ok),
            ("realm_port", port_ok(self.realm_port)),
            (
                "game_port",
                port_ok(self.game_port) && self.game_port != self.realm_port,
            ),
            ("gsids", gsids_ok),
            ("game_slots", self.game_slots > 0),
            ("soj_threshold", self.soj_threshold != Some(0)),
            (
                "memory_limit_mb",
                self.memory_limit_mb >= MIN_MEMORY_LIMIT_MB,
            ),
            ("backup_folder", folder_ok(&self.backup_folder)),
            ("backup_keep", self.backup_keep > 0),
        ];
        match checks.into_iter().find(|(_, ok)| !ok) {
            Some((field, _)) => Err(Failure::Invalid(Some(field))),
            None => Ok(()),
        }
    }
}

/// The ports Sanctuary opens for itself when it hosts `servers` logical game servers.
fn own_ports(config: &RealmConfig, servers: usize) -> Vec<u16> {
    let mut ports = vec![
        config.health.bind.port(),
        config.admin.bind.port(),
        config.internal.control_bind.port(),
        config.internal.worker_bind.port(),
    ];
    if config.database.url.is_none() {
        ports.push(config.database.port.get());
    }
    // One engine port per server, counting up; port 0 for the store is picked when it opens.
    let worker = &config.worker;
    for base in [worker.engine_listen, worker.engine_store_bind] {
        if base.port() != 0 {
            ports.extend((base.port()..=u16::MAX).take(servers));
        }
    }
    ports
}

/// The fields that an environment variable fixes, whatever the file says.
fn overridden() -> Vec<&'static str> {
    let names: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .collect();
    KEYS.iter()
        .filter(|(_, keys)| {
            keys.iter().any(|(section, key)| {
                let variable = format!("SANCTUARY_{section}__{key}");
                names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&variable))
            })
        })
        .map(|(field, _)| *field)
        .collect()
}

#[derive(Serialize)]
pub(super) struct SettingsState {
    settings: Settings,
    restart_needed: bool,
    config_file: String,
    overridden: Vec<&'static str>,
    included: Vec<problems::Included>,
}

fn load(file: &Path) -> Result<RealmConfig, ConfigError> {
    RealmConfig::load(ConfigSource::Default(file.to_owned()))
}

async fn state_of(admin: &Admin, file: &Path) -> Result<SettingsState, Failure> {
    let saved = load(file).map_err(Failure::unavailable)?;
    // Off the async threads: looking for the game's files reads and may write them.
    let looked = (saved.clone(), admin.executable.clone());
    let state_dir = admin.context.state_dir().to_owned();
    let included =
        tokio::task::spawn_blocking(move || problems::included(&looked.0, &looked.1, &state_dir))
            .await
            .map_err(Failure::unavailable)?;
    Ok(SettingsState {
        settings: Settings::from(&saved),
        restart_needed: saved != *admin.context.config,
        config_file: file.display().to_string(),
        overridden: overridden(),
        included,
    })
}

fn config_file(admin: &Admin) -> Result<&Path, Failure> {
    admin.context.config_file().ok_or(Failure::Unavailable)
}

pub(super) async fn read(State(admin): State<Arc<Admin>>) -> Result<Json<SettingsState>, Failure> {
    state_of(&admin, config_file(&admin)?).await.map(Json)
}

pub(super) async fn write(
    State(admin): State<Arc<Admin>>,
    Input(settings): Input<Settings>,
) -> Result<Json<SettingsState>, Failure> {
    let file = config_file(&admin)?;
    let _writing = admin.settings_file.lock().await;
    let saved = load(file).map_err(Failure::unavailable)?;
    settings.check(&saved)?;
    let changed = change_file(file, &saved, &settings, &overridden())?;
    if !changed.is_empty() {
        let audit = audit_entry("change_settings", "settings", changed.join(","), None, None);
        admin.control.store.append_audit(&audit).await?;
    }
    state_of(&admin, file).await.map(Json)
}

#[derive(Serialize)]
pub(super) struct Startup {
    supported: bool,
    enabled: bool,
}

#[derive(Deserialize)]
pub(super) struct StartupChange {
    enabled: bool,
}

/// Talking to the service manager blocks.
async fn ask_windows<T: Send + 'static>(
    ask: impl FnOnce() -> Result<T, StartupError> + Send + 'static,
) -> Result<T, Failure> {
    match tokio::task::spawn_blocking(ask).await {
        Ok(Ok(answer)) => Ok(answer),
        Ok(Err(StartupError::Unsupported)) => Err(Failure::Conflict("startup_not_supported")),
        Ok(Err(error)) => Err(Failure::unavailable(error)),
        Err(error) => Err(Failure::unavailable(error)),
    }
}

async fn current_startup(admin: &Admin) -> Result<Json<Startup>, Failure> {
    let state_dir = admin.context.state_dir().to_owned();
    let enabled = ask_windows(move || start_with_computer(&state_dir)).await?;
    Ok(Json(Startup {
        supported: enabled.is_some(),
        enabled: enabled.unwrap_or(false),
    }))
}

pub(super) async fn startup(State(admin): State<Arc<Admin>>) -> Result<Json<Startup>, Failure> {
    current_startup(&admin).await
}

pub(super) async fn set_startup(
    State(admin): State<Arc<Admin>>,
    Input(change): Input<StartupChange>,
) -> Result<Json<Startup>, Failure> {
    let state_dir = admin.context.state_dir().to_owned();
    ask_windows(move || set_start_with_computer(&state_dir, change.enabled)).await?;
    let mut audit = audit_entry("set_startup", "program", "sanctuary", None, None);
    audit.metadata["enabled"] = change.enabled.into();
    admin.control.store.append_audit(&audit).await?;
    current_startup(&admin).await
}

/// Writes the fields that differ, keeping the rest of the file, and returns their names. The new
/// file replaces the old one only if the program could start with it.
fn change_file(
    file: &Path,
    saved: &RealmConfig,
    next: &Settings,
    fixed: &[&str],
) -> Result<Vec<&'static str>, Failure> {
    let current = serde_json::to_value(Settings::from(saved)).map_err(Failure::unavailable)?;
    // What the file holds for a port is the whole address.
    let with_port =
        |bind: SocketAddr, port| Value::from(SocketAddr::new(bind.ip(), port).to_string());
    let realm_bind = with_port(saved.network.realm_bind, next.realm_port);
    let ingress_bind = with_port(saved.network.ingress_bind, next.game_port);
    let next = serde_json::to_value(next).map_err(Failure::unavailable)?;
    let changed: Vec<_> = KEYS
        .iter()
        .filter(|(field, _)| !fixed.contains(field) && current[*field] != next[*field])
        .collect();
    if changed.is_empty() {
        return Ok(Vec::new());
    }

    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Failure::unavailable(error)),
    };
    let mut document: DocumentMut = text.parse().map_err(Failure::unavailable)?;
    for (field, keys) in &changed {
        let value = match *field {
            "realm_port" => &realm_bind,
            "game_port" => &ingress_bind,
            field => &next[field],
        };
        for (section, key) in *keys {
            set(&mut document, section, key, value)?;
        }
    }

    // Beside the file, so that relative paths mean the same and the rename cannot cross disks.
    let draft = file.with_extension("toml.new");
    let written = write_draft(file, &draft, &document.to_string()).and_then(|()| {
        RealmConfig::load(ConfigSource::Explicit(draft.clone()))
            .and_then(|config| config.validate())
            .map_err(|error| refused(&error))?;
        fs::rename(&draft, file).map_err(Failure::unavailable)
    });
    if written.is_err()
        && let Err(error) = fs::remove_file(&draft)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "cannot remove the unused settings draft");
    }
    written?;
    Ok(changed.iter().map(|(field, _)| *field).collect())
}

fn write_draft(file: &Path, draft: &Path, text: &str) -> Result<(), Failure> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(Failure::unavailable)?;
    }
    // The file may hold a database password: the copy starts with its permissions.
    if file.exists() {
        fs::copy(file, draft).map_err(Failure::unavailable)?;
    }
    fs::write(draft, text).map_err(Failure::unavailable)
}

fn refused(error: &ConfigError) -> Failure {
    tracing::warn!(%error, "settings refused");
    let field = match error {
        ConfigError::Setting { key, .. } => KEYS
            .iter()
            .find(|(_, keys)| {
                keys.iter()
                    .any(|(section, name)| *key == format!("{section}.{name}"))
            })
            .map(|(field, _)| *field),
        _ => None,
    };
    Failure::Invalid(field)
}

/// Sets or, for null, removes one key, keeping the comments around it.
fn set(document: &mut DocumentMut, section: &str, key: &str, value: &Value) -> Result<(), Failure> {
    let table = document
        .entry(section)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or(Failure::Unavailable)?;
    let mut new = match value {
        Value::Null => {
            table.remove(key);
            return Ok(());
        }
        Value::Bool(flag) => toml_edit::Value::from(*flag),
        Value::String(text) => toml_edit::Value::from(text.as_str()),
        Value::Array(numbers) => {
            toml_edit::Value::Array(numbers.iter().filter_map(Value::as_i64).collect())
        }
        number => toml_edit::Value::from(number.as_i64().ok_or(Failure::Unavailable)?),
    };
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        None => {
            table.insert(key, Item::Value(new));
        }
    }
    Ok(())
}
