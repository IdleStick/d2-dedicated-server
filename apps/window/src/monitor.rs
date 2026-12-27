//! What the window should show, decided from whether the server answers.

use std::time::{Duration, Instant};

pub(crate) const START_TIMEOUT: Duration = Duration::from_secs(60);
/// One unanswered probe can be a busy moment, not a stopped server.
pub(crate) const MISSES_UNTIL_STOPPED: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// Nothing is known yet.
    Unknown,
    Starting {
        since: Instant,
    },
    Up {
        misses: u32,
    },
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    ShowPages,
    Start,
    ShowStopped,
    ShowTimeout,
}

impl State {
    /// Takes the answer of one probe.
    pub(crate) fn probe(&mut self, up: bool, now: Instant) -> Option<Step> {
        if up {
            let was_up = matches!(self, Self::Up { .. });
            *self = Self::Up { misses: 0 };
            return (!was_up).then_some(Step::ShowPages);
        }
        match self {
            // Only the first look starts the server: after a stop, the user decides.
            Self::Unknown => Some(Step::Start),
            Self::Starting { since } if now.duration_since(*since) >= START_TIMEOUT => {
                *self = Self::Failed;
                Some(Step::ShowTimeout)
            }
            Self::Up { misses } => {
                *misses += 1;
                if *misses < MISSES_UNTIL_STOPPED {
                    return None;
                }
                *self = Self::Stopped;
                Some(Step::ShowStopped)
            }
            Self::Starting { .. } | Self::Stopped | Self::Failed => None,
        }
    }

    /// Whether the page on screen offers to start the server.
    #[cfg(any(windows, test))]
    pub(crate) fn can_start(self) -> bool {
        matches!(self, Self::Stopped | Self::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_server_is_started_once_and_times_out() {
        let start = Instant::now();
        let mut state = State::Unknown;
        assert_eq!(state.probe(false, start), Some(Step::Start));
        state = State::Starting { since: start };
        assert_eq!(state.probe(false, start + START_TIMEOUT / 2), None);
        assert_eq!(
            state.probe(false, start + START_TIMEOUT),
            Some(Step::ShowTimeout)
        );
        assert!(state.can_start());
        // It may still come up late.
        assert_eq!(state.probe(true, start), Some(Step::ShowPages));
    }

    #[test]
    fn a_stopped_server_is_not_restarted_and_its_return_reloads_the_pages() {
        let now = Instant::now();
        let mut state = State::Unknown;
        assert_eq!(state.probe(true, now), Some(Step::ShowPages));
        assert_eq!(state.probe(false, now), None);
        assert_eq!(state.probe(true, now), None);
        assert_eq!(state.probe(false, now), None);
        assert_eq!(state.probe(false, now), Some(Step::ShowStopped));
        assert_eq!(state.probe(false, now + START_TIMEOUT), None);
        assert_eq!(state.probe(true, now), Some(Step::ShowPages));
    }
}
