use std::fs;

use super::*;

const DATA: &[u8] = b"our own stand-in for the archive";

fn known() -> Known {
    Known {
        length: DATA.len(),
        sha256: Sha256::digest(DATA).into(),
    }
}

/// A cache with one entry of the version check file.
fn cache(data: &[u8]) -> Vec<u8> {
    let mut header = [0; 0x144];
    header[..4].copy_from_slice(&0x144_u32.to_le_bytes());
    header[0x40..][..CHECK_REVISION_ARCHIVE.len()]
        .copy_from_slice(CHECK_REVISION_ARCHIVE.as_bytes());
    let crc = crc32(&header);
    header[0x0C..0x10].copy_from_slice(&crc.to_le_bytes());
    let mut cache = b"BN3\x1a".to_vec();
    cache.resize(0x2c, 0);
    cache.extend(header);
    cache.extend(data);
    cache
}

#[test]
fn the_checksum_is_the_usual_crc32() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn only_the_known_file_comes_out_of_a_cache() {
    let known = known();
    let good = cache(DATA);
    assert_eq!(find_in_cache(&good, &known), Cached::Found(DATA));

    let mut other = DATA.to_vec();
    other[0] ^= 1;
    assert_eq!(find_in_cache(&cache(&other), &known), Cached::Different);
    assert_eq!(
        find_in_cache(&good[..good.len() - 1], &known),
        Cached::Different
    );
    assert_eq!(find_in_cache(&good[..0x100], &known), Cached::Absent);
    assert_eq!(find_in_cache(&[], &known), Cached::Absent);

    let mut damaged = good.clone();
    damaged[0x2c + 0x0C] ^= 1;
    assert_eq!(find_in_cache(&damaged, &known), Cached::Absent);
    // A block that the game reused for something else.
    let mut reused = good.clone();
    reused[0x2c..0x2c + 0x144].fill(0);
    assert_eq!(find_in_cache(&reused, &known), Cached::Absent);

    // Lengths that the file claims are never trusted, so hostile ones change nothing.
    let mut hostile = good;
    hostile[0x08..0x2c].fill(0xff);
    hostile.extend(0x144_u32.to_le_bytes());
    hostile.extend([0xff; 0x200]);
    assert_eq!(find_in_cache(&hostile, &known), Cached::Found(DATA));
}

struct Computer {
    folder: tempfile::TempDir,
    pc: ThisPc,
    look: Mutex<Look>,
}

impl Computer {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let pc = ThisPc {
            game_folder: Some(folder.path().join("installed")),
            cache_file: Some(folder.path().join(CACHE_FILE)),
        };
        Self {
            folder,
            pc,
            look: Mutex::new(Look::new(Duration::ZERO)),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn put(&self, folder: &str, files: &[&str]) {
        fs::create_dir_all(self.path(folder)).unwrap();
        for file in files {
            fs::write(self.path(folder).join(file), DATA).unwrap();
        }
    }

    fn game(&self, config: &RealmConfig) -> Option<Source> {
        let place = config.game_folder_on(&self.path("sanctuary"), &self.pc);
        place.map(|place| place.source)
    }

    fn check(&self, config: &RealmConfig) -> Option<Place> {
        config.version_check_on(
            &self.path("sanctuary"),
            &self.path("state"),
            &self.pc,
            &known(),
            &self.look,
        )
    }
}

#[test]
fn the_settings_win_over_the_included_files_and_those_over_this_computer() {
    let computer = Computer::new();
    let mut config = RealmConfig::default();
    assert_eq!(computer.game(&config), None);
    assert_eq!(computer.check(&config), None);

    computer.put("installed", &GAME_FILES);
    fs::write(computer.path(CACHE_FILE), cache(DATA)).unwrap();
    assert_eq!(computer.game(&config), Some(Source::ThisPc));
    let found = computer.check(&config).unwrap();
    assert_eq!(found.source, Source::ThisPc);
    assert_eq!(
        fs::read(found.folder.join(CHECK_REVISION_ARCHIVE)).unwrap(),
        DATA
    );
    // The copy stays when the game deletes its cache.
    fs::remove_file(computer.path(CACHE_FILE)).unwrap();
    assert_eq!(computer.check(&config), Some(found));

    // An incomplete folder beside the programs is passed over.
    computer.put("game", &GAME_FILES[..1]);
    assert_eq!(computer.game(&config), Some(Source::ThisPc));
    computer.put("game", &GAME_FILES);
    computer.put("game", &[CHECK_REVISION_ARCHIVE]);
    assert_eq!(computer.game(&config), Some(Source::Included));
    assert_eq!(computer.check(&config).unwrap().source, Source::Included);

    // A chosen folder is taken as it is, and nothing else is tried.
    config.worker.game_dir = Some(computer.path("own"));
    config.realm.version_check_dir = Some(computer.path("own"));
    assert_eq!(computer.game(&config), Some(Source::Settings));
    assert_eq!(
        computer.check(&config).unwrap().folder,
        computer.path("own")
    );
}

#[test]
fn a_chosen_folder_may_hold_a_cache_instead() {
    let computer = Computer::new();
    let mut config = RealmConfig::default();
    config.realm.version_check_dir = Some(computer.path("own"));
    computer.put("own", &[]);
    fs::write(computer.path("own").join(CACHE_FILE), cache(DATA)).unwrap();
    let place = computer.check(&config).unwrap();
    assert_eq!(place.source, Source::Settings);
    assert!(holds_version_check(&place.folder));
}

#[test]
fn only_a_1_14d_installation_is_taken_unasked() {
    let computer = Computer::new();
    computer.put("installed", &GAME_FILES);
    let folder = computer.path("installed");
    let program = |version: u32| {
        let words = [0xFEEF_04BD, 0x0001_0000, 0x0001_000E, version];
        let bytes: Vec<u8> = words.iter().flat_map(|w: &u32| w.to_le_bytes()).collect();
        fs::write(folder.join("Game.exe"), bytes).unwrap();
    };
    program(0x0003_0047);
    assert!(check_installation(&folder).is_ok());
    program(0x0002_0046);
    assert!(matches!(
        check_installation(&folder),
        Err(Unusable::OtherVersion)
    ));
    fs::remove_file(folder.join("d2exp.mpq")).unwrap();
    assert!(matches!(
        check_installation(&folder),
        Err(Unusable::Incomplete)
    ));
}
