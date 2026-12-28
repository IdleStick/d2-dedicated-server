# Code Reuse Ledger

**No third-party program code is part of what Sanctuary ships.** From libd2 (listed below) come test values, one short table of numbers, and two adapted tables with their small decoders in a crate that is only used for tests. Protocol facts and design ideas from the reference repositories are cited in [REFERENCE_AUDIT.md](REFERENCE_AUDIT.md). Normal package dependencies are listed in `Cargo.lock` and `apps/admin-ui/package-lock.json`; `tools/package.py` puts their licence texts into every package.

Do not mark a component approved until its licence and technical fit have been reviewed.

## Entry format
Source URL, commit, files or components, licence and copyright notice, dependency implications, 1.14d compatibility evidence, security and build review, modifications, attribution and distribution obligations, approval status.

## Review results

| Component | Commit | Licence | Intended use | Status |
|---|---|---|---|---|
| 5andr0/d2-server | `42cb37c` | AGPL-3.0-or-later; port of Redivivus | Separate worker process, built by `tools/build_engine.py` and distributed as a changed build | **Used** ([ADR 0011](decisions/0011-d2-server-engine.md)). Source files are changed by `tools/engine/d2-server.patch` (AGPL-3.0-or-later, 2026-12-26): `/players` in a game's chat does nothing, a new store request sets a game's number, a live-world realm server always uses the game pool, a character saved during a trade keeps what it had when the trade opened, one saved right after an item changed loads with its items, and a new command `check-save --items` says whether a save's carried items would load (2026-12-27), games share the tables and map rooms their tile lookup, and on Windows the program asks for the segment heap, which only saves memory (2026-12-27), and the cube used at the open stash closes the stash first and is refused to a player busy with anything else, as in the original (2026-12-27), and an Act III unique or champion carries the Jade Figurine, as in the original (2026-12-27), and the answer to an act's cutscene counts while the player still changes act, as in the original (2026-12-27), and a skill used on an object or an item can interrupt the last cast, as in the original (2026-12-27), and a game gives back the tiles of unloaded map rooms and empties the records only tests read, and a freed monster leaves less behind, which only saves memory (2026-12-27), and reduced prices on a player's items count when they buy, gamble and repair, as in the original (2026-12-27), and a hit from a barrel, trap or fire sets off the victim's own hit effects, such as a skill cast when struck, as in the original (2026-12-27), and a saved quest item such as the Horadric Staff keeps the difficulty it was found in, as in the original (2026-12-28). Its build settings and lock file are edited to use our `tools/engine/bnet-crypt-vm` (AGPL-3.0-or-later) instead of the unlicensed crate. `LICENSE`, `NOTICE.md`, `SOURCE.md`, the patch and the replacement's source ship beside it |
| 5andr0/d2-gateway | `377638e` | AGPL-3.0-or-later | Temporary test rig in Phase 1 | Evaluation only |
| 5andr0/d2-proto | `749f382` | AGPL-3.0-or-later | Reference for packet facts. Do not transcribe its specification files | Reference only |
| 5andr0/bnet-crypt-vm | `96e7a21` | None | None. Our replacement offers the names d2-server uses, written from d2-server's use of them, and refuses every proof | **Rejected.** Not fetched, built or distributed |
| 5andr0/d2r-client, d2r-engine | `a2b1442`, `91d1b15` | AGPL-3.0-or-later | None (D2R) | **Rejected** |
| jaenster/d2-dedicated-server: `d2gs` DLL | `b7212d7` | MIT, © 2026 jaenster | Separate 32-bit component beside a copy of the owner's `Game.exe` | Allowed with notice. Pending the Phase 1 Windows test |
| jaenster/d2-dedicated-server: `d2ingress`, `realmd` | `b7212d7` | MIT, © 2026 jaenster | Design reference. Any adapted code must carry the notice and be listed here | Allowed with notice. None copied |
| jaenster/d2-dedicated-server: container images | v0.6.2 | Contain Blizzard game data | None | **Rejected** |
| jaenster/libd2: `packages/bnet` | `d34d7a7` | MIT, © 2026 jaenster; blobs excluded; also embeds Blizzard tables elsewhere | Reference for X-SHA-1 and codecs. The expected results in `xsha1.zig` and `checkrev.zig` are copied into `crates/bnet/tests/auth.rs`, which names the source. The 16 bit widths of a save's stats in `crates/save/src/stats.rs` were checked against `packages/save/src/attributes.zig`. Adapted with its notice into `crates/scripted-client`, which is never shipped: code lengths and code assignment of the game stream's compression (`packages/util/src/huffman.zig` → `huffman.rs`) and the server packets' sizes (`packages/net/src/sc.zig` → `packets.rs`) | **Used: test values, those 16 numbers, and two adapted tables for tests.** Never use its data package |
| jaenster/redivivus | `7210c05` | MIT text on a decompilation of `Game.exe` | Facts about client behaviour | **Facts only.** Pending D1 for any other use |
| ThePhrozenKeep/D2MOO | `4c74633` | MIT, © 2020-2025 The Phrozen Keep community; README says "non-commercial use only" | Structure documentation (1.10f) | Reference only |
| jaenster/d2-clientless, d2bs-wine | `1d890a7`, `3844e60` | None | External test client, if licensed | **Blocked** until the author adds a licence |
| pvpgn/pvpgn-server | not pinned | GPL-2.0 | Compare behaviour as a black box | Reference only |

## Programs and libraries that a package contains

The installer and the `.deb` ship these beside Sanctuary's own code. Their licence texts are in the package's `licenses` folder.

| Component | Version | Licence | How it is used |
|---|---|---|---|
| d2-server | `42cb37c` | AGPL-3.0-or-later | See above |
| PostgreSQL, from [theseus-rs/postgresql-binaries](https://github.com/theseus-rs/postgresql-binaries) | 19.0.0, pinned by SHA-256 in `tools/fetch_postgres.py` | PostgreSQL License; its libraries' notices come with the bundle | Separate programs `initdb`, `pg_ctl`, `postgres` |
| Microsoft Visual C++ runtime (Windows only) | From the build computer's Visual Studio | Redistributable under the Visual Studio licence terms | DLLs that PostgreSQL needs |
| Rust crates, among them `tao`, `wry`, `tray-icon`, `rfd`, `sysinfo`, `windows-service` | `Cargo.lock` | Permissive, listed in `rust-crates.txt` | Linked |
| React and the other packages in the admin pages | `package-lock.json` | Listed in `admin-pages.txt` | Bundled into the pages |

Inno Setup 6.7.3 builds the Windows installer. Its setup program is part of the result, which its licence allows.
