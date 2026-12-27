//! Resets the ladder, by hand or when a season has lasted its months.
//!
//! The order is what keeps characters safe: a backup, then the ladder is shut and its games are
//! ended, and only once no game holds a ladder character does one transaction change them. A stop
//! at any point before that commit leaves the old season as it was.

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use realm_backup::{BackupError, Backups};
use realm_persistence::{NewAuditEntry, PersistenceError, season_name};
use realm_service::with_causes;
use serde_json::json;
use time::OffsetDateTime;
use tokio::sync::OwnedMutexGuard;
use tokio::time::{Instant, interval, sleep};
use tokio_util::sync::CancellationToken;

use crate::admin::audit_entry;
use crate::control::Control;
use crate::presence::Kick;

/// An admitted player who never connects is let go after 65 s, and a worker waits 60 s for a save:
/// a ladder game that still holds somebody after this will not end.
const DRAIN_DEADLINE: Duration = Duration::from_secs(150);
const DRAIN_POLL: Duration = Duration::from_secs(1);
const SCHEDULE_CHECK: Duration = Duration::from_secs(15);
/// How long before a planned reset the players are told.
const WARNING_SECONDS: i64 = 5 * 60;
/// After a reset by the clock that failed. Each attempt disconnects the ladder players.
const RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

fn starting_line(number: i32) -> String {
    format!(
        "{} is ending now. Running ladder games end, and ladder characters become non-ladder \
         ones.",
        season_name(number)
    )
}

