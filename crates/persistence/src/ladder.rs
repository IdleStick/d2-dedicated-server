use std::future::Future;

use realm_domain::{CharacterMode, Edition};
use sqlx::Row;
use sqlx::postgres::PgRow;

use crate::characters::{experience_column, small_column};
use crate::{PersistenceError, PgStore};

/// One character of a ladder board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LadderEntry {
    pub name: String,
    /// 0..=6.
    pub class: u8,
    pub level: u8,
    pub experience: u32,
    /// A hardcore character that died.
    pub dead: bool,
    pub title_progression: u8,
}

pub trait LadderRepository {
    /// The best `limit` ladder characters of one edition and mode, of one class or of all: most
    /// experience first, and of equals the one that got there first. Deleted characters and those
    /// of disabled accounts are left out; dead ones stay.
    fn ladder(
        &self,
        edition: Edition,
        mode: CharacterMode,
        class: Option<u8>,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<LadderEntry>, PersistenceError>> + Send;
}

// Two queries, so that each can walk its own index instead of sorting.
macro_rules! select_ladder {
    ($class:literal) => {
        concat!(
            "SELECT c.name, c.class, c.level, c.experience, c.dead, c.title_progression \
             FROM characters c JOIN accounts a ON a.id = c.account_id \
             WHERE c.deleted_at IS NULL AND c.progression = 'ladder' AND a.status = 'active' \
             AND c.edition = $1 AND c.character_mode = $2 ",
            $class,
            "ORDER BY c.experience DESC, c.experience_at, c.id LIMIT $3"
        )
    };
}

impl LadderRepository for PgStore {
    async fn ladder(
        &self,
        edition: Edition,
        mode: CharacterMode,
        class: Option<u8>,
        limit: u32,
    ) -> Result<Vec<LadderEntry>, PersistenceError> {
        let sql = if class.is_some() {
            select_ladder!("AND c.class = $4 ")
        } else {
            select_ladder!("")
        };
        let mut query = sqlx::query(sql)
            .bind(edition.as_str())
            .bind(mode.as_str())
            .bind(i64::from(limit));
        if let Some(class) = class {
            query = query.bind(i16::from(class));
        }
        let rows = query.fetch_all(&self.pool).await?;
        rows.iter().map(entry_from).collect()
    }
}

pub(crate) fn entry_from(row: &PgRow) -> Result<LadderEntry, PersistenceError> {
    Ok(LadderEntry {
        name: row.try_get("name")?,
        class: small_column(row, "class")?,
        level: small_column(row, "level")?,
        experience: experience_column(row)?,
        dead: row.try_get("dead")?,
        title_progression: small_column(row, "title_progression")?,
    })
}
