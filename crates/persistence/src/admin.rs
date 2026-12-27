//! Moderation records: bans and the append-only audit log.

use std::future::Future;
use std::net::IpAddr;

use realm_domain::{AccountId, CharacterId};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{PersistenceError, PgStore};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BanTarget {
    Account(AccountId),
    Character(CharacterId),
    /// CIDR notation; the database validates it.
    IpNetwork(String),
}

#[derive(Debug, Clone)]
pub struct NewBan {
    pub target: BanTarget,
    pub reason: String,
    pub created_by: String,
    /// `None` means permanent.
    pub expires_at: Option<OffsetDateTime>,
    /// Also ban the CD keys the targeted account has logged in with, for as long as this ban.
    pub cd_keys: bool,
}

#[derive(Debug, Clone)]
pub struct Ban {
    pub id: Uuid,
    pub reason: String,
    pub created_by: String,
    pub expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone)]
pub struct NewAuditEntry {
    pub actor: String,
    pub action: String,
    pub target_type: String,
    pub target_id: String,
    pub reason: Option<String>,
    pub expires_at: Option<OffsetDateTime>,
    pub metadata: serde_json::Value,
}

/// A CD key as it is stored and compared: a keyed digest, never the key's own values.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CdKeyDigest(pub [u8; 32]);

impl std::fmt::Debug for CdKeyDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CdKeyDigest(..)")
    }
}

/// How many of the CD keys last used by an account are remembered for a ban. Far above what one
/// player owns, and a bound on what logins with ever new keys can store.
pub const REMEMBERED_CD_KEYS: i64 = 8;

pub trait CdKeyRepository {
    /// The position in `keys` of the first that a ban in force covers.
    fn banned_cd_key(
        &self,
        keys: &[CdKeyDigest],
    ) -> impl Future<Output = Result<Option<usize>, PersistenceError>> + Send;

    /// Notes the keys an account logged in with, so that a ban can cover them.
    fn remember_cd_keys(
        &self,
        account: AccountId,
        keys: &[CdKeyDigest],
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;
}

fn bytes(keys: &[CdKeyDigest]) -> Vec<Vec<u8>> {
    keys.iter().map(|key| key.0.to_vec()).collect()
}

impl CdKeyRepository for PgStore {
    async fn banned_cd_key(&self, keys: &[CdKeyDigest]) -> Result<Option<usize>, PersistenceError> {
        if keys.is_empty() {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT min(position) AS position FROM unnest($1::bytea[]) \
             WITH ORDINALITY AS c (digest, position) \
             WHERE EXISTS (SELECT 1 FROM ban_cd_keys k JOIN active_bans b ON b.id = k.ban_id \
             WHERE k.digest = c.digest)",
        )
        .bind(bytes(keys))
        .fetch_one(&self.pool)
        .await?;
        row.try_get::<Option<i64>, _>("position")?
            .map(position_of)
            .transpose()
    }

    async fn remember_cd_keys(
        &self,
        account: AccountId,
        keys: &[CdKeyDigest],
    ) -> Result<(), PersistenceError> {
        if keys.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO account_cd_keys (account_id, digest) \
             SELECT DISTINCT $1, unnest($2::bytea[]) \
             ON CONFLICT (account_id, digest) DO UPDATE SET last_used_at = now()",
        )
        .bind(Uuid::from(account))
        .bind(bytes(keys))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM account_cd_keys WHERE account_id = $1 AND digest NOT IN \
             (SELECT digest FROM account_cd_keys WHERE account_id = $1 \
             ORDER BY last_used_at DESC, digest LIMIT $2)",
        )
        .bind(Uuid::from(account))
        .bind(REMEMBERED_CD_KEYS)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// Ordinality counts from 1.
fn position_of(ordinality: i64) -> Result<usize, PersistenceError> {
    usize::try_from(ordinality - 1).map_err(|error| PersistenceError::corrupt("position", error))
}

pub trait BanRepository {
    fn create_ban(
        &self,
        ban: &NewBan,
    ) -> impl Future<Output = Result<Uuid, PersistenceError>> + Send;

