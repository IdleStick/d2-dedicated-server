//! What all addresses together, and each address's failures, may take from the public port.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

const MAX_CONNECTIONS: usize = 2048;
const MAX_FAILED_LOGINS_PER_IP: u32 = 10;
/// The same as the default of `realm.game_creations_per_hour`, for tests that do not load a
/// configuration.
const DEFAULT_GAME_CREATIONS_PER_HOUR: u32 = 20;
/// How many chat commands a session may send at once, and how often one more after that: each goes
/// to everyone in the channel, whose queues would overflow and disconnect them.
const CHAT_BURST: u32 = 10;
const CHAT_REFILL: Duration = Duration::from_millis(500);
const FAILED_LOGIN_WINDOW: Duration = Duration::from_secs(60);
const GAME_CREATION_WINDOW: Duration = Duration::from_secs(60 * 60);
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
    pub(crate) failed_logins_per_ip: u32,
    /// Per hour; 0: no limit.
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

impl Limits {
    /// The limits the owner set; the rest are fixed.
    pub(crate) fn from_config(realm: &realm_config::RealmSection) -> Self {
        Self {
            game_creations_per_ip: realm.game_creations_per_hour,
            ..Self::default()
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: MAX_CONNECTIONS,
            failed_logins_per_ip: MAX_FAILED_LOGINS_PER_IP,
            game_creations_per_ip: DEFAULT_GAME_CREATIONS_PER_HOUR,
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

/// What each address did within the current window. One window for all addresses: the table
/// empties itself and can never grow for longer.
struct Window {
    length: Duration,
    started: Instant,
    counts: HashMap<IpAddr, u32>,
}

impl Window {
    fn new(length: Duration) -> Self {
        Self {
            length,
            started: Instant::now(),
            counts: HashMap::new(),
        }
    }

    fn counts(&mut self) -> &mut HashMap<IpAddr, u32> {
        if self.started.elapsed() >= self.length {
            self.counts.clear();
            self.started = Instant::now();
        }
        &mut self.counts
    }
}

struct State {
    total: usize,
    failed_logins: Window,
    game_creations: Window,
}

impl State {
    fn window(&mut self, action: Action) -> &mut Window {
        match action {
            Action::FailedLogin => &mut self.failed_logins,
            Action::GameCreation => &mut self.game_creations,
        }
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
                failed_logins: Window::new(FAILED_LOGIN_WINDOW),
                game_creations: Window::new(GAME_CREATION_WINDOW),
            }),
        })
    }

    /// A place for one connection, or `None` when there is none left.
    pub(crate) fn admit(self: &Arc<Self>) -> Option<Slot> {
        let mut state = self.lock();
        if state.total >= self.limits.connections {
            return None;
        }
        state.total += 1;
        Some(Slot {
            gate: Arc::clone(self),
        })
    }

    /// `None`: the action has no limit.
    fn limit(&self, action: Action) -> Option<u32> {
        match action {
            Action::FailedLogin => Some(self.limits.failed_logins_per_ip),
            Action::GameCreation => Some(self.limits.game_creations_per_ip).filter(|&n| n > 0),
        }
    }

    pub(crate) fn allows(&self, action: Action, ip: IpAddr) -> bool {
        let Some(limit) = self.limit(action) else {
            return true;
        };
        let mut state = self.lock();
        state.window(action).counts().get(&ip).copied().unwrap_or(0) < limit
    }

    pub(crate) fn record(&self, action: Action, ip: IpAddr) {
        // Nothing to count against.
        if self.limit(action).is_none() {
            return;
        }
        *self.lock().window(action).counts().entry(ip).or_default() += 1;
    }

    // Every update leaves the counts consistent, so a poisoned lock is still usable.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One admitted connection; dropping it gives the place back.
pub(crate) struct Slot {
    gate: Arc<Gate>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.gate.lock().total -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    fn gate(game_creations_per_ip: u32) -> Arc<Gate> {
        Gate::new(Limits {
            game_creations_per_ip,
            ..Limits::default()
        })
    }

    fn create(gate: &Gate) -> bool {
        let allowed = gate.allows(Action::GameCreation, IP);
        if allowed {
            gate.record(Action::GameCreation, IP);
        }
        allowed
    }

    #[tokio::test(start_paused = true)]
    async fn creations_stop_at_the_limit_until_the_hour_is_over() {
        let gate = gate(3);
        assert!((0..3).all(|_| create(&gate)));
        assert!(!create(&gate));
        // The failed-login window of a minute does not renew the hour.
        tokio::time::advance(FAILED_LOGIN_WINDOW * 2).await;
        assert!(!create(&gate));
        tokio::time::advance(GAME_CREATION_WINDOW).await;
        assert!(create(&gate));
    }

    #[tokio::test(start_paused = true)]
    async fn zero_creations_means_no_limit_and_no_counting() {
        let gate = gate(0);
        assert!((0..1000).all(|_| create(&gate)));
        assert!(gate.lock().game_creations.counts.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn failed_logins_keep_their_minute() {
        let gate = gate(0);
        for _ in 0..MAX_FAILED_LOGINS_PER_IP {
            gate.record(Action::FailedLogin, IP);
        }
        assert!(!gate.allows(Action::FailedLogin, IP));
        tokio::time::advance(FAILED_LOGIN_WINDOW).await;
        assert!(gate.allows(Action::FailedLogin, IP));
    }
}
