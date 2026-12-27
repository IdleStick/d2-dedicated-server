#!/usr/bin/env python3
"""Builds everything and assembles an installation in target/dist, then packs it for this OS:
an Inno Setup installer on Windows; a .deb and a .tar.gz on Linux.

The installer and the Linux packages carry the files of Diablo II 1.14d that the program needs, so
--game and --version-check (the folders holding them) are required; see docs/DEVELOPMENT.md.
--without-game only builds and assembles, for CI, which has no game files, and makes no package.
"""

import argparse
import json
import os
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

import build_engine
import fetch_postgres

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "target" / "dist"
ADMIN_UI = ROOT / "apps" / "admin-ui"
PACKAGING = ROOT / "packaging"
WINDOWS = sys.platform == "win32"
OS_NAME = "windows" if WINDOWS else "linux"
EXE = ".exe" if WINDOWS else ""
# Updates are installed by a service of their own on Windows only.
PROGRAMS = ("sanctuary-server", "Sanctuary") + (("sanctuary-updater",) if WINDOWS else ())
PACKAGES = ("sanctuary-server", "sanctuary-window") + (("sanctuary-updater",) if WINDOWS else ())
TRIPLE = "x86_64-pc-windows-msvc" if WINDOWS else "x86_64-unknown-linux-gnu"
# The PostgreSQL programs that the server runs, the last two for its backups; the rest stays out.
POSTGRES_PROGRAMS = ("initdb", "pg_ctl", "postgres", "pg_dump", "pg_restore")
# Import libraries, extension build files and server languages whose runtimes we do not ship.
POSTGRES_UNUSED = (
    "*.lib", "*.a", "pgxs", "pkgconfig", "doc", "man", "*plpython*", "*plperl*", "*pltcl*",
    # The Python that the Linux build brings for plpython.
    "libpython*", "python3.*",
)
# Every distribution has these. The copies in the Linux bundle are Debian 12's, which need a newer
# C library than Ubuntu 22.04 has; packaging/linux/control asks for the system's instead.
SYSTEM_LIBRARIES = ("libstdc++.so*", "libgcc_s.so*", "libexpat.so*", "libcrypt.so*")
# Prefixes of the Microsoft Visual C++ runtime, which Windows itself does not include.
VC_RUNTIME = ("vcruntime", "msvcp", "concrt", "vccorlib", "vcomp")
# Blizzard's files must never be in anything we hand out.
FORBIDDEN_SUFFIXES = ()
FORBIDDEN_NAMES = ("game.exe",)

# The files an installation needs from Diablo II 1.14d; the last comes from the folder of the version check.
GAME_FILES = ("Game.exe", "Patch_D2.mpq", "d2exp.mpq", "d2data.mpq", "CheckRevision.mpq")

INNO_VERSION = "6.7.3"
INNO_URL = f"https://api.nuget.org/v3-flatcontainer/tools.innosetup/{INNO_VERSION}/tools.innosetup.{INNO_VERSION}.nupkg"
INNO_SHA256 = "f780898e402ff80612cc8d9fcb8c6e02932bd1cb4c900ffdaa31f9341cfb49f4"
INNO = ROOT / "target" / "tools" / f"innosetup-{INNO_VERSION}"


def run(*command, cwd=ROOT, env=None):
    subprocess.run([str(part) for part in command], cwd=cwd, env=env, check=True)


def cargo_metadata(folder):
    command = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TRIPLE]
    output = subprocess.run(command, cwd=folder, check=True, capture_output=True).stdout
    return json.loads(output)


