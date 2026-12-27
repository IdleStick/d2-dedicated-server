//! A planned restart or stop as control tells it to the realm and the worker, and which warning is
//! due when. Both count down on their own timers, so that the lines are exact to the second.

use std::time::Duration;

use realm_domain::text_enum;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::SYNC_INTERVAL;

/// How often the realm and the worker look for a line that is due.
pub const COUNTDOWN_TICK: Duration = Duration::from_millis(250);
const CANCELLED: &str = "The shutdown was cancelled.";
const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
/// The last seconds are counted one by one.
const LAST_SECONDS: u64 = 20;
/// Told this shortly before the last seconds, the count of them follows at once: nothing is said.
const JUST_BEFORE: std::ops::RangeInclusive<u64> =
    LAST_SECONDS + 1..=LAST_SECONDS + SYNC_INTERVAL.as_secs();
/// The minute marks, after the last seconds: every minute up to 10, then every 5 up to 30.
const MINUTE_MARKS: [u64; 14] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, 25, 30];

text_enum!(
    ShutdownAction {
        Restart = "restart",
        Stop = "stop",
        /// Ends every game to install a newer Sanctuary; players hear what they hear of a restart.
        Update = "update",
    }
);

/// One plan that concerns whoever is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShutdownNotice {
    /// Another plan has another number.
    pub id: u64,
    pub action: ShutdownAction,
    /// How long until it happens.
    pub in_ms: u64,
    /// Games are being waited for: it may happen sooner.
    pub waiting: bool,
    /// The owner took the plan back.
    pub cancelled: bool,
}

/// The remaining time of the next warning due when `left` seconds remain: the smallest mark that
/// has been reached.
fn mark(left: u64) -> Option<u64> {
    (1..=LAST_SECONDS)
        .chain(MINUTE_MARKS.map(|minutes| minutes * MINUTE))
        .find(|&mark| mark >= left)
}

/// The remaining time as a line gives it, and the seconds those words stand for.
fn words(left: u64) -> (String, u64) {
    let (count, unit, length) = if left >= 2 * HOUR {
        ((left + HOUR / 2) / HOUR, "hour", HOUR)
    } else if left >= MINUTE {
        ((left + MINUTE / 2) / MINUTE, "minute", MINUTE)
    } else {
        (left, "second", 1)
    };
    let plural = if count == 1 { "" } else { "s" };
    (format!("{count} {unit}{plural}"), count * length)
}

fn closing(left: u64) -> String {
    format!("Server shutting down in {}.", words(left).0)
}

/// What a plan that waits for the games says first.
fn no_new_games(action: ShutdownAction, left: u64) -> String {
    let until = match action {
        ShutdownAction::Restart | ShutdownAction::Update => {
            "No new games until the server has restarted."
        }
        ShutdownAction::Stop => "No new games: the server is shutting down.",
    };
    let (time, _) = words(left);
    format!("{until} Games still running in {time} will be closed.")
}

#[derive(Debug)]
struct Held {
    id: u64,
    action: ShutdownAction,
    deadline: Instant,
    waiting: bool,
    introduced: bool,
    /// The remaining seconds of the last warning: only shorter ones follow.
    said: u64,
}

impl Held {
    /// Whole seconds, so that a mark is due from the moment it is reached.
    fn left(&self, now: Instant) -> u64 {
        let left = self.deadline.saturating_duration_since(now);
        left.as_secs() + u64::from(left.subsec_nanos() > 0)
    }
}

/// The plan one role has heard of, and the lines it has said about it.
#[derive(Debug, Default)]
pub struct Countdown {
    held: Option<Held>,
    cancelled: bool,
}

impl Countdown {
    /// Takes over what control answered.
    pub fn heard(&mut self, notices: &[ShutdownNotice], now: Instant) {
        let taken_back = |held: &Held| notices.iter().any(|n| n.cancelled && n.id == held.id);
        if self.held.as_ref().is_some_and(taken_back) {
            self.held = None;
            self.cancelled = true;
        }
        let Some(notice) = notices.iter().find(|notice| !notice.cancelled) else {
            // Without a word of cancellation it has happened, or no longer concerns us.
            self.held = None;
            return;
        };
        let deadline = now + Duration::from_millis(notice.in_ms);
        match &mut self.held {
            Some(held) if held.id == notice.id => {
                held.deadline = deadline;
                held.waiting = notice.waiting;
            }
            _ => {
                self.held = Some(Held {
                    id: notice.id,
                    action: notice.action,
                    deadline,
                    waiting: notice.waiting,
                    introduced: false,
                    said: u64::MAX,
                });
            }
        }
    }

    /// Whether a plan is being counted down.
    pub fn planned(&self) -> bool {
        self.held.is_some()
    }

