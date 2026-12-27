//! The scheduler: knows the running games, admits characters to them, hands out route tickets and
//! commits the workers' saves. It holds no gameplay rules. It also serves the admin pages and
//! their API.

mod admin;
mod control;
mod directory;
mod http;
mod presence;
mod season;
#[cfg(test)]
mod season_tests;
mod shutdown;
#[cfg(test)]
mod tests;
mod update;

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use realm_persistence::{PersistenceError, PgStore};
use realm_service::{AppContext, AppError, listen, with_causes};
use tokio::time::interval;
use tokio_util::sync::CancellationToken;

use crate::control::Control;
use crate::update::Updater;

const DAILY_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Serves the internal endpoints and the admin pages until `context` is shut down. Workers commit
/// their last saves through the former, so the program should cancel this role after them.
pub async fn run(context: AppContext) -> Result<(), AppError> {
    let control = Arc::new(Control::new(
        context.postgres()?.clone(),
        context.internal_token(),
        &context.config.worker,
    ));
    let address = context.config.internal.control_bind;
    let internal = listen(address, "internal.control_bind").await?;
    let pages = listen(context.config.admin.bind, "admin.bind").await?;
    tracing::info!(address = %internal.local_addr()?, "control listening");
    tracing::info!(address = %pages.local_addr()?, "admin pages listening");
    let shutdown = context.shutdown.clone();
    let store = control.store.clone();
    // Before any worker asks, so that a stopped server never starts its engine.
    control.load_stopped_servers().await?;
    let updater = Arc::new(Updater::new(&context, std::env::current_exe()?)?);
    let plans = shutdown::run(
        control.clone(),
        context.clone(),
        updater.clone(),
        shutdown.clone(),
    );
    let (reporting, reported) = (updater.clone(), control.clone());
    let shutdown_report = shutdown.clone();
    let history_days = context.config.realm.player_history_days;
    let expiry_days = context.config.realm.character_expiry_days;
    let shutdown_daily = shutdown.clone();
    let admin = admin::Admin::new(control.clone(), context, updater)?;
    let seasons = admin.seasons.clone();
    let shutdown_seasons = shutdown.clone();
    let internal = axum::serve(internal, http::router(control))
        .with_graceful_shutdown(shutdown.clone().cancelled_owned());
    let pages = admin::serve(pages, admin, shutdown);
    let daily = async {
        clean_daily(&store, history_days, expiry_days, shutdown_daily).await;
        Ok(())
    };
    let schedule = async {
        seasons.run_schedule(shutdown_seasons).await;
        Ok(())
    };
    let plans = async {
        plans.await;
        Ok(())
    };
    let report = async {
        tokio::select! {
            () = shutdown_report.cancelled() => {}
            () = reporting.after_start(&reported) => {}
        }
        Ok(())
    };
    tokio::try_join!(
        internal.into_future(),
        pages,
        daily,
        schedule,
        plans,
        report
    )?;
    Ok(())
}

/// Removes the characters that have expired and the old entries of the player history, once at the
/// start and then daily.
async fn clean_daily(
    store: &PgStore,
    history_days: NonZeroU32,
    expiry_days: Option<NonZeroU32>,
    shutdown: CancellationToken,
) {
    let mut daily = interval(DAILY_INTERVAL);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = daily.tick() => {}
        }
        if let Err(error) = expire_characters(store, expiry_days.map(NonZeroU32::get)).await {
            tracing::error!(error = %with_causes(&error), "cannot remove expired characters");
        }
        if let Err(error) = store.prune_player_history(history_days).await {
            tracing::error!(error = %with_causes(&error), "cannot prune the player history");
        }
    }
}

async fn expire_characters(store: &PgStore, days: Option<u32>) -> Result<(), PersistenceError> {
    // First, so that nothing is removed against a policy from before this start.
    store.set_expiry_policy(days).await?;
    let Some(days) = days else {
        return Ok(());
    };
    let removed = store.remove_expired(days).await?;
    if removed > 0 {
        tracing::info!(removed, "expired characters removed");
    }
    Ok(())
}