fn finished_line(next: i32) -> String {
    format!("{} has begun.", season_name(next))
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ResetError {
    #[error("a reset is running already")]
    AlreadyRunning,
    #[error("there are no backups of this database: a reset without one has to be confirmed")]
    NeedsConfirmation,
    #[error("the backup before the reset failed")]
    Backup(#[from] BackupError),
    #[error("a ladder game did not end")]
    GamesDidNotEnd,
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl ResetError {
    /// The name the admin pages know it by.
    fn code(&self) -> &'static str {
        match self {
            Self::AlreadyRunning => "reset_running",
            Self::NeedsConfirmation => "backup_confirmation_needed",
            Self::Backup(_) => "backup_failed",
            Self::GamesDidNotEnd => "games_did_not_end",
            Self::Persistence(_) => "unavailable",
        }
    }
}

/// How the last reset since the program started ended.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LastReset {
    pub(crate) at: OffsetDateTime,
    /// `None`: it succeeded.
    pub(crate) failed: Option<&'static str>,
}

pub(crate) struct Seasons {
    control: Arc<Control>,
    backups: Option<Arc<Backups>>,
    pub(crate) months: Option<NonZeroU32>,
    /// The owner's consent for resets by the clock of a database without backups.
    without_backup: bool,
    pub(crate) drain_deadline: Duration,
    running: Arc<tokio::sync::Mutex<()>>,
    last: Mutex<Option<LastReset>>,
}

impl Seasons {
    pub(crate) fn new(
        control: Arc<Control>,
        backups: Option<Arc<Backups>>,
        months: Option<NonZeroU32>,
        without_backup: bool,
    ) -> Self {
        Self {
            control,
            backups,
            months,
            without_backup,
            drain_deadline: DRAIN_DEADLINE,
            running: Arc::default(),
            last: Mutex::default(),
        }
    }

    pub(crate) fn backups_supported(&self) -> bool {
        self.backups.as_ref().is_some_and(|b| b.supported())
    }

    pub(crate) fn running(&self) -> bool {
        self.running.try_lock().is_err()
    }

    fn last_slot(&self) -> MutexGuard<'_, Option<LastReset>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn last(&self) -> Option<LastReset> {
        *self.last_slot()
    }

    fn claim(&self) -> Result<OwnedMutexGuard<()>, ResetError> {
        Arc::clone(&self.running)
            .try_lock_owned()
            .map_err(|_| ResetError::AlreadyRunning)
    }

    /// Starts a reset that goes on by itself, so that whoever asked need not stay.
    pub(crate) fn start(self: &Arc<Self>, without_backup: bool) -> Result<(), ResetError> {
        let claim = self.claim()?;
        if !self.backups_supported() && !without_backup {
            return Err(ResetError::NeedsConfirmation);
        }
        let seasons = Arc::clone(self);
        tokio::spawn(async move { seasons.reset(claim, without_backup).await });
        Ok(())
    }

    async fn reset(&self, _claim: OwnedMutexGuard<()>, without_backup: bool) {
        let result = self.attempt(without_backup).await;
        match &result {
            Ok(characters) => tracing::info!(characters, "new ladder season"),
            Err(error) => {
                tracing::error!(error = %with_causes(error), "the ladder was not reset");
            }
        }
        *self.last_slot() = Some(LastReset {
            at: OffsetDateTime::now_utc(),
            failed: result.err().map(|error| error.code()),
        });
    }

    /// Returns how many characters left the ladder.
    pub(crate) async fn attempt(&self, without_backup: bool) -> Result<u64, ResetError> {
        let store = &self.control.store;
        let season = store.season().await?;
        let backup = match &self.backups {
            Some(backups) if backups.supported() => Some(backups.create().await?.name),
            _ if without_backup => None,
            _ => return Err(ResetError::NeedsConfirmation),
        };
        self.control.announce_season(&starting_line(season.number));
        store.close_ladder().await?;
        let name = season_name(season.number);
        let target = season.number;
        let mut audit = audit_entry("ladder_reset", "ladder_season", target, Some(&name), None);
        audit.metadata["backup"] = json!(backup);
        let result = self.end_games_and_commit(season.number, &audit).await;
        match result {
            Ok(_) => self
                .control
                .presence()
                .announce(finished_line(season.number + 1)),
            // A database that cannot be asked now is asked again by the schedule.
            Err(_) => {
                if let Err(error) = store.reopen_ladder().await {
                    tracing::error!(error = %with_causes(&error), "the ladder stays shut");
                }
            }
        }
        result
    }

    /// Disconnects whoever plays a ladder character, which makes the engine save and let go, and
    /// commits the reset once it has.
    async fn end_games_and_commit(
        &self,
        number: i32,
        audit: &NewAuditEntry,
    ) -> Result<u64, ResetError> {
        let store = &self.control.store;
        let deadline = Instant::now() + self.drain_deadline;
        loop {
            let holders = store.ladder_lease_holders().await?;
            let connected = self.control.presence().characters();
            let mut leaving: HashSet<_> = store
                .ladder_characters_among(&connected)
                .await?
                .into_iter()
                .collect();
            leaving.extend(&holders);
            let disconnect = || {
                let mut presence = self.control.presence();
                for &id in &leaving {
                    presence.kick(Kick::Character(id), Instant::now());
                }
            };
            disconnect();
            if holders.is_empty() {
                match store.reset_season(number, audit).await {
                    Ok(characters) => {
                        // Once more: a login still holds the character as it was.
                        disconnect();
                        return Ok(characters);
                    }
                    // Taken between the question and the transaction.
                    Err(PersistenceError::LeaseHeld) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            if Instant::now() >= deadline {
                return Err(ResetError::GamesDidNotEnd);
            }
            sleep(DRAIN_POLL).await;
        }
    }

    /// Resets the ladder when its season is over, tells the players shortly before, and opens a
    /// ladder that a stopped program left shut.
    pub(crate) async fn run_schedule(self: Arc<Self>, shutdown: CancellationToken) {
        let mut ticks = interval(SCHEDULE_CHECK);
        let mut warned = None;
        let mut retry_at = None;
        let schedule = async {
            loop {
                ticks.tick().await;
                if let Err(error) = self.check(&mut warned, &mut retry_at).await {
                    tracing::error!(error = %with_causes(&error), "cannot check the ladder season");
                }
            }
        };
        tokio::select! {
            () = shutdown.cancelled() => {}
            () = schedule => {}
        }
    }

    async fn check(
        &self,
        warned: &mut Option<i32>,
        retry_at: &mut Option<Instant>,
    ) -> Result<(), PersistenceError> {
        // Held by a running reset, whose closed ladder must stay closed.
        let Ok(claim) = self.claim() else {
            return Ok(());
        };
        let store = &self.control.store;
        store.reopen_ladder().await?;
        let Some(months) = self.months else {
            return Ok(());
        };
        let (season, _, left) = store.season_end(months.get()).await?;
        if left > 0 {
            if left <= WARNING_SECONDS && *warned != Some(season.number) {
                let minutes = (left + 59) / 60;
                self.control.announce_season(&format!(
                    "{} ends in {minutes} minutes. Running ladder games will then end, and \
                     ladder characters become non-ladder ones.",
                    season_name(season.number)
                ));
                *warned = Some(season.number);
            }
            return Ok(());
        }
        if retry_at.is_some_and(|at| Instant::now() < at) {
            return Ok(());
        }
        self.reset(claim, self.without_backup).await;
        *retry_at = self
            .last()
            .and_then(|last| last.failed)
            .map(|_| Instant::now() + RETRY_AFTER);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seasons_are_named_by_their_number_and_the_first_is_zero() {
        assert_eq!(season_name(0), "Ladder 0");
        assert_eq!(finished_line(1), "Ladder 1 has begun.");
        assert!(starting_line(0).starts_with("Ladder 0 is ending now."));
    }
}
