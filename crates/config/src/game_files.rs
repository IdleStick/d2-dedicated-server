//! Where the files of Diablo II are. In each case the first of these wins: the folder in the
//! settings (then nothing else is tried), the folder `game` beside the programs, and what this
//! computer's own Diablo II has.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use realm_bnet::auth::CHECK_REVISION_ARCHIVE;
use sha2::{Digest, Sha256};

use crate::RealmConfig;

/// The files of a 1.14d installation that the engine reads.
pub const GAME_FILES: [&str; 4] = ["Game.exe", "Patch_D2.mpq", "d2exp.mpq", "d2data.mpq"];
/// The folder beside the programs in which an installation may carry the files of Diablo II.
const BUNDLED_GAME_DIR: &str = "game";
/// Diablo II's store of what it downloaded from Battle.net.
const CACHE_FILE: &str = "bncache.dat";
/// The folder for our own copy of the version check file, inside the state folder.
const COPY_DIR: &str = "found-version-check";

/// What Diablo II's own installer and cache offer on this computer.
#[derive(Debug, Default)]
pub struct ThisPc {
    pub game_folder: Option<PathBuf>,
    pub cache_file: Option<PathBuf>,
}

static THIS_PC: OnceLock<ThisPc> = OnceLock::new();

/// Lets the program fall back on this computer's Diablo II. Without this call nothing is looked
/// for outside the settings and the program's own folder, which keeps tests independent of the
/// computer they run on. Only the first call counts.
pub fn use_this_pc(mut pc: ThisPc) {
    if let Some(folder) = &pc.game_folder {
        match check_installation(folder) {
            Ok(()) => {
                tracing::info!(folder = %folder.display(), "found Diablo II on this computer")
            }
            Err(reason) => {
                tracing::warn!(folder = %folder.display(), %reason, "not using the Diablo II found on this computer");
                pc.game_folder = None;
            }
        }
    }
    // A second call has nothing to add.
    let _ = THIS_PC.set(pc);
}

fn this_pc() -> &'static ThisPc {
    static NOTHING: ThisPc = ThisPc {
        game_folder: None,
        cache_file: None,
    };
    THIS_PC.get().unwrap_or(&NOTHING)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Settings,
    Included,
    ThisPc,
}

/// The folder to use. One from the settings is named even when it lacks the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub folder: PathBuf,
    pub source: Source,
}

impl Place {
    fn new(folder: impl Into<PathBuf>, source: Source) -> Self {
        Self {
            folder: folder.into(),
            source,
        }
    }
}

/// Whether the folder has all of `wanted`, without regard to case, and they can be opened.
fn holds(folder: &Path, wanted: &[&str]) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    let files: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_file())
        .collect();
    wanted.iter().all(|wanted| {
        files.iter().any(|file| {
            file.file_name().eq_ignore_ascii_case(wanted) && File::open(file.path()).is_ok()
        })
    })
}

pub fn holds_game(folder: &Path) -> bool {
    holds(folder, &GAME_FILES)
}

pub fn holds_version_check(folder: &Path) -> bool {
    holds(folder, &[CHECK_REVISION_ARCHIVE])
}

