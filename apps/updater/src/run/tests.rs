use std::collections::BTreeMap;

use realm_update::{Manifest, SigningKey, download_dir, read_outcome, sign};
use sha2::{Digest, Sha256};

use super::*;

const INSTALLER: &str = "sanctuary-2.0.0-windows-x64-setup.exe";
const CONTENT: &[u8] = b"the new installer";

/// What the stand-in installer leaves of a program folder.
fn half_install(program: &Path) {
    fs::write(program.join("server.exe"), "new").unwrap();
    fs::remove_file(program.join("postgres/bin/pg.exe")).unwrap();
    fs::write(program.join("added.dll"), "new").unwrap();
}

struct Stand {
    program: PathBuf,
    end: InstallEnd,
    /// Whether the version of the files that are there comes to answer.
    answers: bool,
    free: u64,
    calls: Vec<&'static str>,
}

impl Machine for Stand {
    fn install(&mut self, installer: &Path, _log: &Path) -> InstallEnd {
        self.calls.push("install");
        assert_eq!(fs::read(installer).unwrap(), CONTENT);
        half_install(&self.program);
        self.end
    }

    fn start_server(&mut self) -> io::Result<()> {
        self.calls.push("start");
        Ok(())
    }

    fn stop_server(&mut self) -> io::Result<()> {
        self.calls.push("stop");
        Ok(())
    }

    fn server_version(&mut self) -> Option<Version> {
        None
    }

    fn wait_for_server(&mut self, _version: &Version) -> bool {
        self.answers
    }

    fn free_space(&mut self, _folder: &Path) -> io::Result<u64> {
        Ok(self.free)
    }
}

struct Case {
    /// Deleted with the case.
    _folder: tempfile::TempDir,
    program: PathBuf,
    download: PathBuf,
    key: SigningKey,
}

impl Case {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("program");
        let download = download_dir(folder.path());
        for (file, content) in [
            ("server.exe", "old"),
            ("postgres/bin/pg.exe", "old"),
            ("game/Game.exe", "owner's"),
        ] {
            let path = program.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        let case = Self {
            _folder: folder,
            program,
            download,
            key: SigningKey::from_bytes(&[3; 32]),
        };
        case.release(Version::new(2, 0, 0), INSTALLER);
        case
    }

    fn release(&self, version: Version, file: &str) {
        let manifest = Manifest {
            version,
            notes: String::new(),
            windows: Some(Package {
                file: file.to_owned(),
                size: CONTENT.len() as u64,
                sha256: Sha256::digest(CONTENT).into(),
            }),
            linux: vec![],
        };
        let (bytes, signature) = sign(manifest, &self.key).unwrap();
        fs::create_dir_all(&self.download).unwrap();
        fs::write(self.download.join(MANIFEST), bytes).unwrap();
        fs::write(self.download.join(SIGNATURE), signature).unwrap();
        fs::write(self.download.join(file), CONTENT).unwrap();
    }

    fn stand(&self, end: InstallEnd) -> Stand {
        Stand {
            program: self.program.clone(),
            end,
            answers: true,
            free: u64::MAX,
            calls: vec![],
        }
    }

    fn run(&self, stand: &mut Stand) -> OutcomeKind {
        let update = Update {
            program: &self.program,
            download: &self.download,
            current: Version::new(1, 0, 0),
            key: Some(PublicKey::from(&self.key)),
        };
        let result = update.run(stand).unwrap();
        let recorded = read_outcome(&self.program).unwrap().unwrap();
        assert_eq!(recorded.result, result);
        result
    }

    fn files(&self) -> BTreeMap<String, String> {
        [
            "server.exe",
            "postgres/bin/pg.exe",
            "game/Game.exe",
            "added.dll",
        ]
        .into_iter()
        .filter_map(|file| {
            let content = fs::read_to_string(self.program.join(file)).ok()?;
            Some((file.to_owned(), content))
        })
        .collect()
    }

    fn leftovers(&self) -> bool {
        let helper = helper_dir(&self.program);
        helper.join(WORK_DIR).exists() || helper.join(PREVIOUS_DIR).exists()
    }
}

