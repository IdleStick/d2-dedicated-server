//! Supervision of one worker child process.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

/// Keeps a child out of reach of Ctrl+C and the like, so that it stops when this program says
/// so and not at the same moment as this program.
pub fn isolate_from_console(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        // A console of its own, without a window: neither Ctrl+C nor closing ours reaches it.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        command.process_group(0);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("cannot start {program}: {source}")]
    Spawn { program: String, source: io::Error },
    #[error("cannot wait for the child process: {0}")]
    Wait(io::Error),
    #[error("cannot kill the child process: {0}")]
    Kill(io::Error),
    #[cfg(windows)]
    #[error("cannot tie the child process to this one: {0}")]
    Job(#[from] win32job::JobError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    Exited(ExitStatus),
    Killed,
}

#[derive(Debug)]
pub struct ManagedProcess {
    child: Child,
    // Held apart from `child` because `Child::wait` closes a stdin it still owns, which would
    // ask the process to exit.
    stdin: Option<ChildStdin>,
    // Never read: Windows ends the child when this handle closes, which it also does for a
    // program that is ended without a chance to clean up.
    #[cfg(windows)]
    _job: win32job::Job,
}

impl ManagedProcess {
    pub fn spawn<A: AsRef<OsStr>>(
        program: impl AsRef<OsStr>,
        args: impl IntoIterator<Item = A>,
        cwd: &Path,
    ) -> Result<Self, ProcessError> {
        // Passed on explicitly: a child with a console of its own would not find ours.
        Self::start(program.as_ref(), args, &[], cwd, Stdio::inherit)
    }

    /// Like [`Self::spawn`], with the child's output piped to the caller, which must read both
    /// pipes or the child blocks.
    pub fn spawn_captured<A: AsRef<OsStr>>(
        program: impl AsRef<OsStr>,
        args: impl IntoIterator<Item = A>,
        cwd: &Path,
    ) -> Result<(Self, ChildStdout, ChildStderr), ProcessError> {
        let program = program.as_ref();
        let mut process = Self::start(program, args, &[], cwd, Stdio::piped)?;
        let pipes = (process.child.stdout.take(), process.child.stderr.take());
        let (Some(stdout), Some(stderr)) = pipes else {
            return Err(ProcessError::Spawn {
                program: program.to_string_lossy().into_owned(),
                source: io::ErrorKind::BrokenPipe.into(),
            });
        };
        Ok((process, stdout, stderr))
    }

    fn start<A: AsRef<OsStr>>(
        program: &OsStr,
        args: impl IntoIterator<Item = A>,
        env: &[(&str, &str)],
        cwd: &Path,
        output: fn() -> Stdio,
    ) -> Result<Self, ProcessError> {
        let mut command = Command::new(program);
        isolate_from_console(command.as_std_mut());
        let mut child = command
            .stdout(output())
            .stderr(output())
            .args(args)
            .envs(env.iter().copied())
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| ProcessError::Spawn {
                program: program.to_string_lossy().into_owned(),
                source,
            })?;
        // On Linux systemd ends what is left of the service (`KillMode=mixed` in its unit).
        #[cfg(windows)]
        let job = kill_on_close(&child)?;
        let stdin = child.stdin.take();
        Ok(Self {
            child,
            stdin,
            #[cfg(windows)]
            _job: job,
        })
    }

    /// `None` once the exit status has been collected.
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// Waits for the process to exit by itself; its stdin stays open.
    pub async fn wait(&mut self) -> Result<ExitStatus, ProcessError> {
        self.child.wait().await.map_err(ProcessError::Wait)
    }

    /// Asks the process to exit by closing its stdin, the one signal that works on both Windows
    /// and Linux, and kills it if it is still running after `grace`.
    pub async fn stop(mut self, grace: Duration) -> Result<StopOutcome, ProcessError> {
        drop(self.stdin.take());
        match tokio::time::timeout(grace, self.child.wait()).await {
            Ok(status) => status.map(StopOutcome::Exited).map_err(ProcessError::Wait),
            Err(_elapsed) => {
                self.child.kill().await.map_err(ProcessError::Kill)?;
                Ok(StopOutcome::Killed)
            }
        }
    }
}

/// A job object that ends `child` when the last handle to it closes.
#[cfg(windows)]
fn kill_on_close(child: &Child) -> Result<win32job::Job, ProcessError> {
    let mut limits = win32job::ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&limits)?;
    // No handle means it has already exited: there is nothing to tie.
    if let Some(handle) = child.raw_handle() {
        job.assign_process(handle as isize)?;
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    const HELPER: &str = "process::tests::child_helper";
    const EXIT_ON_EOF: &str = "helper-exits-on-eof";
    const IGNORE_STDIN: &str = "helper-ignores-stdin";
    /// Bounds the life of a child that a broken supervisor failed to kill.
    const HELPER_LIFETIME: Duration = Duration::from_secs(60);

    /// Not a test: the child process of the tests below. The mode is passed as an extra test
    /// filter, which matches nothing, so running ignored tests directly does nothing.
    #[test]
    #[ignore = "child process of the ManagedProcess tests"]
    fn child_helper() {
        if std::env::args().any(|arg| arg == EXIT_ON_EOF) {
            std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
        } else if std::env::args().any(|arg| arg == IGNORE_STDIN) {
            std::thread::sleep(HELPER_LIFETIME);
        }
    }

    fn spawn_helper(mode: &str) -> ManagedProcess {
        ManagedProcess::spawn(
            std::env::current_exe().unwrap(),
            ["--exact", HELPER, "--ignored", mode],
            &std::env::temp_dir(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn closing_stdin_lets_a_cooperative_child_exit() {
        let mut process = spawn_helper(EXIT_ON_EOF);
        assert!(process.id().is_some());
        let early = tokio::time::timeout(Duration::from_millis(500), process.wait()).await;
        assert!(early.is_err(), "wait() must not close stdin");

        let outcome = process.stop(HELPER_LIFETIME).await.unwrap();
        assert!(matches!(outcome, StopOutcome::Exited(status) if status.success()));
    }

    #[tokio::test]
    async fn a_child_that_ignores_stdin_is_killed() {
        let process = spawn_helper(IGNORE_STDIN);
        let outcome = process.stop(Duration::from_millis(200)).await.unwrap();
        assert_eq!(outcome, StopOutcome::Killed);
    }

    #[tokio::test]
    async fn a_missing_program_is_a_spawn_error() {
        let result =
            ManagedProcess::spawn("sanctuary-no-such-program", [""; 0], &std::env::temp_dir());
        assert!(matches!(result, Err(ProcessError::Spawn { source, .. })
            if source.kind() == io::ErrorKind::NotFound));
    }
}