    fn lift_ban(
        &self,
        id: Uuid,
        lifted_by: &str,
    ) -> impl Future<Output = Result<(), PersistenceError>> + Send;

    /// Bans targeting the account itself that are neither expired nor lifted.
    fn active_account_bans(
        &self,
        account: AccountId,
    ) -> impl Future<Output = Result<Vec<Ban>, PersistenceError>> + Send;

    /// Whether a ban in force targets the account or the character.
    fn is_banned(
        &self,
        account: AccountId,
        character: CharacterId,
    ) -> impl Future<Output = Result<bool, PersistenceError>> + Send;
}

pub trait IpBanRepository {
    /// Whether a ban in force covers the address.
    fn is_ip_banned(
        &self,
        address: IpAddr,
    ) -> impl Future<Output = Result<bool, PersistenceError>> + Send;
}

pub trait AuditRepository {
    fn append_audit(
        &self,
        entry: &NewAuditEntry,
    ) -> impl Future<Output = Result<i64, PersistenceError>> + Send;
}

impl BanRepository for PgStore {
    async fn create_ban(&self, ban: &NewBan) -> Result<Uuid, PersistenceError> {
        let mut tx = self.pool.begin().await?;
        let (id, _) = insert_ban(&mut tx, Uuid::now_v7(), ban).await?;
        tx.commit().await?;
        Ok(id)
    }

    async fn lift_ban(&self, id: Uuid, lifted_by: &str) -> Result<(), PersistenceError> {
        let lifted = sqlx::query(
            "UPDATE bans SET lifted_at = now(), lifted_by = $2 \
             WHERE id = $1 AND lifted_at IS NULL",
        )
        .bind(id)
        .bind(lifted_by)
        .execute(&self.pool)
        .await?;
        if lifted.rows_affected() == 0 {
            return Err(PersistenceError::NotFound);
        }
        Ok(())
    }

    async fn active_account_bans(&self, account: AccountId) -> Result<Vec<Ban>, PersistenceError> {
        let rows = sqlx::query(
            "SELECT id, reason, created_by, expires_at FROM active_bans \
             WHERE account_id = $1 ORDER BY created_at, id",
        )
        .bind(Uuid::from(account))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(Ban {
                    id: row.try_get("id")?,
                    reason: row.try_get("reason")?,
                    created_by: row.try_get("created_by")?,
                    expires_at: row.try_get("expires_at")?,
                })
            })
            .collect()
    }

    async fn is_banned(
        &self,
        account: AccountId,
        character: CharacterId,
    ) -> Result<bool, PersistenceError> {
        let row = sqlx::query(
            "SELECT EXISTS (SELECT 1 FROM active_bans \
             WHERE account_id = $1 OR character_id = $2) AS banned",
        )
        .bind(Uuid::from(account))
        .bind(Uuid::from(character))
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get("banned")?)
    }
}

impl IpBanRepository for PgStore {
    async fn is_ip_banned(&self, address: IpAddr) -> Result<bool, PersistenceError> {
        let row = sqlx::query(
            "SELECT EXISTS (SELECT 1 FROM active_bans WHERE ip_network >>= $1::inet) AS banned",
        )
        .bind(address.to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get("banned")?)
    }
}

