use std::{fmt, future::Future};

use realm_domain::{AccountId, text_enum};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::admin::insert_audit;
use crate::{NewAuditEntry, PersistenceError, PgStore, parse_column};

text_enum!(AccountStatus {
    Active = "active",
    Disabled = "disabled",
});

/// Stored login proof. Opaque here because the legacy client proof scheme is still an open
/// security ADR; never log it.
#[derive(Clone, PartialEq, Eq)]
pub struct Credential {
    pub scheme: String,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("scheme", &self.scheme)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct NewAccount {
    pub id: AccountId,
    pub name: String,
    /// Normalised by the application; original case rules are UNVERIFIED.
    pub name_key: String,
    pub credential: Credential,
}

#[derive(Debug, Clone)]
pub struct Account {
    pub id: AccountId,
    pub name: String,
    pub credential: Credential,
    pub status: AccountStatus,
    /// Moderates every chat channel.
    pub chat_moderator: bool,
}

pub trait AccountRepository {
    fn create_account(
        &self,
        account: &NewAccount,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    fn find_account(
        &self,
        name_key: &str,
    ) -> impl Future<Output = Result<Option<Account>, PersistenceError>> + Send;
}

impl AccountRepository for PgStore {
    async fn create_account(&self, account: &NewAccount) -> Result<(), PersistenceError> {
        let mut connection = self.pool.acquire().await?;
        insert_account(&mut connection, account).await
    }

    async fn find_account(&self, name_key: &str) -> Result<Option<Account>, PersistenceError> {
        let row = sqlx::query(
            "SELECT id, name, credential_scheme, credential, status, chat_moderator \
             FROM accounts WHERE name_key = $1",
        )
        .bind(name_key)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(Account {
                id: row.try_get::<Uuid, _>("id")?.into(),
                name: row.try_get("name")?,
                credential: Credential {
                    scheme: row.try_get("credential_scheme")?,
                    bytes: row.try_get("credential")?,
                },
                status: parse_column(&row, "status")?,
                chat_moderator: row.try_get("chat_moderator")?,
            })
        })
        .transpose()
    }
}

async fn insert_account(
    connection: &mut PgConnection,
    account: &NewAccount,
) -> Result<(), PersistenceError> {
    sqlx::query(
        "INSERT INTO accounts (id, name, name_key, credential_scheme, credential) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::from(account.id))
    .bind(&account.name)
    .bind(&account.name_key)
    .bind(&account.credential.scheme)
    .bind(&account.credential.bytes)
    .execute(connection)
    .await?;
    Ok(())
}

impl PgStore {
    /// [`AccountRepository::create_account`] with its audit entry in the same transaction.
    pub async fn create_account_audited(
        &self,
        account: &NewAccount,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        insert_account(&mut tx, account).await?;
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Makes an account a chat moderator of the whole realm, or no longer one, with its audit
    /// entry.
    pub async fn set_chat_moderator(
        &self,
        account: AccountId,
        moderator: bool,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        let changed = sqlx::query(
            "UPDATE accounts SET chat_moderator = $2, updated_at = now() WHERE id = $1",
        )
        .bind(Uuid::from(account))
        .bind(moderator)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            return Err(PersistenceError::NotFound);
        }
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn chat_moderators(&self) -> Result<Vec<AccountId>, PersistenceError> {
        let rows = sqlx::query("SELECT id FROM accounts WHERE chat_moderator")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| Ok(row.try_get::<Uuid, _>("id")?.into()))
            .collect()
    }
}
