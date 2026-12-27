//! Standard config, data and log directories.

use std::ffi::OsString;
use std::path::PathBuf;

const APP_DIR: &str = "sanctuary";
const PROGRAMDATA: &str = "PROGRAMDATA";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
}

impl Os {
    pub const CURRENT: Self = if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub config: PathBuf,
    pub data: PathBuf,
    pub log: PathBuf,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("environment variable PROGRAMDATA is not set, so the default directories are unknown")]
    MissingProgramData,
}

/// Takes the OS and environment as arguments so both layouts are testable on either host.
pub fn resolve(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Result<Dirs, PathError> {
    let [config, data, log] = match os {
        Os::Linux => ["/etc", "/var/lib", "/var/log"].map(|base| PathBuf::from(base).join(APP_DIR)),
        Os::Windows => {
            let base = env(PROGRAMDATA)
                .filter(|value| !value.is_empty())
                .ok_or(PathError::MissingProgramData)?;
            ["config", "data", "logs"].map(|leaf| PathBuf::from(&base).join(APP_DIR).join(leaf))
        }
    };
    Ok(Dirs { config, data, log })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program_data(name: &str) -> Option<OsString> {
        (name == PROGRAMDATA).then(|| OsString::from("pd"))
    }

    #[test]
    fn windows_layout_is_under_program_data() {
        let dirs = resolve(Os::Windows, program_data).unwrap();
        let base = PathBuf::from("pd").join("sanctuary");
        assert_eq!(dirs.config, base.join("config"));
        assert_eq!(dirs.data, base.join("data"));
        assert_eq!(dirs.log, base.join("logs"));
    }

    #[test]
    fn linux_layout_follows_the_filesystem_hierarchy() {
        let dirs = resolve(Os::Linux, |_| None).unwrap();
        assert_eq!(dirs.config, PathBuf::from("/etc").join("sanctuary"));
        assert_eq!(dirs.data, PathBuf::from("/var/lib").join("sanctuary"));
        assert_eq!(dirs.log, PathBuf::from("/var/log").join("sanctuary"));
    }

    #[test]
    fn missing_program_data_is_an_error() {
        let result = resolve(Os::Windows, |_| None);
        assert_eq!(result, Err(PathError::MissingProgramData));
    }
}
