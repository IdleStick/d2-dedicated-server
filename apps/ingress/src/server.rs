//! The accept loop and its shutdown.

use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::task::{JoinError, JoinSet};
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;

use crate::limits::{Gate, Limits};
use crate::redeem::Redeem;
use crate::relay;
use crate::sessions::Sessions;

/// Accept fails when the process is out of file handles; retrying at once would only spin.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

pub(crate) async fn serve<R: Redeem>(
    listener: TcpListener,
    tickets: Arc<R>,
    sessions: Arc<Sessions>,
    limits: Limits,
    shutdown: CancellationToken,
) {
    let gate = Gate::new(limits);
    let mut connections = JoinSet::new();
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => break,
            Some(finished) = connections.join_next() => {
                report(finished);
                continue;
            }
            accepted = listener.accept() => accepted,
        };
        let (client, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(%error, "accept failed");
                sleep(ACCEPT_RETRY_DELAY).await;
                continue;
            }
        };
        // A dual-stack bind reports IPv4 clients as mapped addresses.
        let ip = peer.ip().to_canonical();
        let slot = match gate.admit(ip) {
            Ok(slot) => slot,
            Err(reason) => {
                tracing::info!(peer = %ip, %reason, "connection refused");
                continue;
            }
        };
        let tickets = Arc::clone(&tickets);
        let gate = Arc::clone(&gate);
        let sessions = Arc::clone(&sessions);
        connections.spawn(async move {
            relay::handle(client, ip, tickets.as_ref(), &sessions, &gate, limits).await;
            drop(slot);
        });
    }

    drop(listener);
    let drain = async {
        while let Some(finished) = connections.join_next().await {
            report(finished);
        }
    };
    if timeout(limits.shutdown_grace, drain).await.is_err() {
        tracing::info!(open = connections.len(), "closing remaining connections");
        connections.shutdown().await;
    }
}

fn report(finished: Result<(), JoinError>) {
    if let Err(error) = finished {
        tracing::error!(%error, "a connection task failed");
    }
}

#[cfg(test)]
mod tests;
