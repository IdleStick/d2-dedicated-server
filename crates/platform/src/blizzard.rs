//! Where Blizzard's installer and Diablo II leave things on this computer. Only Windows has them.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
#[error("cannot read the registry (error {code:#010x})")]
pub struct RegistryError {
    code: i32,
}

/// The folder that Blizzard's installer wrote down for Diablo II, `None` when there is none.
#[cfg(windows)]
pub fn diablo_ii_folder() -> Result<Option<PathBuf>, RegistryError> {
    // Named outright: the installer is a 32-bit program, so a 64-bit one finds its key here.
    const KEY: &str = r"SOFTWARE\WOW6432Node\Blizzard Entertainment\Diablo II";
    const VALUE: &str = "InstallPath";
    /// `HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)`: no such key or value.
    const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;

    let folder = windows_registry::LOCAL_MACHINE
        .open(KEY)
        .and_then(|key| key.get_string(VALUE));
    match folder {
        Ok(folder) => Ok(Some(folder)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)),
        Err(error) if error.code().0 == NOT_FOUND => Ok(None),
        Err(error) => Err(RegistryError {
            code: error.code().0,
        }),
    }
}

#[cfg(not(windows))]
pub fn diablo_ii_folder() -> Result<Option<PathBuf>, RegistryError> {
    Ok(None)
}

/// The file in which Diablo II keeps what it downloaded from Battle.net, whether or not it is
/// there now.
pub fn diablo_ii_cache() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let shared = std::env::var_os("PROGRAMDATA").filter(|value| !value.is_empty())?;
    Some(PathBuf::from(shared).join(r"Blizzard Entertainment\Diablo II\bncache.dat"))
}
