//! Finding, starting and watching the server.

#[cfg(windows)]
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
#[cfg(windows)]
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use realm_config::{AdminConfig, CONFIG_FILE_NAME, ConfigSource, HealthConfig, RealmConfig};
use realm_platform::paths::{self, Dirs, Os};
use realm_platform::process::isolate_from_console;
#[cfg(windows)]
use realm_platform::service::{SERVICE_NAME, START_ARGUMENT};

#[cfg(windows)]
use crate::closing::StopAnswer;

const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const SERVER_PROGRAM: &str = "sanctuary-server";
const MAX_REASON_BYTES: usize = 1000;
/// The server records a request to stop in its database before it answers.
#[cfg(windows)]
const STOP_ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// Far above the first line of an HTTP answer.
#[cfg(windows)]
const MAX_STATUS_LINE_BYTES: u64 = 64;

/// `[admin] bind` and `[health] bind`, read once from where the server reads them.
static ADDRESSES: LazyLock<(AdminConfig, HealthConfig)> = LazyLock::new(|| {
    let source = ConfigSource::explicit(None).unwrap_or_else(|| {
        let folder = system_dirs().map(|dirs| dirs.config).unwrap_or_default();
        ConfigSource::Default(folder.join(CONFIG_FILE_NAME))
    });
    // A file this program cannot use stops the server too, and that is where it gets reported.
    RealmConfig::load(source).map_or_else(
        |_| Default::default(),
        |config| (config.admin, config.health),
    )
});

fn admin_address() -> SocketAddr {
    ADDRESSES.0.bind
}

#[cfg(windows)]
pub(crate) fn health_address() -> SocketAddr {
    ADDRESSES.1.bind
}

pub(crate) fn admin_url() -> String {
    format!("http://{}/", admin_address())
}

pub(crate) fn reachable() -> bool {
    TcpStream::connect_timeout(&admin_address(), PROBE_TIMEOUT).is_ok()
}

/// Asks the admin API to stop Sanctuary, which anyone on this computer may.
#[cfg(windows)]
pub(crate) fn request_stop() -> StopAnswer {
    request_stop_at(admin_address())
}

#[cfg(windows)]
fn request_stop_at(address: SocketAddr) -> StopAnswer {
    let Ok(stream) = TcpStream::connect_timeout(&address, PROBE_TIMEOUT) else {
        return StopAnswer::Unreachable;
    };
    match post_stop(stream, address) {
        Ok(true) => StopAnswer::Accepted,
        Ok(false) => StopAnswer::Failed,
        Err(error) => {
            crate::complain(&format!("cannot ask the server to stop: {error}"));
            StopAnswer::Failed
        }
    }
}

