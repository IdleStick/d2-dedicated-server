//! What the admin pages read, as JSON built by the views of the schema.

use realm_domain::{AccountId, CharacterId, Gsid};
use serde_json::Value;
use sqlx::postgres::{PgArguments, PgRow};
use sqlx::query::Query;
use sqlx::{Postgres, Row};
use uuid::Uuid;

use crate::admin::insert_audit;
use crate::{Credential, NewAuditEntry, PersistenceError, PgStore};

/// One page of a list, continued by passing `next` back as `after`.
#[derive(Debug, serde::Serialize)]
pub struct Page {
    pub items: Vec<Value>,
    pub next: Option<String>,
}

fn body(row: &PgRow) -> Result<Value, PersistenceError> {
    Ok(serde_json::from_str(row.try_get("body")?)?)
}

impl PgStore {
    /// Runs a query of `body` and `cursor` columns that asks for one row more than `limit`.
    async fn page(
        &self,
        query: Query<'_, Postgres, PgArguments>,
        limit: u32,
    ) -> Result<Page, PersistenceError> {
        let mut rows = query
            .bind(i64::from(limit) + 1)
            .fetch_all(&self.pool)
            .await?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next = match rows.last() {
            Some(row) if more => Some(row.try_get("cursor")?),
            _ => None,
        };
        let items = rows.iter().map(body).collect::<Result<_, _>>()?;
        Ok(Page { items, next })
    }

    /// Accounts whose name contains `search`, by name.
    pub async fn account_page(
        &self,
        search: &str,
        after: &str,
        limit: u32,
    ) -> Result<Page, PersistenceError> {
        let query = sqlx::query(
            "SELECT body::text AS body, name_key AS cursor FROM admin_accounts \
             WHERE name_key > $1 AND strpos(lower(body ->> 'name'), lower($2)) > 0 \
             ORDER BY name_key LIMIT $3",
        )
        .bind(after)
        .bind(search);
        self.page(query, limit).await
    }

    /// Characters whose name contains `search`, by name.
    pub async fn character_page(
        &self,
        search: &str,
        after: &str,
        limit: u32,
    ) -> Result<Page, PersistenceError> {
        let query = sqlx::query(
            "SELECT body::text AS body, name_key AS cursor FROM admin_characters \
             WHERE name_key > $1 AND strpos(lower(body ->> 'name'), lower($2)) > 0 \
             ORDER BY name_key LIMIT $3",
        )
        .bind(after)
        .bind(search);
        self.page(query, limit).await
    }

