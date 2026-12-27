//! Restart, stop and start, of all of Sanctuary or of one logical server, at once or later.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use realm_domain::Gsid;
use realm_internal_api::ShutdownAction;
use realm_persistence::{AuditRepository, NewAuditEntry};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::time::{Instant, timeout};

use super::change::known_server;
use super::{Admin, Failure, Input, audit_entry, done};
use crate::control::default_server_name;
use crate::shutdown::{PlanError, Scope, When};

/// How long a change waits for its audit entry.
const AUDIT_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Restart,
    Stop,
    /// Installs the downloaded release; all of Sanctuary only.
    Update,
    /// Starts a stopped server, at once.
    Start,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Timing {
    Now,
    At,
    Wait,
}

#[derive(Deserialize)]
pub(super) struct Request {
    /// One logical server; without it, all of Sanctuary.
    gsid: Option<i64>,
    action: Action,
    when: Option<Timing>,
    at: Option<String>,
}

impl From<PlanError> for Failure {
    fn from(error: PlanError) -> Self {
        match error {
            PlanError::Time => Self::Invalid(Some("at")),
            PlanError::AllPlanned => Self::Conflict("shutdown_planned"),
            PlanError::Underway => Self::Conflict("shutdown_underway"),
            PlanError::Stopped => Self::Conflict("server_stopped"),
        }
    }
}

fn server(gsid: i64) -> Result<Gsid, Failure> {
    Gsid::new(gsid).map_err(|_| Failure::NotFound)
}

/// Writes the audit entry if it can. The owner must be able to restart and stop while the database
/// is down, so a missing entry does not hold them back.
pub(super) async fn audit_anyway(admin: &Admin, audit: &NewAuditEntry) {
    let action = audit.action.as_str();
    match timeout(AUDIT_WAIT, admin.control.store.append_audit(audit)).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            tracing::error!(%error, action, "cannot write the audit entry; going on without it");
        }
        Err(_elapsed) => {
            tracing::error!(action, "writing the audit entry hangs; going on without it");
        }
    }
}

fn entry(action: &str, scope: Scope) -> NewAuditEntry {
    match scope {
        Scope::All => audit_entry(action, "program", "sanctuary", None, None),
        Scope::Server(gsid) => {
            let action = format!("{action}_server");
            audit_entry(&action, "server", gsid, None, None)
        }
    }
}

pub(super) async fn plan(
    State(admin): State<Arc<Admin>>,
    Input(request): Input<Request>,
) -> Result<Json<Value>, Failure> {
    let scope = match request.gsid {
        Some(gsid) => {
            let gsid = server(gsid)?;
            known_server(&admin, gsid).await?;
            Scope::Server(gsid)
        }
        None => Scope::All,
    };
    let action = match request.action {
        Action::Restart => ShutdownAction::Restart,
        Action::Stop => ShutdownAction::Stop,
        Action::Update => {
            if scope != Scope::All {
                return Err(Failure::Invalid(Some("action")));
            }
            if admin.updater.ready().is_none() {
                return Err(Failure::Conflict("no_update_ready"));
            }
            ShutdownAction::Update
        }
        Action::Start => {
            let Scope::Server(gsid) = scope else {
                return Err(Failure::Invalid(Some("action")));
            };
            let audit = entry("start", scope);
            let name = default_server_name(gsid);
            admin
                .control
                .store
                .set_game_server_stopped(gsid, &name, false, &audit)
                .await?;
            admin.control.directory().shutdowns.start(gsid);
            return Ok(done());
        }
    };
    let timing = request.when.ok_or(Failure::Invalid(Some("when")))?;
    let when = match timing {
        Timing::Now => When::Now,
        Timing::Wait => When::Wait,
        Timing::At => {
            let at = request
                .at
                .and_then(|text| OffsetDateTime::parse(&text, &Rfc3339).ok())
                .ok_or(Failure::Invalid(Some("at")))?;
            let left = Duration::try_from(at - OffsetDateTime::now_utc());
            When::In(left.map_err(|_| Failure::Invalid(Some("at")))?)
        }
    };
    admin
        .control
        .directory()
        .shutdowns
        .plan(scope, action, when, Instant::now())?;
    let mut audit = entry(action.as_str(), scope);
    audit.metadata["when"] = serde_json::json!(timing);
    audit_anyway(&admin, &audit).await;
    Ok(done())
}

#[derive(Deserialize)]
pub(super) struct Cancel {
    gsid: Option<i64>,
}

pub(super) async fn cancel(
    State(admin): State<Arc<Admin>>,
    Input(request): Input<Cancel>,
) -> Result<Json<Value>, Failure> {
    let scope = match request.gsid {
        Some(gsid) => Scope::Server(server(gsid)?),
        None => Scope::All,
    };
    let cancelled = admin
        .control
        .directory()
        .shutdowns
        .cancel(scope, Instant::now());
    if !cancelled {
        return Err(Failure::NotFound);
    }
    audit_anyway(&admin, &entry("cancel_shutdown", scope)).await;
    Ok(done())
}
