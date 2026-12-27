use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use realm_update::{
    MANIFEST, Manifest, Package, PublicKey, SIGNATURE, SigningKey, Version, download_dir, sign,
};

use sha2::{Digest, Sha256};

use super::install::{Steps, carry_out};
use super::*;

const INSTALLER: &str = "sanctuary-9.0.0-windows-x64-setup.exe";
const CONTENT: &[u8] = b"the installer of version 9";

/// What the stand-in for the release server says to one path: the whole answer, head and body.
/// The connection is closed after it.
type Answers = Arc<Mutex<HashMap<String, Vec<u8>>>>;

fn serve() -> (String, Answers) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let answers = Answers::default();
    let served = Arc::clone(&answers);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 2048];
            let read = stream.read(&mut request).unwrap_or(0);
            let text = String::from_utf8_lossy(&request[..read]).into_owned();
            let path = text.split(' ').nth(1).unwrap_or_default().to_owned();
            let answer = served.lock().unwrap().get(&path).cloned();
            let answer = answer.unwrap_or_else(|| answer_of("404 Not Found", b""));
            // The client may hang up first: that is what some cases are about.
            let _ = stream.write_all(&answer);
        }
    });
    (base, answers)
}

fn answer_of(status: &str, body: &[u8]) -> Vec<u8> {
    cut(status, body, body.len())
}

/// An answer that says it has `length` bytes.
fn cut(status: &str, body: &[u8], length: usize) -> Vec<u8> {
    let head =
        format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
    [head.as_bytes(), body].concat()
}