    /// Newest first.
    pub async fn ban_page(
        &self,
        active_only: bool,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Page, PersistenceError> {
        let query = sqlx::query(
            "SELECT body::text AS body, id::text AS cursor FROM admin_bans \
             WHERE (active OR NOT $1) AND ($2::uuid IS NULL OR id < $2) \
             ORDER BY id DESC LIMIT $3",
        )
        .bind(active_only)
        .bind(after);
        self.page(query, limit).await
    }

    /// Newest first.
    pub async fn audit_page(
        &self,
        after: Option<i64>,
        limit: u32,
    ) -> Result<Page, PersistenceError> {
        let query = sqlx::query(
            "SELECT body::text AS body, id::text AS cursor FROM admin_audit \
             WHERE $1::bigint IS NULL OR id < $1 ORDER BY id DESC LIMIT $2",
        )
        .bind(after);
        self.page(query, limit).await
    }

    /// Newest first: of `account` if one is given, and only what has an account name, character
    /// name, game name or address beginning with `search`.
    pub async fn player_history_page(
        &self,
        search: &str,
        account: Option<Uuid>,
        after: Option<i64>,
        limit: u32,
    ) -> Result<Page, PersistenceError> {
        let query = sqlx::query(
            "SELECT body::text AS body, id::text AS cursor FROM admin_player_history \
             WHERE ($1 = '' OR starts_with(lower(account_name), lower($1)) \
                 OR starts_with(lower(character_name), lower($1)) \
                 OR starts_with(lower(game_name), lower($1)) \
                 OR starts_with(address, lower($1))) \
             AND ($2::uuid IS NULL OR account_id = $2) \
             AND ($3::bigint IS NULL OR id < $3) ORDER BY id DESC LIMIT $4",
        )
        .bind(search)
        .bind(account)
        .bind(after);
        self.page(query, limit).await
    }

    /// The account with its characters and the bans against it.
    pub async fn account_details(&self, id: Uuid) -> Result<Option<Value>, PersistenceError> {
        let row = sqlx::query(
            "SELECT (body || jsonb_build_object( \
             'cd_keys', (SELECT count(*) FROM account_cd_keys k WHERE k.account_id = $1), \
             'character_list', (SELECT coalesce(jsonb_agg(c.body ORDER BY c.created_at, c.id), \
             '[]') FROM admin_characters c WHERE c.account_id = $1), \
             'bans', (SELECT coalesce(jsonb_agg(b.body ORDER BY b.id DESC), '[]') \
             FROM admin_bans b WHERE b.account_id = $1)))::text AS body \
             FROM admin_accounts WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| body(&row)).transpose()
    }

    /// The character with the bans against it and its kept saves.
    pub async fn character_details(&self, id: Uuid) -> Result<Option<Value>, PersistenceError> {
        let row = sqlx::query(
            "SELECT (body || jsonb_build_object( \
             'created_at', rfc3339(created_at), 'updated_at', rfc3339(updated_at), \
             'experience', (SELECT ch.experience FROM characters ch WHERE ch.id = $1), \
             'progression', (SELECT ch.title_progression FROM characters ch WHERE ch.id = $1), \
             'last_saved_at', (SELECT rfc3339(max(s.created_at)) FROM character_saves s \
             WHERE s.character_id = $1), \
             'bans', (SELECT coalesce(jsonb_agg(b.body ORDER BY b.id DESC), '[]') \
             FROM admin_bans b WHERE b.character_id = $1), \
             'saves', (SELECT coalesce(jsonb_agg(jsonb_build_object('version', s.version, \
             'created_at', rfc3339(s.created_at), 'reason', s.reason, \
             'size', octet_length(s.payload)) ORDER BY s.version DESC), '[]') \
             FROM character_saves s WHERE s.character_id = $1)))::text AS body \
             FROM admin_characters WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| body(&row)).transpose()
    }

    pub async fn account_name(&self, id: AccountId) -> Result<Option<String>, PersistenceError> {
        let row = sqlx::query("SELECT name FROM accounts WHERE id = $1")
            .bind(Uuid::from(id))
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|row| row.try_get("name")).transpose()?)
    }

    pub async fn character_name(
        &self,
        id: CharacterId,
    ) -> Result<Option<String>, PersistenceError> {
        let row = sqlx::query("SELECT name FROM characters WHERE id = $1 AND deleted_at IS NULL")
            .bind(Uuid::from(id))
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|row| row.try_get("name")).transpose()?)
    }

    /// Every logical server that was ever set up, with its name.
    pub async fn game_server_names(&self) -> Result<Vec<(Gsid, String)>, PersistenceError> {
        let rows = sqlx::query("SELECT gsid, name FROM logical_game_servers ORDER BY gsid")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| {
                let gsid = Gsid::new(row.try_get::<i32, _>("gsid")?.into())
                    .map_err(|error| PersistenceError::corrupt("gsid", error))?;
                Ok((gsid, row.try_get("name")?))
            })
            .collect()
    }

    /// The logical servers the owner has stopped.
    pub async fn stopped_game_servers(&self) -> Result<Vec<Gsid>, PersistenceError> {
        let rows = sqlx::query("SELECT gsid FROM logical_game_servers WHERE stopped")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| {
                Gsid::new(row.try_get::<i32, _>("gsid")?.into())
                    .map_err(|error| PersistenceError::corrupt("gsid", error))
            })
            .collect()
    }

    /// Stops or starts a logical server for good, creating its row under `name` if none reported
    /// yet.
    pub async fn set_game_server_stopped(
        &self,
        gsid: Gsid,
        name: &str,
        stopped: bool,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO logical_game_servers (gsid, name, stopped) VALUES ($1, $2, $3) \
             ON CONFLICT (gsid) DO UPDATE SET stopped = excluded.stopped, updated_at = now()",
        )
        .bind(gsid.get())
        .bind(name)
        .bind(stopped)
        .execute(&mut *tx)
        .await?;
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Names a logical server, creating its row if none reported yet.
    pub async fn name_game_server(
        &self,
        gsid: Gsid,
        name: &str,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO logical_game_servers (gsid, name) VALUES ($1, $2) \
             ON CONFLICT (gsid) DO UPDATE SET name = excluded.name, updated_at = now()",
        )
        .bind(gsid.get())
        .bind(name)
        .execute(&mut *tx)
        .await?;
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Replaces an account's login credential, with its audit entry.
    pub async fn set_credential(
        &self,
        account: AccountId,
        credential: &Credential,
        audit: &NewAuditEntry,
    ) -> Result<(), PersistenceError> {
        let mut tx = self.pool.begin().await?;
        let changed = sqlx::query(
            "UPDATE accounts SET credential_scheme = $2, credential = $3, updated_at = now() \
             WHERE id = $1",
        )
        .bind(Uuid::from(account))
        .bind(&credential.scheme)
        .bind(&credential.bytes)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            return Err(PersistenceError::NotFound);
        }
        insert_audit(&mut tx, audit).await?;
        tx.commit().await?;
        Ok(())
    }
}
