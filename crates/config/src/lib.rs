//! Configuration shared by every realm application.
//!
//! Sources, later ones winning: built-in defaults, a TOML file, then environment variables named
//! `SANCTUARY_<SECTION>__<KEY>`.

mod game_files;
mod secret;

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::{NonZeroU16, NonZeroU32};
use std::path::{Path, PathBuf};

use figment::Figment;
use figment::error::Kind;
use figment::providers::{Env, Format, Toml};
use realm_domain::Gsid;
use serde::Deserialize;

pub use game_files::{
    GAME_FILES, Place, Source, ThisPc, holds_game, holds_version_check, use_this_pc,
};
pub use secret::Secret;

const ENV_PREFIX: &str = "SANCTUARY_";
/// Names the config file, so it is not a configuration key itself.
pub const CONFIG_PATH_ENV: &str = "SANCTUARY_CONFIG";
/// The config file's name in the system's config folder.
pub const CONFIG_FILE_NAME: &str = "realm.toml";
pub const DATABASE_URL_ENV: &str = "SANCTUARY_DATABASE__URL";

/// A hundred years, far beyond use: dates further off leave what the database and client hold.
pub const MAX_SEASON_MONTHS: u32 = 1200;
pub const MAX_EXPIRY_DAYS: u32 = 36_500;

/// The unmodified 1.14d client has these ports built in and cannot be told to dial others.
const CLIENT_REALM_PORT: u16 = 6112;
const CLIENT_GAME_PORT: u16 = 4000;

const DEFAULT_MAX_CONNECTIONS: NonZeroU32 = NonZeroU32::new(10).unwrap();
/// Of the PostgreSQL that Sanctuary runs itself; not 5432, so an installed server can coexist.
const DEFAULT_DATABASE_PORT: NonZeroU16 = NonZeroU16::new(5433).unwrap();
const DEFAULT_MAX_CHARACTERS: NonZeroU32 = NonZeroU32::new(18).unwrap();
/// More characters would not fit the one frame the client reads its list from.
pub const MAX_LISTED_CHARACTERS: u32 = 18;
/// The most games one engine hosts at once.
pub const MAX_GAME_SLOTS: u32 = 64;
/// One engine's worth: the memory limit is what really holds games back.
const DEFAULT_MAX_GAMES: NonZeroU32 = NonZeroU32::new(MAX_GAME_SLOTS).unwrap();
/// UNVERIFIED placeholder: the original threshold is not established, so it stays a setting.
const DEFAULT_SOJ_THRESHOLD: NonZeroU32 = NonZeroU32::new(100).unwrap();
const DEFAULT_HISTORY_DAYS: NonZeroU32 = NonZeroU32::new(365).unwrap();
const DEFAULT_GAME_CREATIONS_PER_HOUR: u32 = 20;
const DEFAULT_MEMORY_LIMIT_MB: u32 = 2048;
const DEFAULT_BACKUPS_KEPT: NonZeroU32 = NonZeroU32::new(7).unwrap();
/// In the state directory.
const BACKUP_DIR: &str = "backups";
/// An engine without a game already takes about 90 MB, and every game about 70 MB more.
pub const MIN_MEMORY_LIMIT_MB: u32 = 256;

const HEALTH_PORT: u16 = 8100;
const CONTROL_PORT: u16 = 8200;
const WORKER_PORT: u16 = 8210;
const ENGINE_PORT: u16 = 4001;
const ADMIN_PORT: u16 = 8110;
/// The installed folder of the admin pages, next to the executable.
const ADMIN_UI_DIR: &str = "admin-ui";
const CREDENTIAL_KEY_FILE: &str = "credential.key";

/// Shorter shared secrets are guessable by anything that reaches an internal endpoint.
const MIN_TOKEN_LEN: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read config file {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("invalid configuration (file {}): {details}", path.display())]
    Invalid { path: PathBuf, details: String },
    #[error("{key} must be \"auto\" or a reachable address, not the unspecified address")]
    UnspecifiedAdvertised { key: &'static str },
    #[error("{key} {problem}")]
    Setting { key: &'static str, problem: String },
}

/// Where the config file comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// Named by the operator, so it must exist.
    Explicit(PathBuf),
    /// The platform default location, which may be absent.
    Default(PathBuf),
}

