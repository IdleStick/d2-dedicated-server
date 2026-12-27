//! Who is connected, as the realm and the ingress report it, and who was told to leave.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use realm_domain::{AccountId, CharacterId, Gsid};
use realm_internal_api::{Connected, SYNC_INTERVAL, SyncConnections, SyncReply, SyncRole};
use tokio::time::Instant;

/// A role that stopped reporting has no connections left to show.
const REPORT_LIFETIME: Duration = SYNC_INTERVAL.saturating_mul(5);
/// Long enough for every role to report at least twice. A reconnect within this time is closed
/// too.
const KICK_LIFETIME: Duration = SYNC_INTERVAL.saturating_mul(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kick {
    Account(AccountId),
    Character(CharacterId),
}

impl Kick {
    fn covers(self, connection: &Connected) -> bool {
        match self {
            Self::Account(id) => connection.account_id == id,
            Self::Character(id) => connection.character_id == Some(id),
        }
    }
}

#[derive(Default)]
pub(crate) struct Presence {
    reports: HashMap<SyncRole, (Instant, Vec<Connected>)>,
    kicks: Vec<(Kick, Instant)>,
    /// Waits for the realm's next report.
    notices: Vec<String>,
    /// Lines for the ladder games of a server; each waits for its next report.
    game_notices: HashMap<Gsid, Vec<String>>,
}

impl Presence {
    /// Takes over a role's connections and answers which to close: the kicked ones and those at
    /// the positions in `banned`.
    pub(crate) fn report(
        &mut self,
        report: SyncConnections,
        banned: &[usize],
        now: Instant,
    ) -> SyncReply {
        self.kicks
            .retain(|(_, since)| now.duration_since(*since) < KICK_LIFETIME);
        let disconnect = report
            .connected
            .iter()
            .enumerate()
            .filter(|(position, connection)| {
                banned.contains(position)
                    || self.kicks.iter().any(|(kick, _)| kick.covers(connection))
            })
            .map(|(_, connection)| *connection)
            .collect();
        let notices = match report.role {
            SyncRole::Realm => std::mem::take(&mut self.notices),
            SyncRole::Ingress => Vec::new(),
        };
        self.reports.insert(report.role, (now, report.connected));
        SyncReply {
            disconnect,
            notices,
            ..SyncReply::default()
        }
    }

    pub(crate) fn kick(&mut self, kick: Kick, now: Instant) {
        // Repeated while a reset waits for a game to end: one of each is enough.
        self.kicks.retain(|(held, _)| *held != kick);
        self.kicks.push((kick, now));
    }

    pub(crate) fn announce(&mut self, line: String) {
        self.notices.push(line);
    }

    pub(crate) fn announce_in_ladder_games(&mut self, line: &str, servers: &[Gsid]) {
        for &gsid in servers {
            self.game_notices
                .entry(gsid)
                .or_default()
                .push(line.to_owned());
        }
    }

    pub(crate) fn take_game_notices(&mut self, gsid: Gsid) -> Vec<String> {
        self.game_notices.remove(&gsid).unwrap_or_default()
    }

    /// The characters the connected players have chosen.
    pub(crate) fn characters(&self) -> Vec<CharacterId> {
        self.reports
            .values()
            .flat_map(|(_, connected)| connected)
            .filter_map(|connection| connection.character_id)
            .collect()
    }

    pub(crate) fn online(&self, now: Instant) -> HashSet<AccountId> {
        self.reports
            .values()
            .filter(|(received, _)| now.duration_since(*received) < REPORT_LIFETIME)
            .flat_map(|(_, connected)| connected)
            .map(|connection| connection.account_id)
            .collect()
    }
}
