//! Getting a release's files over HTTPS. All that arrives is hostile until it is checked.

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use realm_update::{MANIFEST, Package, SIGNATURE, UpdateError, check_package};
use reqwest::{Client, Response, StatusCode};
use tokio::io::AsyncWriteExt;

use super::Problem;

/// The largest installer this downloads. The public one is far below it.
pub(super) const MAX_INSTALLER_BYTES: u64 = 200 * 1024 * 1024;
/// An Ed25519 signature is 64 bytes.
const MAX_SIGNATURE_BYTES: usize = 64;
/// The download, the helper's copy and the installed files are on the disk at the same time.
const SPACE_FACTOR: u64 = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Silence for this long ends a transfer.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const SMALL_TIMEOUT: Duration = Duration::from_secs(30);
const PACKAGE_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Says nothing about the computer or its owner.
const USER_AGENT: &str = "Sanctuary";
const PARTIAL_SUFFIX: &str = ".partial";

/// Where releases are.
#[derive(Clone)]
pub(super) struct Remote {
    client: Client,
    /// Ends in `/`.
    base: String,
}

impl Remote {
    /// With `https_only`, neither the address nor a redirect from it may be anything else.
    pub(super) fn new(base: String, https_only: bool) -> Result<Self, Problem> {
        let client = Client::builder()
            .https_only(https_only)
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .build()
            .map_err(|error| no_connection(&error))?;
        Ok(Self { client, base })
    }

    async fn get(&self, file: &str, limit: Duration) -> Result<Response, Problem> {
        let url = format!("{}{file}", self.base);
        let sent = self.client.get(url).timeout(limit).send().await;
        let response = sent.map_err(|error| no_connection(&error))?;
        match response.status() {
            StatusCode::OK => Ok(response),
            StatusCode::NOT_FOUND => Err(Problem::NoRelease),
            status => {
                tracing::warn!(file, %status, "the release server refused");
                Err(Problem::NoConnection)
            }
        }
    }

    async fn small(&self, file: &str, cap: usize) -> Result<Vec<u8>, Problem> {
        let mut response = self.get(file, SMALL_TIMEOUT).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| no_connection(&e))? {
            if bytes.len() + chunk.len() > cap {
                tracing::warn!(file, "the file on the release server is too large");
                return Err(Problem::WrongFile);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    /// The latest release's description and its signature, not yet verified.
    pub(super) async fn description(&self) -> Result<(Vec<u8>, Vec<u8>), Problem> {
        let manifest = self
            .small(MANIFEST, realm_update::MAX_MANIFEST_BYTES)
            .await?;
        let signature = self.small(SIGNATURE, MAX_SIGNATURE_BYTES).await?;
        Ok((manifest, signature))
    }

    /// Puts the package into `folder` under its name, which it has only once it is checked.
    /// What an earlier download left there is removed first.
    pub(super) async fn package(
        &self,
        package: &Package,
        folder: &Path,
        received: &AtomicU64,
    ) -> Result<(), Problem> {
        remove(folder).map_err(|error| cannot_write(&error))?;
        fs::create_dir_all(folder).map_err(|error| cannot_write(&error))?;
        let needed = package.size.saturating_mul(SPACE_FACTOR);
        if realm_platform::disk::free_space(folder).is_some_and(|free| free < needed) {
            return Err(Problem::NoSpace);
        }
        // The name is one the manifest's check allows: a bare file name.
        let partial = folder.join(format!("{}{PARTIAL_SUFFIX}", package.file));
        let fetched = self.stream(package, &partial, received).await;
        let checked = match fetched {
            Ok(()) => check_file(&partial, package).await,
            Err(problem) => Err(problem),
        };
        if let Err(problem) = checked {
            if let Err(error) = remove(folder) {
                tracing::warn!(%error, "cannot remove the unusable download");
            }
            return Err(problem);
        }
        fs::rename(&partial, folder.join(&package.file)).map_err(|error| cannot_write(&error))
    }

    async fn stream(
        &self,
        package: &Package,
        to: &Path,
        received: &AtomicU64,
    ) -> Result<(), Problem> {
        let mut response = self.get(&package.file, PACKAGE_TIMEOUT).await?;
        let mut file = tokio::fs::File::create(to)
            .await
            .map_err(|error| cannot_write(&error))?;
        let mut total = 0_u64;
        while let Some(chunk) = response.chunk().await.map_err(|e| no_connection(&e))? {
            total += chunk.len() as u64;
            if total > package.size {
                return Err(Problem::WrongFile);
            }
            file.write_all(&chunk)
                .await
                .map_err(|error| cannot_write(&error))?;
            received.store(total, Ordering::Relaxed);
        }
        file.sync_all().await.map_err(|error| cannot_write(&error))
    }
}

/// Whether the file is the package. Hashing takes a moment, so it runs beside the other work.
pub(super) async fn check_file(path: &Path, package: &Package) -> Result<(), Problem> {
    let (path, package) = (path.to_owned(), package.clone());
    let checked = tokio::task::spawn_blocking(move || {
        let mut file = File::open(path)?;
        check_package(&mut file, &package)
    });
    match checked.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(UpdateError::Io(error))) => Err(cannot_write(&error)),
        Ok(Err(error)) => {
            tracing::warn!(%error, "the downloaded file is not the release's");
            Err(Problem::WrongFile)
        }
        Err(error) => {
            tracing::error!(%error, "checking the download crashed");
            Err(Problem::WrongFile)
        }
    }
}

/// Removes the folder and what is in it, if it is there.
pub(super) fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn no_connection(error: &reqwest::Error) -> Problem {
    tracing::warn!(error = %realm_service::with_causes(error), "cannot fetch from the release server");
    Problem::NoConnection
}

pub(super) fn cannot_write(error: &io::Error) -> Problem {
    tracing::error!(%error, "cannot write the update's files");
    Problem::CannotWrite
}
