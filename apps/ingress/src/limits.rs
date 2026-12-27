//! What one address, and all of them together, may take from the public endpoint.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

const MAX_CONNECTIONS: usize = 1024;
/// Several players of one household arrive from one address.
const MAX_CONNECTIONS_PER_IP: usize = 16;
/// Guessing 48 bits at this rate is hopeless within a ticket's life.
const MAX_FAILED_JOINS_PER_IP: u32 = 10;
const FAILED_JOIN_WINDOW: Duration = Duration::from_secs(60);
const JOIN_DEADLINE: Duration = Duration::from_secs(10);
/// Covers connecting to a worker and its greeting; both are on the private network.
const ENGINE_DEADLINE: Duration = Duration::from_secs(5);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) connections: usize,
    pub(crate) connections_per_ip: usize,
    pub(crate) failed_joins_per_ip: u32,
    pub(crate) join_deadline: Duration,
    pub(crate) engine_deadline: Duration,
    pub(crate) shutdown_grace: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: MAX_CONNECTIONS,
            connections_per_ip: MAX_CONNECTIONS_PER_IP,
            failed_joins_per_ip: MAX_FAILED_JOINS_PER_IP,
            join_deadline: JOIN_DEADLINE,
            engine_deadline: ENGINE_DEADLINE,
            shutdown_grace: SHUTDOWN_GRACE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Refused {
    #[error("the endpoint is full")]
    Full,
    #[error("too many connections from this address")]
    TooManyConnections,
    #[error("too many failed joins from this address")]
    TooManyFailures,
}

struct State {
    total: usize,
    open: HashMap<IpAddr, usize>,
    failures: HashMap<IpAddr, u32>,
    window_started: Instant,
}

impl State {
    // One window for all addresses: the table empties itself and can never grow for longer.
    fn failures(&mut self) -> &mut HashMap<IpAddr, u32> {
        if self.window_started.elapsed() >= FAILED_JOIN_WINDOW {
            self.failures.clear();
            self.window_started = Instant::now();
        }
        &mut self.failures
    }
}

pub(crate) struct Gate {
    limits: Limits,
    state: Mutex<State>,
}

impl Gate {
    pub(crate) fn new(limits: Limits) -> Arc<Self> {
        Arc::new(Self {
            limits,
            state: Mutex::new(State {
                total: 0,
                open: HashMap::new(),
                failures: HashMap::new(),
                window_started: Instant::now(),
            }),
        })
    }

    pub(crate) fn admit(self: &Arc<Self>, ip: IpAddr) -> Result<Slot, Refused> {
        let mut state = self.lock();
        if self.is_blocked(&mut state, ip) {
            return Err(Refused::TooManyFailures);
        }
        if state.total >= self.limits.connections {
            return Err(Refused::Full);
        }
        if state.open.get(&ip).copied().unwrap_or(0) >= self.limits.connections_per_ip {
            return Err(Refused::TooManyConnections);
        }
        *state.open.entry(ip).or_default() += 1;
        state.total += 1;
        Ok(Slot {
            gate: Arc::clone(self),
            ip,
        })
    }

    /// Asked again before a ticket is tried: connections opened earlier may have failed since.
    pub(crate) fn check_failures(&self, ip: IpAddr) -> Result<(), Refused> {
        if self.is_blocked(&mut self.lock(), ip) {
            return Err(Refused::TooManyFailures);
        }
        Ok(())
    }

    pub(crate) fn record_failure(&self, ip: IpAddr) {
        *self.lock().failures().entry(ip).or_default() += 1;
    }

    fn is_blocked(&self, state: &mut State, ip: IpAddr) -> bool {
        state.failures().get(&ip).copied().unwrap_or(0) >= self.limits.failed_joins_per_ip
    }

    // Every update leaves the counts consistent, so a poisoned lock is still usable.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One admitted connection; dropping it gives the place back.
pub(crate) struct Slot {
    gate: Arc<Gate>,
    ip: IpAddr,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut state = self.gate.lock();
        state.total -= 1;
        if let Some(open) = state.open.get_mut(&self.ip) {
            *open -= 1;
            if *open == 0 {
                state.open.remove(&self.ip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    const IP: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
    const OTHER: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));

    #[tokio::test(start_paused = true)]
    async fn failures_block_one_address_until_the_window_ends() {
        let gate = Gate::new(Limits {
            failed_joins_per_ip: 2,
            ..Limits::default()
        });
        gate.record_failure(IP);
        assert!(gate.check_failures(IP).is_ok());
        gate.record_failure(IP);
        assert_eq!(gate.admit(IP).err(), Some(Refused::TooManyFailures));
        assert!(gate.admit(OTHER).is_ok());

        tokio::time::advance(FAILED_JOIN_WINDOW).await;
        assert!(gate.admit(IP).is_ok());
    }

    #[tokio::test]
    async fn connection_places_are_bounded_and_returned() {
        let gate = Gate::new(Limits {
            connections: 2,
            connections_per_ip: 1,
            ..Limits::default()
        });
        let first = gate.admit(IP).unwrap();
        assert_eq!(gate.admit(IP).err(), Some(Refused::TooManyConnections));
        let _second = gate.admit(OTHER).unwrap();
        let third = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));
        assert_eq!(gate.admit(third).err(), Some(Refused::Full));
        drop(first);
        assert!(gate.admit(IP).is_ok());
    }
}
