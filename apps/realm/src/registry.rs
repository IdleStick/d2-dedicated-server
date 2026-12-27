//! Who is logged on. A session lives as long as its BNCS connection; its realm connection and its
//! chat presence hang off it. Nothing here outlives the program.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use realm_bnet::Secret;
use realm_bnet::auth::constant_time_eq;
use realm_domain::AccountId;
use realm_internal_api::{Connected, Countdown};
use realm_persistence::{Account, Character};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::chat::{Channel, InGame, Listed};
use crate::wire::Outbox;

pub(crate) type SessionId = u64;

/// The character a session plays.
#[derive(Clone)]
pub(crate) struct Selected {
    pub(crate) character: Character,
    pub(crate) characters_on_account: u16,
}

pub(crate) struct Session {
    pub(crate) account: AccountId,
    pub(crate) account_name: String,
    /// Where the login came from.
    address: IpAddr,
    pub(crate) product: u32,
    pub(crate) outbox: Outbox,
    pub(crate) selected: Option<Selected>,
    /// `Character*Account`, or the account alone.
    pub(crate) chat_name: String,
    pub(crate) statstring: Vec<u8>,
    /// On the lobby's screen, which shows the realm's lines also before a channel is joined.
    pub(crate) in_lobby: bool,
    pub(crate) channel: Option<String>,
    pub(crate) game: Option<InGame>,
    /// Moderates every channel; the owner's tick on the account.
    pub(crate) realm_moderator: bool,
    /// Whose talk this login does not want.
    pub(crate) ignored: Listed,
    realm_connection: Option<(CancellationToken, IpAddr)>,
}

impl Session {
    /// What control is told about this login: once, and once more for a realm connection from
    /// another address.
    fn connections(&self) -> impl Iterator<Item = Connected> {
        let other = self
            .realm_connection
            .as_ref()
            .filter(|(open, address)| !open.is_cancelled() && *address != self.address)
            .map(|(_, address)| *address);
        std::iter::once(self.address)
            .chain(other)
            .map(|address| Connected {
                account_id: self.account,
                character_id: self.selected.as_ref().map(|s| s.character.id),
                address,
            })
    }
}

/// The random words a client carries from BNCS to the realm connection.
#[derive(Clone, Copy)]
pub(crate) struct Ticket {
    pub(crate) cookie: Secret<u32>,
    pub(crate) chunk1: Secret<[u32; 2]>,
    pub(crate) chunk2: Secret<[u32; 12]>,
}

const TICKET_BYTES: usize = 4 + 2 * 4 + 12 * 4;

impl Ticket {
    fn random() -> Result<Self, getrandom::Error> {
        let mut bytes = [0; TICKET_BYTES];
        getrandom::fill(&mut bytes)?;
        let mut words = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word));
        let mut word = || words.next().unwrap_or_default();
        Ok(Self {
            cookie: Secret(word()),
            chunk1: Secret(std::array::from_fn(|_| word())),
            chunk2: Secret(std::array::from_fn(|_| word())),
        })
    }

    fn secret(&self) -> Vec<u8> {
        self.chunk1
            .0
            .iter()
            .chain(&self.chunk2.0)
            .flat_map(|word| word.to_le_bytes())
            .collect()
    }
}

struct Pending {
    session: SessionId,
    secret: Vec<u8>,
    expires: Instant,
}

#[derive(Default)]
pub(crate) struct State {
    last_id: SessionId,
    pub(crate) sessions: HashMap<SessionId, Session>,
    /// By lower case name, those somebody is in.
    pub(crate) channels: HashMap<String, Channel>,
    accounts: HashMap<AccountId, SessionId>,
    /// By cookie; at most one per session.
    tickets: HashMap<u32, Pending>,
    /// The planned shutdown the lobby hears of.
    pub(crate) countdown: Countdown,
}

