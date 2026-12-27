//! The window's own pages, for when the server's cannot be shown.

use crate::closing::{CLOSE_WINDOW, Failure, RETRY_STOP, START, STOP_TIMEOUT};

pub(crate) const TITLE: &str = "Sanctuary";

#[derive(Debug, Clone, Copy)]
pub(crate) enum Page<'a> {
    Starting,
    Stopped,
    /// The server is away while an installer replaces the programs.
    Updating,
    Failed {
        reason: &'a str,
        log: Option<&'a str>,
    },
    Stopping,
    StillRunning(Failure),
    /// Shown in the user's browser, so without a button.
    Problem(&'a str),
}

pub(crate) fn page(shown: Page<'_>) -> String {
    let button = |message, label| {
        format!("<button onclick=\"window.ipc.postMessage('{message}')\">{label}</button> ")
    };
    let (heading, body) = match shown {
        Page::Starting => ("Starting Sanctuary...", String::new()),
        Page::Stopped => ("Sanctuary is stopped", button(START, "Start")),
        // No button: a server started now would hold the files that are being replaced.
        Page::Updating => (
            "Sanctuary is being updated",
            "<p>This window carries on by itself. If nothing happens for a long time, close it \
             and open Sanctuary again.</p>"
                .to_owned(),
        ),
        Page::Failed { reason, log } => {
            let log = log.map_or_else(String::new, |log| {
                format!("<p>The log is here: {}</p>", escape(log))
            });
            let again = button(START, "Try again");
            let body = format!("<p>{}</p>{log}{again}", escape(reason));
            ("Sanctuary did not start", body)
        }
        Page::Stopping => (
            "Stopping Sanctuary...",
            "<p>Characters are being saved. This window closes by itself.</p>".to_owned(),
        ),
        Page::StillRunning(failure) => {
            let reason = match failure {
                Failure::Failed => "Asking it to stop did not work.".to_owned(),
                Failure::TooSlow => {
                    format!("It was not down after {} seconds.", STOP_TIMEOUT.as_secs())
                }
            };
            let again = button(RETRY_STOP, "Try again");
            let leave = button(CLOSE_WINDOW, "Close only the window");
            (
                "Sanctuary is still running",
                format!("<p>{reason}</p>{again}{leave}"),
            )
        }
        Page::Problem(problem) => (
            "Sanctuary did not start",
            format!("<p>{}</p>", escape(problem)),
        ),
    };
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{TITLE}</title><style>\
         body{{background:#1c161e;color:#eee;font:16px system-ui,sans-serif;display:flex;\
         flex-direction:column;align-items:center;justify-content:center;min-height:90vh;\
         margin:0 2em;text-align:center}}h1{{color:#d6a848}}\
         button{{font:inherit;padding:.5em 2em;margin-top:1em;background:#d6a848;border:0;\
         border-radius:4px;cursor:pointer}}</style><h1>{heading}</h1>{body}"
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_are_shown_as_text() {
        assert!(!page(Page::Problem("<script>")).contains("<script>"));
    }
}