fn redirect(to: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .into_bytes()
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

/// Publishes version 9, described and signed by `signer`, its installer behind a redirect.
fn publish(answers: &Answers, signer: &SigningKey) {
    let package = Package {
        file: INSTALLER.to_owned(),
        size: CONTENT.len() as u64,
        sha256: Sha256::digest(CONTENT).into(),
    };
    let manifest = Manifest {
        version: Version::new(9, 0, 0),
        notes: "Better".to_owned(),
        windows: Some(package),
        linux: Vec::new(),
    };
    let (bytes, signature) = sign(manifest, signer).unwrap();
    let mut answers = answers.lock().unwrap();
    answers.insert(format!("/{MANIFEST}"), answer_of("200 OK", &bytes));
    answers.insert(format!("/{SIGNATURE}"), answer_of("200 OK", &signature));
    answers.insert(format!("/{INSTALLER}"), redirect("/elsewhere"));
    answers.insert("/elsewhere".to_owned(), answer_of("200 OK", CONTENT));
}

fn updater(base: &str, folder: &Path) -> Arc<Updater> {
    let source = Source {
        base: base.to_owned(),
        key: PublicKey::from(&key()),
        https_only: false,
    };
    let mut updater = Updater::with(
        Some(source),
        Version::new(0, 1, 0),
        folder.to_owned(),
        folder.join("sanctuary-server"),
    );
    updater.installable = true;
    Arc::new(updater)
}

async fn downloaded(updater: &Arc<Updater>) -> (Phase, Option<Problem>) {
    updater.clone().download().unwrap();
    loop {
        let (phase, problem) = {
            let state = updater.state();
            (state.phase, state.problem)
        };
        if phase != Phase::Downloading {
            return (phase, problem);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn checked(updater: &Arc<Updater>) -> (Phase, Option<Problem>) {
    updater.clone().check().await.unwrap();
    let state = updater.state();
    (state.phase, state.problem)
}

#[tokio::test]
async fn a_signed_release_is_downloaded_through_a_redirect() {
    let (base, answers) = serve();
    let folder = tempfile::tempdir().unwrap();
    let updater = updater(&base, folder.path());
    assert_eq!(
        checked(&updater).await,
        (Phase::Idle, Some(Problem::NoRelease))
    );
    publish(&answers, &SigningKey::from_bytes(&[8; 32]));
    assert_eq!(
        checked(&updater).await,
        (Phase::Idle, Some(Problem::BadSignature))
    );
    publish(&answers, &key());
    assert_eq!(checked(&updater).await, (Phase::Available, None));
    let downloads = download_dir(folder.path());
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::write(downloads.join("sanctuary-8-setup.exe"), "old").unwrap();
    assert_eq!(downloaded(&updater).await, (Phase::Ready, None));
    assert_eq!(updater.ready().as_deref(), Some("9.0.0"));
    assert_eq!(
        updater.received.load(Ordering::Relaxed),
        CONTENT.len() as u64
    );
    let mut names: Vec<_> = std::fs::read_dir(&downloads)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, [INSTALLER, MANIFEST, SIGNATURE]);
}

#[tokio::test]
async fn a_file_that_is_not_the_releases_is_not_kept() {
    let (base, answers) = serve();
    let folder = tempfile::tempdir().unwrap();
    let updater = updater(&base, folder.path());
    publish(&answers, &key());
    checked(&updater).await;

    let mut other = CONTENT.to_vec();
    other[0] ^= 1;
    let longer = [CONTENT, b"!"].concat();
    let cases = [
        (answer_of("200 OK", &other), Problem::WrongFile),
        (answer_of("200 OK", &longer), Problem::WrongFile),
        (answer_of("200 OK", &CONTENT[1..]), Problem::WrongFile),
        (
            cut("200 OK", &CONTENT[1..], CONTENT.len()),
            Problem::NoConnection,
        ),
        (answer_of("404 Not Found", b""), Problem::NoRelease),
    ];
    for (answer, problem) in cases {
        answers
            .lock()
            .unwrap()
            .insert("/elsewhere".to_owned(), answer);
        assert_eq!(
            downloaded(&updater).await,
            (Phase::Available, Some(problem))
        );
        assert!(!download_dir(folder.path()).exists(), "{problem:?}");
    }
}

#[tokio::test]
async fn an_oversized_description_and_plain_http_are_refused() {
    let (base, answers) = serve();
    let folder = tempfile::tempdir().unwrap();
    publish(&answers, &key());
    let huge = vec![b' '; realm_update::MAX_MANIFEST_BYTES + 1];
    answers
        .lock()
        .unwrap()
        .insert(format!("/{MANIFEST}"), answer_of("200 OK", &huge));
    let updater = updater(&base, folder.path());
    assert_eq!(
        checked(&updater).await,
        (Phase::Idle, Some(Problem::WrongFile))
    );
    let strict = Remote::new(base, true).unwrap();
    assert_eq!(strict.description().await, Err(Problem::NoConnection));
}

/// Stand-ins that note which steps were taken, and fail at one of them.
struct Script {
    fails_at: Option<&'static str>,
    taken: RefCell<Vec<&'static str>>,
}

impl Script {
    fn step(&self, name: &'static str) -> bool {
        self.taken.borrow_mut().push(name);
        self.fails_at != Some(name)
    }
}

impl Steps for Script {
    async fn engines_closed(&self) -> bool {
        self.step("close")
    }

    async fn back_up(&self) -> Result<Option<String>, InstallFailure> {
        match self.step("backup") {
            true => Ok(None),
            false => Err(InstallFailure::BackupFailed),
        }
    }

    async fn check_download(&self, _: Option<&str>) -> Result<(), InstallFailure> {
        match self.step("check") {
            true => Ok(()),
            false => Err(InstallFailure::WrongFile),
        }
    }

    fn start_helper(&self) -> Result<(), InstallFailure> {
        match self.step("start") {
            true => Ok(()),
            false => Err(InstallFailure::HelperMissing),
        }
    }

    async fn helper_ended(&self) {
        self.step("ended");
    }
}

#[tokio::test]
async fn the_helper_starts_only_after_the_games_are_saved_and_backed_up() {
    let all = ["close", "backup", "check", "start", "ended"];
    let cases = [
        (Some("close"), InstallFailure::ServersSilent, 1),
        (Some("backup"), InstallFailure::BackupFailed, 2),
        (Some("check"), InstallFailure::WrongFile, 3),
        (Some("start"), InstallFailure::HelperMissing, 4),
        (None, InstallFailure::HelperFailed, 5),
    ];
    for (fails_at, failure, steps) in cases {
        let script = Script {
            fails_at,
            taken: RefCell::default(),
        };
        assert_eq!(carry_out(&script).await, failure);
        assert_eq!(*script.taken.borrow(), all[..steps]);
    }
}
