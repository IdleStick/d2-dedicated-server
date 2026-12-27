//! Persistence in memory, enough of it for the realm.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use realm_domain::{AccountId, CharacterId, CharacterMode, Edition};
use realm_engine_api::{CharacterSave, SaveReason};
use realm_persistence::{
    Account, AccountRepository, AccountStatus, Ban, BanRepository, CdKeyDigest, CdKeyRepository,
    Character, CharacterRepository, CharacterSaveRepository, CharacterSummary, CommittedSave,
    Conflict, Credential, ExpiryStore, FencingToken, IpBanRepository, LadderEntry,
    LadderRepository, NewAccount, NewAuditEntry, NewBan, NewCharacter, NewPlayerEvent,
    PersistenceError, PlayerHistoryRepository, SaveCommit, SeasonStore, StoredSave,
};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::PasswordStore;

#[derive(Default)]
struct Data {
    accounts: Vec<NewAccount>,
    characters: Vec<(Character, CharacterSave)>,
    bans: Bans,
    /// The keys each account logged in with.
    used_keys: Vec<(AccountId, CdKeyDigest)>,
    history: Vec<NewPlayerEvent>,
    moderators: Vec<String>,
}

#[derive(Default)]
pub(super) struct Bans {
    pub(super) accounts: Vec<AccountId>,
    pub(super) characters: Vec<CharacterId>,
    pub(super) addresses: Vec<IpAddr>,
    pub(super) cd_keys: Vec<CdKeyDigest>,
}

#[derive(Clone, Default)]
pub(super) struct MemoryStore(Arc<Mutex<Data>>);

impl MemoryStore {
    pub(super) fn ban(&self, change: impl FnOnce(&mut Bans)) {
        change(&mut self.0.lock().unwrap().bans);
    }

    /// Ticks the account of that name, before or after it exists.
    pub(super) fn make_chat_moderator(&self, name: &str) {
        let name = name.to_ascii_lowercase();
        self.0.lock().unwrap().moderators.push(name);
    }

    pub(super) fn used_keys(&self) -> Vec<CdKeyDigest> {
        let data = self.0.lock().unwrap();
        data.used_keys.iter().map(|(_, key)| *key).collect()
    }

    pub(super) fn history(&self) -> Vec<NewPlayerEvent> {
        self.0.lock().unwrap().history.clone()
    }
}

impl PasswordStore for MemoryStore {
    async fn set_credential(
        &self,
        id: AccountId,
        credential: &Credential,
        _: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut data = self.0.lock().unwrap();
        let account = data.accounts.iter_mut().find(|a| a.id == id);
        account.ok_or(PersistenceError::NotFound)?.credential = credential.clone();
        Ok(())
    }
}

impl PlayerHistoryRepository for MemoryStore {
    async fn record_player_event(&self, event: &NewPlayerEvent) -> Result<(), PersistenceError> {
        self.0.lock().unwrap().history.push(event.clone());
        Ok(())
    }
}

/// The ranking itself is PostgreSQL's and tested there.
impl LadderRepository for MemoryStore {
    async fn ladder(
        &self,
        _: Edition,
        _: CharacterMode,
        _: Option<u8>,
        _: u32,
    ) -> Result<Vec<LadderEntry>, PersistenceError> {
        Ok(Vec::new())
    }
}

/// Seasons and expiry are PostgreSQL's and tested there.
impl SeasonStore for MemoryStore {
    async fn ladder_closed(&self) -> Result<bool, PersistenceError> {
        Ok(false)
    }
}

impl ExpiryStore for MemoryStore {
    async fn expiry_times(
        &self,
        _: AccountId,
        _: u32,
    ) -> Result<Vec<(CharacterId, OffsetDateTime)>, PersistenceError> {
        Ok(Vec::new())
    }
}

impl IpBanRepository for MemoryStore {
    async fn is_ip_banned(&self, address: IpAddr) -> Result<bool, PersistenceError> {
        Ok(self.0.lock().unwrap().bans.addresses.contains(&address))
    }
}

impl AccountRepository for MemoryStore {
    async fn create_account(&self, account: &NewAccount) -> Result<(), PersistenceError> {
        let mut data = self.0.lock().unwrap();
        if data.accounts.iter().any(|a| a.name_key == account.name_key) {
            return Err(PersistenceError::Conflict(Conflict::AccountName));
        }
        data.accounts.push(account.clone());
        Ok(())
    }

    async fn find_account(&self, name_key: &str) -> Result<Option<Account>, PersistenceError> {
        let data = self.0.lock().unwrap();
        Ok(data
            .accounts
            .iter()
            .find(|a| a.name_key == name_key)
            .map(|a| Account {
                id: a.id,
                name: a.name.clone(),
                credential: a.credential.clone(),
                status: AccountStatus::Active,
                chat_moderator: data.moderators.contains(&a.name_key),
            }))
    }
}