    /// The lines to say now. A call that comes late says the time that remains by then, once.
    pub fn due(&mut self, now: Instant) -> Vec<String> {
        let mut lines = Vec::new();
        if std::mem::take(&mut self.cancelled) {
            lines.push(CANCELLED.to_owned());
        }
        let Some(held) = &mut self.held else {
            return lines;
        };
        let left = held.left(now);
        if !std::mem::replace(&mut held.introduced, true) && held.waiting && left > MINUTE {
            lines.push(no_new_games(held.action, left));
        }
        if left > 0
            && !JUST_BEFORE.contains(&left)
            && let Some(mark) = mark(left)
            && mark < held.said
        {
            held.said = mark.min(words(left).1);
            lines.push(closing(left));
        }
        lines
    }

    /// The one line for somebody who has just arrived.
    pub fn current(&self, now: Instant) -> Option<String> {
        let held = self.held.as_ref()?;
        let left = held.left(now);
        if left == 0 {
            return None;
        }
        if held.waiting {
            return Some(no_new_games(held.action, left));
        }
        // Rounded down to a mark: within half a minute everyone is told the same words.
        let (_, said) = words(left);
        let told_soon = said < left && mark(said) == Some(said);
        (!told_soon).then(|| closing(left))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(id: u64, left: u64) -> ShutdownNotice {
        ShutdownNotice {
            id,
            action: ShutdownAction::Restart,
            in_ms: left * 1000,
            waiting: false,
            cancelled: false,
        }
    }

    /// Ticks through a whole plan and gives each line with the seconds left when it was said.
    fn run(planned: ShutdownNotice) -> Vec<(u64, String)> {
        let start = Instant::now();
        let mut countdown = Countdown::default();
        countdown.heard(&[planned], start);
        let ticks = planned.in_ms / 250 + 4;
        (0..ticks)
            .flat_map(|tick| {
                let now = start + Duration::from_millis(250 * tick);
                let left = planned.in_ms.saturating_sub(250 * tick).div_ceil(1000);
                countdown.due(now).into_iter().map(move |line| (left, line))
            })
            .collect()
    }

    #[test]
    fn warnings_come_at_their_marks_and_only_there() {
        let lines = run(notice(1, 2 * HOUR));
        let minutes = [30, 25, 20, 15, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1].map(|m| m * MINUTE);
        let expected: Vec<u64> = minutes.into_iter().chain((1..=20).rev()).collect();
        assert_eq!(
            lines.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(lines[0].1, "Server shutting down in 30 minutes.");
        assert_eq!(lines[13].1, "Server shutting down in 1 minute.");
        assert_eq!(lines[14].1, "Server shutting down in 20 seconds.");
        assert_eq!(lines.last().unwrap().1, "Server shutting down in 1 second.");
    }

    #[test]
    fn a_short_plan_says_its_time_at_once_and_no_line_twice() {
        let first = |left| {
            let lines = run(notice(1, left));
            (lines[0].1.clone(), lines[1].0)
        };
        let line = |text: &str, next| (format!("Server shutting down in {text}."), next);
        assert_eq!(first(7 * MINUTE), line("7 minutes", 6 * MINUTE));
        // Rounded to the mark that would follow: that one is skipped.
        assert_eq!(first(7 * MINUTE + 10), line("7 minutes", 6 * MINUTE));
        assert_eq!(first(MINUTE), line("1 minute", 20));
        assert_eq!(first(58), line("58 seconds", 20));
        assert_eq!(first(12), line("12 seconds", 11));
    }

    #[test]
    fn a_late_tick_gives_the_time_left_and_a_cancellation_is_told_once() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut countdown = Countdown::default();
        countdown.heard(&[notice(1, HOUR)], start);
        assert!(countdown.due(start).is_empty());
        // Past the marks 30, 25 and 20.
        let late = countdown.due(after(HOUR - 18 * MINUTE));
        assert_eq!(late, ["Server shutting down in 18 minutes."]);
        assert!(countdown.due(after(HOUR - 16 * MINUTE)).is_empty());
        let taken_back = ShutdownNotice {
            cancelled: true,
            ..notice(1, 0)
        };
        countdown.heard(&[taken_back], after(HOUR - 16 * MINUTE));
        assert_eq!(countdown.due(after(HOUR - MINUTE)), [CANCELLED]);
        countdown.heard(&[taken_back], after(HOUR));
        assert!(countdown.due(after(HOUR)).is_empty());
    }

    #[test]
    fn waiting_says_so_first_and_counts_down_when_the_games_end() {
        let start = Instant::now();
        let mut countdown = Countdown::default();
        let waiting = ShutdownNotice {
            waiting: true,
            ..notice(1, HOUR)
        };
        countdown.heard(&[waiting], start);
        assert_eq!(
            countdown.due(start),
            [
                "No new games until the server has restarted. Games still running in 60 minutes \
                 will be closed."
            ]
        );
        // The time the roles take to hear of it goes by without a line of its own.
        countdown.heard(&[notice(1, 22)], start);
        assert!(countdown.due(start).is_empty());
        countdown.heard(&[notice(1, 20)], start);
        assert_eq!(
            countdown.due(start),
            ["Server shutting down in 20 seconds."]
        );
        // It happened: nothing is said to have been cancelled.
        countdown.heard(&[], start);
        assert!(countdown.due(start).is_empty());
    }
}
