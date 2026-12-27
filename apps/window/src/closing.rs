//! What closing the window does, and how stopping Sanctuary from here proceeds.

use std::time::{Duration, Instant};

use crate::monitor::MISSES_UNTIL_STOPPED;

/// A server ending gives its roles 55 seconds, then stops the database.
pub(crate) const STOP_TIMEOUT: Duration = Duration::from_secs(90);

/// What Sanctuary needs to do with a chosen folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Read,
    /// Read, and also write, rename and delete what is in it.
    Change,
}

impl Access {
    /// As the pages name it (settings.tsx).
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "read" => Some(Self::Read),
            "change" => Some(Self::Change),
            _ => None,
        }
    }
}

/// The person's choice for the close button of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum OnClose {
    #[default]
    Close,
    Stop,
    Tray,
}

impl OnClose {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Stop => "stop",
            Self::Tray => "tray",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        [Self::Close, Self::Stop, Self::Tray]
            .into_iter()
            .find(|choice| choice.name() == name)
    }
}

/// What a page may tell the window, each as one exact text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FromPage {
    /// Open the folder dialog, starting at what the field holds, for a folder that Sanctuary
    /// needs that access to.
    ChooseFolder(Access, String),
    /// Ask where to save the join file with this text. A page's own download does not work in the
    /// window: WebView2 holds back a `.cmd` and wry hides the question about it.
    SaveJoinFile(String),
    Start,
    OnClose(OnClose),
    RetryStop,
    CloseWindow,
}

pub(crate) const START: &str = "start";
pub(crate) const RETRY_STOP: &str = "stop:retry";
pub(crate) const CLOSE_WINDOW: &str = "window:close";
/// The admin pages build this one themselves (settings.tsx).
const ON_CLOSE_PREFIX: &str = "on-close:";
const CHOOSE_FOLDER_PREFIX: &str = "choose-folder:";
/// The admin pages build this one themselves (connect.tsx).
const SAVE_JOIN_FILE_PREFIX: &str = "save-join-file:";

impl FromPage {
    pub(crate) fn parse(message: &str) -> Option<Self> {
        if let Some(name) = message.strip_prefix(ON_CLOSE_PREFIX) {
            return OnClose::from_name(name).map(Self::OnClose);
        }
        if let Some(rest) = message.strip_prefix(CHOOSE_FOLDER_PREFIX) {
            // A path holds colons of its own: only the first one ends the access.
            let (access, start) = rest.split_once(':')?;
            return Access::from_name(access)
                .map(|access| Self::ChooseFolder(access, start.to_owned()));
        }
        if let Some(content) = message.strip_prefix(SAVE_JOIN_FILE_PREFIX) {
            return Some(Self::SaveJoinFile(content.to_owned()));
        }
        match message {
            START => Some(Self::Start),
            RETRY_STOP => Some(Self::RetryStop),
            CLOSE_WINDOW => Some(Self::CloseWindow),
            _ => None,
        }
    }
}

/// How the admin API took the request to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopAnswer {
    Accepted,
    Failed,
    /// Nothing answers there: not running, or not listening yet.
    Unreachable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closing {
    Exit,
    Hide,
    Stop,
}

