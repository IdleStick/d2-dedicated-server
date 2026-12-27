//! The backup folder: one folder per backup, named by local date and time.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

pub(crate) const DUMP_FILE: &str = "database.dump";
pub(crate) const KEY_FILE: &str = "credential.key";
pub(crate) const MANIFEST_FILE: &str = "backup.json";
/// The local date and time, in characters that every file system takes.
pub(crate) const NAME_FORMAT: &str = "%Y-%m-%d_%H-%M-%S";
/// Ends the name of a backup that is still being written.
pub(crate) const PARTIAL_SUFFIX: &str = ".partial";
/// The version of this program, which all its parts share.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Far above the manifest of any backup.
const MAX_MANIFEST_LEN: u64 = 4096;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Manifest {
    pub(crate) sanctuary_version: String,
    #[serde(with = "time::serde::rfc3339")]
    pub(crate) created_at: OffsetDateTime,
    pub(crate) postgres_version: String,
}

/// A complete backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    /// The folder's name.
    pub name: String,
    pub created_at: OffsetDateTime,
    pub version: String,
    /// Bytes of its files.
    pub size: u64,
    /// Made by a later version of this program, which this one cannot restore.
    pub newer: bool,
}

/// Whether `version` is after this program's. What does not read as a version counts as after.
fn is_newer(version: &str) -> bool {
    let numbers = |text: &str| -> Option<Vec<u64>> {
        text.split('.').map(|part| part.parse().ok()).collect()
    };
    numbers(version).is_none_or(|theirs| Some(theirs) > numbers(VERSION))
}

/// The first of `stem`, `stem-2`, `stem-3`, … that no backup has: clocks are set back, and two
/// backups can be made within one second.
pub(crate) fn free_name(folder: &Path, stem: &str) -> String {
    let mut name = stem.to_owned();
    let mut number = 1;
    while folder.join(&name).exists() {
        number += 1;
        name = format!("{stem}-{number}");
    }
    name
}

/// The complete backups, newest first. Anything else in the folder is left out.
pub(crate) fn list(folder: &Path) -> io::Result<Vec<Backup>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut backups = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_partial(&name) || !entry.path().is_dir() {
            continue;
        }
        match read(&entry.path(), name) {
            Ok(backup) => backups.push(backup),
            Err(error) => {
                let folder = entry.path();
                tracing::warn!(folder = %folder.display(), %error, "not a usable backup");
            }
        }
    }
    backups.sort_by(|a, b| (b.created_at, &b.name).cmp(&(a.created_at, &a.name)));
    Ok(backups)
}

fn read(folder: &Path, name: String) -> io::Result<Backup> {
    let mut text = String::new();
    fs::File::open(folder.join(MANIFEST_FILE))?
        .take(MAX_MANIFEST_LEN)
        .read_to_string(&mut text)?;
    let manifest: Manifest = serde_json::from_str(&text)?;
    let mut size = text.len() as u64;
    for file in [DUMP_FILE, KEY_FILE] {
        size += fs::metadata(folder.join(file))?.len();
    }
    Ok(Backup {
        name,
        created_at: manifest.created_at,
        newer: is_newer(&manifest.sanctuary_version),
        version: manifest.sanctuary_version,
        size,
    })
}

/// Whether a backup being written has this name. The folder may be the owner's and hold more than
/// backups, so the date in front has to be there as well.
fn is_partial(name: &str) -> bool {
    name.split_once(PARTIAL_SUFFIX)
        .is_some_and(|(stem, _)| NaiveDateTime::parse_and_remainder(stem, NAME_FORMAT).is_ok())
}

/// Removes what a backup that was cut short left behind.
pub(crate) fn remove_partial(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let partial = entry.file_name().to_str().is_some_and(is_partial);
        if partial && entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

/// The backups beyond the newest `keep`, of a list that is newest first. `spare` stays.
pub(crate) fn expired<'a>(
    backups: &'a [Backup],
    keep: usize,
    spare: Option<&'a str>,
) -> impl Iterator<Item = &'a Backup> {
    backups
        .iter()
        .skip(keep)
        .filter(move |backup| Some(backup.name.as_str()) != spare)
}

pub(crate) fn path_of(folder: &Path, backup: &Backup) -> PathBuf {
    folder.join(&backup.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(folder: &Path, name: &str, second: i64, version: &str) {
        let backup = folder.join(name);
        fs::create_dir(&backup).unwrap();
        fs::write(backup.join(DUMP_FILE), "dump").unwrap();
        fs::write(backup.join(KEY_FILE), "key").unwrap();
        let manifest = Manifest {
            sanctuary_version: version.to_owned(),
            created_at: OffsetDateTime::from_unix_timestamp(second).unwrap(),
            postgres_version: "19.0".to_owned(),
        };
        let text = serde_json::to_string(&manifest).unwrap();
        fs::write(backup.join(MANIFEST_FILE), text).unwrap();
    }

    fn names<'a>(backups: impl IntoIterator<Item = &'a Backup>) -> Vec<&'a str> {
        backups
            .into_iter()
            .map(|backup| backup.name.as_str())
            .collect()
    }

    #[test]
    fn only_complete_backups_are_listed_and_the_newest_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        // Named out of order, as after the clock was set back: the time inside counts.
        write(path, "b", 100, VERSION);
        write(path, "a", 300, "99.0.0");
        write(path, "c", 200, "0.0.1");
        let partial = "2026-12-26_14-58-32-2.partial";
        write(path, partial, 400, VERSION);
        fs::create_dir(path.join("the owner's.partial")).unwrap();
        write(path, "no-dump", 500, VERSION);
        fs::remove_file(path.join("no-dump").join(DUMP_FILE)).unwrap();

        let backups = list(path).unwrap();
        assert_eq!(names(&backups), ["a", "c", "b"]);
        let newer: Vec<_> = backups.iter().map(|backup| backup.newer).collect();
        assert_eq!(newer, [true, false, false]);
        assert_eq!(names(expired(&backups, 1, None)), ["c", "b"]);
        assert_eq!(names(expired(&backups, 1, Some("b"))), ["c"]);
        assert!(names(expired(&backups, 3, None)).is_empty());

        remove_partial(path).unwrap();
        assert!(!path.join(partial).exists());
        assert!(path.join("the owner's.partial").exists());
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(free_name(folder.path(), "now"), "now");
        fs::create_dir(folder.path().join("now")).unwrap();
        fs::create_dir(folder.path().join("now-2")).unwrap();
        assert_eq!(free_name(folder.path(), "now"), "now-3");
    }
}
