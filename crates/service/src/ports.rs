//! The listening ports: the public ones are waited for, the others are needed at once.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::net::TcpListener;

use crate::app::AppContext;

const RETRY: Duration = Duration::from_secs(5);

/// A port players connect to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicPort {
    Realm,
    Game,
}

impl PublicPort {
    pub(crate) const ALL: [Self; 2] = [Self::Realm, Self::Game];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Realm => "realm_port",
            Self::Game => "game_port",
        }
    }

    const fn setting(self) -> &'static str {
        match self {
            Self::Realm => "network.realm_bind",
            Self::Game => "network.ingress_bind",
        }
    }
}

/// Which public ports a role is still waiting for, as known to the whole program.
#[derive(Debug, Clone, Default)]
pub struct ClosedPorts(Arc<[AtomicBool; PublicPort::ALL.len()]>);

impl ClosedPorts {
    pub fn contains(&self, port: PublicPort) -> bool {
        self.0[port as usize].load(Ordering::Relaxed)
    }

    fn insert(&self, port: PublicPort) -> Waiting<'_> {
        self.0[port as usize].store(true, Ordering::Relaxed);
        Waiting { ports: self, port }
    }
}

/// Dropped with the wait, however that ends.
struct Waiting<'a> {
    ports: &'a ClosedPorts,
    port: PublicPort,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.ports.0[self.port as usize].store(false, Ordering::Relaxed);
    }
}

/// Binds a public port, trying for as long as it takes: the owner can remove any cause while the
/// program runs. `None` when the program was asked to stop first.
pub async fn bind_public(
    context: &AppContext,
    port: PublicPort,
    address: SocketAddr,
) -> Option<TcpListener> {
    let mut waiting = None;
    loop {
        match TcpListener::bind(address).await {
            Ok(listener) => {
                if waiting.is_some() {
                    tracing::info!(%address, "got the port");
                }
                return Some(listener);
            }
            Err(error) if waiting.is_none() => {
                tracing::warn!(
                    %address,
                    setting = port.setting(),
                    %error,
                    "cannot listen; trying again every {} seconds",
                    RETRY.as_secs()
                );
                waiting = Some(context.closed_ports().insert(port));
            }
            Err(_) => {}
        }
        tokio::select! {
            () = context.shutdown.cancelled() => return None,
            () = tokio::time::sleep(RETRY) => {}
        }
    }
}

/// A port the program cannot work without.
#[derive(Debug, thiserror::Error)]
#[error("cannot listen on {address} (setting `{setting}`): {source}")]
pub struct ListenError {
    address: SocketAddr,
    setting: &'static str,
    source: io::Error,
}

pub async fn listen(
    address: SocketAddr,
    setting: &'static str,
) -> Result<TcpListener, ListenError> {
    TcpListener::bind(address)
        .await
        .map_err(|source| ListenError {
            address,
            setting,
            source,
        })
}

#[cfg(test)]
mod tests;
