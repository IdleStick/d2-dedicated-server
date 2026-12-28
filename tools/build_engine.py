"""Builds the game engine (d2-server) from its pinned source into target/engine/bin.

The engine is a separate AGPL-3.0 program that Sanctuary starts as a child process. Nothing of it
is linked into Sanctuary or stored in this repository. One dependency of it has no licence and is
replaced by tools/engine/bnet-crypt-vm, and Sanctuary changes d2-server with one patch, so the output
carries what is needed to rebuild it.
"""

import filecmp
import re
import shutil
import stat
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ENGINE = ROOT / "target" / "engine"
SOURCES = ENGINE / "src"
OUTPUT = ENGINE / "bin"
OWNER = "https://github.com/5andr0"
# d2-server depends on a crate of this name that has no licence. Ours takes its place.
REPLACED = "bnet-crypt-vm"
REPLACEMENT = ROOT / "tools" / "engine" / REPLACED
# Sanctuary's changes to d2-server itself; describe_source lists them.
PATCH = ROOT / "tools" / "engine" / "d2-server.patch"

# d2-server's own build settings expect the other checkouts beside it.
PINNED = {
    "d2-server": "42cb37c462ed8824e0763257be82898b930cf453",
    "d2-proto": "749f382211ea3941b55942fc2a2bea5e47cd0190",
    "casc-reader-rs": "a8a694f8b15a308418768e1fab620c038dc3fa04",
}


def git(folder, *args):
    subprocess.run(["git", "-C", str(folder), *args], check=True)


def checkout(name, commit):
    folder = SOURCES / name
    if not (folder / ".git").exists():
        folder.mkdir(parents=True, exist_ok=True)
        git(folder, "init", "--quiet")
        # The engine embeds text files and checks their bytes.
        git(folder, "config", "core.autocrlf", "false")
        git(folder, "remote", "add", "origin", f"{OWNER}/{name}.git")
    git(folder, "fetch", "--quiet", "--depth", "1", "origin", commit)
    git(folder, "checkout", "--quiet", "--force", commit)


def remove(folder):
    if not folder.exists():
        return
    # Git marks its object files read-only, which stops Windows from deleting them.
    for path in folder.rglob("*"):
        path.chmod(path.stat().st_mode | stat.S_IWRITE)
    shutil.rmtree(folder)


def use_replacement(server):
    """Points the engine's build at our crate. The checkout restores both files on the next run."""
    copy = SOURCES / REPLACED
    # Also throws away a checkout of the original that an earlier version of this script made.
    remove(copy)
    shutil.copytree(REPLACEMENT, copy, ignore=shutil.ignore_patterns("target", "Cargo.lock"))
    with (server / ".cargo" / "config.toml").open("a", encoding="utf-8", newline="\n") as config:
        config.write(f'\n[patch."{OWNER}/{REPLACED}"]\n{REPLACED} = {{ path = "../{REPLACED}" }}\n')
    # Only the replaced package's entry changes: it loses its git source and dependencies, so that
    # --locked still holds every other package to the engine's lock file.
    lock = server / "Cargo.lock"
    entry = rf'(name = "{REPLACED}"\nversion = "[^"]+"\n)source = [^\n]+\ndependencies = \[\n(?: [^\n]+\n)*\]\n'
    text, found = re.subn(entry, r"\1", lock.read_text(encoding="utf-8"))
    if found != 1:
        sys.exit(f"{lock} does not list {REPLACED} as expected")
    lock.write_text(text, encoding="utf-8", newline="\n")


