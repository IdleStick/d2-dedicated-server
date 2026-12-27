//! The program folder: copying it aside, putting it back and clearing what runs leave behind.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Folders of the program folder that are not the program: the owner's game files, and the
/// helper's own place.
const NOT_PROGRAM: [&str; 2] = ["game", "update"];
/// What a file that was in use is renamed to, here and in packaging/windows/sanctuary.iss.
const ASIDE_EXTENSION: &str = "old";

fn is_aside(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == ASIDE_EXTENSION)
}

/// Every file of the program below `root`, relative to it.
fn program_files(root: &Path) -> io::Result<Vec<std::path::PathBuf>> {
    let mut found = Vec::new();
    let mut folders = vec![std::path::PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(root.join(&folder))? {
            let entry = entry?;
            let relative = folder.join(entry.file_name());
            if NOT_PROGRAM.iter().any(|name| relative == Path::new(name)) {
                continue;
            }
            if entry.file_type()?.is_dir() {
                folders.push(relative);
            } else if !is_aside(&relative) {
                found.push(relative);
            }
        }
    }
    Ok(found)
}

/// The bytes the program takes.
pub(crate) fn program_size(program: &Path) -> io::Result<u64> {
    let mut size = 0;
    for file in program_files(program)? {
        size += fs::metadata(program.join(file))?.len();
    }
    Ok(size)
}

pub(crate) fn copy_program(from: &Path, to: &Path) -> io::Result<()> {
    for file in program_files(from)? {
        let target = to.join(&file);
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::copy(from.join(&file), target)?;
    }
    Ok(())
}

/// Makes the program folder hold exactly the files of `previous` again.
pub(crate) fn put_back(previous: &Path, program: &Path) -> io::Result<()> {
    let old = program_files(previous)?;
    for added in program_files(program)? {
        if !old.contains(&added) {
            remove_or_move_aside(&program.join(added))?;
        }
    }
    for file in old {
        let target = program.join(&file);
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder)?;
        }
        remove_or_move_aside(&target)?;
        fs::copy(previous.join(&file), target)?;
    }
    Ok(())
}

/// Windows refuses to delete a program that runs, but lets it be renamed.
fn remove_or_move_aside(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => tracing::info!(file = %file.display(), %error, "in use, renaming it"),
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let mut aside = file.as_os_str().to_owned();
    aside.push(format!(".{}.{ASIDE_EXTENSION}", now.as_nanos()));
    fs::rename(file, aside)
}

/// Deletes the renamed files that are no longer in use. One that still is stays for a later run.
pub(crate) fn clear_aside(program: &Path) {
    let mut folders = vec![program.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            tracing::warn!(folder = %folder.display(), "cannot look for renamed files");
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if !NOT_PROGRAM.iter().any(|name| path == program.join(name)) {
                    folders.push(path);
                }
            } else if is_aside(&path)
                && let Err(error) = fs::remove_file(&path)
            {
                tracing::info!(file = %path.display(), %error, "still in use");
            }
        }
    }
}

/// Removes a folder of the helper's own; one that is not there is as wanted.
pub(crate) fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
