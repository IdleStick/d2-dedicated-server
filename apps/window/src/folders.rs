//! The folders the owner chooses in the system's dialog, and letting the Sanctuary service into
//! them: it runs as its own account, which cannot read the folders under a user's profile.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use realm_platform::service::SERVICE_NAME;
use rfd::FileDialog;

use crate::closing::Access;
use crate::server;

/// What an entry needs to let an account list a folder and read and run its files.
const READ_AND_EXECUTE: u32 = 0x0012_00a9;
/// Everyone, `BUILTIN\Users` and Authenticated Users as SDDL names them: the service's account
/// is each of these.
const EVERYBODY: [&str; 3] = ["WD", "BU", "AU"];
/// Where `icacls` writes a folder's rights for us to read.
const RIGHTS_FILE: &str = "folder.acl";

impl Access {
    pub(crate) fn dialog_title(self) -> &'static str {
        match self {
            Self::Read => {
                "Choose a folder. Sanctuary will be allowed to read it, and changes nothing in it."
            }
            Self::Change => {
                "Choose a folder. Sanctuary will be allowed to change what is in it, to write its files there."
            }
        }
    }

    /// The right as `icacls` names it.
    fn right(self) -> &'static str {
        match self {
            Self::Read => "RX",
            Self::Change => "M",
        }
    }
}

/// How the dialog ended.
#[derive(Debug)]
pub(crate) struct Picked {
    /// Absent when the owner cancelled.
    path: Option<PathBuf>,
    problem: Option<Problem>,
}

/// Why the service may not be able to use the chosen folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Problem {
    TooBroad,
    NotGranted,
}

impl Picked {
    /// What the page is told (settings.tsx).
    pub(crate) fn to_json(&self) -> String {
        let problem = self.problem.map(|problem| match problem {
            Problem::TooBroad => "too_broad",
            Problem::NotGranted => "not_granted",
        });
        let path = self.path.as_ref().map(|path| path.to_string_lossy());
        serde_json::json!({ "path": path, "problem": problem }).to_string()
    }
}

/// Shows the dialog and, where Sanctuary is installed as a service, gives it that access to the
/// choice.
pub(crate) fn choose(dialog: FileDialog, access: Access, scratch: &Path) -> Picked {
    let path = dialog.pick_folder();
    let problem = path
        .as_deref()
        .and_then(|folder| share_with_service(folder, access, scratch).err());
    Picked { path, problem }
}

fn share_with_service(folder: &Path, access: Access, scratch: &Path) -> Result<(), Problem> {
    match server::service_installed() {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(error) => return Err(not_granted(&error)),
    }
    match too_broad(folder) {
        Ok(false) => {}
        Ok(true) => return Err(Problem::TooBroad),
        Err(error) => return Err(not_granted(&error)),
    }
    let account = format!(r"NT SERVICE\{SERVICE_NAME}");
    grant(folder, access, &account, scratch)
}

fn not_granted(error: &io::Error) -> Problem {
    crate::complain(&format!("cannot let the service into a folder: {error}"));
    Problem::NotGranted
}

/// A drive, the Windows folder, or a folder that holds the owner's whole profile.
fn too_broad(folder: &Path) -> io::Result<bool> {
    let system_folder = |name| {
        let value =
            std::env::var_os(name).ok_or_else(|| io::Error::other(format!("{name} is not set")))?;
        Path::new(&value).canonicalize()
    };
    // Resolved, so that another spelling or a junction does not get around the refusal.
    let folder = folder.canonicalize()?;
    Ok(folder.parent().is_none()
        || folder.starts_with(system_folder("SystemRoot")?)
        || system_folder("USERPROFILE")?.starts_with(&folder))
}

/// Adds the right for `account` to the folder and what is in it, and nothing else.
fn grant(folder: &Path, access: Access, account: &str, scratch: &Path) -> Result<(), Problem> {
    let entry = format!("{account}:(OI)(CI){}", access.right());
    let arguments = [folder.as_os_str(), OsStr::new("/grant"), OsStr::new(&entry)];
    let code =
        server::run_system32("icacls.exe", arguments).map_err(|error| not_granted(&error))?;
    if code == Some(0) {
        return Ok(());
    }
    let failed = || io::Error::other(format!("icacls ended with {code:?}"));
    if access == Access::Change {
        return Err(not_granted(&failed()));
    }
    // Under Program Files the owner may not change rights, and nobody needs to.
    match readable_by_everybody(folder, scratch) {
        Ok(true) => Ok(()),
        Ok(false) => Err(not_granted(&failed())),
        Err(error) => Err(not_granted(&error)),
    }
}

fn readable_by_everybody(folder: &Path, scratch: &Path) -> io::Result<bool> {
    saved_rights(folder, &scratch.join(RIGHTS_FILE)).map(|sddl| sddl_lets_everybody_read(&sddl))
}

/// A folder's rights as the SDDL that `icacls` saves, which unlike what it prints is the same in
/// every language of Windows.
fn saved_rights(folder: &Path, file: &Path) -> io::Result<String> {
    let arguments = [folder.as_os_str(), OsStr::new("/save"), file.as_os_str()];
    let code = server::run_system32("icacls.exe", arguments)?;
    if code != Some(0) {
        return Err(io::Error::other(format!(
            "icacls /save ended with {code:?}"
        )));
    }
    let bytes = std::fs::read(file);
    std::fs::remove_file(file)?;
    let bytes = bytes?;
    let units = bytes.as_chunks().0.iter().copied().map(u16::from_le_bytes);
    Ok(String::from_utf16_lossy(&units.collect::<Vec<_>>()))
}

