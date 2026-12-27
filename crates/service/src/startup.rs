//! Whether Sanctuary's Windows service starts with the computer. Elsewhere, and in a server that
//! is not that service, there is nothing to set.

use std::io;
use std::path::Path;

/// Its presence in the state folder switches "Start with Windows" off. The installer
/// (packaging/windows/sanctuary.iss) writes it under the same name.
const START_BY_HAND_FILE: &str = "start-by-hand";

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error("this server does not run as a Windows service")]
    Unsupported,
    #[cfg(windows)]
    #[error("cannot ask Windows about the service: {0}")]
    Query(#[from] windows_service::Error),
    #[error("cannot read or change the {START_BY_HAND_FILE} file: {0}")]
    Marker(#[from] io::Error),
}

/// Whether the service is to run only when someone starts it.
pub fn starts_by_hand(state_dir: &Path) -> io::Result<bool> {
    state_dir.join(START_BY_HAND_FILE).try_exists()
}

fn set_starts_by_hand(state_dir: &Path, by_hand: bool) -> io::Result<()> {
    let marker = state_dir.join(START_BY_HAND_FILE);
    if by_hand {
        return std::fs::File::create(marker).map(drop);
    }
    match std::fs::remove_file(marker) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// `None` where it cannot be chosen.
pub fn start_with_computer(state_dir: &Path) -> Result<Option<bool>, StartupError> {
    if !is_own_service()? {
        return Ok(None);
    }
    Ok(Some(!starts_by_hand(state_dir)?))
}

pub fn set_start_with_computer(state_dir: &Path, enabled: bool) -> Result<(), StartupError> {
    if !is_own_service()? {
        return Err(StartupError::Unsupported);
    }
    Ok(set_starts_by_hand(state_dir, !enabled)?)
}

/// Whether this very process is what the installed service runs.
#[cfg(windows)]
fn is_own_service() -> Result<bool, StartupError> {
    use realm_platform::service::SERVICE_NAME;
    use windows_service::service::ServiceAccess;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    const NO_SUCH_SERVICE: i32 = 1060;

    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
        Ok(service) => service,
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(NO_SUCH_SERVICE) =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error.into()),
    };
    Ok(service.query_status()?.process_id == Some(std::process::id()))
}

#[cfg(not(windows))]
fn is_own_service() -> Result<bool, StartupError> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_is_the_switch() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!starts_by_hand(folder.path()).unwrap());
        set_starts_by_hand(folder.path(), true).unwrap();
        assert!(starts_by_hand(folder.path()).unwrap());
        set_starts_by_hand(folder.path(), false).unwrap();
        set_starts_by_hand(folder.path(), false).unwrap();
        assert!(!starts_by_hand(folder.path()).unwrap());
    }
}
