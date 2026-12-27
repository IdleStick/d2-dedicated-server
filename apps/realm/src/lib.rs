//! The realm role: what the 1.14d client logs in to, chats on, keeps its characters on and finds
//! games through. Games themselves belong to the control role.

mod bncs;
mod cd_keys;
mod characters;
mod chat;
mod files;
mod games;
mod ladder;
mod limits;
mod mcp;
mod registry;
mod server;
mod wire;

#[cfg(test)]
mod tests;

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use realm_config::{AdvertisedAddress, RealmConfig};
use realm_credentials::{CredentialError, CredentialKey};
use realm_domain::AccountId;
use realm_internal_api::{ApiError, ControlClient};
use realm_persistence::{
    AccountRepository, BanRepository, CdKeyRepository, CharacterRepository,
    CharacterSaveRepository, Credential, ExpiryStore, IpBanRepository, LadderRepository,
    NewAuditEntry, NewPlayerEvent, PersistenceError, PgStore, PlayerHistoryRepository, SeasonStore,
};
use realm_service::{AppContext, AppError, PublicPort, bind_public};

use crate::cd_keys::KeysInUse;
use crate::files::{Files, Places};
use crate::ladder::Ladders;
use crate::limits::{Gate, Limits};
use crate::registry::Registry;

/// A player's own change of password; the admin role stores one the same way.
pub(crate) trait PasswordStore {
    fn set_credential(
        &self,
        account: AccountId,
        credential: &Credential,
        audit: &NewAuditEntry,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;
}

impl PasswordStore for PgStore {
    async fn set_credential(
        &self,
        account: AccountId,
        credential: &Credential,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        // The inherent method, which takes precedence over this one.
        PgStore::set_credential(self, account, credential, audit).await
    }
}

/// What the realm needs from persistence; `PgStore` in the program.
pub(crate) trait Store:
    AccountRepository
    + CharacterRepository
    + CharacterSaveRepository
    + BanRepository
    + CdKeyRepository
    + IpBanRepository
    + PasswordStore
    + PlayerHistoryRepository
    + LadderRepository
    + SeasonStore
    + ExpiryStore
    + Send
    + Sync
    + 'static
{
}

impl<T> Store for T where
    T: AccountRepository
        + CharacterRepository
        + CharacterSaveRepository
        + BanRepository
        + CdKeyRepository
        + IpBanRepository
        + PasswordStore
        + PlayerHistoryRepository
        + LadderRepository
        + SeasonStore
        + ExpiryStore
        + Send
        + Sync
        + 'static
{
}

#[derive(Debug, thiserror::Error)]
enum SetupError {
    #[error("{0} is an IPv6 address, and the 1.14d client only dials IPv4")]
    Ipv6Advertised(&'static str),
    #[error(transparent)]
    Credential(#[from] CredentialError),
    #[error(transparent)]
    Control(#[from] ApiError),
    #[error("cannot find the file of this program")]
    Executable(#[source] std::io::Error),
}

/// Everything the connections share.
pub(crate) struct Realm<S> {
    config: Arc<RealmConfig>,
    store: S,
    key: CredentialKey,
    control: ControlClient,
    files: Files,
    registry: Registry,
    ladders: Ladders,
    keys_in_use: KeysInUse,
    gate: Arc<Gate>,
    limits: Limits,
    /// `None`: the address the client reached us on.
    advertised_realm: Option<Ipv4Addr>,
    advertised_game: Option<Ipv4Addr>,
}

impl<S: Store> Realm<S> {
    fn new(context: &AppContext, store: S, limits: Limits) -> Result<Self, SetupError> {
        let config = Arc::clone(&context.config);
        let key_file = config.credential_key_path(context.state_dir());
        let network = &config.network;
        let executable = std::env::current_exe().map_err(SetupError::Executable)?;
        let state_dir = context.state_dir().to_owned();
        Ok(Self {
            advertised_realm: ipv4(network.advertised_realm, "network.advertised_realm")?,
            advertised_game: ipv4(network.advertised_ingress, "network.advertised_ingress")?,
            key: CredentialKey::load_or_create(&key_file)?,
            control: ControlClient::new(&config.internal.control_url, context.internal_token())?,
            files: Files::load(Places {
                config: Arc::clone(&config),
                executable,
                state_dir,
            }),
            registry: Registry::default(),
            ladders: Ladders::default(),
            keys_in_use: KeysInUse::default(),
            gate: Gate::new(limits),
            limits,
            store,
            config,
        })
    }

    /// Writes to the player history. The player is not to notice when that fails.
    async fn record(&self, event: NewPlayerEvent) {
        if let Err(error) = self.store.record_player_event(&event).await {
            log_failure(&error);
        }
    }
}

fn ipv4(advertised: AdvertisedAddress, key: &'static str) -> Result<Option<Ipv4Addr>, SetupError> {
    match advertised {
        AdvertisedAddress::Auto => Ok(None),
        AdvertisedAddress::Ip(IpAddr::V4(address)) => Ok(Some(address)),
        AdvertisedAddress::Ip(IpAddr::V6(_)) => Err(SetupError::Ipv6Advertised(key)),
    }
}

fn log_failure(error: &PersistenceError) {
    tracing::error!(
        error = %realm_service::with_causes(error),
        "the database failed a request"
    );
}

/// Serves the realm port until `context` is shut down.
pub async fn run(context: AppContext) -> Result<(), AppError> {
    let store = context.postgres()?.clone();
    let realm = Arc::new(Realm::new(
        &context,
        store,
        Limits::from_config(&context.config.realm),
    )?);
    let address = context.config.network.realm_bind;
    let Some(listener) = bind_public(&context, PublicPort::Realm, address).await else {
        return Ok(());
    };
    tracing::info!(address = %listener.local_addr()?, "realm listening");
    server::serve(listener, realm, context.shutdown).await;
    Ok(())
}
