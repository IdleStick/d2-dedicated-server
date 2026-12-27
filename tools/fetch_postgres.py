#!/usr/bin/env python3
"""Fetch the pinned PostgreSQL bundle for this OS into target/postgres/<version>/."""

import hashlib
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from contextlib import contextmanager
from pathlib import Path

VERSION = "19.0.0"
RELEASE_URL = f"https://github.com/theseus-rs/postgresql-binaries/releases/download/{VERSION}"
BUNDLES = {
    "Windows": (
        f"postgresql-{VERSION}-x86_64-pc-windows-msvc.zip",
        "5b0ceae52de3dbb356a2003fd95c5a323e220bab1e1b6e3ba3bb0da61f8b9ef9",
    ),
    "Linux": (
        f"postgresql-{VERSION}-x86_64-unknown-linux-gnu.tar.gz",
        "ec7044fb9e2f1126383a869e463c8028d403d161c6a4a88501f43ca64112b623",
    ),
}
DESTINATION = Path(__file__).resolve().parent.parent / "target" / "postgres" / VERSION


def download(url, path):
    """Saves `url` to `path` and returns the SHA-256 of what arrived."""
    digest = hashlib.sha256()
    with urllib.request.urlopen(url) as response, path.open("wb") as file:
        while chunk := response.read(1 << 20):
            digest.update(chunk)
            file.write(chunk)
    return digest.hexdigest()


@contextmanager
def temporary_folder(**options):
    """A `TemporaryDirectory` that PostgreSQL can use too. On Windows, Python lets only administrators
    and the owner into one. PostgreSQL gives up an administrator's rights when it starts, and on
    Windows Server the owner of what an administrator makes is the group, not the user."""
    with tempfile.TemporaryDirectory(**options) as folder:
        if os.name == "nt":
            full_access = f"{os.environ['USERNAME']}:(OI)(CI)F"
            subprocess.run(["icacls", folder, "/grant", full_access], check=True, stdout=subprocess.DEVNULL)
        yield Path(folder)


def unpack(archive, folder):
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as bundle:
            # extractall drops drive letters, leading slashes and ".." from member names.
            bundle.extractall(folder)
    else:
        with tarfile.open(archive) as bundle:
            # Early Python 3.11 releases, such as Debian 12's, have no filters. The archive is
            # the pinned one: its checksum was checked before this.
            filtered = {"filter": "data"} if hasattr(tarfile, "data_filter") else {}
            bundle.extractall(folder, **filtered)


def fetch():
    """Returns the folder with the PostgreSQL programs, downloading them if absent."""
    if DESTINATION.is_dir():
        return DESTINATION / "bin"
    system = platform.system()
    if system not in BUNDLES or platform.machine().lower() not in ("amd64", "x86_64"):
        sys.exit(f"no pinned PostgreSQL bundle for {system} {platform.machine()}")
    name, expected = BUNDLES[system]
    DESTINATION.parent.mkdir(parents=True, exist_ok=True)
    # Beside the destination, so the final rename cannot leave a half-unpacked folder behind.
    with temporary_folder(dir=DESTINATION.parent) as temporary:
        archive = temporary / name
        print(f"downloading {name}", file=sys.stderr)
        actual = download(f"{RELEASE_URL}/{name}", archive)
        if actual != expected:
            sys.exit(f"checksum of {name} is {actual}, expected {expected}")
        unpacked = temporary / "unpacked"
        unpack(archive, unpacked)
        # The bundles hold one folder named after themselves.
        entries = list(unpacked.iterdir())
        root = entries[0] if len(entries) == 1 else unpacked
        shutil.move(root, DESTINATION)
    return DESTINATION / "bin"


if __name__ == "__main__":
    print(fetch())
