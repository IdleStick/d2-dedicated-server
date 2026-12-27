use std::future::Future;

use realm_domain::{AccountId, CharacterId, Difficulty, ModeCombination, Progression};
use realm_engine_api::{CharacterSave, SaveReason};
use sqlx::{PgConnection, Row, postgres::PgRow};
use uuid::Uuid;

use crate::admin::insert_audit;
use crate::saves::{FIRST_SAVE_VERSION, append_save, fence_idle_character, insert_save};
use crate::{
    FencingToken, NewAuditEntry, PersistenceError, PgStore, SaveCommit, modes_from, parse_column,
};

/// Length of the portrait bytes a save header carries.
pub const APPEARANCE_LEN: usize = 32;

/// What listings show about a character, taken from its newest save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharacterSummary {
    /// 1..=99.
    pub level: u8,
    pub highest_difficulty: Difficulty,
    /// A hardcore character that died.
    pub dead: bool,
    pub appearance: [u8; APPEARANCE_LEN],
    pub experience: u32,
    /// Acts completed over all difficulties, which gives the title.
    pub title_progression: u8,
}

impl CharacterSummary {
    /// What a save header says; `experience` comes from the stats behind it.
    pub fn from_header(header: &realm_save::Summary, experience: u32) -> Self {
        Self {
            level: header.level,
            highest_difficulty: header.status.highest_difficulty(),
            dead: header.status.dead(),
            appearance: header.appearance,
            experience,
            title_progression: header.status.progression(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewCharacter {
    pub id: CharacterId,
    pub account_id: AccountId,
    pub name: String,
    pub name_key: String,
    /// 0..=6.
    pub class: u8,
    pub modes: ModeCombination,
    pub summary: CharacterSummary,
}

#[derive(Debug, Clone)]
pub struct Character {
    pub id: CharacterId,
    pub account_id: AccountId,
    pub name: String,
    pub class: u8,
    pub modes: ModeCombination,
    pub summary: CharacterSummary,
    pub save_version: i64,
}

/// Deleted characters are invisible to every method here.
pub trait CharacterRepository {
    /// Stores the character and its first save (version 1) together. Refused once the account
    /// holds `max_per_account` characters.
    fn create_character(
        &self,
        character: &NewCharacter,
        first_save: &CharacterSave,
        max_per_account: u32,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    fn find_character(
        &self,
        id: CharacterId,
    ) -> impl Future<Output = Result<Option<Character>, PersistenceError>> + Send;

    /// In creation order.
    fn list_characters(
        &self,
        account: AccountId,
    ) -> impl Future<Output = Result<Vec<Character>, PersistenceError>> + Send;

    /// Frees the name and keeps the saves. Fails with [`PersistenceError::NotFound`] unless the
    /// account owns the character, and with [`PersistenceError::LeaseHeld`] while it is in use.
    fn delete_character(
        &self,
        account: AccountId,
        id: CharacterId,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    /// Makes a Classic character an Expansion one together with the save that says so, which was
    /// made from version `expected_version`. Fails with [`PersistenceError::NotFound`] unless the
    /// account owns it and it is Classic, and with [`PersistenceError::LeaseHeld`] while it is in
    /// use.
    fn convert_to_expansion(
        &self,
        account: AccountId,
        id: CharacterId,
        expected_version: i64,
        save: &CharacterSave,
        summary: CharacterSummary,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;
}

/// The token recorded with the save written at creation; leases start at 1.
const NO_LEASE_TOKEN: FencingToken = FencingToken(0);

macro_rules! select_character {
    ($filter:literal) => {
        concat!(
            "SELECT id, account_id, name, class, level, edition, progression, character_mode, \
             highest_difficulty, dead, appearance, experience, title_progression, save_version \
             FROM characters \
             WHERE deleted_at IS NULL AND ",
            $filter
        )
    };
}

pub(crate) fn small_column(row: &PgRow, column: &str) -> Result<u8, PersistenceError> {
    u8::try_from(row.try_get::<i16, _>(column)?)
        .map_err(|error| PersistenceError::corrupt(column, error))
}

pub(crate) fn experience_column(row: &PgRow) -> Result<u32, PersistenceError> {
    u32::try_from(row.try_get::<i64, _>("experience")?)
        .map_err(|error| PersistenceError::corrupt("experience", error))
}

fn character_from(row: &PgRow) -> Result<Character, PersistenceError> {
    let appearance: Vec<u8> = row.try_get("appearance")?;
    Ok(Character {
        id: row.try_get::<Uuid, _>("id")?.into(),
        account_id: row.try_get::<Uuid, _>("account_id")?.into(),
        name: row.try_get("name")?,
        class: small_column(row, "class")?,
        modes: modes_from(row)?,
        summary: CharacterSummary {
            level: small_column(row, "level")?,
            highest_difficulty: parse_column(row, "highest_difficulty")?,
            dead: row.try_get("dead")?,
            appearance: appearance
                .as_slice()
                .try_into()
                .map_err(|error| PersistenceError::corrupt("appearance", error))?,
            experience: experience_column(row)?,
            title_progression: small_column(row, "title_progression")?,
        },
        save_version: row.try_get("save_version")?,
    })
}

impl CharacterRepository for PgStore {
    async fn create_character(
        &self,
        character: &NewCharacter,
        first_save: &CharacterSave,
        max_per_account: u32,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        insert_character(&mut tx, character, first_save, max_per_account).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn find_character(&self, id: CharacterId) -> Result<Option<Character>, PersistenceError> {
        let row = sqlx::query(select_character!("id = $1"))
            .bind(Uuid::from(id))
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| character_from(&row)).transpose()
    }

    async fn list_characters(
        &self,
        account: AccountId,
    ) -> Result<Vec<Character>, PersistenceError> {
        let rows = sqlx::query(select_character!("account_id = $1 ORDER BY created_at, id"))
            .bind(Uuid::from(account))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(character_from).collect()
    }

    async fn delete_character(
        &self,
        account: AccountId,
        id: CharacterId,
    ) -> Result<(), PersistenceError> {
        let id = Uuid::from(id);
        let mut tx = self.pool.begin().await?;
        // Character before lease, the order every writer of both takes.
        sqlx::query(
            "SELECT 1 FROM characters \
             WHERE id = $1 AND account_id = $2 AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(id)
        .bind(Uuid::from(account))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PersistenceError::NotFound)?;
        remove_locked(&mut tx, id).await?;
        tx.commit().await?;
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
        let mut tx = self.pool.begin().await?;
        // The row lock also keeps a lease from being acquired until this is committed.
        sqlx::query(
            "UPDATE characters SET edition = 'expansion' \
             WHERE id = $1 AND account_id = $2 AND deleted_at IS NULL AND edition = 'classic' \
             RETURNING id",
        )
        .bind(Uuid::from(id))
        .bind(Uuid::from(account))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PersistenceError::NotFound)?;
        let commit = SaveCommit {
            character: id,
            expected_version,
            token: fence_idle_character(&mut tx, id).await?,
            save,
            reason: SaveReason::Checkpoint,
            summary,
            sale: None,
        };
        append_save(&mut tx, &commit, expected_version, summary).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// Stores the character and its first save in the caller's transaction.
async fn insert_character(
    connection: &mut PgConnection,
    character: &NewCharacter,
    first_save: &CharacterSave,
    max_per_account: u32,
) -> Result<(), PersistenceError> {
    let account = Uuid::from(character.account_id);

    check_room(connection, account, max_per_account).await?;
    if character.modes.progression == Progression::Ladder {
        // Waits for a reset that is committing, which then leaves no row to find.
        sqlx::query(
            "SELECT 1 FROM ladder_seasons \
                 WHERE ended_at IS NULL AND closed_at IS NULL FOR SHARE",
        )
        .fetch_optional(&mut *connection)
        .await?
        .ok_or(PersistenceError::LadderClosed)?;
    }

    let summary = &character.summary;
    sqlx::query(
        "INSERT INTO characters (id, account_id, name, name_key, class, level, edition, \
             progression, character_mode, highest_difficulty, dead, appearance, save_version, \
             experience, title_progression) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(Uuid::from(character.id))
    .bind(account)
    .bind(&character.name)
    .bind(&character.name_key)
    .bind(i16::from(character.class))
    .bind(i16::from(summary.level))
    .bind(character.modes.edition.as_str())
    .bind(character.modes.progression.as_str())
    .bind(character.modes.character_mode.as_str())
    .bind(summary.highest_difficulty.as_str())
    .bind(summary.dead)
    .bind(&summary.appearance[..])
    .bind(FIRST_SAVE_VERSION)
    .bind(i64::from(summary.experience))
    .bind(i16::from(summary.title_progression))
    .execute(&mut *connection)
    .await?;
    insert_save(
        connection,
        character.id,
        FIRST_SAVE_VERSION,
        NO_LEASE_TOKEN,
        first_save,
        SaveReason::Checkpoint,
    )
    .await?;
    Ok(())
}

/// Refuses once the account holds `max` characters. The account's row lock serializes all who add
/// one, so that concurrent ones cannot pass the cap.
pub(crate) async fn check_room(
    connection: &mut PgConnection,
    account: Uuid,
    max: u32,
) -> Result<(), PersistenceError> {
    sqlx::query("SELECT 1 FROM accounts WHERE id = $1 FOR NO KEY UPDATE")
        .bind(account)
        .execute(&mut *connection)
        .await?;
    let held: i64 = sqlx::query(
        "SELECT count(*) AS held FROM characters WHERE account_id = $1 AND deleted_at IS NULL",
    )
    .bind(account)
    .fetch_one(&mut *connection)
    .await?
    .try_get("held")?;
    if held >= i64::from(max) {
        return Err(PersistenceError::CharacterLimit { limit: max });
    }
    Ok(())
}

/// Deletes a character whose row the caller has locked, unless it is in use.
pub(crate) async fn remove_locked(
    connection: &mut PgConnection,
    id: Uuid,
) -> Result<(), PersistenceError> {
    let lease = sqlx::query(
        "SELECT released_at IS NULL AND expires_at > now() AS held \
         FROM character_leases WHERE character_id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(lease) = lease
        && lease.try_get("held")?
    {
        return Err(PersistenceError::LeaseHeld);
    }
    // An expired holder must not save into a deleted character.
    sqlx::query(
        "UPDATE character_leases SET released_at = now() \
         WHERE character_id = $1 AND released_at IS NULL",
    )
    .bind(id)
    .execute(&mut *connection)
    .await?;
    sqlx::query("UPDATE characters SET deleted_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

impl PgStore {
    /// [`CharacterRepository::create_character`] with its audit entry in the same transaction.
    pub async fn create_character_audited(
        &self,
        character: &NewCharacter,
        first_save: &CharacterSave,
        max_per_account: u32,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        insert_character(&mut tx, character, first_save, max_per_account).await?;
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }
}
