//! The relayed connections, told to control so that it can name the ones to close.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use realm_internal_api::{Connected, ControlClient, SyncRole, report_connections};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Table {
    next: u64,
    open: HashMap<u64, (Connected, CancellationToken)>,
}

#[derive(Default)]
pub(crate) struct Sessions(Mutex<Table>);

impl Sessions {
    // Every change to the table is complete before the lock is released.
    fn lock(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn add(self: &Arc<Self>, connected: Connected) -> Session {
        let closed = CancellationToken::new();
        let mut table = self.lock();
        table.next += 1;
        let id = table.next;
        table.open.insert(id, (connected, closed.clone()));
        Session {
            sessions: Arc::clone(self),
            id,
            closed,
        }
    }

    fn connected(&self) -> Vec<Connected> {
        self.lock().open.values().map(|(c, _)| *c).collect()
    }

    pub(crate) fn disconnect(&self, gone: &[Connected]) {
        for (connected, closed) in self.lock().open.values() {
            if gone.contains(connected) {
                closed.cancel();
            }
        }
    }
}

/// One relayed connection; dropping it takes it off the list.
pub(crate) struct Session {
    sessions: Arc<Sessions>,
    id: u64,
    /// Cancelled when the connection must be closed.
    pub(crate) closed: CancellationToken,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.sessions.lock().open.remove(&self.id);
    }
}

/// Reports the connections and closes the ones control names, until `shutdown`.
pub(crate) async fn sync(
    sessions: Arc<Sessions>,
    control: Arc<ControlClient>,
    shutdown: CancellationToken,
) {
    let report = report_connections(
        &control,
        SyncRole::Ingress,
        || sessions.connected(),
        |answer| match answer {
            Ok(reply) => sessions.disconnect(&reply.disconnect),
            Err(error) => {
                tracing::warn!(error = %realm_service::with_causes(&error), "cannot sync");
            }
        },
    );
    tokio::select! {
        () = shutdown.cancelled() => {}
        never = report => match never {},
    }
}