#[test]
fn a_good_release_is_installed_and_the_copies_are_deleted() {
    let case = Case::new();
    fs::write(
        case.download.join(BACKUP_NOTE),
        "before update 2.0.0.dump\n",
    )
    .unwrap();
    let mut stand = case.stand(InstallEnd::Succeeded);
    assert_eq!(case.run(&mut stand), OutcomeKind::Installed);
    assert_eq!(stand.calls, ["install", "start"]);
    assert!(!case.leftovers());
    let outcome = read_outcome(&case.program).unwrap().unwrap();
    assert_eq!(outcome.to, Some(Version::new(2, 0, 0)));
    assert_eq!(outcome.backup.as_deref(), Some("before update 2.0.0.dump"));
}

#[test]
fn a_failed_installer_has_the_old_files_put_back() {
    for (end, reason) in [
        (InstallEnd::Failed, PutBackReason::InstallerFailed),
        (InstallEnd::TimedOut, PutBackReason::InstallerTimedOut),
    ] {
        let case = Case::new();
        let before = case.files();
        let mut stand = case.stand(end);
        assert_eq!(case.run(&mut stand), OutcomeKind::PutBack(reason));
        assert_eq!(stand.calls, ["install", "stop", "start"]);
        assert_eq!(case.files(), before);
        assert!(!case.leftovers());
    }
}

#[test]
fn a_new_version_that_does_not_answer_is_not_rolled_back() {
    let case = Case::new();
    let mut stand = case.stand(InstallEnd::Succeeded);
    stand.answers = false;
    assert_eq!(
        case.run(&mut stand),
        OutcomeKind::Broken(BrokenReason::NewVersionSilent)
    );
    assert_eq!(case.files()["server.exe"], "new");
    // For whoever has to repair it.
    assert!(case.leftovers());
}

#[test]
fn nothing_is_installed_that_does_not_pass_every_check() {
    type Spoil = fn(&Case);
    let cases: [(Spoil, NothingReason); 6] = [
        (
            |case| fs::write(case.download.join(INSTALLER), "the new installex").unwrap(),
            NothingReason::BadPackage,
        ),
        (
            |case| fs::write(case.download.join(INSTALLER), [CONTENT, b"+"].concat()).unwrap(),
            NothingReason::BadPackage,
        ),
        (
            |case| fs::write(case.download.join(MANIFEST), "{}").unwrap(),
            NothingReason::BadRelease,
        ),
        (
            |case| case.release(Version::new(1, 0, 0), INSTALLER),
            NothingReason::NotNewer,
        ),
        (
            |case| fs::remove_file(case.download.join(SIGNATURE)).unwrap(),
            NothingReason::NoDownload,
        ),
        (
            |case| {
                fs::remove_file(case.download.join(INSTALLER)).unwrap();
                fs::create_dir(case.download.join(INSTALLER)).unwrap();
            },
            NothingReason::NoDownload,
        ),
    ];
    for (spoil, reason) in cases {
        let case = Case::new();
        spoil(&case);
        let before = case.files();
        let mut stand = case.stand(InstallEnd::Succeeded);
        assert_eq!(case.run(&mut stand), OutcomeKind::NothingChanged(reason));
        assert!(stand.calls.is_empty());
        assert_eq!(case.files(), before);
        assert!(!case.leftovers());
    }

    let case = Case::new();
    let mut stand = case.stand(InstallEnd::Succeeded);
    stand.free = 1;
    assert_eq!(
        case.run(&mut stand),
        OutcomeKind::NothingChanged(NothingReason::NoSpace)
    );
    assert!(stand.calls.is_empty());
}

#[test]
fn what_a_killed_run_left_is_cleared_by_the_next() {
    let case = Case::new();
    let helper = helper_dir(&case.program);
    for folder in [WORK_DIR, PREVIOUS_DIR] {
        fs::create_dir_all(helper.join(folder)).unwrap();
        fs::write(helper.join(folder).join(INSTALLER), "half").unwrap();
    }
    fs::write(case.program.join("server.exe.1.old"), "older").unwrap();
    let mut stand = case.stand(InstallEnd::Failed);
    let before = case.files();
    assert_eq!(
        case.run(&mut stand),
        OutcomeKind::PutBack(PutBackReason::InstallerFailed)
    );
    assert_eq!(case.files(), before);
    assert!(!case.program.join("server.exe.1.old").exists());
    assert!(!case.leftovers());
}
