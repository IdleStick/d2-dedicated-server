//! Planned restarts and stops, of all of Sanctuary or of one logical server, and which servers the
//! owner has stopped. The plans are held in memory: a program that ends for another reason forgets
//! them. That a server is stopped is kept in the database too.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use realm_domain::Gsid;
use realm_internal_api::{COUNTDOWN_TICK, SYNC_INTERVAL, ShutdownAction, ShutdownNotice};
use realm_service::{AppContext, with_causes};
use time::OffsetDateTime;
use tokio::time::{Instant, interval};
use tokio_util::sync::CancellationToken;

use crate::admin::audit_entry;
use crate::control::{Control, default_server_name};
use crate::update::Updater;

pub(crate) const EARLIEST: Duration = Duration::from_secs(60);
pub(crate) const LATEST: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// A game that is waited for is ended when it still runs this long after the wish.
pub(crate) const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);
/// Before a plan with a set time, no new games are opened from here on.
const LAST_CALL: Duration = Duration::from_secs(60);
/// Once the games waited for have ended: the last 20 seconds of warnings, and the time the roles
/// take to hear of it.
const FINAL_COUNTDOWN: Duration = Duration::from_secs(20).saturating_add(SYNC_INTERVAL);
/// How long a cancellation is repeated: longer than any role takes to ask.
const CANCELLATION_TOLD: Duration = Duration::from_secs(15);
/// A server that has not confirmed by then is not asked about any longer. Its engine has 30 seconds
/// to stop.
pub(crate) const ORDER_DEADLINE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    All,
    Server(Gsid),
}