/// Whether an entry `(A;flags;rights;;;account)` gives everybody this folder itself.
fn sddl_lets_everybody_read(sddl: &str) -> bool {
    sddl.split('(').skip(1).any(|entry| {
        let entry = entry.split(')').next().unwrap_or_default();
        let [kind, flags, rights, _, _, account] = entry.split(';').collect::<Vec<_>>()[..] else {
            return false;
        };
        // Flags are pairs of letters. "IO" marks an entry for the contents only.
        let inherit_only = flags.as_bytes().chunks(2).any(|flag| flag == b"IO");
        let reads = matches!(rights, "FA" | "GA")
            || rights
                .strip_prefix("0x")
                .and_then(|mask| u32::from_str_radix(mask, 16).ok())
                .is_some_and(|mask| mask & READ_AND_EXECUTE == READ_AND_EXECUTE);
        kind == "A" && !inherit_only && reads && EVERYBODY.contains(&account)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for the service's account, which exists only where Sanctuary is installed.
    const ACCOUNT: &str = r"BUILTIN\Guests";

    /// Under the build folder: rights are changed on nothing but what a test made itself.
    fn temp_folder() -> tempfile::TempDir {
        tempfile::TempDir::new_in(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"))
            .unwrap()
    }

    #[test]
    fn a_grant_adds_only_the_asked_right_to_the_folder_and_what_is_in_it() {
        let scratch = temp_folder();
        // A space and a character a shell would act on.
        let folder = scratch.path().join("Diablo II & more");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("d2data.mpq");
        std::fs::write(&file, "").unwrap();

        assert_eq!(
            grant(&folder, Access::Read, ACCOUNT, scratch.path()),
            Ok(())
        );

        let list = scratch.path().join("test.acl");
        let of_folder = saved_rights(&folder, &list).unwrap();
        assert!(of_folder.contains("(A;OICI;0x1200a9;;;BG)"), "{of_folder}");
        let of_file = saved_rights(&file, &list).unwrap();
        assert!(of_file.contains("(A;ID;0x1200a9;;;BG)"), "{of_file}");

        assert_eq!(
            grant(&folder, Access::Change, ACCOUNT, scratch.path()),
            Ok(())
        );
        let of_folder = saved_rights(&folder, &list).unwrap();
        assert!(of_folder.contains("(A;OICI;0x1301bf;;;BG)"), "{of_folder}");
        let of_file = saved_rights(&file, &list).unwrap();
        assert!(of_file.contains("(A;ID;0x1301bf;;;BG)"), "{of_file}");
    }

    #[test]
    fn a_failed_grant_is_reported_unless_everybody_can_read_what_only_needs_reading() {
        let scratch = temp_folder();
        // Fails whoever runs it, as a refusal of Windows does.
        let unknown = "no-such-account-for-sanctuary";
        let folder = scratch.path().join("game");
        std::fs::create_dir(&folder).unwrap();
        // A folder under a drive's root, as on a CI runner, already lets every user read it, which
        // is the case the second assertion makes on purpose. Only its owner may read this one.
        let owner = format!("{}:(OI)(CI)F", std::env::var("USERNAME").unwrap());
        let code = server::run_system32(
            "icacls.exe",
            [
                folder.as_os_str(),
                OsStr::new("/inheritance:r"),
                OsStr::new("/grant:r"),
                OsStr::new(&owner),
            ],
        )
        .unwrap();
        assert_eq!(code, Some(0));
        let grant_to = |access, account| grant(&folder, access, account, scratch.path());
        assert_eq!(grant_to(Access::Read, unknown), Err(Problem::NotGranted));
        assert_eq!(grant_to(Access::Read, r"BUILTIN\Users"), Ok(()));
        assert_eq!(grant_to(Access::Read, unknown), Ok(()));
        assert_eq!(grant_to(Access::Change, unknown), Err(Problem::NotGranted));
    }

    #[test]
    fn drives_windows_and_the_profile_are_too_broad() {
        let var = |name| PathBuf::from(std::env::var_os(name).unwrap());
        let profile = var("USERPROFILE");
        for folder in [
            profile.ancestors().last().unwrap(),
            profile.parent().unwrap(),
            &profile,
            &var("SystemRoot"),
            &var("SystemRoot").join("System32"),
        ] {
            assert!(too_broad(folder).unwrap(), "{}", folder.display());
        }
        let inside = temp_folder();
        assert!(!too_broad(inside.path()).unwrap());
    }

    #[test]
    fn only_an_entry_for_everybody_on_the_folder_itself_counts() {
        assert!(sddl_lets_everybody_read("D:(A;;0x1200a9;;;BU)"));
        assert!(sddl_lets_everybody_read("D:AI(A;CIOI;FA;;;WD)"));
        for sddl in [
            "D:(A;OICIIO;GXGR;;;BU)",
            "D:(A;OICIIO;FA;;;BU)",
            "D:(A;;0x120089;;;BU)",
            "D:(D;;FA;;;BU)",
            "D:(A;;FA;;;BA)",
        ] {
            assert!(!sddl_lets_everybody_read(sddl), "{sddl}");
        }
    }
}
