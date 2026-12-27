//! Makes the release key, once, and signs releases with it. Not part of any package.
//! docs/DEVELOPMENT.md says how to use it.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use realm_platform::permissions::create_private_dir;
use realm_update::{
    MANIFEST, MAX_PACKAGE_BYTES, Manifest, Package, PublicKey, SIGNATURE, SigningKey, UpdateError,
    Version, current_version, sign, verify,
};
use sha2::{Digest, Sha256};

const USAGE: &str = "\
Usage: sign-release new-key [--key-dir <folder>] [--public <file>]
       sign-release sign --notes <file> [--dist <folder>] [--version <x.y.z>]
                    [--key-dir <folder>] [--public <file>]

The private key is kept in --key-dir, by default .sanctuary in your user folder.
--public is the public key in the repository, by default packaging/update.pub.";

const KEY_FILE: &str = "update.key";
const KEY_FOLDER: &str = ".sanctuary";

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("{USAGE}")]
    Usage,
    #[error("your user folder is unknown: give --key-dir")]
    NoHome,
    #[error("the key must not be kept in the project's folder")]
    KeyInProject,
    #[error("{} exists already: a key is made once", .0.display())]
    Exists(PathBuf),
    #[error("cannot use {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot get random bytes: {0}")]
    Random(getrandom::Error),
    #[error("{} is not the private key", .0.display())]
    BadKeyFile(PathBuf),
    #[error("{} is not the public half of this private key", .0.display())]
    WrongPublicKey(PathBuf),
    #[error("{} is too large for a release", .0.display())]
    TooLarge(PathBuf),
    #[error(transparent)]
    Update(#[from] UpdateError),
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> Error {
    |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

#[derive(Debug, Default)]
struct Options {
    key_dir: Option<PathBuf>,
    public: Option<PathBuf>,
    dist: Option<PathBuf>,
    notes: Option<PathBuf>,
    version: Option<Version>,
}

fn main() -> ExitCode {
    match run(std::env::args_os().skip(1)) {
        Ok(said) => {
            let _ = writeln!(io::stdout(), "{said}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            let _ = writeln!(io::stderr(), "{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(mut args: impl Iterator<Item = OsString>) -> Result<String, Error> {
    let command = args.next().ok_or(Error::Usage)?;
    let mut options = Options::default();
    while let Some(name) = args.next() {
        let value = args.next().ok_or(Error::Usage)?;
        match name.to_str() {
            Some("--key-dir") => options.key_dir = Some(value.into()),
            Some("--public") => options.public = Some(value.into()),
            Some("--dist") => options.dist = Some(value.into()),
            Some("--notes") => options.notes = Some(value.into()),
            Some("--version") => {
                let text = value.to_str().ok_or(Error::Usage)?;
                options.version = Some(Version::parse(text).map_err(UpdateError::from)?);
            }
            _ => return Err(Error::Usage),
        }
    }
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let key_dir = match options.key_dir.take() {
        Some(folder) => folder,
        None => home()?.join(KEY_FOLDER),
    };
    let public = options
        .public
        .take()
        .unwrap_or_else(|| project.join("packaging/update.pub"));
    match command.to_str() {
        Some("new-key") => new_key(&project, &key_dir, &public),
        Some("sign") => {
            let dist = options.dist.unwrap_or_else(|| project.join("target/dist"));
            let version = match options.version {
                Some(version) => version,
                None => current_version()?,
            };
            let notes = options.notes.ok_or(Error::Usage)?;
            sign_release(&key_dir, &public, &dist, version, &notes)
        }
        _ => Err(Error::Usage),
    }
}

fn home() -> Result<PathBuf, Error> {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or(Error::NoHome)
}

fn new_key(project: &Path, key_dir: &Path, public: &Path) -> Result<String, Error> {
    let project = fs::canonicalize(project).map_err(at(project))?;
    let absolute = std::path::absolute(key_dir).map_err(at(key_dir))?;
    // Canonical as far as it exists, to compare like with like.
    let existing = absolute.ancestors().find(|folder| folder.exists());
    let existing = existing.map(fs::canonicalize).transpose();
    if existing
        .map_err(at(key_dir))?
        .is_some_and(|folder| folder.starts_with(project))
    {
        return Err(Error::KeyInProject);
    }
    for taken in [key_dir.join(KEY_FILE), public.to_owned()] {
        if taken.exists() {
            return Err(Error::Exists(taken));
        }
    }
    // Only a folder made now is private for certain; `remove_dir` takes an empty one only.
    if key_dir.exists() {
        fs::remove_dir(key_dir).map_err(at(key_dir))?;
    }
    create_private_dir(key_dir).map_err(at(key_dir))?;

    let mut seed = [0; 32];
    getrandom::fill(&mut seed).map_err(Error::Random)?;
    let key_file = key_dir.join(KEY_FILE);
    File::create_new(&key_file)
        .and_then(|mut file| file.write_all(&seed))
        .map_err(at(&key_file))?;
    let text = PublicKey::from(&SigningKey::from_bytes(&seed)).to_hex();
    fs::write(public, format!("{text}\n")).map_err(at(public))?;
    Ok(format!(
        "Public key, written to {}: {text}\nThe private key is in {}. Keep a copy of it somewhere safe.",
        public.display(),
        key_file.display()
    ))
}

fn sign_release(
    key_dir: &Path,
    public: &Path,
    dist: &Path,
    version: Version,
    notes: &Path,
) -> Result<String, Error> {
    let key_file = key_dir.join(KEY_FILE);
    let seed = fs::read(&key_file).map_err(at(&key_file))?;
    let seed = <[u8; 32]>::try_from(seed).map_err(|_| Error::BadKeyFile(key_file))?;
    let key = SigningKey::from_bytes(&seed);
    let published = fs::read_to_string(public).map_err(at(public))?;
    let published = PublicKey::from_hex(published.trim())?;
    // The programs out there would refuse the release.
    if published != PublicKey::from(&key) {
        return Err(Error::WrongPublicKey(public.to_owned()));
    }

    let name = |rest: &str| format!("sanctuary-{version}-{rest}");
    let windows = package(dist, name("windows-x64-setup.exe"))?;
    let mut linux = Vec::new();
    for file in [name("linux-x64.deb"), name("linux-x64.tar.gz")] {
        if dist.join(&file).exists() {
            linux.push(package(dist, file)?);
        }
    }
    let manifest = Manifest {
        version: version.clone(),
        notes: fs::read_to_string(notes)
            .map_err(at(notes))?
            .trim()
            .to_owned(),
        windows: Some(windows),
        linux,
    };
    let (bytes, signature) = sign(manifest.clone(), &key)?;
    for (file, content) in [(MANIFEST, &bytes), (SIGNATURE, &signature)] {
        let path = dist.join(file);
        fs::write(&path, content).map_err(at(&path))?;
    }
    verify(&bytes, &signature, &published)?;

    let files = manifest.windows.iter().chain(&manifest.linux);
    let files: Vec<_> = files.map(|package| package.file.as_str()).collect();
    Ok(format!(
        "Signed release {version}. Publish these from {}: {MANIFEST}, {SIGNATURE}, {}",
        dist.display(),
        files.join(", ")
    ))
}

fn package(dist: &Path, file: String) -> Result<Package, Error> {
    let path = dist.join(&file);
    if fs::metadata(&path).map_err(at(&path))?.len() > MAX_PACKAGE_BYTES {
        return Err(Error::TooLarge(path));
    }
    let content = fs::read(&path).map_err(at(&path))?;
    Ok(Package {
        file,
        size: content.len() as u64,
        sha256: Sha256::digest(&content).into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(words: &[&str], folder: &Path) -> Result<String, Error> {
        let mut args: Vec<OsString> = words.iter().map(Into::into).collect();
        for (option, name) in [("--key-dir", "key"), ("--public", "update.pub")] {
            args.extend([option.into(), folder.join(name).into()]);
        }
        run(args.into_iter())
    }

    #[test]
    fn a_release_signed_with_a_new_key_verifies() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let said = command(&["new-key"], folder).unwrap();
        let seed = fs::read(folder.join("key").join(KEY_FILE)).unwrap();
        let secret: String = seed.iter().map(|b| format!("{b:02x}")).collect();
        assert!(!said.contains(&secret));
        assert!(matches!(
            command(&["new-key"], folder),
            Err(Error::Exists(_))
        ));

        let installer = folder.join("sanctuary-9.0.0-windows-x64-setup.exe");
        fs::write(&installer, "an installer").unwrap();
        let notes = folder.join("notes.txt");
        fs::write(&notes, "What is new\n").unwrap();
        let words = [
            "sign",
            "--version",
            "9.0.0",
            "--dist",
            folder.to_str().unwrap(),
            "--notes",
            notes.to_str().unwrap(),
        ];
        command(&words, folder).unwrap();
        let public = fs::read_to_string(folder.join("update.pub")).unwrap();
        let manifest = verify(
            &fs::read(folder.join(MANIFEST)).unwrap(),
            &fs::read(folder.join(SIGNATURE)).unwrap(),
            &PublicKey::from_hex(public.trim()).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest.notes, "What is new");
    }

    #[test]
    fn the_key_stays_out_of_the_project() {
        let inside = Path::new(env!("CARGO_MANIFEST_DIR")).join("key-that-is-refused");
        let public = inside.join("update.pub");
        let args = ["new-key", "--key-dir"].map(OsString::from);
        let args =
            args.into_iter()
                .chain([inside.clone().into(), "--public".into(), public.into()]);
        assert!(matches!(run(args), Err(Error::KeyInProject)));
        assert!(!inside.exists());
    }
}
