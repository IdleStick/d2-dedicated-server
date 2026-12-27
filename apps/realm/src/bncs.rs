//! The BNCS connection: version check, account, realm logon and the lobby.

use std::net::{IpAddr, SocketAddr, SocketAddrV4};

use realm_bnet::Secret;
use realm_bnet::auth::{
    CHECK_REVISION_ARCHIVE, GAME_VERSION_114D, Hash, verify_proof, version_answer,
    version_challenge,
};
use realm_bnet::bncs::{
    AuthCheckResult, CdKey, ChangePasswordResult, ClientMessage, CreateAccountResult, LogonResult,
    NewsEntry, PRODUCT_D2DV, PRODUCT_D2XP, Realm as RealmEntry, RealmLogon, RealmTicket,
    ServerMessage,
};
use realm_bnet::frame;
use realm_credentials::SCHEME;
use realm_domain::AccountId;
use realm_persistence::{
    Account, AccountStatus, CdKeyDigest, Conflict, Credential, NewAccount, NewAuditEntry,
    NewPlayerEvent, PersistenceError, PlayerEventKind,
};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::time::{Instant, interval, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::cd_keys::{self, Claim, Refused};
use crate::chat::PUBLIC_CHANNELS;
use crate::limits::{Action, Chat, ChatBucket};
use crate::registry::SessionId;
use crate::wire::{Inbox, Outbox};
use crate::{Realm, Store, log_failure};

/// The port the client dials; an advertised address is reached through a forward of it.
const CLIENT_REALM_PORT: u16 = 6112;
/// The client's edit box.
const MAX_ACCOUNT_NAME: usize = 15;
/// Realm policy, as is the set of characters: the client's own rules are unknown.
const MIN_ACCOUNT_NAME: usize = 2;
const ACCOUNT_PUNCTUATION: &str = "-_.[]";
/// Outside the codes the client names, so that it shows its general failure.
const CREATION_REFUSED: u32 = 9;
/// The message of the day must leave room in its frame.
const MAX_MOTD: usize = 1024;

#[derive(Clone, Copy)]
enum Stage {
    Connected,
    Challenged {
        salt: [u8; 4],
        product: u32,
    },
    Verified {
        product: u32,
    },
    LoggedIn {
        session: SessionId,
        account: AccountId,
    },
}

struct Connection<'a, S> {
    realm: &'a Realm<S>,
    out: Outbox,
    ip: IpAddr,
    local: SocketAddr,
    server_token: u32,
    stage: Stage,
    chat: ChatBucket,
    /// The CD keys this connection sent and passed with.
    keys: Vec<CdKeyDigest>,
    /// Holds them as long as the connection lasts, while the CD key check is on.
    claim: Option<Claim<'a>>,
}

/// What a client sends to show that it knows a password.
struct Proof {
    client_token: u32,
    server_token: u32,
    hash: Hash,
}

/// The connection must end: the client broke the protocol or the realm cannot serve it.
struct Close;

pub(crate) async fn serve<S: Store>(
    realm: &Realm<S>,
    mut inbox: Inbox,
    write: OwnedWriteHalf,
    ip: IpAddr,
    local: SocketAddr,
    kill: CancellationToken,
) {
    let Ok(server_token) = getrandom::u32() else {
        tracing::error!("the system random generator failed");
        return;
    };
    let (out, writer) = Outbox::start(write, kill.clone());
    let mut connection = Connection {
        realm,
        out,
        ip,
        local,
        server_token,
        stage: Stage::Connected,
        chat: ChatBucket::new(),
        keys: Vec::new(),
        claim: None,
    };
    let limits = realm.limits;
    let verified_by = Instant::now() + limits.version_deadline;
    let login_by = Instant::now() + limits.login_deadline;
    let mut idle_by = Instant::now() + limits.idle_timeout;
    let mut pings = interval(limits.ping_interval);
    pings.reset();
    while !kill.is_cancelled() {
        match inbox.frame(frame::bncs) {
            Ok(Some((id, body))) => {
                let Ok(message) = ClientMessage::decode(id, &body) else {
                    tracing::debug!(peer = %ip, id, "malformed BNCS message");
                    break;
                };
                if connection.handle(message).await.is_err() {
                    break;
                }
                continue;
            }
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(peer = %ip, %error, "malformed BNCS frame");
                break;
            }
        }
        let logged_in = matches!(connection.stage, Stage::LoggedIn { .. });
        let unverified = matches!(
            connection.stage,
            Stage::Connected | Stage::Challenged { .. }
        );
        tokio::select! {
            () = kill.cancelled() => break,
            alive = inbox.fill() => {
                if !alive {
                    break;
                }
                idle_by = Instant::now() + limits.idle_timeout;
            }
            _ = pings.tick() => connection.out.bncs(&ServerMessage::Ping(server_token)),
            () = sleep_until(idle_by) => break,
            () = sleep_until(verified_by), if unverified => break,
            () = sleep_until(login_by), if !logged_in => break,
        }
    }
    // First, so that the player can be back with the same keys at once.
    connection.claim = None;
    if let Stage::LoggedIn { session, account } = connection.stage {
        realm.registry.log_out(session);
        connection
            .record(PlayerEventKind::Logout, Some(account))
            .await;
    }
    drop(connection);
    if let Err(error) = writer.await {
        tracing::error!(%error, "a writer task failed");
    }
    // Ends the realm connection of this login.
    kill.cancel();
}