#[derive(Debug, thiserror::Error)]
enum Unusable {
    #[error("files of the game are missing or cannot be read")]
    Incomplete,
    #[error("cannot read Game.exe")]
    Unreadable(#[source] io::Error),
    #[error("it is not version 1.14d")]
    OtherVersion,
}

/// A folder that nobody chose is only taken when it is a whole 1.14d installation.
fn check_installation(folder: &Path) -> Result<(), Unusable> {
    /// Several times the size of 1.14d's `Game.exe`.
    const MAX_PROGRAM: u64 = 16 * 1024 * 1024;
    /// `VS_FIXEDFILEINFO`, the version resource of a Windows program: its signature and layout
    /// version, then the file version 1.14.3.71 that 1.14d's `Game.exe` carries.
    const VERSION_1_14D: [u32; 4] = [0xFEEF_04BD, 0x0001_0000, 0x0001_000E, 0x0003_0047];

    if !holds_game(folder) {
        return Err(Unusable::Incomplete);
    }
    let program =
        read_capped(&folder.join(GAME_FILES[0]), MAX_PROGRAM).map_err(Unusable::Unreadable)?;
    let wanted: Vec<u8> = VERSION_1_14D.iter().flat_map(|w| w.to_le_bytes()).collect();
    if !program.windows(wanted.len()).any(|at| at == wanted) {
        return Err(Unusable::OtherVersion);
    }
    Ok(())
}

/// The whole file, refused when it is larger than `most`.
fn read_capped(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

/// The only file we take out of a cache.
struct Known {
    length: usize,
    sha256: [u8; 32],
}

/// Battle.net's `CheckRevision.mpq` for 1.14d, as the owner's copy from Battle.net's file server
/// has it. Every user of a computer can write the cache, and what we serve runs on the players'
/// computers, so nothing else is taken from it.
const CHECK_REVISION: Known = Known {
    length: 168_704,
    sha256: [
        0x70, 0xce, 0x21, 0x84, 0x63, 0xf1, 0xed, 0xa7, 0x7e, 0x1c, 0x0a, 0x25, 0x98, 0x53, 0x95,
        0x15, 0x9c, 0xc9, 0x58, 0x07, 0x2a, 0x8e, 0x98, 0x92, 0x09, 0xd0, 0x53, 0x07, 0xe4, 0xf9,
        0x75, 0x28,
    ],
};

impl Known {
    fn is(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.length && Sha256::digest(bytes)[..] == self.sha256[..]
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Cached<'a> {
    Found(&'a [u8]),
    /// Another file is cached under the name.
    Different,
    Absent,
}

/// Looks for the version check file in a `bncache.dat` (`D2BnCacheFileHeaderStrc` and
/// `D2BnCacheEntryHeaderStrc` in Redivivus's `Bnclient`). The tables that say where entries are
/// and how long are not needed: an entry's header carries its name and a checksum of itself, the
/// data follows it whole, and we know how long the only acceptable data is. An entry that the game
/// has dropped but not yet overwritten is found too, which is as good: the hash decides.
fn find_in_cache<'a>(cache: &'a [u8], known: &Known) -> Cached<'a> {
    const SIGNATURE: &[u8] = b"BN3\x1a";
    const HEADER: usize = 0x144;
    const HEADER_CRC: std::ops::Range<usize> = 0x0C..0x10;
    const NAME_AT: usize = 0x40;

    if !cache.starts_with(SIGNATURE) {
        return Cached::Absent;
    }
    let mut found = Cached::Absent;
    let size = (HEADER as u32).to_le_bytes();
    for (at, header) in cache.windows(HEADER).enumerate() {
        if !header.starts_with(&size) {
            continue;
        }
        let name = header[NAME_AT..].split(|&byte| byte == 0).next();
        if !name.is_some_and(|name| name.eq_ignore_ascii_case(CHECK_REVISION_ARCHIVE.as_bytes())) {
            continue;
        }
        let mut zeroed = [0; HEADER];
        zeroed.copy_from_slice(header);
        zeroed[HEADER_CRC].fill(0);
        if header[HEADER_CRC] != crc32(&zeroed).to_le_bytes() {
            continue;
        }
        let data = cache[at + HEADER..].get(..known.length);
        match data.filter(|data| known.is(data)) {
            Some(data) => return Cached::Found(data),
            None => found = Cached::Different,
        }
    }
    found
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

/// When the cache was last looked into without success. Its lock also keeps two roles from
/// writing the copy at once.
struct Look {
    pause: Duration,
    missed: Option<Instant>,
    /// So that a foreign file is reported once, not at every look.
    reported: bool,
}

impl Look {
    const fn new(pause: Duration) -> Self {
        Self {
            pause,
            missed: None,
            reported: false,
        }
    }
}

static LOOK: Mutex<Look> = Mutex::new(Look::new(Duration::from_secs(5)));

/// The folder with our copy of the version check file, taking it out of `cache` first when there
/// is no good copy yet. The copy is needed because the game keeps its cache to itself while it
/// runs and may delete it.
fn copy_from_cache(
    cache: Option<&Path>,
    state_dir: &Path,
    known: &Known,
    look: &Mutex<Look>,
) -> Option<PathBuf> {
    /// The game itself throws a larger cache away.
    const MAX_CACHE: u64 = 10 * 1024 * 1024;

    let folder = state_dir.join(COPY_DIR);
    let copy = folder.join(CHECK_REVISION_ARCHIVE);
    let good = || read_capped(&copy, known.length as u64).is_ok_and(|bytes| known.is(&bytes));
    if good() {
        return Some(folder);
    }
    let cache = cache?;
    let mut look = look.lock().unwrap_or_else(PoisonError::into_inner);
    if look.missed.is_some_and(|at| at.elapsed() < look.pause) {
        // Another role may have written it while we waited for the lock.
        return good().then_some(folder);
    }
    look.missed = Some(Instant::now());
    let bytes = match read_capped(cache, MAX_CACHE) {
        Ok(bytes) => bytes,
        Err(error) => {
            // Normal while Diablo II runs, and before it was ever connected to Battle.net.
            tracing::debug!(%error, cache = %cache.display(), "cannot read Diablo II's cache");
            return None;
        }
    };
    match find_in_cache(&bytes, known) {
        Cached::Found(data) => {
            let partial = copy.with_extension("partial");
            let written = std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::write(&partial, data))
                .and_then(|()| std::fs::rename(&partial, &copy));
            if let Err(error) = written {
                tracing::warn!(%error, folder = %folder.display(), "cannot keep a copy of {CHECK_REVISION_ARCHIVE}");
                return None;
            }
            tracing::info!(cache = %cache.display(), "took {CHECK_REVISION_ARCHIVE} from Diablo II's cache");
            Some(folder)
        }
        Cached::Different => {
            if !look.reported {
                tracing::warn!(cache = %cache.display(), "Diablo II's cache holds a different {CHECK_REVISION_ARCHIVE} than Battle.net's: not using it");
                look.reported = true;
            }
            None
        }
        Cached::Absent => None,
    }
}

impl RealmConfig {
    /// The folder with the files of Diablo II, for a program at `executable`.
    pub fn game_folder(&self, executable: &Path) -> Option<Place> {
        self.game_folder_on(executable, this_pc())
    }

    pub fn game_path(&self, executable: &Path) -> Option<PathBuf> {
        self.game_folder(executable).map(|place| place.folder)
    }

    /// The folder with the version check files. May read and write files.
    pub fn version_check_folder(&self, executable: &Path, state_dir: &Path) -> Option<Place> {
        self.version_check_on(executable, state_dir, this_pc(), &CHECK_REVISION, &LOOK)
    }

    fn game_folder_on(&self, executable: &Path, pc: &ThisPc) -> Option<Place> {
        if let Some(folder) = &self.worker.game_dir {
            return Some(Place::new(folder, Source::Settings));
        }
        let beside = executable.with_file_name(BUNDLED_GAME_DIR);
        if holds_game(&beside) {
            return Some(Place::new(beside, Source::Included));
        }
        pc.game_folder
            .as_ref()
            .filter(|folder| holds_game(folder))
            .map(|folder| Place::new(folder, Source::ThisPc))
    }

    fn version_check_on(
        &self,
        executable: &Path,
        state_dir: &Path,
        pc: &ThisPc,
        known: &Known,
        look: &Mutex<Look>,
    ) -> Option<Place> {
        if let Some(folder) = &self.realm.version_check_dir {
            // A host without Diablo II may bring the cache of a computer that has it.
            let copied = (!holds_version_check(folder) && holds(folder, &[CACHE_FILE]))
                .then(|| copy_from_cache(Some(&folder.join(CACHE_FILE)), state_dir, known, look))
                .flatten();
            let folder = copied.as_ref().unwrap_or(folder);
            return Some(Place::new(folder, Source::Settings));
        }
        let beside = executable.with_file_name(BUNDLED_GAME_DIR);
        if holds_version_check(&beside) {
            return Some(Place::new(beside, Source::Included));
        }
        copy_from_cache(pc.cache_file.as_deref(), state_dir, known, look)
            .map(|folder| Place::new(folder, Source::ThisPc))
    }
}

#[cfg(test)]
mod tests;
