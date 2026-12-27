//! Without a window of our own: start the server if needed, then open the pages in the browser.

use std::thread;
use std::time::Instant;

use crate::monitor::{START_TIMEOUT, State, Step};
use crate::server::{self, Paths};

const PROBE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// The error says why nothing appeared.
pub(crate) fn run(paths: &Paths) -> Result<(), String> {
    let mut state = State::Unknown;
    let mut launched = None;
    loop {
        match state.probe(server::reachable(), Instant::now()) {
            Some(Step::ShowPages) => break,
            Some(Step::Start) => match server::start(paths) {
                Ok(server) => {
                    launched = Some(server);
                    state = State::Starting {
                        since: Instant::now(),
                    };
                }
                Err(error) => return Err(error.to_string()),
            },
            Some(Step::ShowTimeout | Step::ShowStopped) | None => {}
        }
        if let Some(server) = &mut launched {
            let ended = server.exit_reason();
            if ended.is_some() || state == State::Failed {
                let reason = ended.unwrap_or_else(|| {
                    format!("no answer within {} seconds", START_TIMEOUT.as_secs())
                });
                return Err(format!(
                    "the server did not start ({reason}); see {}",
                    server.log
                ));
            }
        }
        thread::sleep(PROBE_INTERVAL);
    }
    let url = server::admin_url();
    server::open(&url).map_err(|error| format!("cannot open a browser ({error}); open {url}"))
}
