//! Sanctuary's server: one program that runs every role of the realm and its database.

mod args;
mod server;
#[cfg(windows)]
mod service;

use std::error::Error;
use std::io::{self, Write};
use std::process::ExitCode;

use realm_platform::shutdown::shutdown_signal;
use realm_service::with_causes;
use tokio::runtime::Runtime;

use crate::args::{Command, Options};

type MainError = Box<dyn Error + Send + Sync>;

fn main() -> ExitCode {
    match try_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let line = report(error.as_ref());
            // Nothing is left to report to if stderr itself fails.
            let _ = writeln!(io::stderr(), "sanctuary-server: {line}");
            ExitCode::FAILURE
        }
    }
}

/// Logs why the server ended, and returns the line. Without logging yet, it goes nowhere.
fn report(error: &(dyn Error + 'static)) -> String {
    let line = with_causes(error).replace('\n', " ");
    tracing::error!(error = %line, "stopped with an error");
    line
}

fn try_main() -> Result<(), MainError> {
    match args::parse(std::env::args_os().skip(1))? {
        Command::Help => writeln!(io::stdout(), "{}", args::USAGE)?,
        Command::Run(options) => Runtime::new()?.block_on(run(options))?,
        Command::Service(options) => serve_windows(options)?,
    }
    Ok(())
}

async fn run(options: Options) -> Result<(), MainError> {
    // Registered before the start, so that a request during it is not lost.
    server::run(options, shutdown_signal()?).await?;
    Ok(())
}

#[cfg(windows)]
fn serve_windows(options: Options) -> Result<(), MainError> {
    Ok(service::run(options)?)
}

#[cfg(not(windows))]
fn serve_windows(_options: Options) -> Result<(), MainError> {
    Err("`service` is for Windows; on Linux systemd runs `sanctuary-server run`".into())
}
