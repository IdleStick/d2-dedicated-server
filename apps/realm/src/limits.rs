//! What one address, and all of them together, may take from the public port.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

const MAX_CONNECTIONS: usize = 2048;
/// A player holds two connections, and a household shares one address.
const MAX_CONNECTIONS_PER_IP: usize = 32;
const MAX_FAILED_LOGINS_PER_IP: u32 = 10;
const MAX_ACCOUNT_CREATIONS_PER_IP: u32 = 5;
/// Far above what a household needs, and well below the games that fit, which one player could
/// otherwise all hold: an empty game keeps its place for about a minute.
const MAX_GAME_CREATIONS_PER_IP: u32 = 10;
/// How many chat commands a session may send at once, and how often one more after that: each goes
/// to everyone in the channel, whose queues would overflow and disconnect them.
const CHAT_BURST: u32 = 10;
const CHAT_REFILL: Duration = Duration::from_millis(500);
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// For the first bytes of a connection, which the client sends at once.
const OPENING_DEADLINE: Duration = Duration::from_secs(10);
/// The client passes the version check by itself within seconds.
const VERSION_DEADLINE: Duration = Duration::from_secs(60);
/// The player types name and password on a connection that is already open.
const LOGIN_DEADLINE: Duration = Duration::from_secs(5 * 60);
const PING_INTERVAL: Duration = Duration::from_secs(30);
/// Several pings unanswered.
const IDLE_TIMEOUT: Duration = Duration::from_secs(3 * 60);
/// The client copies the realm ticket from one connection to the next without waiting.
const TICKET_TTL: Duration = Duration::from_secs(30);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) connections: usize,
    pub(crate) connections_per_ip: usize,
    pub(crate) failed_logins_per_ip: u32,
    pub(crate) account_creations_per_ip: u32,
    pub(crate) game_creations_per_ip: u32,
    pub(crate) chat_burst: u32,
    pub(crate) chat_refill: Duration,
    pub(crate) opening_deadline: Duration,
    pub(crate) version_deadline: Duration,
    pub(crate) login_deadline: Duration,
    pub(crate) ping_interval: Duration,
    pub(crate) idle_timeout: Duration,
    pub(crate) ticket_ttl: Duration,
    pub(crate) shutdown_grace: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: MAX_CONNECTIONS,
            connections_per_ip: MAX_CONNECTIONS_PER_IP,
            failed_logins_per_ip: MAX_FAILED_LOGINS_PER_IP,
            account_creations_per_ip: MAX_ACCOUNT_CREATIONS_PER_IP,
            game_creations_per_ip: MAX_GAME_CREATIONS_PER_IP,
            chat_burst: CHAT_BURST,
            chat_refill: CHAT_REFILL,
            opening_deadline: OPENING_DEADLINE,
            version_deadline: VERSION_DEADLINE,
            login_deadline: LOGIN_DEADLINE,
            ping_interval: PING_INTERVAL,
            idle_timeout: IDLE_TIMEOUT,
            ticket_ttl: TICKET_TTL,
            shutdown_grace: SHUTDOWN_GRACE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Action {
    FailedLogin,
    AccountCreation,
    GameCreation,
}

/// What becomes of one chat command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chat {
    Pass,
    /// The first one dropped of a burst: the sender is told.
    DropAndTell,
    Drop,
}

/// One session's chat: a burst, then a steady rate. A burst is over once all of it has refilled.
pub(crate) struct ChatBucket {
    full_at: Instant,
    told: bool,
}

impl ChatBucket {
    pub(crate) fn new() -> Self {
        Self {
            full_at: Instant::now(),
            told: false,
        }
    }

    pub(crate) fn take(&mut self, limits: &Limits) -> Chat {
        let now = Instant::now();
        if self.full_at <= now {
            self.full_at = now;
            self.told = false;
        }
        let room = limits.chat_refill * limits.chat_burst.saturating_sub(1);
        if self.full_at - now <= room {
            self.full_at += limits.chat_refill;
            return Chat::Pass;
        }
        if std::mem::replace(&mut self.told, true) {
            Chat::Drop
        } else {
            Chat::DropAndTell
        }
    }
}

struct State {
    total: usize,
    open: HashMap<IpAddr, usize>,
    counts: HashMap<(Action, IpAddr), u32>,
    window_started: Instant,
}

impl State {
    // One window for all addresses: the table empties itself and can never grow for longer.
    fn counts(&mut self) -> &mut HashMap<(Action, IpAddr), u32> {
        if self.window_started.elapsed() >= RATE_WINDOW {
            self.counts.clear();
            self.window_started = Instant::now();
        }
        &mut self.counts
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
                counts: HashMap::new(),
                window_started: Instant::now(),
            }),
        })
    }

    /// A place for one connection, or `None` when there is none left for this address.
    pub(crate) fn admit(self: &Arc<Self>, ip: IpAddr) -> Option<Slot> {
        let mut state = self.lock();
        if state.total >= self.limits.connections
            || state.open.get(&ip).copied().unwrap_or(0) >= self.limits.connections_per_ip
        {
            return None;
        }
        *state.open.entry(ip).or_default() += 1;
        state.total += 1;
        Some(Slot {
            gate: Arc::clone(self),
            ip,
        })
    }

    pub(crate) fn allows(&self, action: Action, ip: IpAddr) -> bool {
        let limit = match action {
            Action::FailedLogin => self.limits.failed_logins_per_ip,
            Action::AccountCreation => self.limits.account_creations_per_ip,
            Action::GameCreation => self.limits.game_creations_per_ip,
        };
        self.lock()
            .counts()
            .get(&(action, ip))
            .copied()
            .unwrap_or(0)
            < limit
    }

    pub(crate) fn record(&self, action: Action, ip: IpAddr) {
        *self.lock().counts().entry((action, ip)).or_default() += 1;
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