/// What a realm connection learns from its ticket.
pub(crate) struct Redeemed {
    pub(crate) session: SessionId,
    pub(crate) account: AccountId,
    pub(crate) product: u32,
    /// Cancelled when the BNCS login ends.
    pub(crate) login: CancellationToken,
}

#[derive(Default)]
pub(crate) struct Registry(Mutex<State>);

impl Registry {
    // No update can stop half way, so a poisoned lock is still usable.
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One login per account: an earlier one is disconnected.
    pub(crate) fn log_in(
        &self,
        account: Account,
        product: u32,
        address: IpAddr,
        outbox: Outbox,
    ) -> SessionId {
        let mut state = self.lock();
        let (account, account_name, realm_moderator) =
            (account.id, account.name, account.chat_moderator);
        state.last_id += 1;
        let id = state.last_id;
        if let Some(earlier) = state.accounts.insert(account, id)
            && let Some(earlier) = state.sessions.get(&earlier)
        {
            earlier.outbox.kill.cancel();
        }
        state.sessions.insert(
            id,
            Session {
                account,
                chat_name: account_name.clone(),
                account_name,
                address,
                product,
                outbox,
                selected: None,
                statstring: product.to_le_bytes().to_vec(),
                in_lobby: false,
                channel: None,
                game: None,
                realm_moderator,
                ignored: Listed::new(),
                realm_connection: None,
            },
        );
        id
    }

    pub(crate) fn log_out(&self, id: SessionId) {
        let mut state = self.lock();
        state.leave_channel(id);
        state.tickets.retain(|_, pending| pending.session != id);
        if let Some(session) = state.sessions.remove(&id)
            && state.accounts.get(&session.account) == Some(&id)
        {
            state.accounts.remove(&session.account);
        }
    }

    pub(crate) fn issue_ticket(
        &self,
        session: SessionId,
        ttl: Duration,
    ) -> Result<Ticket, getrandom::Error> {
        let ticket = Ticket::random()?;
        let mut state = self.lock();
        state
            .tickets
            .retain(|_, pending| pending.session != session);
        state.tickets.insert(
            ticket.cookie.0,
            Pending {
                session,
                secret: ticket.secret(),
                expires: Instant::now() + ttl,
            },
        );
        Ok(ticket)
    }

    /// Uses the ticket up. `connection` replaces the session's earlier realm connection.
    pub(crate) fn redeem(
        &self,
        ticket: &Ticket,
        connection: &CancellationToken,
        address: IpAddr,
    ) -> Option<Redeemed> {
        let mut state = self.lock();
        let pending = state.tickets.get(&ticket.cookie.0)?;
        if !constant_time_eq(&pending.secret, &ticket.secret()) {
            return None;
        }
        let pending = state.tickets.remove(&ticket.cookie.0)?;
        if pending.expires <= Instant::now() {
            return None;
        }
        let session = state.sessions.get_mut(&pending.session)?;
        let opened = (connection.clone(), address);
        if let Some((earlier, _)) = session.realm_connection.replace(opened) {
            earlier.cancel();
        }
        Some(Redeemed {
            session: pending.session,
            account: session.account,
            product: session.product,
            login: session.outbox.kill.clone(),
        })
    }

    pub(crate) fn connected(&self) -> Vec<Connected> {
        let state = self.lock();
        state
            .sessions
            .values()
            .flat_map(Session::connections)
            .collect()
    }

    /// Ends every login with a connection among `gone`, its realm connection included.
    pub(crate) fn disconnect(&self, gone: &[Connected]) {
        for session in self.lock().sessions.values() {
            if session.connections().any(|c| gone.contains(&c)) {
                session.outbox.kill.cancel();
            }
        }
    }

    pub(crate) fn select(&self, id: SessionId, selected: Option<Selected>) {
        if let Some(session) = self.lock().sessions.get_mut(&id) {
            session.selected = selected;
            session.game = None;
        }
    }

    pub(crate) fn selected(&self, id: SessionId) -> Option<Selected> {
        self.lock().sessions.get(&id)?.selected.clone()
    }
}
