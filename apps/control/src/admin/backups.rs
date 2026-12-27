//! The backups: what there is, one more, and going back to one.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use realm_backup::{BackupError, Backups};
use realm_persistence::AuditRepository;
use serde::Serialize;
use serde_json::Value;
use time::OffsetDateTime;

use super::{Admin, Failure, audit_entry, done};

#[derive(Serialize)]
pub(super) struct Overview {
    /// Not with the owner's own database.
    supported: bool,
    folder: String,
    keep: usize,
    items: Vec<Item>,
    last_restore: Option<LastRestore>,
}

#[derive(Serialize)]
struct Item {
    name: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    version: String,
    size: u64,
    newer: bool,
}

#[derive(Serialize)]
struct LastRestore {
    name: String,
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    failed: bool,
}

impl From<BackupError> for Failure {
    fn from(error: BackupError) -> Self {
        match error {
            BackupError::Unsupported => Self::Conflict("backups_not_supported"),
            BackupError::Newer(_) => Self::Conflict("backup_from_newer_version"),
            BackupError::NotFound => Self::NotFound,
            error => Self::unavailable(error),
        }
    }
}

fn backups(admin: &Admin) -> Result<Arc<Backups>, Failure> {
    let backups = admin.context.backups().cloned();
    backups.ok_or(Failure::Conflict("backups_not_supported"))
}

fn overview(backups: &Backups) -> Result<Json<Overview>, Failure> {
    let items = if backups.supported() {
        backups.list()?
    } else {
        Vec::new()
    };
    Ok(Json(Overview {
        supported: backups.supported(),
        folder: backups.folder().display().to_string(),
        keep: backups.keep(),
        items: items
            .into_iter()
            .map(|backup| Item {
                name: backup.name,
                created_at: backup.created_at,
                version: backup.version,
                size: backup.size,
                newer: backup.newer,
            })
            .collect(),
        last_restore: backups.last_restore().map(|last| LastRestore {
            name: last.name,
            at: last.at,
            failed: last.failed,
        }),
    }))
}

pub(super) async fn list(State(admin): State<Arc<Admin>>) -> Result<Json<Overview>, Failure> {
    overview(&*backups(&admin)?)
}

pub(super) async fn create(State(admin): State<Arc<Admin>>) -> Result<Json<Overview>, Failure> {
    let backups = backups(&admin)?;
    let store = admin.control.store.clone();
    // A task of its own: a browser that stops waiting must not cut the backup short.
    let made = tokio::spawn({
        let backups = Arc::clone(&backups);
        async move {
            let backup = backups.create().await?;
            let audit = audit_entry("backup", "backup", &backup.name, None, None);
            store.append_audit(&audit).await?;
            Ok::<_, Failure>(())
        }
    });
    made.await.map_err(Failure::unavailable)??;
    overview(&backups)
}

pub(super) async fn restore(
    State(admin): State<Arc<Admin>>,
    Path(name): Path<String>,
) -> Result<Json<Value>, Failure> {
    // Only a name of the list goes further.
    let backup = backups(&admin)?.restorable(&name)?;
    let audit = audit_entry("restore_backup", "backup", &backup.name, None, None);
    admin.control.store.append_audit(&audit).await?;
    admin.context.restore(backup.name);
    Ok(done())
}
