//! The server as a Windows service: stopping the service or shutting Windows down ends it as
//! Ctrl+C would, with time for the final saves.

use std::ffi::OsString;
use std::pin::pin;
use std::time::Duration;

use realm_platform::service::{SERVICE_NAME, START_ARGUMENT};
use realm_service::starts_by_hand;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{
    self, ServiceControlHandlerResult, ServiceStatusHandle,
};

use crate::args::Options;
use crate::{MainError, report, server};

/// How often a stop that takes long says that it is still going.
const CHECKPOINT_EVERY: Duration = Duration::from_secs(5);
/// Past this without a further checkpoint, Windows takes the service for hung.
const WAIT_HINT: Duration = Duration::from_secs(30);
/// Any failure: it makes the service manager run its recovery actions.
const FAILED: ServiceExitCode = ServiceExitCode::ServiceSpecific(1);

pub(crate) fn run(options: Options) -> windows_service::Result<()> {
    realm_service_entry::run(SERVICE_NAME, move |arguments| {
        if let Err(error) = serve(options, &arguments) {
            report(error.as_ref());
        }
    })
}

fn serve(options: Options, arguments: &[OsString]) -> Result<(), MainError> {
    let stop = CancellationToken::new();
    let asked = stop.clone();
    let status = service_control_handler::register(SERVICE_NAME, move |control| match control {
        // Preshutdown, unlike shutdown, waits long enough for a database to close.
        ServiceControl::Stop | ServiceControl::Preshutdown => {
            asked.cancel();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    if started_by_windows(arguments) && switched_off(&options) {
        set(&status, ServiceState::Stopped, ServiceExitCode::NO_ERROR, 0)?;
        return Ok(());
    }
    // Running at once: the first start creates a database, which outlasts the start time limit.
    set(&status, ServiceState::Running, ServiceExitCode::NO_ERROR, 0)?;
    let ended = Runtime::new()
        .map_err(MainError::from)
        .and_then(|runtime| runtime.block_on(serve_until(options, stop, &status)));
    let code = match ended {
        Ok(()) => ServiceExitCode::NO_ERROR,
        Err(_) => FAILED,
    };
    // Logged first: the process may be gone as soon as Windows learns that the service stopped.
    if let Err(error) = &ended {
        report(error.as_ref());
    }
    set(&status, ServiceState::Stopped, code, 0)?;
    Ok(())
}

fn started_by_windows(arguments: &[OsString]) -> bool {
    !arguments.iter().skip(1).any(|arg| arg == START_ARGUMENT)
}

/// "Start with Windows" is off.
fn switched_off(options: &Options) -> bool {
    // A state folder that cannot be found or read fails the start, which then says why.
    server::state_dir(options.state_dir.as_deref())
        .is_ok_and(|folder| starts_by_hand(&folder).unwrap_or(false))
}

async fn serve_until(
    options: Options,
    stop: CancellationToken,
    status: &ServiceStatusHandle,
) -> Result<(), MainError> {
    let mut server = pin!(server::run(options, stop.clone().cancelled_owned()));
    tokio::select! {
        ended = &mut server => return Ok(ended?),
        () = stop.cancelled() => {}
    }
    let mut checkpoint = 0;
    loop {
        checkpoint += 1;
        let pending = ServiceState::StopPending;
        if let Err(error) = set(status, pending, ServiceExitCode::NO_ERROR, checkpoint) {
            tracing::warn!(%error, "cannot tell Windows that the stop is under way");
        }
        if let Ok(ended) = tokio::time::timeout(CHECKPOINT_EVERY, &mut server).await {
            return Ok(ended?);
        }
    }
}

fn set(
    status: &ServiceStatusHandle,
    current_state: ServiceState,
    exit_code: ServiceExitCode,
    checkpoint: u32,
) -> windows_service::Result<()> {
    let (controls_accepted, wait_hint) = match current_state {
        ServiceState::Running => (
            ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN,
            Duration::ZERO,
        ),
        ServiceState::StopPending => (ServiceControlAccept::empty(), WAIT_HINT),
        _ => (ServiceControlAccept::empty(), Duration::ZERO),
    };
    status.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state,
        controls_accepted,
        exit_code,
        checkpoint,
        wait_hint,
        process_id: None,
    })
}
