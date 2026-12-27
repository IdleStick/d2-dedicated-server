//! Single-use route tickets, carried in the token and hash of the join packet (ADR 0007).
//! They live in memory only: a restart forgets pending joins and players try again.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

/// Far above the joins one realm can have in flight within a ticket's life.
const DEFAULT_CAPACITY: usize = 4096;

/// Two draws in a row failing by chance is already improbable; this many means the random
/// source is broken.
const ISSUE_ATTEMPTS: usize = 8;

/// The 48 random bits a client presents to be let into a game. Both halves are non-zero.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket {
    token: u16,
    hash: u32,
}

impl Ticket {
    pub fn new(token: u16, hash: u32) -> Option<Self> {
        (token != 0 && hash != 0).then_some(Self { token, hash })
    }

    pub fn token(self) -> u16 {
        self.token
    }

    pub fn hash(self) -> u32 {
        self.hash
    }

    fn random() -> Result<Option<Self>, IssueError> {
        let mut bytes = [0; 6];
        getrandom::fill(&mut bytes).map_err(IssueError::Random)?;
        let [a, b, c, d, e, f] = bytes;
        Ok(Self::new(
            u16::from_le_bytes([a, b]),
            u32::from_le_bytes([c, d, e, f]),
        ))
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IssueError {
    #[error("too many tickets are waiting to be used")]
    Full,
    #[error("the ticket lifetime is zero or too long")]
    InvalidTtl,
    #[error("cannot draw random bytes: {0}")]
    Random(getrandom::Error),
    #[error("could not find an unused ticket")]
    Exhausted,
}

struct Pending<R> {
    route: R,
    expires: Instant,
}

/// The tickets issued and not yet used, each leading to a route `R`.
pub struct TicketBook<R> {
    capacity: usize,
    pending: Mutex<HashMap<Ticket, Pending<R>>>,
}

impl<R> TicketBook<R> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            pending: Mutex::new(HashMap::new()),
        }
    }

    /// Stores `route` under a fresh ticket that lives for `ttl`.
    pub fn issue(&self, route: R, ttl: Duration) -> Result<Ticket, IssueError> {
        let now = Instant::now();
        let expires = now
            .checked_add(ttl)
            .filter(|_| !ttl.is_zero())
            .ok_or(IssueError::InvalidTtl)?;
        let mut pending = self.lock();
        pending.retain(|_, entry| entry.expires > now);
        if pending.len() >= self.capacity {
            return Err(IssueError::Full);
        }
        for _ in 0..ISSUE_ATTEMPTS {
            let Some(ticket) = Ticket::random()? else {
                continue;
            };
            // A collision must never redirect a ticket somebody else is holding.
            if let Entry::Vacant(vacant) = pending.entry(ticket) {
                vacant.insert(Pending { route, expires });
                return Ok(ticket);
            }
        }
        Err(IssueError::Exhausted)
    }

    /// Takes the route of `ticket`. Of any number of calls, one at most gets it.
    pub fn redeem(&self, ticket: Ticket) -> Option<R> {
        let entry = self.lock().remove(&ticket)?;
        (entry.expires > Instant::now()).then_some(entry.route)
    }

    // No update can leave the map half done, so a poisoned lock is still usable.
    fn lock(&self) -> MutexGuard<'_, HashMap<Ticket, Pending<R>>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<R> Default for TicketBook<R> {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

// Routes hold the engine's own token and hash, so none of the content is shown.
impl<R> fmt::Debug for TicketBook<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TicketBook")
            .field("pending", &self.lock().len())
            .field("capacity", &self.capacity)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL: Duration = Duration::from_secs(30);

    #[test]
    fn neither_half_is_zero_and_debug_shows_no_ticket() {
        assert!(Ticket::new(0, 1).is_none());
        assert!(Ticket::new(1, 0).is_none());
        let ticket = Ticket::new(0x1234, 0x5678_9ABC).unwrap();
        assert_eq!(format!("{ticket:?}"), "Ticket(..)");
        let book = TicketBook::new(2);
        book.issue("secret route", TTL).unwrap();
        assert!(!format!("{book:?}").contains("secret"));
    }

    #[test]
    fn one_of_many_concurrent_redeemers_wins() {
        let book = TicketBook::default();
        let ticket = book.issue(7, TTL).unwrap();
        let won = std::thread::scope(|scope| {
            let redeemers: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| book.redeem(ticket)))
                .collect();
            redeemers
                .into_iter()
                .filter_map(|redeemer| redeemer.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(won, [7]);
    }

    #[tokio::test(start_paused = true)]
    async fn tickets_expire_and_make_room() {
        let book = TicketBook::new(1);
        let old = book.issue(1, TTL).unwrap();
        assert_eq!(book.issue(2, TTL), Err(IssueError::Full));

        tokio::time::advance(TTL).await;
        let new = book.issue(3, TTL).unwrap();
        assert_eq!(book.redeem(old), None);
        tokio::time::advance(TTL).await;
        assert_eq!(book.redeem(new), None);
        assert_eq!(book.issue(4, Duration::ZERO), Err(IssueError::InvalidTtl));
    }
}
