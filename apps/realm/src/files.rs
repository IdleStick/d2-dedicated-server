//! BNFTP: the version check files of the folder that has them, and nothing else.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use realm_bnet::auth::CHECK_REVISION_ARCHIVE;
use realm_bnet::bnftp::{ReplyHeader, Request, VERSION_1};
use realm_config::{RealmConfig, holds_version_check};
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::wire::Inbox;
use crate::{Realm, Store};

/// Far above the archives the client asks for, small enough to keep in memory.
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// What the client downloads: archives, server lists and terms of use. A folder chosen by mistake
/// must not give away a key or a configuration file.
const SERVED_EXTENSIONS: [&str; 3] = ["mpq", "ini", "txt"];
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(60);
/// The terms of use, named by language as in `tos-unicode_USA.txt`. Without them the client gives
/// up creating an account, so the realm has its own for owners who supply none.
const TERMS_PREFIX: &str = "tos-unicode_";
const TERMS: &str = include_str!("terms.txt");
/// 2026-12-27. Clients keep a copy until this changes, so raise it together with the text.
const TERMS_TIME: Duration = Duration::from_secs(1_798_329_600);
/// Seconds from 1601, where `FILETIME` starts, to 1970.
const FILETIME_EPOCH_OFFSET: u64 = 11_644_473_600;
const FILETIME_PER_SECOND: u64 = 10_000_000;

pub(crate) struct File {
    pub(crate) name: String,
    pub(crate) time: u64,
    bytes: Vec<u8>,
}

/// What it takes to find the version check folder.
#[derive(Clone)]
pub(crate) struct Places {
    pub(crate) config: Arc<RealmConfig>,
    pub(crate) executable: PathBuf,
    pub(crate) state_dir: PathBuf,
}

impl Places {
    fn folder(&self) -> Option<PathBuf> {
        self.config
            .version_check_folder(&self.executable, &self.state_dir)
            .map(|place| place.folder)
    }
}

/// Read once at start, apart from a version check file that was missing then; a client names a
/// file, never a path.
pub(crate) struct Files {
    owner: HashMap<String, File>,
    terms: File,
    places: Places,
    found: OnceLock<File>,
}

impl Files {
    pub(crate) fn load(places: Places) -> Self {
        let files = Self {
            owner: places
                .folder()
                .map(|folder| read_folder_logged(&folder))
                .unwrap_or_default(),
            terms: own_terms(),
            places,
            found: OnceLock::new(),
        };
        if files.version_check().is_none() {
            tracing::warn!(
                "there is no {CHECK_REVISION_ARCHIVE} yet: no client can log in until there is"
            );
        }
        files
    }

    /// Looks for a version check file that is still missing, so that one which turns up is
    /// served without a restart.
    pub(crate) async fn look_again(&self) {
        if self.version_check().is_some() {
            return;
        }
        let places = self.places.clone();
        let search = tokio::task::spawn_blocking(move || {
            let folder = places
                .folder()
                .filter(|folder| holds_version_check(folder))?;
            read_folder_logged(&folder).remove(&CHECK_REVISION_ARCHIVE.to_ascii_lowercase())
        });
        match search.await {
            Ok(Some(file)) => {
                self.found.get_or_init(|| file);
            }
            Ok(None) => {}
            Err(error) => tracing::error!(%error, "cannot look for {CHECK_REVISION_ARCHIVE}"),
        }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&File> {
        let name = name.to_ascii_lowercase();
        self.owner
            .get(&name)
            .or_else(|| name.starts_with(TERMS_PREFIX).then_some(&self.terms))
            .or_else(|| {
                self.found
                    .get()
                    .filter(|file| file.name.eq_ignore_ascii_case(&name))
            })
    }

    pub(crate) fn version_check(&self) -> Option<&File> {
        self.get(CHECK_REVISION_ARCHIVE)
    }
}

/// In the client's format: UTF-16 with a byte order mark and Windows line ends.
fn own_terms() -> File {
    let text = TERMS.replace("\r\n", "\n").replace('\n', "\r\n");
    File {
        name: format!("{TERMS_PREFIX}USA.txt"),
        time: filetime(UNIX_EPOCH + TERMS_TIME),
        bytes: std::iter::once('\u{feff}')
            .chain(text.chars())
            .collect::<String>()
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    }
}

/// The files of `folder`, as far as they can be read.
fn read_folder_logged(folder: &Path) -> HashMap<String, File> {
    let mut files = HashMap::new();
    if let Err(error) = read_folder(folder, &mut files) {
        tracing::warn!(%error, folder = %folder.display(), "cannot read the version check folder");
    }
    files
}

fn read_folder(folder: &Path, files: &mut HashMap<String, File>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let served = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                SERVED_EXTENSIONS
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(extension))
            });
        if !served {
            continue;
        }
        let metadata = std::fs::metadata(&path)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > MAX_FILE {
            continue;
        }
        let file = File {
            time: filetime(metadata.modified()?),
            bytes: std::fs::read(&path)?,
            name,
        };
        files.insert(file.name.to_ascii_lowercase(), file);
    }
    Ok(())
}

fn filetime(time: SystemTime) -> u64 {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    (seconds + FILETIME_EPOCH_OFFSET) * FILETIME_PER_SECOND
}

/// Answers the one request of a file connection.
pub(crate) async fn serve<S: Store>(
    realm: &Realm<S>,
    mut inbox: Inbox,
    mut write: OwnedWriteHalf,
    kill: CancellationToken,
) {
    let request = async {
        loop {
            match Request::decode(inbox.buffered()) {
                Ok(Some((request, _))) => return Some(request),
                Ok(None) if inbox.fill().await => {}
                _ => return None,
            }
        }
    };
    let transfer = async {
        let Ok(Some(request)) = timeout(realm.limits.opening_deadline, request).await else {
            return;
        };
        if request.version != VERSION_1 {
            return;
        }
        realm.files.look_again().await;
        let Some(file) = realm.files.get(&request.file_name) else {
            tracing::debug!("BNFTP: a file the realm does not hold was asked for");
            return;
        };
        let Ok(file_size) = u32::try_from(file.bytes.len()) else {
            return;
        };
        let header = ReplyHeader {
            file_size,
            banner_id: request.banner_id,
            banner_extension: request.banner_extension,
            file_time: file.time,
            file_name: request.file_name,
        };
        let Ok(header) = header.encode() else {
            return;
        };
        let start = usize::try_from(request.start_position).unwrap_or(usize::MAX);
        let rest = file.bytes.get(start..).unwrap_or_default();
        let sent = async {
            write.write_all(&header).await?;
            write.write_all(rest).await
        };
        if !matches!(timeout(TRANSFER_TIMEOUT, sent).await, Ok(Ok(()))) {
            tracing::debug!("BNFTP transfer not completed");
        }
    };
    tokio::select! {
        () = kill.cancelled() => {}
        () = transfer => {}
    }
}
