# Sanctuary on Linux

Run on 2026-12-26 in containers on a Windows 11 PC (Docker Desktop, cgroup v2): 0.1.0 from 3:00 to 4:35 PM PST, 0.2.0 from 8:45 to 9:20 PM PST. Docker is only the test bench. Not run: real Linux hardware, a Linux desktop, ARM.

## What ran where (0.2.0)

| Check | Where | Result |
|---|---|---|
| fmt, clippy, tests (135), live database tests (37), admin pages (18 tests) | Debian 12, Rust 1.99.1, Node 24 | Pass |
| `python tools/package.py`, engine built with its patch | Debian 12 | Pass; file modes fixed, see below |
| Update from a build of 4:09 PM, `.deb` | Debian 12; Ubuntu 24.04 with systemd | Fails, see [Updating](#updating) |
| The same, `install.sh` | Ubuntu 22.04 | Fails, see [Updating](#updating) |
| Fresh install, play, reinstall over it (`.deb` also remove and purge) | `.deb` and `install.sh` on Debian 12 and Ubuntu 22.04 | Pass; data stays, stop takes up to 3 s and leaves no process |
| The unit: `verify`, `security` (4.4 "OK"), stop, start, restart, killed process, **Stop** on the admin pages | Ubuntu 24.04 with systemd | Pass |
| Backup and a new ladder season (with its backup) under the unit's sandbox | Same | Pass |
| Retail 1.14d client: account, ladder character, game, walk, save and exit, new season, log in again, play as non-ladder | Server: the same, after a repair by hand of the old build's database | Pass |

Packages: files owned by root, nothing writable by others, no Windows or game files, licences present, no debug sections, no unresolved library on Debian 12 or Ubuntu 22.04.

`/readyz` answers ready a moment before games can be made: scripted players that start at once get "servers are down" on their first tries (0.1.0 as well).

The window app was not run again (first round, 0.1.0): it builds without GUI libraries and uses `xdg-open`; with the installed service stopped it tries to start a private server, fails, and from the application menu nothing is seen. Not changed, as it is a design decision.

## Updating

**An update to a newer version is not proven on Linux yet.** Installing 0.2.0 over itself keeps all data. The only older package at hand was an internal build of 4:09 PM, from before the security fixes of that afternoon, which nobody had installed. Its database belongs to the superuser `sanctuary`. Every build since works as the role `sanctuary_realm`, which may not change that database, so the update ended with `permission denied for schema public`. No data was lost. The program does not convert such a database, because no installation has one. On Windows the update from a later 0.1.0 build, with the present layout, was [tried and works](phase9-chat-seasons-keys.md).

## Fixed

| Fault | Fix |
|---|---|
| Clippy and tests did not compile (0.1.0) | `Access` moved from a Windows-only module to `closing.rs` |
| `fetch_postgres.py` failed on Debian 12 | Tar filter only where Python has it; the checksum is checked first |
| The database did not start on Ubuntu 22.04 | The system's `libstdc++`, `libgcc_s`, `libcrypt`, `libexpat` are used |
| Unused Python in the package | Excluded |
| `install.sh` deleted `/opt/sanctuary/game` on update | Everything but `game` is replaced |
| Packages built from a Windows-mounted folder had files writable by all, and an executable unit | `tools/package.py` removes others' write permission and sets the unit and desktop file to 0644 |

In such a package other source files (licences, icon) still carry the executable bit; a build from a Git checkout does not.

## How to repeat

1. Debian 12 container with Rust, Node 24 and Python 3, the project mounted read-only and copied without `target`, `node_modules` and `.git`; run the CI commands and `tools/package.py` as a normal user.
2. Install the packages in clean containers (`--init`, so stopped processes are reaped); `curl http://127.0.0.1:8100/readyz` says when the server is up.
3. Update test: `realm-load` picks a random account tag and password each run. For this run a copy of it inside the container read them from `LOAD_TAG` and `LOAD_PASSWORD`, so the same players could log in after the update. Compare counts and a checksum over `character_saves` with `psql` (0.1.0: user `sanctuary`, password in `/var/lib/sanctuary/postgres/password`; 0.2.0: `sanctuary_realm`, `realm-password`).
4. systemd needs no `--privileged`, but `--cap-add SYS_ADMIN --security-opt writable-cgroups=true --cgroupns=private --tmpfs /run --tmpfs /run/lock`: without `SYS_ADMIN` the unit's sandbox cannot be set up (`217/USER`).
5. Real client: connect that container to the `sanctuary-rig` network, mount `Game.exe`, `Patch_D2.mpq`, `d2exp.mpq`, `d2data.mpq` and `CheckRevision.mpq` read-only into `/opt/sanctuary/game`, set `advertised_realm` and `advertised_ingress` to its address, and set the client's `BNETIP` to the same (afterwards back to the relay's).
