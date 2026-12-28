# Implementation Status

The program is named **Sanctuary** (owner's decision, 2026-12-26). State of 2026-12-27.

**It is playable in tests, and not released.** Two unmodified 1.14d clients logged in, made characters, and played together on it ([record](research/phase1-realm-play.md)). The one Windows installer (it carries the Diablo II 1.14d files, so nothing else is needed) ran for the first time on 2026-12-26, on the owner's PC.

## Roadmap

| Phase | State |
|---|---|
| 0 Audit | Done ([REFERENCE_AUDIT.md](REFERENCE_AUDIT.md), [REUSE_LEDGER.md](REUSE_LEDGER.md)) |
| 1 Engine | Done: d2-server as a separate process ([ADR 0011](decisions/0011-d2-server-engine.md)) |
| 2 Workspace, 3 Domain and persistence | Done. Redis was dropped ([ADR 0010](decisions/0010-one-installed-program.md)) |
| 4 Realm protocol | Accounts, characters, chat, game list and joining work with the real client. The ladder board and its search work too. There is no friends feature: the 1.14d client has no screen for it. Channel operators, realm moderators, ladder seasons, expiry and CD key checks work with the real client too ([record](research/phase9-chat-seasons-keys.md)) |
| 5 Game runtime and ingress | Works with the real client, including saves after a clean leave, a kick, a ban and a stop of the program. Trading between two real clients works, also when a connection, the engine or the program ends in the middle of it ([record](research/phase9-combined-run.md#trading-between-two-players)) |
| 6 Several game servers and modes | Two GSIDs ran side by side with a real client on each. Modes are kept apart. Classic, Expansion, ladder and hardcore were tried with the real client ([record](research/phase9-combined-run.md)) |
| 7 Events | Stone of Jordan sales are counted per GSID, once each, and start "Diablo Walks the Earth" in Hell games. With the real client the clone came, fought, died and dropped the Annihilus ([record](research/phase7-diablo-clone.md)). The Pandemonium event works up to the fight in Uber Tristram; its end and the Torch are covered by engine tests only ([record](research/phase7-pandemonium-event.md)) |
| 8 Admin and operations | Admin pages in one window, player history, audit log, settings, memory limit, installers. Daily backups with a restore page. With two real clients in 0.3.0: a restart now, at a time and after the last game, its warnings and its cancelling, one game server restarted and stopped alone, the join file's gateway entry, and Diablo II found on the computer. The Update button is built; its download and its failures ran against a local release server, an installation through it never |
| 9 Hardening | Load and failure drills with scripted players ran and their findings are fixed ([record](research/load-and-failures.md)). An independent security review ran; its findings are fixed, but for the one about a crashed PostgreSQL under [Known limits](#known-limits) |

## What was checked, and where

| Check | Windows 11 | Linux containers ([record](research/linux.md)) |
|---|---|---|
| Format, clippy with warnings denied, all tests | Pass | Pass (Debian 12) |
| Live PostgreSQL tests (`python tools/live_tests.py`) | Pass | Pass |
| Admin pages: lint, types, tests, build | Pass | Pass |
| Real client | Pass, two at once | Pass, one: account, ladder character, game, saved, new season |
| Package | Installer builds. The programs in it ran from their folder: scripted players logged in and played | `.deb` and `.tar.gz` build |
| Installation and service | Installs in 24 s; the service, its own account, the database's first start, the firewall rule and the window work. The update from 0.2.0 to 0.3.0 by a silent run of the installer took 14 s and kept settings, game files, firewall rule and backups; that realm had no accounts yet, and a copy of a 0.2.0 realm with accounts and characters moved to 0.3.0 intact. The Update button's helper, uninstall and a restart of the PC not tried yet | Pass on Debian 12 and Ubuntu 22.04; the `systemd` unit on Ubuntu 24.04 |

The GitHub workflows (`CI`) ran green on Windows and Linux for 0.3.1 on 2026-12-27: format, clippy, all tests, the live PostgreSQL tests and the admin pages. The jobs that build the packages do not run there, because the installers carry Diablo II's files, which only the owner has. The Linux packages (`.deb`, `.tar.gz`) with the game files are not built or tested yet; the Linux column above is about 0.2.0.

Not released yet, for 0.3.4: Ladder 0, the CPU and memory graphs and notices of the admin pages, the warning about an imported character's items, the `/whois` text of an Expansion player, and changes to the engine (less memory, the cube at an open stash, the Jade Figurine, the early end of an act's cutscene, Telekinesis right after another cast, reduced prices at traders, hits from objects setting off the victim's own effects, and quest items keeping their difficulty when saved; listed in [REUSE_LEDGER.md](REUSE_LEDGER.md)). They passed the tests on Windows and ran for an hour with 81 retail clients ([record](research/load-and-failures.md#one-hour-with-81-bots-on-the-server-pc)); not every change was tried by itself in a real client, and the engine's memory use on Linux was not measured.

## Not verified

- Longer play: only short visits to Normal, Nightmare and Hell were made, with few of the seven classes and at most two real clients at once.
- Whether d2-server plays like the original. It is a port of decompiled code with its own tests; no side-by-side comparison was made.
- How close the Pandemonium event's numbers are to Battle.net: the 1.14d client does not contain them. Key drops were not tried.
- Some protocol details, listed as `UNVERIFIED` in [the protocol appendix](research/protocol.md).

## Known limits

- Diablo II always connects to TCP 6112 and 4000. Other ports work only behind a router that maps them.
- A player in a ladder game gets no warning before a season ends; only the lobby's chat does.
- With the CD key check on, a key can stay in use for about 3 minutes after its player lost the connection.
- Games with a password do not appear in the client's game list.
- An account holds at most 18 characters.
- Successful logins and new characters are not rate limited, so an account holder can grow the player history.
- The engine's save store and control port listen on this computer only, but without a password. Another program on the same computer could talk to them.
- If PostgreSQL has crashed, a program on the same computer that takes its port first could be sent the database password; the port is open to this computer only.
- On Windows, a program that holds 6112 or 4000 on one specific address may go unnoticed by the overview page.
- The import warns about carried items only (`warnings` of `POST /api/import/characters`, from the engine's `check-save --items`, a small addition of Sanctuary's patch to the engine). It runs the engine's load of the player's item list without a game: it does not cover the corpse, the mercenary's items, the golem, quests, waypoints or skills, nor anything the game does after the join. It needs the game folder and the engine on the control computer; without them it says `items_unchecked`. The engine's rule is not copied into the realm, so a newer engine changes the answer with it.

## Decisions

All ADRs in [decisions/](decisions/) are accepted; 0001 is superseded by 0011. The owner's decisions are listed in [OPEN_QUESTIONS_AND_RISKS.md](OPEN_QUESTIONS_AND_RISKS.md#1-owner-decisions).

The admin API can import an account (by its stored password hash) and a 1.14d `.d2s` character into it (`POST /api/import/accounts`, `/api/import/characters`; see `docs/ADMIN_API.md`). Run on 2026-12-27 against a private server: the imported account logged in with its plaintext password, listed and joined with a level 88 ladder sorceress, and a clean leave saved it as version 2. Windows only; not run on Linux.
