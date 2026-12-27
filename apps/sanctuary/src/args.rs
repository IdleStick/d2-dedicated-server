//! The command line.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

pub(crate) const USAGE: &str = "\
Usage: sanctuary-server [run | service] [--config <path>] [--state-dir <path>] [--only <role>]...

service: run under the Windows service manager, which the installer sets up.

Options:
  --config <path>     configuration file (or SANCTUARY_CONFIG)
  --state-dir <path>  folder for the database, keys and logs (default: the system's data folder)
  --only <role>       run only this role; repeatable. Needs internal.token in the configuration.
                      Roles: realm, ingress, control, game-worker, events
  --help              show this help";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Role {
    Control,
    Realm,
    Ingress,
    GameWorker,
    Events,
}

impl Role {
    pub(crate) const ALL: [Self; 5] = [
        Self::Control,
        Self::Realm,
        Self::Ingress,
        Self::GameWorker,
        Self::Events,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Realm => "realm",
            Self::Ingress => "ingress",
            Self::GameWorker => "game-worker",
            Self::Events => "events",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) config: Option<PathBuf>,
    pub(crate) state_dir: Option<PathBuf>,
    /// Empty: every role.
    pub(crate) only: BTreeSet<Role>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Run(Options),
    Service(Options),
    Help,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ArgsError {
    #[error("unknown argument {0:?}; see --help")]
    Unknown(OsString),
    #[error("{0} needs a value; see --help")]
    MissingValue(&'static str),
    #[error("unknown role {0:?}; see --help")]
    UnknownRole(OsString),
}

pub(crate) fn parse(args: impl Iterator<Item = OsString>) -> Result<Command, ArgsError> {
    let mut args = args.peekable();
    let service = args.next_if(|arg| arg == "service").is_some();
    if !service {
        args.next_if(|arg| arg == "run");
    }
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        let mut value = |option| args.next().ok_or(ArgsError::MissingValue(option));
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(Command::Help),
            Some("--config") => options.config = Some(value("--config")?.into()),
            Some("--state-dir") => options.state_dir = Some(value("--state-dir")?.into()),
            Some("--only") => {
                let name = value("--only")?;
                let role = Role::ALL
                    .into_iter()
                    .find(|role| name == role.name())
                    .ok_or(ArgsError::UnknownRole(name))?;
                options.only.insert(role);
            }
            _ => return Err(ArgsError::Unknown(arg)),
        }
    }
    Ok(match service {
        true => Command::Service(options),
        false => Command::Run(options),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Command, ArgsError> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn options_and_repeated_roles() {
        assert_eq!(parsed(&[]).unwrap(), Command::Run(Options::default()));
        let command = parsed(&[
            "run",
            "--config",
            "a.toml",
            "--only",
            "ingress",
            "--state-dir",
            "state",
            "--only",
            "game-worker",
        ])
        .unwrap();
        assert_eq!(
            command,
            Command::Run(Options {
                config: Some("a.toml".into()),
                state_dir: Some("state".into()),
                only: [Role::Ingress, Role::GameWorker].into(),
            })
        );
        assert_eq!(parsed(&["--help"]).unwrap(), Command::Help);
        assert_eq!(
            parsed(&["service"]).unwrap(),
            Command::Service(Options::default())
        );
    }

    #[test]
    fn mistakes_are_refused() {
        assert!(matches!(parsed(&["migrate"]), Err(ArgsError::Unknown(_))));
        assert!(matches!(
            parsed(&["--config"]),
            Err(ArgsError::MissingValue("--config"))
        ));
        assert!(matches!(
            parsed(&["--only", "lobby"]),
            Err(ArgsError::UnknownRole(_))
        ));
    }
}
