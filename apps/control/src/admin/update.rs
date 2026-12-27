//! The update's part of the API: asking for a newer release, downloading it and forgetting what
//! was read. Installing it is planned like a restart, see [`super::shutdown`].

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use realm_internal_api::ShutdownAction;

use super::shutdown::audit_anyway;
use super::{Admin, Failure, audit_entry};
use crate::update::{Refused, View};

impl From<Refused> for Failure {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Unsupported => Self::NotFound,
            Refused::Busy => Self::Conflict("update_busy"),
            Refused::NothingToDownload => Self::Conflict("no_update_ready"),
        }
    }
}

fn view(admin: &Admin) -> Json<View> {
    let installing = admin.control.directory().shutdowns.installing();
    Json(admin.updater.view(installing))
}

/// What is planned to be installed must stay as it is.
fn not_planned(admin: &Admin) -> Result<(), Failure> {
    let directory = admin.control.directory();
    let planned = directory
        .shutdowns
        .plans()
        .any(|(_, plan)| plan.action == ShutdownAction::Update);
    match planned {
        true => Err(Failure::Conflict("update_planned")),
        false => Ok(()),
    }
}

pub(super) async fn read(State(admin): State<Arc<Admin>>) -> Json<View> {
    view(&admin)
}

pub(super) async fn check(State(admin): State<Arc<Admin>>) -> Result<Json<View>, Failure> {
    not_planned(&admin)?;
    admin.updater.clone().check().await?;
    Ok(view(&admin))
}

pub(super) async fn download(State(admin): State<Arc<Admin>>) -> Result<Json<View>, Failure> {
    not_planned(&admin)?;
    admin.updater.clone().download()?;
    let audit = audit_entry("download_update", "program", "sanctuary", None, None);
    audit_anyway(&admin, &audit).await;
    Ok(view(&admin))
}

pub(super) async fn dismiss(State(admin): State<Arc<Admin>>) -> Json<View> {
    admin.updater.dismiss();
    view(&admin)
}