impl Scope {
    fn covers(self, gsid: Gsid) -> bool {
        self == Self::All || self == Self::Server(gsid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum When {
    Now,
    /// This long from now.
    In(Duration),
    /// When no game is running, and after [`LONGEST_WAIT`] at the latest.
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PlanError {
    #[error("the time is too near or too far")]
    Time,
    #[error("a plan for all of Sanctuary stands")]
    AllPlanned,
    #[error("it is happening already")]
    Underway,
    #[error("the server is stopped")]
    Stopped,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Plan {
    pub(crate) id: u64,
    pub(crate) action: ShutdownAction,
    pub(crate) when: When,
    deadline: Instant,
    /// Games are still waited for.
    waiting: bool,
    /// Set when it has happened and the server has yet to confirm.
    pub(crate) fired: Option<Instant>,
}

impl Plan {
    pub(crate) fn left(&self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }

    fn notice(&self, now: Instant) -> ShutdownNotice {
        ShutdownNotice {
            id: self.id,
            action: self.action,
            in_ms: u64::try_from(self.left(now).as_millis()).unwrap_or(u64::MAX),
            waiting: self.waiting,
            cancelled: false,
        }
    }

    fn closes_new_games(&self, now: Instant) -> bool {
        self.fired.is_some() || self.when == When::Wait || self.left(now) <= LAST_CALL
    }
}

#[derive(Debug)]
pub(crate) struct Shutdowns {
    plans: BTreeMap<Scope, Plan>,
    cancelled: Vec<(Scope, ShutdownNotice, Instant)>,
    stopped: BTreeSet<Gsid>,
    /// The newest restart or stop each server was ordered to carry out.
    orders: HashMap<Gsid, u64>,
    /// The newest update whose time came, which every engine was told to end for.
    update_order: Option<u64>,
    /// The servers whose engines are gone for it.
    closed_for_update: BTreeSet<Gsid>,
    last_id: u64,
}

impl Default for Shutdowns {
    fn default() -> Self {
        // So that a role that outlived an earlier control does not take a new plan for an old one.
        let now = OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
        Self {
            plans: BTreeMap::new(),
            cancelled: Vec::new(),
            stopped: BTreeSet::new(),
            orders: HashMap::new(),
            update_order: None,
            closed_for_update: BTreeSet::new(),
            last_id: u64::try_from(now).unwrap_or(0),
        }
    }
}

impl Shutdowns {
    /// Replaces the plan for the same scope; one for all replaces every plan.
    pub(crate) fn plan(
        &mut self,
        scope: Scope,
        action: ShutdownAction,
        when: When,
        now: Instant,
    ) -> Result<(), PlanError> {
        let left = match when {
            When::Now => Duration::ZERO,
            When::In(left) if (EARLIEST..=LATEST).contains(&left) => left,
            When::In(_) => return Err(PlanError::Time),
            When::Wait => LONGEST_WAIT,
        };
        match scope {
            Scope::All if self.plans.get(&scope).is_some_and(|p| p.fired.is_some()) => {
                return Err(PlanError::Underway);
            }
            Scope::All => self.plans.clear(),
            Scope::Server(gsid) => {
                if self.plans.contains_key(&Scope::All) {
                    return Err(PlanError::AllPlanned);
                }
                if self.stopped.contains(&gsid) {
                    return Err(PlanError::Stopped);
                }
                if self.plans.get(&scope).is_some_and(|p| p.fired.is_some()) {
                    return Err(PlanError::Underway);
                }
            }
        }
        self.last_id += 1;
        let plan = Plan {
            id: self.last_id,
            action,
            when,
            deadline: now + left,
            waiting: when == When::Wait,
            fired: None,
        };
        self.plans.insert(scope, plan);
        Ok(())
    }

    /// Takes back a plan that has not happened. `false` when there is none.
    pub(crate) fn cancel(&mut self, scope: Scope, now: Instant) -> bool {
        if self.plans.get(&scope).is_none_or(|p| p.fired.is_some()) {
            return false;
        }
        self.take_back(scope, now)
    }

    /// Removes the plan and tells those it concerns that it was cancelled.
    fn take_back(&mut self, scope: Scope, now: Instant) -> bool {
        let Some(plan) = self.plans.remove(&scope) else {
            return false;
        };
        let notice = ShutdownNotice {
            cancelled: true,
            ..plan.notice(now)
        };
        self.cancelled.push((scope, notice, now));
        true
    }

    /// Whether an update is being installed: every engine stays ended until it is, or until
    /// [`Self::abandon_update`].
    pub(crate) fn installing(&self) -> bool {
        let plan = self.plans.get(&Scope::All);
        plan.is_some_and(|p| p.action == ShutdownAction::Update && p.fired.is_some())
    }

    /// Opens the game servers again after an update that could not be installed.
    pub(crate) fn abandon_update(&mut self, now: Instant) {
        if self.installing() {
            self.take_back(Scope::All, now);
        }
    }

    /// Whether every one of these servers has said that its engine is gone.
    pub(crate) fn closed_for_update(&self, gsids: &[Gsid]) -> bool {
        gsids
            .iter()
            .all(|gsid| self.closed_for_update.contains(gsid))
    }

    /// Moves the plans on and returns those whose time has come. Each is returned until
    /// [`Self::fired`] is told that it was carried out.
    pub(crate) fn due(
        &mut self,
        now: Instant,
        games: impl Fn(Scope) -> usize,
    ) -> Vec<(Scope, ShutdownAction)> {
        self.cancelled
            .retain(|(_, _, at)| now.duration_since(*at) < CANCELLATION_TOLD);
        // An update has limits of its own, and ends its plan itself.
        self.plans.retain(|_, plan| {
            plan.action == ShutdownAction::Update
                || plan
                    .fired
                    .is_none_or(|at| now.duration_since(at) < ORDER_DEADLINE)
        });
        let mut due = Vec::new();
        for (&scope, plan) in &mut self.plans {
            if plan.fired.is_some() {
                continue;
            }
            if plan.waiting && games(scope) == 0 {
                plan.waiting = false;
                plan.deadline = plan.deadline.min(now + FINAL_COUNTDOWN);
            }
            if now >= plan.deadline {
                due.push((scope, plan.action));
            }
        }
        due
    }

    pub(crate) fn fired(&mut self, scope: Scope, now: Instant) {
        let Some(plan) = self.plans.get_mut(&scope) else {
            return;
        };
        plan.fired = Some(now);
        plan.waiting = false;
        if plan.action == ShutdownAction::Update {
            self.update_order = Some(plan.id);
            self.closed_for_update.clear();
        }
        if let Scope::Server(gsid) = scope {
            self.orders.insert(gsid, plan.id);
            if plan.action == ShutdownAction::Stop {
                self.stopped.insert(gsid);
            }
        }
    }

    /// The server's engine is gone, as it was asked: the plan is done.
    pub(crate) fn confirmed(&mut self, gsid: Gsid, order: u64) {
        if self.update_order == Some(order) {
            self.closed_for_update.insert(gsid);
        }
        let scope = Scope::Server(gsid);
        let done = |p: &Plan| p.fired.is_some() && p.id == order;
        if self.plans.get(&scope).is_some_and(done) {
            self.plans.remove(&scope);
        }
    }

    /// Notes a server stopped before this program started.
    pub(crate) fn stopped_earlier(&mut self, gsid: Gsid) {
        self.stopped.insert(gsid);
    }

    pub(crate) fn start(&mut self, gsid: Gsid) {
        self.stopped.remove(&gsid);
        self.plans.remove(&Scope::Server(gsid));
    }

    pub(crate) fn stopped(&self, gsid: Gsid) -> bool {
        self.stopped.contains(&gsid)
    }

    /// Whether the server is to run no engine.
    pub(crate) fn engine_off(&self, gsid: Gsid) -> bool {
        self.stopped(gsid) || self.installing()
    }

    /// The order to end its engine that the server was last given. Numbers only grow.
    pub(crate) fn order(&self, gsid: Gsid) -> Option<u64> {
        self.orders.get(&gsid).copied().max(self.update_order)
    }

    /// Whether no new game may be opened on the server.
    pub(crate) fn closed(&self, gsid: Gsid, now: Instant) -> bool {
        self.stopped(gsid)
            || self
                .plans
                .iter()
                .any(|(scope, plan)| scope.covers(gsid) && plan.closes_new_games(now))
    }

    pub(crate) fn plans(&self) -> impl Iterator<Item = (Scope, &Plan)> {
        self.plans.iter().map(|(&scope, plan)| (scope, plan))
    }

    fn cancellations(
        &self,
        covers: impl Fn(Scope) -> bool,
    ) -> impl Iterator<Item = ShutdownNotice> {
        self.cancelled
            .iter()
            .filter(move |(scope, _, _)| covers(*scope))
            .map(|(_, notice, _)| *notice)
    }

    /// What the games of one server are to hear.
    pub(crate) fn for_server(&self, gsid: Gsid, now: Instant) -> Vec<ShutdownNotice> {
        self.plans
            .iter()
            .filter(|(scope, _)| scope.covers(gsid))
            .map(|(_, plan)| plan.notice(now))
            .chain(self.cancellations(|scope| scope.covers(gsid)))
            .collect()
    }

    /// What the lobby is to hear. `taking` are the servers whose engines take games: while one of
    /// them is left alone by every plan, players lose nothing and a plan for another server is not
    /// their concern.
    pub(crate) fn for_lobby(&self, taking: &[Gsid], now: Instant) -> Vec<ShutdownNotice> {
        let untouched = taking
            .iter()
            .any(|&gsid| !self.stopped(gsid) && !self.plans.keys().any(|scope| scope.covers(gsid)));
        let plan = self.plans.get(&Scope::All).or_else(|| {
            let soonest = self.plans.values().min_by_key(|plan| plan.deadline);
            soonest.filter(|_| !untouched)
        });
        plan.map(|plan| plan.notice(now))
            .into_iter()
            .chain(self.cancellations(|_| true))
            .collect()
    }
}

/// Carries out the plans when their time comes, until `shutdown` is cancelled.
pub(crate) async fn run(
    control: Arc<Control>,
    context: AppContext,
    updater: Arc<Updater>,
    shutdown: CancellationToken,
) {
    let mut ticks = interval(COUNTDOWN_TICK);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticks.tick() => {}
        }
        let due = control.due_shutdowns(Instant::now());
        for (scope, action) in due {
            match scope {
                Scope::All => match action {
                    ShutdownAction::Restart => context.restart(),
                    ShutdownAction::Stop => context.stop(),
                    ShutdownAction::Update => {
                        control.directory().shutdowns.fired(scope, Instant::now());
                        tokio::select! {
                            () = shutdown.cancelled() => return,
                            () = updater.install(&control, &context) => {}
                        }
                        continue;
                    }
                },
                // Written first: a server that was told to stop must stay stopped.
                Scope::Server(gsid) if action == ShutdownAction::Stop => {
                    let audit = audit_entry("server_stopped", "server", gsid, None, None);
                    let name = default_server_name(gsid);
                    let stored = control
                        .store
                        .set_game_server_stopped(gsid, &name, true, &audit)
                        .await;
                    if let Err(error) = stored {
                        tracing::error!(%gsid, error = %with_causes(&error),
                            "cannot stop the server yet");
                        continue;
                    }
                }
                Scope::Server(_) => {}
            }
            tracing::info!(
                ?scope,
                action = action.as_str(),
                "carrying out a planned shutdown"
            );
            control.directory().shutdowns.fired(scope, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gsid(n: i64) -> Gsid {
        Gsid::new(n).unwrap()
    }

    const RESTART: ShutdownAction = ShutdownAction::Restart;
    const STOP: ShutdownAction = ShutdownAction::Stop;

    #[test]
    fn a_plan_with_a_time_refuses_new_games_in_its_last_minute_and_then_happens() {
        let mut shutdowns = Shutdowns::default();
        let start = Instant::now();
        for left in [Duration::from_secs(59), LATEST + Duration::from_secs(1)] {
            let refused = shutdowns.plan(Scope::All, RESTART, When::In(left), start);
            assert_eq!(refused, Err(PlanError::Time));
        }
        let later = |seconds| start + Duration::from_secs(seconds);
        let when = When::In(Duration::from_secs(600));
        shutdowns.plan(Scope::All, RESTART, when, start).unwrap();
        assert!(!shutdowns.closed(gsid(1), later(539)));
        assert!(shutdowns.closed(gsid(1), later(540)));
        assert!(shutdowns.due(later(599), |_| 1).is_empty());
        assert_eq!(shutdowns.due(later(600), |_| 1), [(Scope::All, RESTART)]);
    }

    #[test]
    fn waiting_ends_with_the_games_or_after_an_hour() {
        let start = Instant::now();
        let later = |seconds| start + Duration::from_secs(seconds);
        let mut shutdowns = Shutdowns::default();
        shutdowns.plan(Scope::All, STOP, When::Wait, start).unwrap();
        assert!(shutdowns.closed(gsid(1), start));
        assert!(shutdowns.due(later(1800), |_| 1).is_empty());
        assert!(shutdowns.for_server(gsid(1), start)[0].waiting);
        assert!(shutdowns.due(later(1801), |_| 0).is_empty());
        let notice = shutdowns.for_server(gsid(1), later(1801))[0];
        assert_eq!((notice.waiting, notice.in_ms), (false, 22_000));
        assert_eq!(shutdowns.due(later(1823), |_| 0), [(Scope::All, STOP)]);

        // One game outlives the hour.
        let mut shutdowns = Shutdowns::default();
        shutdowns.plan(Scope::All, STOP, When::Wait, start).unwrap();
        assert!(shutdowns.due(later(3599), |_| 1).is_empty());
        assert_eq!(shutdowns.due(later(3600), |_| 1), [(Scope::All, STOP)]);
    }

    #[test]
    fn a_plan_for_one_server_leaves_the_others_alone() {
        let now = Instant::now();
        let mut shutdowns = Shutdowns::default();
        let two = Scope::Server(gsid(2));
        shutdowns.plan(two, STOP, When::Wait, now).unwrap();
        assert!(shutdowns.closed(gsid(2), now));
        assert!(!shutdowns.closed(gsid(1), now));
        assert!(shutdowns.for_server(gsid(1), now).is_empty());
        let both = [gsid(1), gsid(2)];
        assert!(shutdowns.for_lobby(&both, now).is_empty());
        // Without another server, the lobby hears of it too.
        assert_eq!(shutdowns.for_lobby(&[gsid(2)], now).len(), 1);
        // A game on server 1 is not waited for.
        assert!(
            shutdowns
                .due(now, |scope| usize::from(scope != two))
                .is_empty()
        );
        let end = now + FINAL_COUNTDOWN;
        assert_eq!(shutdowns.due(end, |_| 1), [(two, STOP)]);
        shutdowns.fired(two, end);
        assert!(shutdowns.stopped(gsid(2)) && !shutdowns.stopped(gsid(1)));
        let order = shutdowns.order(gsid(2)).unwrap();
        shutdowns.confirmed(gsid(2), order);
        assert_eq!(shutdowns.plans().count(), 0);
        assert!(shutdowns.closed(gsid(2), end));
        assert_eq!(
            shutdowns.plan(two, RESTART, When::Now, end),
            Err(PlanError::Stopped)
        );
        shutdowns.start(gsid(2));
        assert!(!shutdowns.closed(gsid(2), end));
    }

    #[test]
    fn an_update_keeps_every_engine_off_until_it_is_given_up() {
        let now = Instant::now();
        let mut shutdowns = Shutdowns::default();
        let both = [gsid(1), gsid(2)];
        shutdowns
            .plan(Scope::All, ShutdownAction::Update, When::Now, now)
            .unwrap();
        assert!(!shutdowns.engine_off(gsid(1)));
        shutdowns.fired(Scope::All, now);
        let order = shutdowns.order(gsid(1)).unwrap();
        assert!(shutdowns.engine_off(gsid(1)));
        shutdowns.confirmed(gsid(1), order);
        assert!(!shutdowns.closed_for_update(&both));
        shutdowns.confirmed(gsid(2), order);
        assert!(shutdowns.closed_for_update(&both));
        // Longer than the orders to single servers are waited for.
        let late = now + ORDER_DEADLINE * 2;
        assert!(shutdowns.due(late, |_| 0).is_empty());
        assert!(shutdowns.installing() && !shutdowns.cancel(Scope::All, late));
        shutdowns.abandon_update(late);
        assert!(!shutdowns.engine_off(gsid(1)) && !shutdowns.closed(gsid(1), late));
        assert!(shutdowns.for_lobby(&both, late)[0].cancelled);
    }

    #[test]
    fn a_new_plan_replaces_the_old_and_a_cancellation_is_passed_on() {
        let now = Instant::now();
        let mut shutdowns = Shutdowns::default();
        let one = Scope::Server(gsid(1));
        shutdowns.plan(one, RESTART, When::Wait, now).unwrap();
        shutdowns
            .plan(Scope::All, RESTART, When::Wait, now)
            .unwrap();
        assert_eq!(shutdowns.plans().count(), 1);
        assert_eq!(
            shutdowns.plan(one, STOP, When::Now, now),
            Err(PlanError::AllPlanned)
        );
        let first = shutdowns.for_server(gsid(1), now)[0].id;
        shutdowns.plan(Scope::All, STOP, When::Now, now).unwrap();
        let second = shutdowns.for_server(gsid(1), now);
        assert!(second.len() == 1 && second[0].id != first);
        assert!(shutdowns.cancel(Scope::All, now));
        assert!(!shutdowns.cancel(Scope::All, now));
        assert!(shutdowns.for_lobby(&[], now)[0].cancelled);
        assert!(!shutdowns.closed(gsid(1), now));
    }
}
