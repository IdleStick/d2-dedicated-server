use sqlx::error::ErrorKind;

/// A uniqueness rule that a write ran into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    AccountName,
    CharacterName,
    OpenGameName,
    GameServer,
    Worker,
}

#[derive(Debug, thiserror::Error)]
pub enum PersistenceError {
    #[error("already exists: {0:?}")]
    Conflict(Conflict),
    #[error("referenced record does not exist ({constraint})")]
    MissingReference { constraint: String },
    #[error("record not found")]
    NotFound,
    #[error("the account already has {limit} characters")]
    CharacterLimit { limit: u32 },
    #[error("the character is leased to a worker")]
    LeaseHeld,
    /// The season is being reset, or the game belongs to one that has ended.
    #[error("the ladder does not take this now")]
    LadderClosed,
    #[error("the fencing token is no longer current")]
    StaleFencingToken,
    #[error("save version conflict: expected {expected}, found {actual}")]
    VersionConflict { expected: i64, actual: i64 },
    #[error("stored {column} is invalid")]
    CorruptData {
        column: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("JSON conversion failed")]
    Json(#[from] serde_json::Error),
    #[error("migration failed")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("database error")]
    Database(#[source] sqlx::Error),
}

impl PersistenceError {
    pub(crate) fn corrupt(
        column: &str,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::CorruptData {
            column: column.to_owned(),
            source: Box::new(source),
        }
    }
}

impl From<sqlx::Error> for PersistenceError {
    fn from(error: sqlx::Error) -> Self {
        let Some(database) = error.as_database_error() else {
            return Self::Database(error);
        };
        let Some(constraint) = database.constraint() else {
            return Self::Database(error);
        };
        match database.kind() {
            ErrorKind::ForeignKeyViolation => Self::MissingReference {
                constraint: constraint.to_owned(),
            },
            ErrorKind::UniqueViolation => match constraint {
                "accounts_name_key_unique" => Self::Conflict(Conflict::AccountName),
                "characters_name_key_unique" => Self::Conflict(Conflict::CharacterName),
                "games_open_name_key_unique" => Self::Conflict(Conflict::OpenGameName),
                "logical_game_servers_pkey" => Self::Conflict(Conflict::GameServer),
                "workers_pkey" => Self::Conflict(Conflict::Worker),
                _ => Self::Database(error),
            },
            _ => Self::Database(error),
        }
    }
}