impl<S: Store> Connection<'_, S> {
    async fn handle(&mut self, message: ClientMessage) -> Result<(), Close> {
        match message {
            ClientMessage::AuthInfo(info) => {
                self.realm.files.look_again().await;
                self.auth_info(info.product)
            }
            ClientMessage::AuthCheck {
                exe_version,
                exe_hash,
                exe_info,
                keys,
                ..
            } => {
                self.auth_check(exe_version, exe_hash, &exe_info, &keys)
                    .await
            }
            ClientMessage::CreateAccount2 {
                password_hash,
                username,
            } => self.create_account(password_hash, username).await,
            ClientMessage::LogonResponse2 {
                client_token,
                server_token,
                proof,
                username,
            } => {
                let proof = Proof {
                    client_token,
                    server_token,
                    hash: proof,
                };
                self.log_on(&proof, &username).await
            }
            ClientMessage::GetFileTime {
                request_id,
                unknown,
                file_name,
            } => {
                self.realm.files.look_again().await;
                let file_time = self.realm.files.get(&file_name).map_or(0, |file| file.time);
                self.out.bncs(&ServerMessage::FileTime {
                    request_id,
                    unknown,
                    file_time,
                    file_name,
                });
                Ok(())
            }
            ClientMessage::ChangePassword {
                client_token,
                server_token,
                old_proof,
                new_hash,
                username,
            } => {
                if !matches!(self.stage, Stage::Verified { .. }) {
                    return Err(Close);
                }
                let proof = Proof {
                    client_token,
                    server_token,
                    hash: old_proof,
                };
                let result = self.change_password(&proof, new_hash, &username).await?;
                self.out.bncs(&ServerMessage::ChangePassword(result));
                Ok(())
            }
            ClientMessage::Unknown { id } => {
                tracing::debug!(id, "unknown BNCS message ignored");
                Ok(())
            }
            other => {
                if let Stage::LoggedIn { session, .. } = self.stage {
                    self.lobby(session, other).await?;
                }
                Ok(())
            }
        }
    }

    fn auth_info(&mut self, product: u32) -> Result<(), Close> {
        if !matches!(self.stage, Stage::Connected)
            || ![PRODUCT_D2DV, PRODUCT_D2XP].contains(&product)
        {
            return Err(Close);
        }
        let Some(archive) = self.realm.files.version_check() else {
            tracing::warn!("a client was turned away: there is no {CHECK_REVISION_ARCHIVE}");
            return Err(Close);
        };
        let mut salt = [0; 4];
        getrandom::fill(&mut salt).map_err(|_| Close)?;
        self.out.bncs(&ServerMessage::Ping(self.server_token));
        self.out.bncs(&ServerMessage::AuthInfo {
            logon_type: 0,
            server_token: self.server_token,
            udp_value: 0,
            file_time: archive.time,
            archive_name: archive.name.clone(),
            challenge: version_challenge(salt),
        });
        self.stage = Stage::Challenged { salt, product };
        Ok(())
    }

    async fn auth_check(
        &mut self,
        exe_version: u32,
        exe_hash: u32,
        exe_info: &str,
        keys: &[CdKey],
    ) -> Result<(), Close> {
        let Stage::Challenged { salt, product } = self.stage else {
            return Err(Close);
        };
        let expected = version_answer(salt, GAME_VERSION_114D, true);
        let matches = exe_version == expected.exe_version
            && exe_hash == expected.exe_hash
            && exe_info == expected.exe_info;
        if !matches {
            // None of these are secrets; they settle how the client splits its answer.
            tracing::debug!(
                ?salt,
                exe_version,
                exe_hash,
                exe_info,
                expected_version = expected.exe_version,
                expected_hash = expected.exe_hash,
                expected_info = expected.exe_info,
                "version check answer differs"
            );
        }
        let passed = matches || !self.realm.config.realm.check_game_version;
        if passed && !matches {
            tracing::info!("let in a client with a different game version or changed game files");
        }
        let result = if !passed {
            AuthCheckResult::WrongVersion
        } else if let Some(refused) = self.check_keys(product, keys).await? {
            tracing::info!(peer = %self.ip, reason = ?refused, "turned away for its CD key");
            refused.result()
        } else {
            self.stage = Stage::Verified { product };
            AuthCheckResult::Passed
        };
        // Battle.net named whoever held a key in use; a stranger is told nothing here.
        self.out.bncs(&ServerMessage::AuthCheck {
            result,
            info: String::new(),
        });
        Ok(())
    }

    /// Keeps the digests of the keys of a client that may go on, and holds them while the CD key
    /// check is on.
    async fn check_keys(&mut self, product: u32, keys: &[CdKey]) -> Result<Option<Refused>, Close> {
        let realm = self.realm;
        let checking = realm.config.realm.check_cd_keys;
        if checking && let Some(refused) = cd_keys::implausible(product, keys) {
            return Ok(Some(refused));
        }
        let (slots, digests) = cd_keys::digests(&realm.key, keys);
        let banned = realm
            .store
            .banned_cd_key(&digests)
            .await
            .map_err(|error| failed(&error))?;
        if let Some(position) = banned {
            return Ok(Some(Refused::Banned(slots[position])));
        }
        if checking {
            match realm.keys_in_use.claim(&digests) {
                Ok(claim) => self.claim = Some(claim),
                Err(position) => return Ok(Some(Refused::InUse(slots[position]))),
            }
        }
        self.keys = digests;
        Ok(None)
    }

    async fn create_account(&mut self, hash: Hash, name: String) -> Result<(), Close> {
        if !matches!(self.stage, Stage::Verified { .. }) {
            return Err(Close);
        }
        let result = self.new_account(hash, name).await?;
        self.out.bncs(&ServerMessage::CreateAccount(result));
        Ok(())
    }

    async fn new_account(&self, hash: Hash, name: String) -> Result<CreateAccountResult, Close> {
        let refused = CreateAccountResult::Other(CREATION_REFUSED);
        let realm = self.realm;
        if !realm.config.realm.allow_account_creation
            || !realm.gate.allows(Action::AccountCreation, self.ip)
        {
            return Ok(refused);
        }
        if name.len() < MIN_ACCOUNT_NAME {
            return Ok(CreateAccountResult::NameTooShort);
        }
        if name.len() > MAX_ACCOUNT_NAME
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ACCOUNT_PUNCTUATION.contains(c))
        {
            return Ok(CreateAccountResult::InvalidCharacters);
        }
        realm.gate.record(Action::AccountCreation, self.ip);
        let id = AccountId::new();
        let credential = self.sealed(id, &hash)?;
        let account = NewAccount {
            id,
            name_key: name.to_ascii_lowercase(),
            name,
            credential,
        };
        match realm.store.create_account(&account).await {
            Ok(()) => {
                self.record(PlayerEventKind::AccountCreated, Some(id)).await;
                Ok(CreateAccountResult::Ok)
            }
            Err(PersistenceError::Conflict(Conflict::AccountName)) => {
                Ok(CreateAccountResult::AlreadyExists)
            }
            Err(error) => Err(failed(&error)),
        }
    }

    fn sealed(&self, id: AccountId, hash: &Hash) -> Result<Credential, Close> {
        let sealed = self.realm.key.seal(id, &hash.0).map_err(|error| {
            tracing::error!(%error, "cannot seal a credential");
            Close
        })?;
        Ok(Credential {
            scheme: SCHEME.to_owned(),
            bytes: sealed,
        })
    }

    async fn account(&self, name: &str) -> Result<Option<Account>, Close> {
        self.realm
            .store
            .find_account(&name.to_ascii_lowercase())
            .await
            .map_err(|error| failed(&error))
    }

    /// Whether the client knows the account's password.
    fn proves(&self, account: &Account, proof: &Proof) -> Result<bool, Close> {
        let hash = self
            .realm
            .key
            .open(
                account.id,
                &account.credential.scheme,
                &account.credential.bytes,
            )
            .map_err(|error| {
                tracing::error!(%error, account = %account.id, "cannot open a credential");
                Close
            })?;
        // The token the client echoes must be ours, or a captured proof could be replayed.
        Ok(proof.server_token == self.server_token
            && verify_proof(
                proof.client_token,
                self.server_token,
                &Secret(*hash),
                &proof.hash,
            ))
    }

    async fn is_closed(&self, account: &Account) -> Result<bool, Close> {
        let bans = self
            .realm
            .store
            .active_account_bans(account.id)
            .await
            .map_err(|error| failed(&error))?;
        Ok(account.status != AccountStatus::Active || !bans.is_empty())
    }

    /// Wrong old passwords count as failed logins, or this would be a way around their limit.
    async fn change_password(
        &self,
        old: &Proof,
        new_hash: Hash,
        name: &str,
    ) -> Result<ChangePasswordResult, Close> {
        let realm = self.realm;
        if !realm.gate.allows(Action::FailedLogin, self.ip) {
            return Ok(ChangePasswordResult::Failed);
        }
        let account = match self.account(name).await? {
            Some(account) if self.proves(&account, old)? => account,
            refused => {
                self.refuse_password_change(refused.map(|account| account.id))
                    .await;
                return Ok(ChangePasswordResult::Failed);
            }
        };
        if self.is_closed(&account).await? {
            self.refuse_password_change(Some(account.id)).await;
            return Ok(ChangePasswordResult::Failed);
        }
        let credential = self.sealed(account.id, &new_hash)?;
        let audit = NewAuditEntry {
            actor: account.name,
            action: "change_password".to_owned(),
            target_type: "account".to_owned(),
            target_id: account.id.to_string(),
            reason: None,
            expires_at: None,
            metadata: Default::default(),
        };
        realm
            .store
            .set_credential(account.id, &credential, &audit)
            .await
            .map_err(|error| failed(&error))?;
        tracing::info!(peer = %self.ip, account = %account.id, "password changed");
        self.record(PlayerEventKind::PasswordChanged, Some(account.id))
            .await;
        Ok(ChangePasswordResult::Changed)
    }

    async fn record(&self, kind: PlayerEventKind, account: Option<AccountId>) {
        self.realm
            .record(NewPlayerEvent {
                kind,
                account_id: account,
                character_name: None,
                game_name: None,
                address: self.ip,
            })
            .await;
    }

    /// Counts against the limit of failed logins, which also bounds what the history takes in.
    async fn refuse_password_change(&self, account: Option<AccountId>) {
        self.realm.gate.record(Action::FailedLogin, self.ip);
        tracing::info!(peer = %self.ip, "password change refused");
        self.record(PlayerEventKind::PasswordChangeRefused, account)
            .await;
    }

    async fn log_on(&mut self, proof: &Proof, name: &str) -> Result<(), Close> {
        let Stage::Verified { product } = self.stage else {
            return Err(Close);
        };
        let realm = self.realm;
        if !realm.gate.allows(Action::FailedLogin, self.ip) {
            self.refuse_logon("Too many failed logins. Wait a minute.");
            return Ok(());
        }
        let Some(account) = self.account(name).await? else {
            // The typed name is not kept: people sometimes type their password there.
            self.fail_logon(LogonResult::NoSuchAccount, None).await;
            return Ok(());
        };
        if !self.proves(&account, proof)? {
            self.fail_logon(LogonResult::WrongPassword, Some(account.id))
                .await;
            return Ok(());
        }
        if self.is_closed(&account).await? {
            realm.gate.record(Action::FailedLogin, self.ip);
            self.record(PlayerEventKind::LoginRefused, Some(account.id))
                .await;
            self.refuse_logon("This account is closed.");
            return Ok(());
        }
        let id = account.id;
        // Only after the password: nobody can add keys to another's account.
        realm
            .store
            .remember_cd_keys(id, &self.keys)
            .await
            .map_err(|error| failed(&error))?;
        let session = realm
            .registry
            .log_in(account, product, self.ip, self.out.clone());
        self.stage = Stage::LoggedIn {
            session,
            account: id,
        };
        tracing::info!(peer = %self.ip, account = %id, "logged in");
        self.record(PlayerEventKind::Login, Some(id)).await;
        self.out.bncs(&ServerMessage::Logon {
            result: LogonResult::Ok,
            reason: None,
        });
        Ok(())
    }

    async fn fail_logon(&self, result: LogonResult, account: Option<AccountId>) {
        self.realm.gate.record(Action::FailedLogin, self.ip);
        tracing::info!(peer = %self.ip, "login refused");
        self.record(PlayerEventKind::LoginRefused, account).await;
        self.out.bncs(&ServerMessage::Logon {
            result,
            reason: None,
        });
    }

    fn refuse_logon(&self, reason: &str) {
        self.out.bncs(&ServerMessage::Logon {
            result: LogonResult::ClosedWithReason,
            reason: Some(reason.to_owned()),
        });
    }

    /// Messages that only a logged in client may send.
    async fn lobby(&mut self, session: SessionId, message: ClientMessage) -> Result<(), Close> {
        let section = &self.realm.config.realm;
        match message {
            ClientMessage::QueryRealms2 => {
                self.out.bncs(&ServerMessage::Realms(vec![RealmEntry {
                    unknown: 1,
                    name: section.name.clone(),
                    description: section.description.clone(),
                }]));
            }
            // The proof is of a password every client knows, so there is nothing to check.
            ClientMessage::LogonRealmEx { .. } => self.log_on_realm(session)?,
            ClientMessage::EnterChat { .. } => {
                self.realm.registry.enter_chat(session, &section.name);
            }
            ClientMessage::GetChannelList { .. } => {
                self.out.bncs(&ServerMessage::ChannelList(
                    PUBLIC_CHANNELS.map(str::to_owned).to_vec(),
                ));
            }
            // Joining a channel is heard by its members too.
            ClientMessage::JoinChannel { flags, channel } => {
                if self.may_chat(session) {
                    self.realm.registry.join(session, flags, &channel);
                }
            }
            ClientMessage::ChatCommand { text } => {
                if self.may_chat(session)
                    && let Some(request) = self.realm.registry.command(session, &text)
                {
                    let outcome = self.realm.control.set_players(&request).await;
                    self.realm.registry.players_answered(session, outcome);
                }
            }
            // In a game the player is no longer in the channel.
            ClientMessage::LeaveChat | ClientMessage::NotifyJoin { .. } => {
                self.realm.registry.leave(session);
            }
            ClientMessage::News { .. } => {
                self.out.bncs(&ServerMessage::News {
                    last_logon: 0,
                    oldest: 0,
                    newest: 0,
                    // Timestamp 0 marks the message of the day.
                    entries: vec![NewsEntry {
                        timestamp: 0,
                        message: section.motd.chars().take(MAX_MOTD).collect(),
                    }],
                });
            }
            ClientMessage::StartAdv { .. } => {
                self.out.bncs(&ServerMessage::StartAdv { status: 0 });
            }
            ClientMessage::GetAdvList { .. } => {
                self.out.bncs(&ServerMessage::AdvList { status: 0 });
            }
            ClientMessage::ReadUserData {
                request_id,
                accounts,
                keys,
            } => {
                // No profiles are kept: every value is empty.
                let counts = (accounts.len(), keys.len());
                self.out.bncs(&ServerMessage::UserData {
                    request_id,
                    accounts: u32::try_from(counts.0).map_err(|_| Close)?,
                    keys: u32::try_from(counts.1).map_err(|_| Close)?,
                    values: vec![String::new(); counts.0 * counts.1],
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// Counts one chat command against the session's rate.
    fn may_chat(&mut self, session: SessionId) -> bool {
        match self.chat.take(&self.realm.limits) {
            Chat::Pass => return true,
            Chat::DropAndTell => {
                tracing::info!(peer = %self.ip, "chat refused: too fast");
                self.realm.registry.flooding(session);
            }
            Chat::Drop => {}
        }
        false
    }

    fn log_on_realm(&self, session: SessionId) -> Result<(), Close> {
        let realm = self.realm;
        let address = match (realm.advertised_realm, self.local) {
            (Some(ip), _) => SocketAddrV4::new(ip, CLIENT_REALM_PORT),
            (None, SocketAddr::V4(local)) => local,
            (None, SocketAddr::V6(_)) => return Err(Close),
        };
        let ticket = realm
            .registry
            .issue_ticket(session, realm.limits.ticket_ttl)
            .map_err(|error| {
                tracing::error!(%error, "the system random generator failed");
                Close
            })?;
        let unique_name = realm
            .registry
            .lock()
            .sessions
            .get(&session)
            .map(|session| session.account_name.clone())
            .ok_or(Close)?;
        self.out
            .bncs(&ServerMessage::RealmLogon(RealmLogon::Ok(Box::new(
                RealmTicket {
                    cookie: ticket.cookie,
                    status: 0,
                    chunk1: ticket.chunk1,
                    address: address.ip().octets(),
                    port: address.port(),
                    chunk2: ticket.chunk2,
                    unique_name,
                },
            ))));
        Ok(())
    }
}

fn failed(error: &PersistenceError) -> Close {
    log_failure(error);
    Close
}
