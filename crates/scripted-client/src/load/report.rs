//! What the run saw.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::SetupError;
use crate::silent::Silent;

/// Failures shown as they happen; the table counts the rest.
const SHOWN: u64 = 60;

#[derive(Default)]
pub(crate) struct Counts {
    pub(crate) logins: u64,
    pub(crate) logins_failed: u64,
    pub(crate) created: u64,
    pub(crate) create_failed: u64,
    pub(crate) joins: u64,
    pub(crate) joins_failed: u64,
    pub(crate) disconnects: u64,
    pub(crate) vanished: u64,
    pub(crate) pings_lost: u64,
    pub(crate) walks: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Time {
    CreateToWorld,
    JoinToWorld,
    Ping,
    Recovery,
}

#[derive(Default)]
struct State {
    counts: Counts,
    times: BTreeMap<Time, Vec<Duration>>,
    failures: BTreeMap<String, u64>,
    shown: u64,
    out: BTreeSet<String>,
}

pub(crate) struct Report {
    started: Instant,
    state: Mutex<State>,
}

impl Report {
    pub(crate) fn new() -> Self {
        Self {
            started: Instant::now(),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn count(&self, change: impl FnOnce(&mut Counts)) {
        change(&mut self.state().counts);
    }

    pub(crate) fn time(&self, kind: Time, time: Duration) {
        self.state().times.entry(kind).or_default().push(time);
    }

    pub(crate) fn fail(&self, stage: &str, reason: &str) {
        let line = format!("{stage}: {reason}");
        let mut state = self.state();
        state.shown += 1;
        if state.shown <= SHOWN {
            let at = self.started.elapsed().as_secs_f32();
            // The table still counts it if stderr is gone.
            let _ = writeln!(io::stderr(), "{at:8.1}s  {line}");
        }
        *state.failures.entry(line).or_default() += 1;
    }

    pub(crate) fn still_out(&self, player: &str, out: bool) {
        let mut state = self.state();
        if out {
            state.out.insert(player.to_owned());
        } else {
            state.out.remove(player);
        }
    }

    /// Writes the table; true when nothing unexpected happened.
    pub(crate) fn write(
        &self,
        to: &mut impl Write,
        players: usize,
        games: usize,
        silent: Option<Silent>,
    ) -> Result<bool, SetupError> {
        let mut state = self.state();
        let seconds = self.started.elapsed().as_secs();
        let mut times = std::mem::take(&mut state.times);
        let mut time = |kind| summary(times.entry(kind).or_default());
        let c = &state.counts;
        let rows = [
            ("players / games", format!("{players} / {games}")),
            ("duration", format!("{seconds} s")),
            (
                "logins ok / failed",
                format!("{} / {}", c.logins, c.logins_failed),
            ),
            (
                "games created ok / failed",
                format!("{} / {}", c.created, c.create_failed),
            ),
            (
                "joins ok / failed",
                format!("{} / {}", c.joins, c.joins_failed),
            ),
            ("create game to world", time(Time::CreateToWorld)),
            ("join to world", time(Time::JoinToWorld)),
            ("ping round trip", time(Time::Ping)),
            ("pings unanswered", c.pings_lost.to_string()),
            ("walk requests sent", c.walks.to_string()),
            ("unexpected disconnects", c.disconnects.to_string()),
            ("vanished on purpose", c.vanished.to_string()),
            ("back in the world after trouble", time(Time::Recovery)),
            ("players still out at the end", state.out.len().to_string()),
        ];
        for (name, value) in rows {
            writeln!(to, "| {name:<32} | {value:<44} |")?;
        }
        if let Some(silent) = silent {
            writeln!(
                to,
                "| {:<32} | {:<44} |",
                "silent connections",
                silent.to_string()
            )?;
        }
        for (failure, times) in &state.failures {
            writeln!(to, "| {:<32} | {times:>5} x {failure}", "failure")?;
        }
        Ok(state.failures.is_empty())
    }
}

/// Median and 95th percentile, by the nearest rank.
fn summary(times: &mut [Duration]) -> String {
    times.sort_unstable();
    let at = |percent: usize| {
        let rank = (times.len() * percent).div_ceil(100).saturating_sub(1);
        times.get(rank).map_or(0, Duration::as_millis)
    };
    match times.len() {
        0 => "-".to_owned(),
        n => format!(
            "median {} ms, p95 {} ms, max {} ms (n={n})",
            at(50),
            at(95),
            at(100)
        ),
    }
}
