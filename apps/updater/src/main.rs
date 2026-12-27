//! `sanctuary-updater`, the Windows service that installs one update and ends. An update at night
//! has nobody to answer Windows' question for administrator rights, and Sanctuary's own account
//! must not be able to write its program folder.
//!
//! Everything in Sanctuary's state folder is written by an account that faces the Internet, so it
//! is treated as hostile here: see `run`.

#![windows_subsystem = "windows"]

#[cfg(any(windows, test))]
mod files;
#[cfg(any(windows, test))]
mod run;
#[cfg(windows)]
mod windows;

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    windows::main()
}

/// On Linux the administrator installs updates, so there is nothing to do.
#[cfg(not(windows))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