impl ConfigSource {
    /// The operator's choice: `--config` first, then `SANCTUARY_CONFIG`.
    pub fn explicit(flag: Option<PathBuf>) -> Option<Self> {
        flag.or_else(|| std::env::var_os(CONFIG_PATH_ENV).map(PathBuf::from))
            .map(Self::Explicit)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RealmConfig {
    pub realm: RealmSection,
    pub network: NetworkConfig,
    pub health: HealthConfig,
    pub admin: AdminConfig,
    pub internal: InternalConfig,
    pub worker: WorkerConfig,
    pub database: DatabaseConfig,
    pub backup: BackupConfig,
    pub logging: LoggingConfig,
}

impl RealmConfig {
    pub fn load(source: ConfigSource) -> Result<Self, ConfigError> {
        let (path, required) = match source {
            ConfigSource::Explicit(path) => (path, true),
            ConfigSource::Default(path) => (path, false),
        };
        let file = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if !required && error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(source) => return Err(ConfigError::Read { path, source }),
        };
        let env = Env::prefixed(ENV_PREFIX)
            .ignore(&[&CONFIG_PATH_ENV[ENV_PREFIX.len()..]])
            .split("__");
        let mut config: Self = Figment::new()
            .merge(Toml::string(&file))
            .merge(env)
            .extract()
            .map_err(|error| ConfigError::Invalid {
                path: path.clone(),
                details: describe(error),
            })?;
        // Absolute, so that resolved paths stay valid if the working directory changes.
        let absolute =
            std::path::absolute(&path).map_err(|source| ConfigError::Read { path, source })?;
        if let Some(folder) = absolute.parent() {
            config.resolve_paths(folder);
        }
        Ok(config)
    }

    /// Makes the relative paths of the settings relative to the config file's folder.
    fn resolve_paths(&mut self, folder: &Path) {
        let engine = self
            .worker
            .engine_program
            .as_mut()
            // A bare program name is looked up on PATH, as in a shell.
            .filter(|program| program.components().count() > 1);
        for path in [
            self.realm.version_check_dir.as_mut(),
            self.realm.credential_key_file.as_mut(),
            self.admin.ui_dir.as_mut(),
            self.database.bin_dir.as_mut(),
            self.backup.folder.as_mut(),
            self.worker.game_dir.as_mut(),
            self.logging.directory.as_mut(),
            engine,
        ]
        .into_iter()
        .flatten()
        {
            // Joining an absolute path yields that path.
            *path = folder.join(&path);
        }
    }

    /// Call after [`Self::load`]. Rejects unusable settings and returns warnings for suspicious
    /// ones.
    pub fn validate(&self) -> Result<Vec<String>, ConfigError> {
        let network = &self.network;
        for (key, advertised) in [
            ("network.advertised_realm", network.advertised_realm),
            ("network.advertised_ingress", network.advertised_ingress),
        ] {
            if matches!(advertised, AdvertisedAddress::Ip(ip) if ip.is_unspecified()) {
                return Err(ConfigError::UnspecifiedAdvertised { key });
            }
        }

        self.check_settings()?;

        let mut warnings = Vec::new();
        for (key, bind, client_port) in [
            ("network.realm_bind", network.realm_bind, CLIENT_REALM_PORT),
            (
                "network.ingress_bind",
                network.ingress_bind,
                CLIENT_GAME_PORT,
            ),
        ] {
            if bind.port() != client_port {
                warnings.push(format!(
                    "{key} uses port {}, but the 1.14d client always dials TCP {client_port}: \
                     a NAT or port forward must map public port {client_port} to it",
                    bind.port()
                ));
            }
        }
        for (key, bind) in [
            ("health.bind", self.health.bind),
            ("internal.control_bind", self.internal.control_bind),
            ("internal.worker_bind", self.internal.worker_bind),
            ("worker.engine_store_bind", self.worker.engine_store_bind),
        ] {
            if !bind.ip().is_loopback() {
                warnings.push(format!(
                    "{key} is not a loopback address: internal endpoints must not be public"
                ));
            }
        }
        Ok(warnings)
    }

    /// The file of the key that seals game passwords, for a program keeping its files in
    /// `state_dir`.
    pub fn credential_key_path(&self, state_dir: &Path) -> PathBuf {
        self.realm
            .credential_key_file
            .clone()
            .unwrap_or_else(|| state_dir.join(CREDENTIAL_KEY_FILE))
    }

    /// Where backups are kept, for a program keeping its files in `state_dir`.
    pub fn backup_path(&self, state_dir: &Path) -> PathBuf {
        self.backup
            .folder
            .clone()
            .unwrap_or_else(|| state_dir.join(BACKUP_DIR))
    }

    fn check_settings(&self) -> Result<(), ConfigError> {
        let reject = |key, problem: &str| {
            Err(ConfigError::Setting {
                key,
                problem: problem.to_owned(),
            })
        };
        if self.realm.name.trim().is_empty() {
            return reject("realm.name", "must not be empty");
        }
        if let Some(token) = &self.internal.token
            && token.expose().len() < MIN_TOKEN_LEN
        {
            return reject("internal.token", "must have at least 32 characters");
        }
        for (key, url) in [
            ("internal.control_url", &self.internal.control_url),
            ("internal.worker_url", &self.internal.worker_url),
        ] {
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return reject(key, "must start with http:// or https://");
            }
        }
        // The admin pages have no login: being on this computer is what lets someone use them.
        if !self.admin.bind.ip().is_loopback() {
            return reject(
                "admin.bind",
                "must be a loopback address such as 127.0.0.1: the admin pages have no login",
            );
        }
        let longer = |value: Option<NonZeroU32>, limit| value.is_some_and(|v| v.get() > limit);
        if longer(self.realm.ladder_season_months, MAX_SEASON_MONTHS) {
            return reject("realm.ladder_season_months", "must be at most 1200");
        }
        if longer(self.realm.character_expiry_days, MAX_EXPIRY_DAYS) {
            return reject("realm.character_expiry_days", "must be at most 36500");
        }
        if self.worker.games_per_engine() > MAX_GAME_SLOTS {
            return Err(ConfigError::Setting {
                key: "worker.max_games",
                problem: format!(
                    "an engine hosts at most {MAX_GAME_SLOTS} games: with {} games, \
                     worker.game_servers must be at least {}",
                    self.worker.max_games,
                    self.worker.max_games.get().div_ceil(MAX_GAME_SLOTS)
                ),
            });
        }
        if self.worker.memory_limit_mb < MIN_MEMORY_LIMIT_MB {
            return reject("worker.memory_limit_mb", "must be at least 256");
        }
        Ok(())
    }
}