impl CharacterRepository for MemoryStore {
    async fn create_character(
        &self,
        new: &NewCharacter,
        first_save: &CharacterSave,
        max_per_account: u32,
    ) -> Result<(), PersistenceError> {
        let mut data = self.0.lock().unwrap();
        if data
            .characters
            .iter()
            .any(|(c, _)| c.name.eq_ignore_ascii_case(&new.name))
        {
            return Err(PersistenceError::Conflict(Conflict::CharacterName));
        }
        let held = data
            .characters
            .iter()
            .filter(|(c, _)| c.account_id == new.account_id)
            .count();
        if held >= max_per_account as usize {
            return Err(PersistenceError::CharacterLimit {
                limit: max_per_account,
            });
        }
        let character = Character {
            id: new.id,
            account_id: new.account_id,
            name: new.name.clone(),
            class: new.class,
            modes: new.modes,
            summary: new.summary,
            save_version: 1,
        };
        data.characters.push((character, first_save.clone()));
        Ok(())
    }

    async fn convert_to_expansion(
        &self,
        account: AccountId,
        id: CharacterId,
        expected_version: i64,
        save: &CharacterSave,
        summary: CharacterSummary,
    ) -> Result<(), PersistenceError> {
        let mut data = self.0.lock().unwrap();
        let (character, stored) = data
            .characters
            .iter_mut()
            .find(|(c, _)| c.id == id && c.account_id == account)
            .filter(|(c, _)| c.modes.edition == Edition::Classic)
            .ok_or(PersistenceError::NotFound)?;
        assert_eq!(expected_version, character.save_version);
        character.modes.edition = Edition::Expansion;
        character.summary = summary;
        character.save_version += 1;
        *stored = save.clone();
        Ok(())
    }

    async fn find_character(&self, id: CharacterId) -> Result<Option<Character>, PersistenceError> {
        let data = self.0.lock().unwrap();
        Ok(data
            .characters
            .iter()
            .find(|(c, _)| c.id == id)
            .map(|(c, _)| c.clone()))
    }

    async fn list_characters(
        &self,
        account: AccountId,
    ) -> Result<Vec<Character>, PersistenceError> {
        let data = self.0.lock().unwrap();
        Ok(data
            .characters
            .iter()
            .filter(|(c, _)| c.account_id == account)
            .map(|(c, _)| c.clone())
            .collect())
    }

    async fn delete_character(
        &self,
        account: AccountId,
        id: CharacterId,
    ) -> Result<(), PersistenceError> {
        let mut data = self.0.lock().unwrap();
        let before = data.characters.len();
        data.characters
            .retain(|(c, _)| c.id != id || c.account_id != account);
        if data.characters.len() == before {
            return Err(PersistenceError::NotFound);
        }
        Ok(())
    }
}

impl CharacterSaveRepository for MemoryStore {
    async fn commit_save(&self, _: &SaveCommit<'_>) -> Result<CommittedSave, PersistenceError> {
        panic!("the realm never commits saves")
    }

    async fn latest_save(
        &self,
        character: CharacterId,
    ) -> Result<Option<StoredSave>, PersistenceError> {
        let data = self.0.lock().unwrap();
        Ok(data
            .characters
            .iter()
            .find(|(c, _)| c.id == character)
            .map(|(c, save)| StoredSave {
                version: c.save_version,
                fencing_token: FencingToken(0),
                save: save.clone(),
                reason: SaveReason::Checkpoint,
            }))
    }
}

impl CdKeyRepository for MemoryStore {
    async fn banned_cd_key(&self, keys: &[CdKeyDigest]) -> Result<Option<usize>, PersistenceError> {
        let data = self.0.lock().unwrap();
        Ok(keys.iter().position(|key| data.bans.cd_keys.contains(key)))
    }

    async fn remember_cd_keys(
        &self,
        account: AccountId,
        keys: &[CdKeyDigest],
    ) -> Result<(), PersistenceError> {
        let mut data = self.0.lock().unwrap();
        data.used_keys
            .extend(keys.iter().map(|key| (account, *key)));
        Ok(())
    }
}

impl BanRepository for MemoryStore {
    async fn create_ban(&self, _: &NewBan) -> Result<Uuid, PersistenceError> {
        panic!("the realm never creates bans")
    }

    async fn lift_ban(&self, _: Uuid, _: &str) -> Result<(), PersistenceError> {
        panic!("the realm never lifts bans")
    }

    async fn active_account_bans(&self, id: AccountId) -> Result<Vec<Ban>, PersistenceError> {
        let data = self.0.lock().unwrap();
        let banned = data.bans.accounts.contains(&id);
        Ok(banned
            .then(|| Ban {
                id: Uuid::nil(),
                reason: String::new(),
                created_by: String::new(),
                expires_at: None,
            })
            .into_iter()
            .collect())
    }

    async fn is_banned(
        &self,
        account: AccountId,
        character: CharacterId,
    ) -> Result<bool, PersistenceError> {
        let data = self.0.lock().unwrap();
        Ok(data.bans.accounts.contains(&account) || data.bans.characters.contains(&character))
    }
}