/// Whether the server said yes. One request does not warrant an HTTP client.
#[cfg(windows)]
fn post_stop(mut stream: TcpStream, address: SocketAddr) -> io::Result<bool> {
    stream.set_read_timeout(Some(STOP_ANSWER_TIMEOUT))?;
    let request = format!(
        "POST /api/stop HTTP/1.1\r\nHost: {address}\r\nX-Sanctuary: 1\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;
    let mut status = String::new();
    BufReader::new(stream.take(MAX_STATUS_LINE_BYTES)).read_line(&mut status)?;
    Ok(status.starts_with("HTTP/1.1 200 "))
}

/// Where this program keeps its own files.
#[derive(Debug, Clone)]
pub(crate) struct Paths {
    pub(crate) state: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[error("no folder for Sanctuary's files: the environment variable {0} is not set")]
pub(crate) struct NoStateFolder(&'static str);

impl Paths {
    pub(crate) fn find() -> Result<Self, NoStateFolder> {
        let var = |name| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let state = if cfg!(windows) {
            const LOCAL: &str = "LOCALAPPDATA";
            var(LOCAL)
                .ok_or(NoStateFolder(LOCAL))?
                .join("Sanctuary")
                .join("window")
        } else {
            var("XDG_STATE_HOME")
                .or_else(|| var("HOME").map(|home| home.join(".local/state")))
                .ok_or(NoStateFolder("HOME"))?
                .join("sanctuary")
        };
        Ok(Self { state })
    }

    /// What a server started by this program printed as its last words.
    fn server_errors(&self) -> PathBuf {
        self.state.join("server-error.log")
    }

    /// The folder the server writes its log files to.
    fn server_logs(&self) -> String {
        // On Linux a server we start keeps everything with us: the system's folder is not
        // ours to write.
        let state = if cfg!(windows) {
            system_dirs().map(|dirs| dirs.data)
        } else {
            Some(self.state.clone())
        };
        state.map_or_else(
            || "the logs folder of Sanctuary's data".to_owned(),
            |state| state.join("logs").display().to_string(),
        )
    }
}

fn system_dirs() -> Option<Dirs> {
    paths::resolve(Os::CURRENT, |name| std::env::var_os(name)).ok()
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StartError {
    #[error("{} is missing. Install Sanctuary again.", .0.display())]
    NoProgram(PathBuf),
    #[error("The server's program could not be started: {0}")]
    Spawn(#[from] io::Error),
    #[cfg(windows)]
    #[error("Windows could not start the Sanctuary service (error {0}).")]
    Service(i32),
}

/// A server that was asked to start.
#[derive(Debug)]
pub(crate) struct Launched {
    /// The process and the file of its errors. Absent for the service, which Windows watches.
    process: Option<(Child, PathBuf)>,
    /// Where to read why it failed.
    pub(crate) log: String,
}

impl Launched {
    /// Whether a server process of ours is still there.
    #[cfg(windows)]
    pub(crate) fn running(&mut self) -> bool {
        self.process.is_some() && self.exit_reason().is_none()
    }

    /// Why a server process of ours has already ended.
    pub(crate) fn exit_reason(&mut self) -> Option<String> {
        let (child, errors) = self.process.as_mut()?;
        let status = child.try_wait().ok().flatten()?;
        Some(last_line(errors).unwrap_or_else(|| status.to_string()))
    }
}

pub(crate) fn start(paths: &Paths) -> Result<Launched, StartError> {
    #[cfg(windows)]
    if let Some(launched) = start_service(paths)? {
        return Ok(launched);
    }
    let program = std::env::current_exe()?
        .with_file_name(format!("{SERVER_PROGRAM}{}", std::env::consts::EXE_SUFFIX));
    if !program.is_file() {
        return Err(StartError::NoProgram(program));
    }
    fs::create_dir_all(&paths.state)?;
    let errors = paths.server_errors();
    let mut command = Command::new(program);
    // Standard output repeats the server's own log files.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(&errors)?);
    if !cfg!(windows) {
        command.arg("--state-dir").arg(&paths.state);
    }
    // Its own hidden console, which its children share: no window, and it outlives this program.
    isolate_from_console(&mut command);
    Ok(Launched {
        process: Some((command.spawn()?, errors)),
        log: paths.server_logs(),
    })
}

/// Runs a program of Windows's own without a console window and returns its exit code. Each
/// argument reaches it as it is: no shell reads them.
#[cfg(windows)]
pub(crate) fn run_system32(
    program: &str,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> io::Result<Option<i32>> {
    let mut command = Command::new(system32(program));
    command.args(arguments);
    isolate_from_console(&mut command);
    command.output().map(|output| output.status.code())
}

/// The exit code of `sc.exe`, which is the Windows error.
#[cfg(windows)]
fn sc(arguments: &[&str]) -> io::Result<Option<i32>> {
    run_system32("sc.exe", arguments)
}

#[cfg(windows)]
pub(crate) fn service_installed() -> io::Result<bool> {
    const NOT_INSTALLED: i32 = 1060;
    Ok(sc(&["query", SERVICE_NAME])? != Some(NOT_INSTALLED))
}

/// `None` when the service is not installed.
#[cfg(windows)]
fn start_service(paths: &Paths) -> Result<Option<Launched>, StartError> {
    const ALREADY_RUNNING: i32 = 1056;

    if !service_installed()? {
        return Ok(None);
    }
    match sc(&["start", SERVICE_NAME, START_ARGUMENT])? {
        Some(0 | ALREADY_RUNNING) => {}
        code => return Err(StartError::Service(code.unwrap_or(-1))),
    }
    Ok(Some(Launched {
        process: None,
        log: paths.server_logs(),
    }))
}

/// The end of what a failed program printed, which names the reason.
fn last_line(file: &Path) -> Option<String> {
    let text = fs::read(file).ok()?;
    let tail = &text[text.len().saturating_sub(MAX_REASON_BYTES)..];
    String::from_utf8_lossy(tail)
        .lines()
        .rfind(|line| !line.trim().is_empty())
        .map(str::to_owned)
}

#[cfg(windows)]
fn system32(program: &str) -> PathBuf {
    // A full path: a PATH from a Unix-like shell has other programs of these names.
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(program)
}

/// Opens a web address or a file with whatever the user has chosen for it.
pub(crate) fn open(target: &str) -> io::Result<()> {
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new(system32("rundll32.exe"));
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    #[cfg(not(windows))]
    let mut command = Command::new("xdg-open");
    command.arg(target).spawn().map(drop)
}