def describe_source(server):
    """Puts beside the program what the AGPL asks us to give with a changed build."""
    for document in ("LICENSE", "NOTICE.md"):
        shutil.copy2(server / document, OUTPUT)
    rebuild = OUTPUT / "rebuild"
    # Laid out as in Sanctuary's repository, so that the script runs where it lies.
    tools = rebuild / "tools"
    remove(rebuild)
    shutil.copytree(SOURCES / REPLACED, tools / "engine" / REPLACED)
    shutil.copy2(PATCH, tools / "engine")
    shutil.copy2(__file__, tools)
    sources = "".join(f"- {name}: {OWNER}/{name} at commit {commit}\n" for name, commit in PINNED.items())
    (OUTPUT / "SOURCE.md").write_text(
        "# Source of this game engine\n\n"
        "The engine is d2-server, licensed AGPL-3.0-or-later (see LICENSE and NOTICE.md), a separate\n"
        "program that Sanctuary starts. It is built from:\n\n"
        f"{sources}\n"
        "## Changes made by Sanctuary (December 2026)\n\n"
        f"d2-server's dependency `{REPLACED}` has no licence and is not part of this build. It is\n"
        f"replaced by the crate in `rebuild/tools/engine/{REPLACED}` (AGPL-3.0-or-later), which offers\n"
        "the same names and refuses every login proof. d2-server's `.cargo/config.toml` and\n"
        "`Cargo.lock` are edited to use the replacement.\n\n"
        f"Source files of d2-server are changed by `rebuild/tools/engine/{PATCH.name}`\n"
        "(December 2026):\n\n"
        "- The chat command `/players` in a game's own chat does nothing; a request of Sanctuary's own\n"
        "  in the realm store sets the number of a game instead, and a realm game server with a live\n"
        "  world always uses its game pool, which takes that request. As in the original, the number\n"
        "  counts only while it is higher than the number of living players.\n"
        "- A second request of Sanctuary's own in the realm store says one line in the chat of everybody\n"
        "  in a game, as when the server is about to shut down.\n"
        "- As in the original, a 1.14d character saved during a trade is saved with the belongings it had\n"
        "  when the trade opened. Before, who dropped out of a trade lost the items they offered.\n"
        "- As in the original, a 1.14d character saved right after an item changed loads with its items.\n"
        "  Before, one saved while a stop cancelled their trade came back without any on screen.\n"
        "- A new command `d2-server check-save --items` loads a save's carried items as a game does and\n"
        "  says whether the game would keep them, for the admin's warning when a character is imported.\n"
        "- The games of one server share the game's tables, and the rooms of a map share their tile\n"
        "  lookup, instead of each holding a copy. On Windows the program asks for the segment heap,\n"
        "  which returns the memory of closed games. Both change memory use only.\n"
        "- A game gives back the tiles of a map room when it unloads the room, and empties each frame\n"
        "  the records of what happened that only the engine's tests read. Before, both grew until the\n"
        "  game ended. The entry that a freed monster leaves behind is about half as large.\n"
        "- As in the original, using the Horadric Cube at the open stash closes the stash first.\n"
        "  Before, the client went on showing the stash. A player busy with anything else cannot open\n"
        "  the cube.\n"
        "- As in the original, a unique or champion of Act III carries the Jade Figurine. Before, it\n"
        "  never dropped, so the quest The Golden Bird could not be started.\n"
        "- As in the original, a client may report the end of an act's cutscene before the new act has\n"
        "  loaded. Before, that report was lost and the player could use no portal for the rest of the\n"
        "  game.\n"
        "- As in the original, a skill used on an object or an item (Telekinesis) can follow another cast\n"
        "  at once. Before, it was dropped until the last cast's animation had ended.\n"
        "- As in the original, reduced prices on a player's items count when they buy, gamble and repair.\n"
        "  Before, the client showed the lower price and the full one was taken.\n"
        "- As in the original, a hit from a barrel, trap or fire counts as a hit for the victim's own\n"
        "  effects: a skill cast when struck or on death, Energy Shield, Bone Armor and Cyclone Armor.\n"
        "- As in the original, a saved quest item keeps the difficulty it was found in. Before, a staff or\n"
        "  Khalim's Will from Nightmare or Hell did not work there in a later game.\n\n"
        "## Rebuilding\n\n"
        "With Git, Python 3 and Rust installed, run `python rebuild/tools/build_engine.py`. The program\n"
        "appears in `rebuild/target/engine/bin`.\n",
        encoding="utf-8",
    )


def main():
    for name, commit in PINNED.items():
        checkout(name, commit)
    server = SOURCES / "d2-server"
    # The checkout restored the sources, so the patch always meets the pinned text.
    git(server, "apply", PATCH)
    use_replacement(server)
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--bin", "d2-server"], cwd=server, check=True
    )
    executable = "d2-server.exe" if sys.platform == "win32" else "d2-server"
    # The engine's settings always name a target, so Cargo adds a folder for it.
    built = list((server / "target").glob(f"*/release/{executable}"))
    if len(built) != 1:
        sys.exit(f"expected one built {executable}, found {len(built)}")
    OUTPUT.mkdir(parents=True, exist_ok=True)
    describe_source(server)
    # An engine that is running cannot be overwritten, and need not be when nothing changed.
    target = OUTPUT / executable
    if not (target.is_file() and filecmp.cmp(built[0], target, shallow=False)):
        try:
            shutil.copy2(built[0], target)
        except PermissionError:
            # Going on would let an older build, perhaps one we may not distribute, be packaged.
            sys.exit(f"{target} is running and was not replaced; the new build is {built[0]}")
    print(target)


if __name__ == "__main__":
    main()
