//! What the helper says about its last run: told to the pages until the owner has read it, and
//! recorded once in the audit log.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use realm_persistence::AuditRepository;
use realm_platform::helper;
use realm_service::with_causes;
use realm_update::{HELPER_SERVICE, Outcome, OutcomeKind, download_dir, read_outcome};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use tokio::time::sleep;

use super::{Updater, fetch};
use crate::admin::audit_entry;
use crate::control::Control;

/// Beside the download folder, which is emptied: which run was recorded and read.
const SEEN_FILE: &str = "update-seen.json";
/// How often a helper that is still at work is looked at again.
const UNDERWAY_CHECK: Duration = Duration::from_secs(5);
/// The database may not answer at once.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Default, Serialize, Deserialize)]
struct Seen {
    #[serde(with = "time::serde::rfc3339::option")]
    recorded: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    dismissed: Option<OffsetDateTime>,
}

#[derive(Serialize)]
pub(crate) struct OutcomeView {
    from: String,
    to: Option<String>,
    /// `installed`, `nothing-changed`, `put-back`, `broken` or `underway` (it ended midway).
    result: Value,
    reason: Value,
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
}

/// The kind and the reason as the helper's file spells them.
fn kind_and_reason(result: OutcomeKind) -> (Value, Value) {
    let mut spelled = serde_json::to_value(result).unwrap_or_default();
    (spelled["kind"].take(), spelled["reason"].take())
}

fn helper_runs() -> bool {
    // Without a helper to ask, none is at work.
    helper::running(HELPER_SERVICE).unwrap_or(false)
}

impl Updater {
    /// The last run, once it is over. A run marked as under way whose helper is gone ended midway.
    fn finished(&self) -> Option<Outcome> {
        let outcome = read_outcome(&self.program_dir).unwrap_or_else(|error| {
            tracing::warn!(error = %with_causes(&error), "cannot read the update's outcome");
            None
        })?;
        (outcome.result != OutcomeKind::Underway || !helper_runs()).then_some(outcome)
    }

    fn seen_file(&self) -> PathBuf {
        self.state_dir.join(SEEN_FILE)
    }

    fn seen(&self) -> Seen {
        let read = fs::read(self.seen_file());
        match read.map(|bytes| serde_json::from_slice(&bytes)) {
            Ok(Ok(seen)) => seen,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Seen::default(),
            unreadable => {
                tracing::warn!(?unreadable, "cannot read what was seen of the last update");
                Seen::default()
            }
        }
    }

    fn note(&self, change: impl FnOnce(&mut Seen)) {
        let mut seen = self.seen();
        change(&mut seen);
        let written = serde_json::to_vec(&seen)
            .map_err(io::Error::from)
            .and_then(|bytes| fs::write(self.seen_file(), bytes));
        if let Err(error) = written {
            tracing::warn!(%error, "cannot note what was seen of the last update");
        }
    }

    /// What the owner has not dismissed yet.
    pub(super) fn outcome(&self) -> Option<OutcomeView> {
        let outcome = self.finished()?;
        if self.seen().dismissed == Some(outcome.at) {
            return None;
        }
        let (result, reason) = kind_and_reason(outcome.result);
        Some(OutcomeView {
            from: outcome.from.to_string(),
            to: outcome.to.map(|version| version.to_string()),
            result,
            reason,
            at: outcome.at,
        })
    }

    pub(super) fn dismiss_outcome(&self) {
        if let Some(outcome) = self.finished() {
            self.note(|seen| seen.dismissed = Some(outcome.at));
        }
    }

    /// Writes the audit entry of a run that has none yet; `false` when that failed.
    pub(super) async fn report_outcome(&self, control: &Control) -> bool {
        let Some(outcome) = self.finished() else {
            return true;
        };
        if self.seen().recorded == Some(outcome.at) {
            return true;
        }
        let action = match outcome.result {
            OutcomeKind::Installed => "update_installed",
            _ => "update_failed",
        };
        let mut audit = audit_entry(action, "program", "sanctuary", None, None);
        let (result, reason) = kind_and_reason(outcome.result);
        audit.metadata["result"] = result;
        audit.metadata["why"] = reason;
        audit.metadata["from"] = outcome.from.to_string().into();
        audit.metadata["to"] = outcome.to.map(|version| version.to_string()).into();
        if let Err(error) = control.store.append_audit(&audit).await {
            tracing::error!(error = %with_causes(&error), "cannot record the update yet");
            return false;
        }
        self.note(|seen| seen.recorded = Some(outcome.at));
        true
    }

    /// At a start: waits for a helper that is still at work, which started this program to see
    /// that it runs, records how it went and clears away the download.
    pub(crate) async fn after_start(&self, control: &Control) {
        while helper_runs() {
            sleep(UNDERWAY_CHECK).await;
        }
        while !self.report_outcome(control).await {
            sleep(RETRY).await;
        }
        // A download made since this start is wanted.
        if self.state().offer.is_some() {
            return;
        }
        if let Err(error) = fetch::remove(&download_dir(&self.state_dir)) {
            tracing::warn!(%error, "cannot remove the old download");
        }
    }
}