/// The close button. Once a stop is under way or has failed, it ends the window only.
pub(crate) fn close_button(choice: OnClose, stopping: bool) -> Closing {
    if stopping {
        return Closing::Exit;
    }
    match choice {
        OnClose::Close => Closing::Exit,
        OnClose::Stop => Closing::Stop,
        OnClose::Tray => Closing::Hide,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stopping {
    /// The admin API is being asked.
    Asking {
        since: Instant,
    },
    /// A server is still starting and cannot be asked yet.
    Waiting {
        since: Instant,
    },
    /// Accepted: characters are being saved until the server no longer answers.
    Going {
        since: Instant,
        misses: u32,
    },
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopStep {
    Ask,
    ShowStopping,
    /// Nothing is left running: the window can go.
    End,
    ShowFailure(Failure),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    Failed,
    TooSlow,
}

impl Stopping {
    pub(crate) fn begin(now: Instant) -> (Self, StopStep) {
        (Self::Asking { since: now }, StopStep::Ask)
    }

    /// `starting` is whether a server may still come up.
    pub(crate) fn answered(
        &mut self,
        answer: StopAnswer,
        starting: bool,
        now: Instant,
    ) -> Option<StopStep> {
        let Self::Asking { since } = *self else {
            return None;
        };
        match answer {
            StopAnswer::Accepted => Some(self.going(now)),
            StopAnswer::Failed => Some(self.failed(Failure::Failed)),
            StopAnswer::Unreachable if starting => {
                *self = Self::Waiting { since };
                None
            }
            StopAnswer::Unreachable => Some(StopStep::End),
        }
    }

    pub(crate) fn probe(&mut self, up: bool, now: Instant) -> Option<StopStep> {
        let (Self::Asking { since } | Self::Waiting { since } | Self::Going { since, .. }) = *self
        else {
            return None;
        };
        if let Self::Going { misses, .. } = self {
            *misses = if up { 0 } else { *misses + 1 };
            if *misses >= MISSES_UNTIL_STOPPED {
                return Some(StopStep::End);
            }
        }
        if now.duration_since(since) >= STOP_TIMEOUT {
            return Some(self.failed(Failure::TooSlow));
        }
        if matches!(self, Self::Waiting { .. }) {
            *self = Self::Asking { since };
            return Some(StopStep::Ask);
        }
        None
    }

    fn going(&mut self, now: Instant) -> StopStep {
        *self = Self::Going {
            since: now,
            misses: 0,
        };
        StopStep::ShowStopping
    }

    fn failed(&mut self, failure: Failure) -> StopStep {
        *self = Self::Failed;
        StopStep::ShowFailure(failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_close_button_follows_the_choice_until_a_stop_is_under_way() {
        assert_eq!(close_button(OnClose::default(), false), Closing::Exit);
        assert_eq!(close_button(OnClose::Tray, false), Closing::Hide);
        assert_eq!(close_button(OnClose::Stop, false), Closing::Stop);
        assert_eq!(close_button(OnClose::Stop, true), Closing::Exit);
        assert_eq!(close_button(OnClose::Tray, true), Closing::Exit);
    }

    #[test]
    fn only_exact_messages_are_taken() {
        assert_eq!(
            FromPage::parse("on-close:tray"),
            Some(FromPage::OnClose(OnClose::Tray))
        );
        assert_eq!(
            FromPage::parse(r"choose-folder:read:D:\Diablo II"),
            Some(FromPage::ChooseFolder(
                Access::Read,
                r"D:\Diablo II".to_owned()
            ))
        );
        assert_eq!(
            FromPage::parse("choose-folder:change:"),
            Some(FromPage::ChooseFolder(Access::Change, String::new()))
        );
        for message in [
            "",
            "choose-folder",
            r"choose-folder:D:\Diablo II",
            "choose-folder:full:",
            "Start",
            "start ",
            "on-close:",
            "on-close:tray\n",
            "on-close:exit",
        ] {
            assert_eq!(FromPage::parse(message), None, "{message:?}");
        }
    }

    #[test]
    fn a_failed_request_stays_open_and_an_accepted_stop_waits_until_the_server_is_gone() {
        let now = Instant::now();
        let (mut stopping, step) = Stopping::begin(now);
        assert_eq!(step, StopStep::Ask);
        assert_eq!(
            stopping.answered(StopAnswer::Failed, false, now),
            Some(StopStep::ShowFailure(Failure::Failed))
        );
        assert_eq!(stopping.probe(false, now), None);

        let (mut stopping, _) = Stopping::begin(now);
        stopping.answered(StopAnswer::Accepted, false, now);
        assert_eq!(stopping.probe(false, now), None);
        assert_eq!(stopping.probe(true, now), None);
        assert_eq!(stopping.probe(false, now), None);
        assert_eq!(stopping.probe(false, now), Some(StopStep::End));
    }

    #[test]
    fn a_server_that_will_not_go_is_reported() {
        let now = Instant::now();
        let (mut stopping, _) = Stopping::begin(now);
        stopping.answered(StopAnswer::Accepted, false, now);
        assert_eq!(
            stopping.probe(true, now + STOP_TIMEOUT),
            Some(StopStep::ShowFailure(Failure::TooSlow))
        );
    }

    #[test]
    fn a_starting_server_is_waited_for_and_then_stopped() {
        let now = Instant::now();
        let (mut stopping, _) = Stopping::begin(now);
        assert_eq!(stopping.answered(StopAnswer::Unreachable, true, now), None);
        assert_eq!(stopping.probe(false, now), Some(StopStep::Ask));
    }

    #[test]
    fn with_nothing_running_the_window_just_goes() {
        let now = Instant::now();
        let (mut stopping, _) = Stopping::begin(now);
        assert_eq!(
            stopping.answered(StopAnswer::Unreachable, false, now),
            Some(StopStep::End)
        );
    }
}
