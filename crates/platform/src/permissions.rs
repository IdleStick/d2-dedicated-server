//! Folders for secrets.

use std::io;
use std::path::Path;

/// Creates `folder` so that it, and whatever is later created in it, is private to the account
/// that runs the program (on Windows also SYSTEM and Administrators). Does nothing when the folder
/// exists: whoever created it chose its permissions. Fails when a file is in its place.
pub fn create_private_dir(folder: &Path) -> io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    // Renaming a folder onto a file replaces the file on some systems.
    if folder.exists() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    // Restricted under another name first: an interrupted run must not leave an open folder
    // that a later one would take for finished.
    let mut name = folder.as_os_str().to_owned();
    name.push(".new");
    let partial = Path::new(&name);
    if partial.exists() {
        std::fs::remove_dir(partial)?;
    }
    std::fs::create_dir_all(partial)?;
    restrict(partial)?;
    std::fs::rename(partial, folder)
}

#[cfg(unix)]
fn restrict(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

/// SIDs name accounts alike on every Windows language.
#[cfg(windows)]
const SYSTEM_AND_ADMINISTRATORS: [&str; 2] = ["S-1-5-18", "S-1-5-32-544"];

#[cfg(windows)]
fn restrict(folder: &Path) -> io::Result<()> {
    let identity = system_tool("whoami.exe", |command| {
        command.args(["/user", "/fo", "csv", "/nh"]);
    })?;
    let user = identity
        .trim()
        .rsplit(',')
        .next()
        .map(|field| field.trim_matches('"'))
        .filter(|sid| sid.starts_with("S-1-"))
        .ok_or_else(|| io::Error::other("whoami did not report a SID"))?;
    system_tool("icacls.exe", |command| {
        command.arg(folder).args(["/inheritance:r", "/grant:r"]);
        for sid in SYSTEM_AND_ADMINISTRATORS.into_iter().chain([user]) {
            command.arg(format!("*{sid}:(OI)(CI)F"));
        }
    })
    .map(drop)
}

// Full paths: a PATH from a Unix-like shell has other programs of these names.
/// Runs a program of Windows's own, without a window, and returns what it printed.
#[cfg(windows)]
fn system_tool(
    name: &str,
    arguments: impl FnOnce(&mut std::process::Command),
) -> io::Result<String> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| io::Error::other("environment variable SystemRoot is not set"))?;
    let mut command = std::process::Command::new(Path::new(&root).join("System32").join(name));
    crate::process::isolate_from_console(&mut command);
    arguments(&mut command);
    let output = command.output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "{name} failed: {}",
            output.status
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
