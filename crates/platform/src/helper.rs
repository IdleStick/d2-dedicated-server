//! Asking the Windows service manager to run the update helper. The installer gives Sanctuary's
//! account the right to start that service and to ask how it is, and nothing else.

#[derive(Debug, thiserror::Error)]
pub enum HelperError {
    #[error("this system has no update helper")]
    Unsupported,
    #[error("the update helper is not installed")]
    NotInstalled,
    #[cfg(windows)]
    #[error("cannot ask Windows about the update helper: {0}")]
    Windows(#[from] windows_service::Error),
}

#[cfg(windows)]
pub fn start(service: &str) -> Result<(), HelperError> {
    use windows_service::service::ServiceAccess;

    const ALREADY_RUNNING: i32 = 1056;

    match open(service, ServiceAccess::START)?.start::<&str>(&[]) {
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(ALREADY_RUNNING) =>
        {
            Ok(())
        }
        started => Ok(started?),
    }
}

/// Whether the helper has not ended yet.
#[cfg(windows)]
pub fn running(service: &str) -> Result<bool, HelperError> {
    use windows_service::service::{ServiceAccess, ServiceState};

    let status = open(service, ServiceAccess::QUERY_STATUS)?.query_status()?;
    Ok(status.current_state != ServiceState::Stopped)
}

#[cfg(windows)]
fn open(
    service: &str,
    access: windows_service::service::ServiceAccess,
) -> Result<windows_service::service::Service, HelperError> {
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    const NO_SUCH_SERVICE: i32 = 1060;

    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(service, access) {
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(NO_SUCH_SERVICE) =>
        {
            Err(HelperError::NotInstalled)
        }
        opened => Ok(opened?),
    }
}

#[cfg(not(windows))]
pub fn start(_service: &str) -> Result<(), HelperError> {
    Err(HelperError::Unsupported)
}

#[cfg(not(windows))]
pub fn running(_service: &str) -> Result<bool, HelperError> {
    Err(HelperError::Unsupported)
}