impl PgStore {
    /// The positions in `connections` of those that a ban in force covers.
    pub async fn banned_connections(
        &self,
        connections: &[(AccountId, Option<CharacterId>, IpAddr)],
    ) -> Result<Vec<usize>, PersistenceError> {
        let accounts: Vec<Uuid> = connections.iter().map(|c| c.0.into()).collect();
        let characters: Vec<Option<Uuid>> =
            connections.iter().map(|c| c.1.map(Uuid::from)).collect();
        let addresses: Vec<String> = connections.iter().map(|c| c.2.to_string()).collect();
        let rows = sqlx::query(
            "SELECT position FROM unnest($1::uuid[], $2::uuid[], $3::text[]) \
             WITH ORDINALITY AS c (account, character, address, position) \
             WHERE EXISTS (SELECT 1 FROM active_bans WHERE account_id = c.account \
             OR character_id = c.character OR ip_network >>= c.address::inet)",
        )
        .bind(accounts)
        .bind(characters)
        .bind(addresses)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| position_of(row.try_get("position")?))
            .collect()
    }

    /// Stores a ban and its audit entry together.
    pub async fn ban(&self, ban: &NewBan, audit: &NewAuditEntry) -> Result<Uuid, PersistenceError> {
        let mut tx = self.pool.begin().await?;
        let (id, cd_keys) = insert_ban(&mut tx, Uuid::now_v7(), ban).await?;
        let mut audit = audit.clone();
        if ban.cd_keys {
            audit.metadata["cd_keys"] = cd_keys.into();
        }
        insert_audit(&mut tx, &audit).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Lifts a ban that is not lifted yet, with its audit entry.
    pub async fn lift_ban_audited(
        &self,
        id: Uuid,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        let lifted = sqlx::query(
            "UPDATE bans SET lifted_at = now(), lifted_by = $2 \
             WHERE id = $1 AND lifted_at IS NULL",
        )
        .bind(id)
        .bind(&audit.actor)
        .execute(&mut *tx)
        .await?;
        if lifted.rows_affected() == 0 {
            return Err(PersistenceError::NotFound);
        }
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// A bare address or one with host bits set is stored as the network it lies in. Returns the ban
/// and how many CD keys it covers.
async fn insert_ban(
    connection: &mut PgConnection,
    id: Uuid,
    ban: &NewBan,
) -> Result<(Uuid, u64), PersistenceError> {
    let (account, character, network) = match &ban.target {
        BanTarget::Account(id) => (Some(Uuid::from(*id)), None, None),
        BanTarget::Character(id) => (None, Some(Uuid::from(*id)), None),
        BanTarget::IpNetwork(network) => (None, None, Some(network.as_str())),
    };
    sqlx::query(
        "INSERT INTO bans \
         (id, account_id, character_id, ip_network, reason, created_by, expires_at) \
         VALUES ($1, $2, $3, network($4::inet), $5, $6, $7)",
    )
    .bind(id)
    .bind(account)
    .bind(character)
    .bind(network)
    .bind(&ban.reason)
    .bind(&ban.created_by)
    .bind(ban.expires_at)
    .execute(&mut *connection)
    .await?;
    let Some(account) = account.filter(|_| ban.cd_keys) else {
        return Ok((id, 0));
    };
    let copied = sqlx::query(
        "INSERT INTO ban_cd_keys (ban_id, digest) \
         SELECT $1, digest FROM account_cd_keys WHERE account_id = $2",
    )
    .bind(id)
    .bind(account)
    .execute(connection)
    .await?;
    Ok((id, copied.rows_affected()))
}

pub(crate) async fn insert_audit(
    connection: &mut PgConnection,
    entry: &NewAuditEntry,
) -> Result<i64, PersistenceError> {
    let row = sqlx::query(
        "INSERT INTO admin_audit_log \
             (actor, action, target_type, target_id, reason, expires_at, metadata) \
             VALUES ($1, $2, $3, $4, $5, $6, $7::jsonb) RETURNING id",
    )
    .bind(&entry.actor)
    .bind(&entry.action)
    .bind(&entry.target_type)
    .bind(&entry.target_id)
    .bind(&entry.reason)
    .bind(entry.expires_at)
    .bind(entry.metadata.to_string())
    .fetch_one(connection)
    .await?;
    Ok(row.try_get("id")?)
}

impl AuditRepository for PgStore {
    async fn append_audit(&self, entry: &NewAuditEntry) -> Result<i64, PersistenceError> {
        let mut connection = self.pool.acquire().await?;
        insert_audit(&mut connection, entry).await
    }
}
