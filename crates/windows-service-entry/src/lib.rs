//! The function the Windows service manager calls when it starts the service. It is a crate of
//! its own because the macro that writes that function needs `unsafe`, which the rest of the
//! workspace forbids.

#![cfg(windows)]

use std::ffi::OsString;
use std::sync::{Mutex, PoisonError};

type Body = Box<dyn FnOnce(Vec<OsString>) + Send>;

/// Windows calls a plain function, so what it has to do waits here.
static BODY: Mutex<Option<Body>> = Mutex::new(None);

/// Hands this thread to the service manager, which runs `body` as the service `name` on a thread
/// of its own, with the arguments the service was started with: its name first, then whatever
/// the one who started it passed. Returns when the service has stopped, and fails at once in a process that the
/// service manager did not start.
pub fn run(
    name: &str,
    body: impl FnOnce(Vec<OsString>) + Send + 'static,
) -> windows_service::Result<()> {
    *BODY.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(body));
    entry::dispatch(name)
}

fn service_main(arguments: Vec<OsString>) {
    let body = BODY.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(body) = body {
        body(arguments);
    }
}

// The macro turns the raw argument list that Windows passes into the one `service_main` takes.
#[allow(unsafe_code)]
mod entry {
    use windows_service::{define_windows_service, service_dispatcher};

    use super::service_main;

    define_windows_service!(ffi_service_main, service_main);

    pub(super) fn dispatch(name: &str) -> windows_service::Result<()> {
        service_dispatcher::start(name, ffi_service_main)
    }
}