// figment quotes offending values and source lines, either of which can hold a password.
fn describe(error: figment::Error) -> String {
    let problems: Vec<String> = error
        .into_iter()
        .map(|error| {
            let problem = match &error.kind {
                Kind::InvalidType(_, expected) | Kind::InvalidValue(_, expected) => {
                    format!("wrong value, expected {expected}")
                }
                kind => kind
                    .to_string()
                    .lines()
                    .filter(|line| !line.contains('|'))
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            match error.path.is_empty() {
                true => problem,
                false => format!("{}: {problem}", error.path.join(".")),
            }
        })
        .collect();
    problems.join("; ")
}

/// Address handed to clients, which differs from the bind address behind NAT.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum AdvertisedAddress {
    /// Detect the address. Detection is not implemented yet: nothing resolves this value.
    #[default]
    Auto,
    Ip(IpAddr),
}

impl TryFrom<String> for AdvertisedAddress {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value == "auto" {
            return Ok(Self::Auto);
        }
        value
            .parse()
            .map(Self::Ip)
            .map_err(|_| format!("expected \"auto\" or an IP address, got {value:?}"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkConfig {
    pub realm_bind: SocketAddr,
    pub ingress_bind: SocketAddr,
    pub advertised_realm: AdvertisedAddress,
    pub advertised_ingress: AdvertisedAddress,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            realm_bind: (Ipv4Addr::UNSPECIFIED, CLIENT_REALM_PORT).into(),
            ingress_bind: (Ipv4Addr::UNSPECIFIED, CLIENT_GAME_PORT).into(),
            advertised_realm: AdvertisedAddress::Auto,
            advertised_ingress: AdvertisedAddress::Auto,
        }
    }
}

fn loopback(port: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, port).into()
}