def build_programs():
    """Returns the folder with our release programs."""
    command = ["cargo", "build", "--release", "--locked"]
    for package in PACKAGES:
        command += ["-p", package]
    if not WINDOWS:
        run(*command)
        return ROOT / "target" / "release"
    # A static C runtime, so that our programs need nothing installed first. With an explicit
    # target the flag does not reach build scripts, and development builds are left alone.
    env = dict(os.environ, CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static")
    run(*command, "--target", TRIPLE, env=env)
    return ROOT / "target" / TRIPLE / "release"


def build_admin_ui():
    npm = shutil.which("npm")
    if not npm:
        sys.exit("npm is not on PATH")
    run(npm, "ci", cwd=ADMIN_UI)
    run(npm, "run", "build", cwd=ADMIN_UI)
    return ADMIN_UI / "dist"


def imports(path):
    """The names of the DLLs a Windows program or DLL loads, delayed ones included."""
    data = path.read_bytes()

    def number(offset, size=4):
        return int.from_bytes(data[offset : offset + size], "little")

    header = number(0x3C)
    if data[header : header + 4] != b"PE\0\0":
        sys.exit(f"{path} is not a Windows program")
    optional = header + 24
    sections = optional + number(header + 20, 2)
    table = [struct.unpack_from("<8sIIII", data, sections + 40 * i) for i in range(number(header + 6, 2))]

    def offset_of(address):
        for _, virtual_size, virtual, raw_size, raw in table:
            if virtual <= address < virtual + max(virtual_size, raw_size):
                return address - virtual + raw
        sys.exit(f"{path}: address {address:#x} is in no section")

    # Where the data directories start in PE32+ and PE32.
    directories = optional + (112 if number(optional, 2) == 0x20B else 96)
    names = set()
    # (directory index, size of one entry, offset of the name's address in it)
    for index, size, field in ((1, 20, 12), (13, 32, 4)):
        start = number(directories + 8 * index)
        if not start:
            continue
        entry = offset_of(start)
        while name := number(entry + field):
            text = offset_of(name)
            names.add(data[text : data.index(b"\0", text)].decode("ascii").lower())
            entry += size
    return names


def copy_postgres(destination):
    source = fetch_postgres.fetch().parent
    ignore = shutil.ignore_patterns(*POSTGRES_UNUSED, *(() if WINDOWS else SYSTEM_LIBRARIES))
    for folder in ("lib", "share"):
        shutil.copytree(source / folder, destination / folder, ignore=ignore, symlinks=True)
    bin_folder = destination / "bin"
    bin_folder.mkdir()
    for name in POSTGRES_PROGRAMS:
        shutil.copy2(source / "bin" / f"{name}{EXE}", bin_folder)
    if not WINDOWS:
        return source
    # Only the DLLs that what we ship asks for, directly or through one another.
    available = {path.name.lower(): path for path in (source / "bin").glob("*.dll")}
    pending = [*bin_folder.iterdir(), *(destination / "lib").rglob("*.dll")]
    while pending:
        for name in imports(pending.pop()):
            found = available.get(name)
            if found and not (bin_folder / found.name).exists():
                pending.append(Path(shutil.copy2(found, bin_folder)))
    return source


def vc_redist():
    """The newest folder of redistributable Visual C++ runtime DLLs on this machine."""
    found = []
    for variable in ("ProgramFiles", "ProgramFiles(x86)"):
        base = Path(os.environ[variable]) / "Microsoft Visual Studio"
        for folder in base.glob("*/*/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT"):
            version = folder.parents[1].name.split(".")
            if all(part.isdigit() for part in version):
                found.append(([int(part) for part in version], folder))
    if not found:
        sys.exit("no Visual C++ redistributable folder: install the Visual Studio C++ build tools")
    return max(found)[1]


def add_vc_runtime(package):
    """Puts the runtime DLLs that PostgreSQL needs beside its programs, and proves that every DLL
    any shipped program asks for is either shipped or part of Windows."""
    postgres_bin = package / "postgres" / "bin"
    system = Path(os.environ["SystemRoot"]) / "System32"
    redist = vc_redist()
    added = set()
    pending = [*package.rglob("*.exe"), *package.rglob("*.dll")]
    while pending:
        program = pending.pop()
        ours = not program.is_relative_to(package / "postgres")
        for name in imports(program):
            if name.startswith(VC_RUNTIME):
                if ours:
                    sys.exit(f"{program.name} needs {name}: it must be built with a static C runtime")
                if not (postgres_bin / name).exists():
                    pending.append(Path(shutil.copy2(redist / name, postgres_bin / name)))
                    added.add(name)
            elif not (
                name.startswith(("api-ms-win-", "ext-ms-"))
                or (program.parent / name).exists()
                or (not ours and (postgres_bin / name).exists())
                or (system / name).exists()
            ):
                sys.exit(f"{program.name} needs {name}, which is neither shipped nor part of Windows")
    note = (
        "Microsoft Visual C++ runtime files, redistributed unchanged under the terms of the Visual\n"
        "Studio licence (https://learn.microsoft.com/visualstudio/releases/2022/redistribution):\n"
        f"{', '.join(sorted(added))} from version {redist.parents[1].name}.\n"
    )
    (package / "licenses" / "visual-c-runtime.txt").write_text(note, encoding="utf-8")


def licence_texts(folder):
    files = sorted(p for p in folder.iterdir() if p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")))
    return "".join(f"\n--- {p.name}\n{p.read_text(encoding='utf-8', errors='replace')}" for p in files if p.is_file())


def crate_notices(workspace, roots):
    """The crates from elsewhere that are linked into `roots`, with their licence texts."""
    metadata = cargo_metadata(workspace)
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    pending = [key for key, package in packages.items() if package["name"] in roots]
    seen = set()
    while pending:
        key = pending.pop()
        if key in seen:
            continue
        seen.add(key)
        pending += [
            dependency["pkg"]
            for dependency in nodes[key]["deps"]
            if any(kind["kind"] is None for kind in dependency["dep_kinds"])
        ]
    parts = []
    for package in sorted((packages[key] for key in seen), key=lambda p: (p["name"], p["version"])):
        if not package["source"]:
            continue
        parts.append(
            f"\n=== {package['name']} {package['version']} ({package['license'] or 'no licence stated'})"
            f" {package['repository'] or ''}\n{licence_texts(Path(package['manifest_path']).parent)}"
        )
    return "".join(parts)


def npm_notices():
    """The JavaScript packages that are built into the admin pages."""
    pending = list(json.loads((ADMIN_UI / "package.json").read_text(encoding="utf-8"))["dependencies"])
    found = {}
    while pending:
        name = pending.pop()
        if name in found:
            continue
        folder = ADMIN_UI / "node_modules" / name
        package = json.loads((folder / "package.json").read_text(encoding="utf-8"))
        found[name] = f"\n=== {name} {package['version']} ({package.get('license')})\n{licence_texts(folder)}"
        pending += package.get("dependencies", {})
    return "".join(found[name] for name in sorted(found))


def add_licences(package, postgres_source):
    licences = package / "licenses"
    postgres = licences / "postgresql"
    postgres.mkdir(parents=True)
    shutil.copy2(ROOT / "LICENSE", licences / "sanctuary.txt")
    for name in ("COPYRIGHT", "LICENSE", "source-input.json"):
        shutil.copy2(postgres_source / name, postgres)
    shutil.copytree(postgres_source / "dependency-notices", postgres / "dependencies")

    # The engine's licence, notices and how to rebuild it, everything but the program itself.
    shutil.copytree(build_engine.OUTPUT, licences / "engine", ignore=shutil.ignore_patterns(f"d2-server{EXE}"))
    server = build_engine.SOURCES / "d2-server"
    others = "".join(
        f"\n=== {name}\n{licence_texts(build_engine.SOURCES / name)}" for name in build_engine.PINNED if name != "d2-server"
    )
    (licences / "engine" / "dependency-licences.txt").write_text(others, encoding="utf-8")
    (licences / "engine-crates.txt").write_text(crate_notices(server, {"d2-server"}), encoding="utf-8")
    (licences / "rust-crates.txt").write_text(crate_notices(ROOT, set(PACKAGES)), encoding="utf-8")
    (licences / "admin-pages.txt").write_text(npm_notices(), encoding="utf-8")


def refuse_game_files(package):
    for path in package.rglob("*"):
        if path.suffix.lower() in FORBIDDEN_SUFFIXES or path.name.lower() in FORBIDDEN_NAMES:
            sys.exit(f"{path} is a game file and must never be packaged")


def assemble(version):
    programs = build_programs()
    pages = build_admin_ui()
    build_engine.main()

    package = DIST / f"sanctuary-{version}-{OS_NAME}-x64"
    if package.exists():
        shutil.rmtree(package)
    package.mkdir(parents=True)
    for name in PROGRAMS:
        shutil.copy2(programs / f"{name}{EXE}", package)
    shutil.copytree(pages, package / "admin-ui")
    (package / "engine").mkdir()
    shutil.copy2(build_engine.OUTPUT / f"d2-server{EXE}", package / "engine")
    postgres_source = copy_postgres(package / "postgres")
    add_licences(package, postgres_source)
    if WINDOWS:
        add_vc_runtime(package)
    refuse_game_files(package)
    return package


def fetch_inno():
    compiler = INNO / "tools" / "ISCC.exe"
    if compiler.is_file():
        return compiler
    INNO.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=INNO.parent) as temporary:
        archive = Path(temporary) / "innosetup.nupkg"
        actual = fetch_postgres.download(INNO_URL, archive)
        if actual != INNO_SHA256:
            sys.exit(f"checksum of the Inno Setup package is {actual}, expected {INNO_SHA256}")
        unpacked = Path(temporary) / "unpacked"
        with zipfile.ZipFile(archive) as bundle:
            bundle.extractall(unpacked)
        shutil.move(unpacked, INNO)
    return compiler


def pack_windows(package, version, game, version_check):
    """The installer takes the game's files from their folders; they never enter the package folder."""
    name = f"{package.name}-setup"
    defines = [f"/DVersion={version}", f"/DSource={package}", f"/DGameFolder={game}", f"/DVersionCheckFolder={version_check}"]
    run(fetch_inno(), "/Qp", *defines, f"/O{DIST}", f"/F{name}", PACKAGING / "windows" / "sanctuary.iss")
    return [DIST / f"{name}.exe"]


# No file may be writable by others than its owner, whatever the checkout had: a folder mounted
# from Windows makes every file writable by all.
OTHERS_WRITE = 0o022


def as_root(entry):
    entry.mode &= ~OTHERS_WRITE
    entry.uid = entry.gid = 0
    entry.uname = entry.gname = "root"
    return entry


# The game's files are data for the engine, never run on Linux, whatever mode the source folder had.
GAME_FILE_MODE = 0o644


def game_file_as_root(entry):
    entry = as_root(entry)
    entry.mode = GAME_FILE_MODE
    return entry


def game_files(game, version_check):
    """The five files by their names in the folder `game` of an installation."""
    return [(game / name, name) for name in GAME_FILES[:-1]] + [(version_check / GAME_FILES[-1], GAME_FILES[-1])]


def pack_linux(package, version, game, version_check):
    linux = PACKAGING / "linux"
    files = game_files(game, version_check)
    icon = ROOT / "apps" / "window" / "icon.ico"
    archive = DIST / f"{package.name}.tar.gz"
    with tarfile.open(archive, "w:gz") as bundle:
        bundle.add(package, f"{package.name}/sanctuary", filter=as_root)
        bundle.add(icon, f"{package.name}/sanctuary/icon.ico", filter=as_root)
        for source, name in files:
            bundle.add(source, f"{package.name}/sanctuary/game/{name}", filter=game_file_as_root)
        for name in ("install.sh", "postinst", "sanctuary.service", "sanctuary.desktop"):
            bundle.add(linux / name, f"{package.name}/{name}", filter=as_root)

    deb = DIST / f"{package.name}.deb"
    with tempfile.TemporaryDirectory(dir=DIST) as temporary:
        root = Path(temporary) / "root"
        shutil.copytree(package, root / "opt" / "sanctuary", symlinks=True)
        shutil.copy2(icon, root / "opt" / "sanctuary")
        (root / "opt" / "sanctuary" / "game").mkdir()
        for source, name in files:
            copy = Path(shutil.copy2(source, root / "opt" / "sanctuary" / "game" / name))
            copy.chmod(GAME_FILE_MODE)
        for name, folder in (
            ("sanctuary.service", "usr/lib/systemd/system"),
            ("sanctuary.desktop", "usr/share/applications"),
        ):
            (root / folder).mkdir(parents=True)
            shutil.copy2(linux / name, root / folder)
            # systemd warns about a unit that is executable.
            (root / folder / name).chmod(0o644)
        control = root / "DEBIAN"
        control.mkdir()
        text = (linux / "control").read_text(encoding="utf-8").replace("@VERSION@", version)
        (control / "control").write_text(text, encoding="utf-8")
        for script in ("postinst", "prerm", "postrm"):
            shutil.copy2(linux / script, control)
            (control / script).chmod(0o755)
        root.chmod(0o755)
        for path in root.rglob("*"):
            if not path.is_symlink():
                path.chmod(path.stat().st_mode & ~OTHERS_WRITE)
        run("dpkg-deb", "--root-owner-group", "--build", root, deb)
    return [archive, deb]


def game_folders():
    """The folders of the game's files, or None for a build without them."""
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--game", metavar="FOLDER", type=Path, help="folder of Diablo II 1.14d (Game.exe, Patch_D2.mpq, d2exp.mpq, d2data.mpq)")
    parser.add_argument("--version-check", metavar="FOLDER", type=Path, help="folder with CheckRevision.mpq")
    parser.add_argument("--without-game", action="store_true", help="only build and assemble, for CI")
    options = parser.parse_args()
    if options.without_game:
        return None
    if None in (options.game, options.version_check):
        parser.error("--game and --version-check are required, or --without-game")
    game, version_check = options.game.resolve(), options.version_check.resolve()
    for source, name in game_files(game, version_check):
        if not source.is_file():
            parser.error(f"{source} is missing")
    return game, version_check


def main():
    folders = game_folders()
    metadata = cargo_metadata(ROOT)
    version = next(p["version"] for p in metadata["packages"] if p["name"] == PACKAGES[0])
    package = assemble(version)
    if folders is None:
        print(package)
        return
    packed = pack_windows(package, version, *folders) if WINDOWS else pack_linux(package, version, *folders)
    for path in (package, *packed):
        print(path)


if __name__ == "__main__":
    main()
