# Developer Guide

For what works, see [implementation status](IMPLEMENTATION_STATUS.md).

## Prerequisites

- [rustup](https://rustup.rs). `rust-toolchain.toml` selects the Rust version, clippy and rustfmt.
- A C linker: on Windows, Visual Studio Build Tools with "Desktop development with C++"; on Linux, gcc (for example `build-essential`).
- Python 3.12 or newer, for the scripts in `tools/`.
- Node.js with npm, for the admin UI: `^22.22.2`, `^24.15.0` or `>=26`. CI uses 24.

No database server, no Redis and no Docker. A Diablo II installation is not needed to build or test.

## PostgreSQL

Sanctuary runs its own PostgreSQL 19. `python tools/fetch_postgres.py` downloads the pinned build for Windows or Linux x86-64 into `target/postgres/19.0.0/` and checks its SHA-256. An installation expects the same folder contents at `postgres/` next to the executable; in a development tree point `[database] bin_dir` at `target/postgres/19.0.0/bin`.

The Windows build needs the Microsoft Visual C++ runtime (`VCRUNTIME140.dll`), which it does not contain. The installer brings it.

At first start the program creates a database cluster in `postgres/data` under its state directory, with a random password kept in that directory, listening on 127.0.0.1 only (`[database] port`, 5433). It starts and stops the server itself, and takes over a server left running by a crash. To start over (**deletes all data**), stop Sanctuary and delete the `postgres` folder of the state directory. Server logs are in `postgres/data/log`, one file per weekday.

To use your own server instead, set `[database] url` or `SANCTUARY_DATABASE__URL`. The client is built without TLS, so keep it on this machine or a private network.

## Configuration

`config/realm.example.toml` documents every key. The file is found in this order:

1. `--config <path>`
2. the `SANCTUARY_CONFIG` environment variable
3. `%PROGRAMDATA%\sanctuary\config\realm.toml` (Windows) or `/etc/sanctuary/realm.toml` (Linux), if present

A file named by 1 or 2 must exist. Environment variables named `SANCTUARY_<SECTION>__<KEY>` override the file, for example `SANCTUARY_LOGGING__FILTER=debug`. Unknown keys are errors. The program does not read `.env`.

## Running

```
cargo run -p sanctuary-server -- --config config/realm.toml --state-dir target/state
```

It runs until Ctrl+C: realm, ingress and the game worker stop first, then control, then PostgreSQL. `--only <role>` (repeatable: `realm`, `ingress`, `control`, `game-worker`, `events`) runs some roles only; the processes then need the same `internal.token`, and their own state directories when they share a machine. A second server on a state directory that is in use exits at once.

The state directory holds the database, keys and logs (`logs/`, one file per day, 14 kept). Without `--state-dir` it is `%PROGRAMDATA%\sanctuary\data` or `/var/lib/sanctuary`. The program creates it private to the account that runs it (on Windows also SYSTEM and Administrators); an existing folder keeps its permissions.

`/healthz` answers while the process is up. `/readyz` returns 200 when the database answers and 503 when it does not; both are on `[health] bind`, 127.0.0.1:8100. On Windows PowerShell use `curl.exe`.

## Game engine

```
python tools/build_engine.py
```

This fetches the pinned source of d2-server, applies our patch (`tools/engine/d2-server.patch`), builds it with our replacement for a dependency that has no licence, and puts the program into `target/engine/bin`. Name it in `[worker] engine_program`, and your Diablo II folder in `[worker] game_dir`, to host games from a development build.

`tools/retail-client-rig` runs real 1.14d clients in containers against it, see [the record](research/phase1-realm-play.md#repeating-the-test). Only this rig needs Docker.

## Migrations

The program applies them at start. To add one, create `crates/persistence/migrations/<number>_<name>.sql`, using the next number after the highest one there, in the same zero-padded form (`0002_...`). They are embedded into the binary at build time. Migrations are forward-only: never edit or renumber one that has been applied anywhere; add a new one.

## Admin UI

```
cd apps/admin-ui
npm ci
npm run dev
```

Open the URL Vite prints. The dev server proxies `/api` to the admin address, `127.0.0.1:8110`. `npm run build` writes static files to `apps/admin-ui/dist`.

## Checks

CI (`.github/workflows/ci.yml`) runs these on Windows and Linux. From the repository root:

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

In `apps/admin-ui`:

```
npm run lint
npm run typecheck
npm test
npm run build
```

### Integration tests

Tests that need PostgreSQL are marked ignored. This runs them against a throwaway cluster, which it deletes afterwards:

```
python tools/live_tests.py
```

Arguments replace the default `--workspace --all-features`, for example `-p realm-persistence`. CI runs it on Windows and Linux.

## Release build

```
python tools/package.py --game "C:\path\to\Diablo II" --version-check "C:\path\to\folder-with-CheckRevision"      # Windows
python tools/package.py --game /path/to/Diablo\ II --version-check /path/to/folder-with-CheckRevision        # Linux
python tools/package.py --without-game      # only builds and assembles; CI uses it, it has no game files
```

This builds the programs, the admin pages and the engine, and leaves an installation folder and an installer in `target/dist`: an Inno Setup installer on Windows, a `.deb` and a `.tar.gz` on Linux. Each package (the Windows installer, the `.deb` and the `.tar.gz`) carries the files of Diablo II 1.14d that Sanctuary needs (`Game.exe`, `Patch_D2.mpq`, `d2exp.mpq`, `d2data.mpq` and `CheckRevision.mpq`), so nothing else has to be installed. The Windows compilation stops if `Game.exe` is not version 1.14d. The files are read from their folders and never enter the installation folder.

## Releases and updates

An installed Sanctuary can update itself on Windows from the newest GitHub release. It installs only what is signed with the project's Ed25519 key. A build has this only if both of these were there when it was compiled:

- `packaging/update.pub`, the public key;
- the environment variable `SANCTUARY_REPOSITORY`, the repository as `owner/name`.

### Once: make the key

```
cargo run -p sign-release -- new-key
```

This writes the private key to `.sanctuary/update.key` in your user folder and the public one to `packaging/update.pub`. Commit the public key. Never copy the private key into the project, a chat or CI; keep a second copy on something offline.

### Each release

1. Raise `version` in the root `Cargo.toml`. An installation accepts only a higher version than its own.
2. Build the packages with the repository named, on Windows and (for the Linux packages) on Linux:

   ```
   $env:SANCTUARY_REPOSITORY = "owner/name"; python tools/package.py      # PowerShell
   SANCTUARY_REPOSITORY=owner/name python tools/package.py                # Linux
   ```

3. Put the Linux packages, if any, beside the Windows installer in `target/dist`, write what is new into a text file (plain text, at most 4000 bytes) and sign:

   ```
   cargo run -p sign-release -- sign --notes notes.txt
   ```

   This writes `update.json` and `update.json.sig` into `target/dist`. It takes the files of the current version by their names.
4. Make a GitHub release and attach `update.json`, `update.json.sig` and every package that `update.json` names. Installations read the release that GitHub calls the latest, so do not mark it as a draft or pre-release. A published file must not be changed: its hash is signed.

### If the private key is lost

Nothing can sign for the installations out there, so none of them can update itself again. Make a new key (delete `packaging/update.pub` first), release as usual, and tell the owners to install that one version by hand; from then on updates work again. The same applies if the key may have been copied by somebody else, and then do it at once.

### How an installation updates

The server downloads the release into `update` in its data folder and starts the service `SanctuaryUpdater` (`apps/updater`). That checks everything again, runs the installer silently and leaves `result.json`, `updater.log` and `installer.log` in `update` in the program folder.

## Game files

Never commit, upload or distribute Diablo II files (executables, MPQ archives, character saves or anything extracted from them). `.gitignore` catches common names only, so check what you stage. CI never downloads game data. An installation referenced by `worker.game_dir` is read-only to this project.
