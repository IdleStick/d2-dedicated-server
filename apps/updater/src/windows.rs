//! The service, and the [`Machine`] it runs on.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use realm_config::{CONFIG_FILE_NAME, ConfigSource, HealthConfig, RealmConfig};
use realm_platform::paths::{self, Os};
use realm_platform::process::ManagedProcess;
use realm_platform::service::{SERVICE_NAME, START_ARGUMENT};
use realm_update::{
    HELPER_SERVICE, Version, built_in_key, current_version, download_dir, helper_dir,
    running_version,
};
use windows_service::service::{
    Service, ServiceAccess, ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState,
    ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use crate::run::{InstallEnd, Machine, Update};

const LOG_FILE: &str = "updater.log";
/// A log past this size is begun anew.
const MAX_LOG_BYTES: u64 = 1024 * 1024;
const INSTALL_LIMIT: Duration = Duration::from_secs(15 * 60);
/// Longer than the time the server is given for its final saves (PreshutdownMs of the installer).
const STOP_LIMIT: Duration = Duration::from_secs(3 * 60);
/// A new version may have to change a large database before it answers.
const START_LIMIT: Duration = Duration::from_secs(5 * 60);
/// A version that dies right after its first answer does not work.
const SETTLE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_secs(1);

#[derive(Debug, thiserror::Error)]
enum HelperError {
    #[error("cannot find the program's folder or the data folder: {0}")]
    Folders(String),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Update(#[from] realm_update::UpdateError),
}

pub(crate) fn main() -> ExitCode {
    let ran = realm_service_entry::run(HELPER_SERVICE, |_| serve());
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Only a start by hand has somebody to read this.
            let _ = writeln!(io::stderr(), "{HELPER_SERVICE} runs as a service: {error}");
            ExitCode::FAILURE
        }
    }
}

fn serve() {
    // A stop is not accepted: half an installation is worse than a late shutdown.
    let registered = service_control_handler::register(HELPER_SERVICE, |control| match control {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    });
    let Ok(status) = registered else {
        return;
    };
    let report = |current_state, exit_code| {
        let set = status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code,
            checkpoint: 0,
            wait_hint: Duration::ZERO,
            process_id: None,
        });
        if let Err(error) = set {
            tracing::warn!(%error, "cannot tell Windows the state");
        }
    };
    report(ServiceState::Running, ServiceExitCode::NO_ERROR);
    let code = match update() {
        Ok(()) => ServiceExitCode::NO_ERROR,
        Err(error) => {
            tracing::error!(%error, "the update could not be run");
            ServiceExitCode::ServiceSpecific(1)
        }
    };
    report(ServiceState::Stopped, code);
}

fn update() -> Result<(), HelperError> {
    let program = std::env::current_exe()?
        .parent()
        .map(Path::to_owned)
        .ok_or_else(|| HelperError::Folders("the program has no folder".to_owned()))?;
    log_to(&helper_dir(&program))?;
    let dirs = paths::resolve(Os::CURRENT, |name| std::env::var_os(name))
        .map_err(|error| HelperError::Folders(error.to_string()))?;
    let download = download_dir(&dirs.data);
    let mut machine = Windows {
        health: health_address(&dirs.config),
    };
    Update {
        program: &program,
        download: &download,
        current: current_version()?,
        key: built_in_key(),
    }
    .run(&mut machine)?;
    Ok(())
}

fn log_to(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let path = folder.join(LOG_FILE);
    let too_large = fs::metadata(&path).is_ok_and(|log| log.len() > MAX_LOG_BYTES);
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .append(!too_large)
        .truncate(too_large)
        .open(path)?;
    // Fails only when a log is set up already.
    let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(Mutex::new(file))
        .try_init();
    Ok(())
}

/// `[health] bind` as the server reads it. A file that cannot be used stops the server too.
fn health_address(config_dir: &Path) -> SocketAddr {
    let source = ConfigSource::Default(config_dir.join(CONFIG_FILE_NAME));
    RealmConfig::load(source).map_or_else(
        |error| {
            tracing::warn!(%error, "cannot read the settings, assuming the usual health address");
            HealthConfig::default().bind
        },
        |config| config.health.bind,
    )
}

struct Windows {
    health: SocketAddr,
}

fn server_service() -> windows_service::Result<Service> {
    ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP,
    )
}

fn start_service() -> windows_service::Result<()> {
    let service = server_service()?;
    if service.query_status()?.current_state == ServiceState::Stopped {
        service.start(&[OsString::from(START_ARGUMENT)])?;
    }
    Ok(())
}

fn stop_service() -> windows_service::Result<()> {
    let service = server_service()?;
    let asked_at = Instant::now();
    if service.query_status()?.current_state != ServiceState::Stopped {
        service.stop()?;
    }
    while service.query_status()?.current_state != ServiceState::Stopped {
        if asked_at.elapsed() > STOP_LIMIT {
            return Err(windows_service::Error::Winapi(
                io::ErrorKind::TimedOut.into(),
            ));
        }
        thread::sleep(POLL);
    }
    Ok(())
}

async fn run_installer(installer: &Path, log: &Path) -> InstallEnd {
    let mut log_argument = OsString::from("/LOG=");
    log_argument.push(log);
    let arguments = [
        OsString::from("/VERYSILENT"),
        OsString::from("/SUPPRESSMSGBOXES"),
        OsString::from("/NORESTART"),
        log_argument,
    ];
    let folder: PathBuf = installer.parent().map(Path::to_owned).unwrap_or_default();
    // Dropping it ends the installer and whatever it started.
    let mut process = match ManagedProcess::spawn(installer, arguments, &folder) {
        Ok(process) => process,
        Err(error) => {
            tracing::error!(%error, "cannot start the installer");
            return InstallEnd::NotStarted;
        }
    };
    match tokio::time::timeout(INSTALL_LIMIT, process.wait()).await {
        Ok(Ok(status)) if status.success() => InstallEnd::Succeeded,
        Ok(Ok(status)) => {
            tracing::error!(%status, "the installer failed");
            InstallEnd::Failed
        }
        Ok(Err(error)) => {
            tracing::error!(%error, "cannot wait for the installer");
            InstallEnd::Failed
        }
        Err(_elapsed) => InstallEnd::TimedOut,
    }
}

impl Machine for Windows {
    fn install(&mut self, installer: &Path, log: &Path) -> InstallEnd {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match runtime {
            Ok(runtime) => runtime.block_on(run_installer(installer, log)),
            Err(error) => {
                tracing::error!(%error, "cannot start the installer");
                InstallEnd::NotStarted
            }
        }
    }

    fn start_server(&mut self) -> io::Result<()> {
        start_service().map_err(io::Error::other)
    }

    fn stop_server(&mut self) -> io::Result<()> {
        stop_service().map_err(io::Error::other)
    }

    fn server_version(&mut self) -> Option<Version> {
        running_version(self.health)
    }

    fn wait_for_server(&mut self, version: &Version) -> bool {
        let began = Instant::now();
        let mut answering_since = None;
        while began.elapsed() < START_LIMIT {
            if running_version(self.health).as_ref() == Some(version) {
                if answering_since.get_or_insert_with(Instant::now).elapsed() >= SETTLE {
                    return true;
                }
            } else {
                answering_since = None;
            }
            thread::sleep(POLL);
        }
        false
    }

    fn free_space(&mut self, folder: &Path) -> io::Result<u64> {
        realm_platform::disk::free_space(folder)
            .ok_or_else(|| io::Error::other("the disk of the program folder is not listed"))
    }
}
