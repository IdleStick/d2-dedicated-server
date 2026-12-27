//! The accept loop, telling the three protocols of the port apart, and closing the logins that
//! control names.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use realm_bnet::frame::Selector;
use realm_internal_api::{COUNTDOWN_TICK, SyncRole, report_connections};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinError, JoinSet};
use tokio::time::{Instant, interval, sleep, timeout};
use tokio_util::sync::CancellationToken;

use crate::wire::Inbox;
use crate::{Realm, Store, bncs, files, log_failure, mcp};

/// Accept fails when the process is out of file handles; retrying at once would only spin.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
/// First byte of a BNCS frame; an MCP frame starts with its length, far below this.
const BNCS_FIRST_BYTE: u8 = 0xff;

pub(crate) async fn serve<S: Store>(
    listener: TcpListener,
    realm: Arc<Realm<S>>,
    shutdown: CancellationToken,
) {
    let mut connections = JoinSet::new();
    connections.spawn(sync(Arc::clone(&realm), shutdown.clone()));
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => break,
            Some(finished) = connections.join_next() => {
                report(finished);
                continue;
            }
            accepted = listener.accept() => accepted,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(%error, "accept failed");
                sleep(ACCEPT_RETRY_DELAY).await;
                continue;
            }
        };
        let ip = peer.ip().to_canonical();
        let Some(slot) = realm.gate.admit(ip) else {
            tracing::info!(peer = %ip, "connection refused: too many");
            continue;
        };
        let realm = Arc::clone(&realm);
        let kill = shutdown.child_token();
        connections.spawn(async move {
            handle(&realm, stream, ip, kill).await;
            drop(slot);
        });
    }

    drop(listener);
    let drain = async {
        while let Some(finished) = connections.join_next().await {
            report(finished);
        }
    };
    if timeout(realm.limits.shutdown_grace, drain).await.is_err() {
        connections.shutdown().await;
    }
}

fn report(finished: Result<(), JoinError>) {
    if let Err(error) = finished {
        tracing::error!(%error, "a connection task failed");
    }
}

/// Reports who is logged in and ends the logins that were kicked or banned.
async fn sync<S: Store>(realm: Arc<Realm<S>>, shutdown: CancellationToken) {
    let report = report_connections(
        &realm.control,
        SyncRole::Realm,
        || realm.registry.connected(),
        |answer| match answer {
            Ok(reply) => {
                // Before anyone is disconnected, so that they read why.
                for line in &reply.notices {
                    realm.registry.announce(line);
                }
                // In one statement: a kept lock would stop the calls below.
                realm
                    .registry
                    .lock()
                    .countdown
                    .heard(&reply.shutdown, Instant::now());
                realm.registry.disconnect(&reply.disconnect);
                if let Some(moderators) = &reply.chat_moderators {
                    realm.registry.set_realm_moderators(moderators);
                }
            }
            Err(error) => {
                tracing::warn!(error = %realm_service::with_causes(&error), "cannot sync");
            }
        },
    );
    let count_down = async {
        let mut ticks = interval(COUNTDOWN_TICK);
        loop {
            ticks.tick().await;
            let due = realm.registry.lock().countdown.due(Instant::now());
            for line in due {
                tracing::info!(line, "telling the lobby");
                realm.registry.announce(&line);
            }
        }
    };
    tokio::select! {
        () = shutdown.cancelled() => {}
        never = report => match never {},
        () = count_down => {}
    }
}

async fn handle<S: Store>(
    realm: &Realm<S>,
    stream: TcpStream,
    ip: IpAddr,
    kill: CancellationToken,
) {
    let Ok(local) = stream.local_addr() else {
        return;
    };
    let (read, write) = stream.into_split();
    let mut inbox = Inbox::new(read);
    let opening = async {
        // A ban that cannot be looked up refuses, as the game port does.
        match realm.store.is_ip_banned(ip).await {
            Ok(false) => {}
            Ok(true) => {
                tracing::info!(peer = %ip, "connection refused: banned address");
                return None;
            }
            Err(error) => {
                log_failure(&error);
                return None;
            }
        }
        // The selector, and for a game connection the byte that tells the two protocols apart.
        loop {
            match *inbox.buffered() {
                [selector, ..] if Selector::try_from(selector) != Ok(Selector::Game) => {
                    return Selector::try_from(selector)
                        .ok()
                        .map(|selector| (selector, 0));
                }
                [_, next, ..] => return Some((Selector::Game, next)),
                _ => {}
            }
            if !inbox.fill().await {
                return None;
            }
        }
    };
    let opening = tokio::select! {
        () = kill.cancelled() => return,
        opening = timeout(realm.limits.opening_deadline, opening) => opening,
    };
    let Ok(Some((selector, next))) = opening else {
        return;
    };
    inbox.skip(1);
    match selector {
        Selector::FileTransfer => files::serve(realm, inbox, write, kill).await,
        Selector::Game if next == BNCS_FIRST_BYTE => {
            bncs::serve(realm, inbox, write, ip, local, kill).await;
        }
        Selector::Game => mcp::serve(realm, inbox, write, ip, local, kill).await,
    }
}
