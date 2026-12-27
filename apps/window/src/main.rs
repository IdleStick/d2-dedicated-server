//! The Sanctuary app: one window with the admin pages of the realm. The realm itself runs in
//! `sanctuary-server`, which this starts when it is not there. What closing the window does to it
//! is the user's choice.

#![windows_subsystem = "windows"]

mod browser;
#[cfg(any(windows, test))]
mod closing;
#[cfg(windows)]
mod folders;
mod monitor;
#[cfg(windows)]
mod own;
#[cfg(windows)]
mod pages;
mod server;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod window;

use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let paths = match server::Paths::find() {
        Ok(paths) => paths,
        Err(error) => return complain(&error.to_string()),
    };
    #[cfg(windows)]
    let result = window::run(&paths);
    #[cfg(not(windows))]
    let result = browser::run(&paths);
    result.map_or_else(|problem| complain(&problem), |()| ExitCode::SUCCESS)
}

/// Only seen where there is a terminal or a system journal.
fn complain(problem: &str) -> ExitCode {
    // Nothing is left to tell if even standard error is gone.
    let _ = writeln!(std::io::stderr(), "Sanctuary: {problem}");
    ExitCode::FAILURE
}
