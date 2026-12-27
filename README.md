<div align="center">

# Sanctuary

**Your own private Battle.net for Diablo II 1.14d.**

One program, on your own computer. Friends connect with the original, unmodified game.

![Diablo II 1.14d](https://img.shields.io/badge/Diablo_II-1.14d-8b0000)
![Windows and Linux](https://img.shields.io/badge/runs_on-Windows_%7C_Linux-1f6feb)
![Rust](https://img.shields.io/badge/server-Rust-b7410e)
![MIT licence](https://img.shields.io/badge/licence-MIT-2ea043)

[Features](#features) · [How close to Battle.net?](#how-close-to-battlenet) · [Get started](#get-started) · [How it works](#how-it-works) · [Status](docs/IMPLEMENTATION_STATUS.md)

<img src="docs/images/overview.png" alt="The Sanctuary window: players online, games, game servers and memory use" width="820">

</div>

> [!WARNING]
> **Not released yet.** Real 1.14d clients play on it in tests, but nobody has played on it for long. [What was tested, and what was not](docs/IMPLEMENTATION_STATUS.md).

## What it is

Sanctuary is a private realm: the server side of Battle.net for Diablo II, rebuilt for a home computer. Your friends choose **Battle.net** in the game's own menu and get accounts, characters stored on the server, chat, a game list, and games for up to eight players.

It installs as one program. It brings its own database, runs in the background, and has one window to manage everything. No Docker, no command line.

## What it targets

| | |
|---|---|
| **Game** | Diablo II with Lord of Destruction, **version 1.14d only**. Not Diablo II: Resurrected, and no other versions |
| **Client** | Blizzard's original program, unmodified. Your realm is one more entry in its own gateway list, next to the original ones |
| **Goal** | The original closed realm, including Diablo Clone and the Pandemonium event, without custom balance |
| **Host** | Windows 10 and 11, Debian 12 and newer, Ubuntu 22.04 and newer, all 64-bit |
| **Size** | A home server for friends: one realm, one public address, one or more game servers behind it |

## Features

✅ seen working with real 1.14d clients · 🧪 built in, checked only by automated tests · ❔ built in, not checked by us

### The realm

| | |
|---|---|
| ✅ | Accounts, login and Blizzard's own version check |
| ✅ | Classic and Expansion, softcore and hardcore, ladder and non-ladder, and converting a Classic character to Expansion |
| ✅ | Chat channels, whispers (`/w`), emotes (`/me`), `/join`, `/who`, `/whois` and the Squelch button |
| ✅ | Channel operators who can kick and ban, and moderators for the whole realm |
| ✅ | Ladders (Ladder 0 is the unofficial first one; the official Ladder 1 and each later one are started by hand or every so many months). Characters move to non-ladder with everything they own, and the final standings are kept |
| ✅ | Game list, games with passwords, and the ladder board with search |
| ✅ | Normal, Nightmare and Hell, open only to characters that have earned them |
| ✅ | Characters that do not match a game are refused in the client's own words |

### The game

| | |
|---|---|
| ✅ | Fighting, parties, merchants, saving and rejoining |
| ✅ | Hardcore death is permanent |
| ✅ | Trading between players. If a connection drops during a trade, both keep their own things |
| ✅ | **Diablo Clone:** Stone of Jordan sales, "Diablo Walks the Earth", the clone, and the Annihilus |
| ✅ | **Pandemonium event:** red portals, organs, and the fight in Uber Tristram |
| 🧪 | The end of that event: organs from the lesser bosses, Hellfire Torch, Standard of Heroes |
| ✅ | Ladder-only runewords. Tried with Spirit: it forms in a ladder game and stays a plain sword in others |
| 🧪 | Ladder-only cube recipes and unique items |
| ❔ | The complete quest line, every skill of the seven classes, mercenaries, gambling, crafting, player killing, the cow level, and where the event's keys drop |

### Running it

| | |
|---|---|
| ✅ | One window for players, games, bans, settings and backups |
| ✅ | Several game servers behind one address, each with its own Diablo Clone counter that survives restarts |
| ✅ | Restart or stop everything, or a single game server: now, at a set time, or when the last game has ended. Players are warned from 30 minutes before, and every second at the end |
| ✅ | A small join file for your players: one double-click puts your realm in their game's gateway list |
| ✅ | On Windows, finds the Diablo II on your computer by itself |
| 🧪 | Updates from the admin pages, with the same choices and warnings as a restart, and a backup first |
| ✅ | The newest 50 saves of every character are kept. A crash cannot bring an older save back over a newer one |
| ✅ | Daily backups, and a page to restore them |
| ✅ | Player history: logins, characters and games, with time and address. Passwords are never stored or shown in readable form |
| ✅ | A memory limit, so that games cannot fill up the computer |
| ✅ | Expiry of characters nobody plays, off by default. The owner can bring them back |
| ✅ | CD key check, off by default: refuses missing or impossible keys, and a key that is in use. Keys can be banned along with an account |
| ✅ | `/players` as an option, off by default. The original realms did not have it |
| ❔ | Starts with the computer, before anyone signs in |

<div align="center">
<img src="docs/images/diablo-clone.png" alt="The Diablo Clone page: Stone of Jordan sales counted for each game server" width="720">
</div>

## How close to Battle.net?

Sanctuary does not contain Blizzard's server. The games run on [d2-server](https://github.com/5andr0/d2-server), an engine rebuilt from the original's reverse-engineered code, which reads monsters, items and drop rates from your own 1.14d files.

**What we cannot promise**

- **Exact behaviour.** Nobody has compared every monster, skill and drop with the original side by side.
- **The Pandemonium event's numbers.** The 1.14d client does not contain the cube recipes or how the three great bosses act. Both are reconstructions.
- **How many Stones of Jordan summon Diablo Clone.** We found no figure from Blizzard. Diablo Clone is on from the start with a placeholder of 100, and you can choose another number or turn it off (0) on the Settings page.

**What Battle.net had and Sanctuary does not**

- Cheat and bot detection
- Proof that a CD key is genuine. Only Blizzard can check that
- More than one realm to choose from

## Get started

**You need**

- your own Diablo II with Lord of Destruction, updated to 1.14d. On Windows, Sanctuary finds it by itself; on Linux you copy its files over
- for friends outside your home: TCP ports **6112** and **4000** forwarded in your router

There is no download yet. To build the installer yourself, install the [prerequisites](docs/DEVELOPMENT.md#prerequisites) and run:

```
python tools/package.py
```

It ends up in `target/dist`: a setup program on Windows, a `.deb` and a `.tar.gz` on Linux.

Then follow [Installing Sanctuary](docs/INSTALL.md). It covers the first start, letting friends in, and pointing a Diablo II client at your realm.

## How it works

```mermaid
flowchart LR
    client["Diablo II 1.14d<br>(unmodified)"]
    subgraph pc["Your computer"]
        realm["Realm<br>login, chat, characters, game list"]
        ingress["Ingress<br>checks each player's ticket"]
        control["Control<br>places games, owns every save"]
        engine["Game engine<br>d2-server"]
        db[("PostgreSQL")]
        window["Sanctuary window"]
    end
    client -- "TCP 6112" --> realm
    client -- "TCP 4000" --> ingress
    realm --> control
    ingress --> engine
    engine -- "saves and events" --> control
    control --> db
    window --> control
```

- **Only two ports face the Internet.** The engine, the database and the admin pages answer on your computer only.
- **The realm decides, not the client.** Each join needs a ticket that works once and expires quickly.
- **Accounts and saves live in the database**, never in the engine. If the engine crashes, characters continue from their last save.

## For developers

The server is written in Rust, the admin pages in React and TypeScript. The [developer guide](docs/DEVELOPMENT.md) covers building, running and testing.

| Path | Contents |
|---|---|
| `apps/sanctuary` | The server program, `sanctuary-server`: runs the server's parts in one process |
| `apps/realm` | Login, chat, characters and the game list for the client |
| `apps/ingress` | The public game port: checks each player's ticket and passes the connection to the engine |
| `apps/control` | Places games on servers, owns characters and saves, serves the admin pages |
| `apps/game-worker` | Runs the game engines |
| `apps/events` | Follows up game events such as Diablo Clone |
| `apps/window`, `apps/admin-ui` | The Sanctuary window and its pages |
| `crates/` | Shared parts: protocol, saves, database, configuration, Windows and Linux differences |
| `tools/` | Building the engine and the installers, live tests, and a rig that runs real clients in containers |

| Topic | Document |
|---|---|
| Design | [Architecture](docs/ARCHITECTURE.md), [decisions](docs/decisions/) |
| The client's protocol | [Protocol notes](docs/research/protocol.md) |
| Tests with real clients | [Realm play](docs/research/phase1-realm-play.md), [Diablo Clone](docs/research/phase7-diablo-clone.md), [Pandemonium event](docs/research/phase7-pandemonium-event.md), [combined run and trading](docs/research/phase9-combined-run.md), [chat, seasons, expiry and CD keys](docs/research/phase9-chat-seasons-keys.md) |
| Load and failures | [Drills with scripted players](docs/research/load-and-failures.md) |
| Unknowns and risks | [Open questions and risks](docs/OPEN_QUESTIONS_AND_RISKS.md) |

## Licences and thanks

- Sanctuary is open source under the [MIT licence](LICENSE), except `tools/engine`, which is built into the engine and is AGPL-3.0-or-later like it.
- The game engine is [d2-server](https://github.com/5andr0/d2-server) by 5andr0, under the AGPL-3.0: a separate program that Sanctuary starts and links nothing from. An installation carries its licence and what is needed to rebuild it.
- [Redivivus](https://github.com/jaenster/redivivus) by jaenster, the recovered 1.14d source, is where we look up how the original behaves.
- The [reuse ledger](docs/REUSE_LEDGER.md) lists everything else that was used or consulted.