/// What clients see of the realm, and the rules of its accounts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RealmSection {
    pub name: String,
    pub description: String,
    pub motd: String,
    /// Folder with the owner's own `CheckRevision.mpq`; never part of the project.
    pub version_check_dir: Option<PathBuf>,
    /// Refuses clients whose answer to the version check is not that of an unchanged 1.14d game,
    /// as Battle.net did.
    pub check_game_version: bool,
    /// Refuses a login without keys that could be real ones, and one with a key that is in use.
    /// Banned keys are refused either way.
    pub check_cd_keys: bool,
    /// Absent: the program keeps a key in its state directory, creating it at first start.
    pub credential_key_file: Option<PathBuf>,
    pub max_characters_per_account: NonZeroU32,
    pub allow_account_creation: bool,
    /// Older entries of the player history are deleted.
    pub player_history_days: NonZeroU32,
    /// A new ladder season starts by itself when the running one is this old. Unset: only by hand.
    pub ladder_season_months: Option<NonZeroU32>,
    /// Lets such a reset run with the owner's own database server, of which there are no backups.
    pub ladder_reset_without_backup: bool,
    /// Characters nobody has played for this long are removed. Unset: none ever is.
    pub character_expiry_days: Option<NonZeroU32>,
    /// How many games one address may create in an hour. 0: no limit.
    pub game_creations_per_hour: u32,
}

impl RealmSection {
    /// How many characters an account may hold: the setting, within what the client can list.
    pub fn character_limit(&self) -> u32 {
        self.max_characters_per_account
            .get()
            .min(MAX_LISTED_CHARACTERS)
    }
}

impl Default for RealmSection {
    fn default() -> Self {
        Self {
            name: "Sanctuary".to_owned(),
            description: "A private Diablo II realm".to_owned(),
            motd: "Welcome to Sanctuary".to_owned(),
            version_check_dir: None,
            check_game_version: true,
            check_cd_keys: false,
            credential_key_file: None,
            max_characters_per_account: DEFAULT_MAX_CHARACTERS,
            allow_account_creation: true,
            player_history_days: DEFAULT_HISTORY_DAYS,
            ladder_season_months: None,
            ladder_reset_without_backup: false,
            character_expiry_days: None,
            game_creations_per_hour: DEFAULT_GAME_CREATIONS_PER_HOUR,
        }
    }
}

/// Health endpoint of the program. Keep it private.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HealthConfig {
    pub bind: SocketAddr,
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            bind: loopback(HEALTH_PORT),
        }
    }
}

/// The admin pages and their API. They have no login, so only this computer may reach them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdminConfig {
    pub bind: SocketAddr,
    /// Absent: [`AdminConfig::ui_path`] looks next to the executable.
    pub ui_dir: Option<PathBuf>,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            bind: loopback(ADMIN_PORT),
            ui_dir: None,
        }
    }
}

impl AdminConfig {
    /// The folder of the pages, for a program at `executable`.
    pub fn ui_path(&self, executable: &Path) -> PathBuf {
        self.ui_dir
            .clone()
            .unwrap_or_else(|| executable.with_file_name(ADMIN_UI_DIR))
    }
}

/// The backups that the program makes of its own database.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupConfig {
    /// Absent: see [`RealmConfig::backup_path`].
    pub folder: Option<PathBuf>,
    /// How many of the newest backups stay.
    pub keep: NonZeroU32,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            folder: None,
            keep: DEFAULT_BACKUPS_KEPT,
        }
    }
}

/// The private endpoints between the realm's parts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InternalConfig {
    /// Shared secret of the internal endpoints. Absent: the program picks a random one per start.
    pub token: Option<Secret>,
    pub control_bind: SocketAddr,
    pub control_url: String,
    pub worker_bind: SocketAddr,
    pub worker_url: String,
}

impl Default for InternalConfig {
    fn default() -> Self {
        Self {
            token: None,
            control_bind: loopback(CONTROL_PORT),
            control_url: format!("http://{}", loopback(CONTROL_PORT)),
            worker_bind: loopback(WORKER_PORT),
            worker_url: format!("http://{}", loopback(WORKER_PORT)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkerConfig {
    /// How many logical game servers this worker hosts. They get GSIDs 1 to this number, so a
    /// server keeps its identity and Diablo Clone progress when the number is lowered and raised.
    pub game_servers: NonZeroU32,
    /// Games at once, over all the servers.
    pub max_games: NonZeroU32,
    /// The owner's licensed 1.14d installation. Read-only: never copied from or written to.
    /// Without it no games can be hosted.
    pub game_dir: Option<PathBuf>,
    /// Absent: the engine bundled next to the executable.
    pub engine_program: Option<PathBuf>,
    pub engine_args: Vec<String>,
    /// Where the engine reaches the worker's save store. Port 0 picks a free one.
    pub engine_store_bind: SocketAddr,
    pub engine_listen: SocketAddr,
    /// Stones of Jordan sold per DClone activation. Written as 0: DClone is off. The default is
    /// an UNVERIFIED placeholder, not the original game's value.
    #[serde(deserialize_with = "zero_is_off")]
    pub soj_threshold: Option<NonZeroU32>,
    /// Lets any player use the `/players` chat command, which Battle.net did not have.
    pub players_command: bool,
    /// What the game engines together may take before no further game is opened.
    pub memory_limit_mb: u32,
}

fn zero_is_off<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<NonZeroU32>, D::Error> {
    Ok(NonZeroU32::new(u32::deserialize(deserializer)?))
}

impl WorkerConfig {
    /// The GSIDs of the servers this worker hosts.
    pub fn gsids(&self) -> Vec<Gsid> {
        (1..=i64::from(self.game_servers.get()))
            .filter_map(|gsid| Gsid::new(gsid).ok())
            .collect()
    }

    /// The games one engine hosts: the total shared out over the servers, rounded up.
    pub fn games_per_engine(&self) -> u32 {
        self.max_games.get().div_ceil(self.game_servers.get())
    }

    /// The engine to start, for a program at `executable`.
    pub fn engine_path(&self, executable: &Path) -> PathBuf {
        self.engine_program.clone().unwrap_or_else(|| {
            executable
                .with_file_name("engine")
                .join(format!("d2-server{}", std::env::consts::EXE_SUFFIX))
        })
    }
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            game_servers: NonZeroU32::MIN,
            max_games: DEFAULT_MAX_GAMES,
            game_dir: None,
            engine_program: None,
            engine_args: Vec::new(),
            engine_store_bind: loopback(0),
            engine_listen: loopback(ENGINE_PORT),
            soj_threshold: Some(DEFAULT_SOJ_THRESHOLD),
            players_command: false,
            memory_limit_mb: DEFAULT_MEMORY_LIMIT_MB,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseConfig {
    /// Set: use this PostgreSQL server. Absent: Sanctuary runs its own.
    pub url: Option<Secret>,
    pub max_connections: NonZeroU32,
    /// Folder with `initdb` and `postgres` for the managed server. Absent: found next to the
    /// executable.
    pub bin_dir: Option<PathBuf>,
    /// Of the managed server.
    pub port: NonZeroU16,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: None,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            bin_dir: None,
            port: DEFAULT_DATABASE_PORT,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Json,
    Pretty,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub format: LogFormat,
    pub filter: String,
    /// Where the daily log files go. Absent: `logs` in the state directory.
    pub directory: Option<PathBuf>,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            format: LogFormat::Json,
            filter: "info".to_owned(),
            directory: None,
        }
    }
}

#[cfg(test)]
mod tests;
