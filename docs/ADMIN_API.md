# Admin API

The contract between the admin pages (`apps/admin-ui`) and the control role (`apps/control`). JSON over HTTP under `/api`, on the same address that serves the pages: `[admin] bind`, by default `http://127.0.0.1:8110`.

## Who may use it
There is no login: **whoever can use this computer can manage Sanctuary.** Every program and every user on it can reach the API and do all of it. What keeps everyone else out:

- `[admin] bind` must be a loopback address; anything else is a configuration error.
- The `Host` header must be `localhost` or a loopback address, which stops DNS rebinding.
- An `Origin` header, if present, must be the address that was asked, so another site's page in the owner's browser is refused.
- Every request that changes something needs the header `X-Sanctuary: 1`. Browsers cannot send it from another site without permission.
- No CORS headers are sent, so other sites cannot read an answer.

Do not forward or proxy the admin port to a network.

## Rules
- Names are `snake_case`. Ids are UUID strings. Times are RFC 3339 in UTC. A missing value is `null`.
- Errors are `{"error": "<code>"}`: 400 `invalid_request` (may add `"field"`), 403 `not_allowed` (refused by the rules above), 404 `not_found`, 409 with a specific code, 503 `unavailable`.
- Lists that can grow take `limit` (at most 100) and `after` (the `next` of the previous page) and answer `{"items": [...], "next": string | null}`.
- Every change is written to the audit log with target and reason. It records `sanctuary` as who did it; a player who changes their own password in the game is recorded by account name, under the action `change_password`.
- Password hashes, saves, tokens and game passwords never appear.

## Reading
| Request | Answer |
|---|---|
| `GET /api/overview` | `Overview` |
| `GET /api/servers` | `Server[]` |
| `GET /api/games` | `Game[]` |
| `GET /api/accounts?search=&after=&limit=` | page of `Account` |
| `GET /api/accounts/{id}` | `AccountDetails` |
| `GET /api/accounts/by-name/{name}` | `AccountDetails` of the account with exactly that name, regardless of case. 404 `not_found` |
| `GET /api/characters?search=&after=&limit=` | page of `Character` |
| `GET /api/characters/{id}` | `CharacterDetails` |
| `GET /api/bans?active=true&after=&limit=` | page of `Ban` |
| `GET /api/audit?after=&limit=` | page of `AuditEntry`, newest first |
| `GET /api/join-file?address=&name=` | Not JSON: the join file for players, as the attachment `Join Sanctuary.cmd`. It changes nothing. `address` is an IPv4 address or a host name that starts with a letter (the client takes anything that starts with a digit for an IPv4 address); `name` is what the gateway list shows: 1 to 31 ASCII letters, digits, spaces, `-`, `_` or `.`, and none of Battle.net's four gateway names. Both are trimmed. 400 names the `field` |
| `GET /api/player-history?search=&account=&after=&limit=` | page of `PlayerEvent`, newest first. `search` is the start of an account, character or game name or of an address, regardless of case; `account` is an account id |
| `GET /api/metrics?range=1h\|6h\|24h` | `Metrics`. `range` defaults to `1h`; anything else is 400 `invalid_request` with `field` `range` |

```ts
Overview = { version, started_at, players_online: number, players_in_game: number /* characters in games now */, games: number, servers_working: number, servers_total: number,
             game_memory_mb: number | null,   // what the engine processes hold; null when none reports it
             memory_limit_mb: number,
             realm_port: number, game_port: number,   // where players connect
             problems: Problem[],
             shutdowns: Shutdown[] }          // what is planned to restart or stop
// gsid null: all of Sanctuary. `at`: when it happens at the latest. `underway`: it has happened and the server has not
// confirmed yet. games and players: what still runs there. servers_working and servers_total leave stopped servers out.
Shutdown = { gsid: number | null, action: 'restart' | 'stop' | 'update', when: 'now' | 'at' | 'wait', at: string, underway: boolean,
             version: string | null,          // what an update installs; null otherwise
             games: number, players: number }
// What stops the realm from working, so that the pages can say how to fix it.
Problem = 'no_game_folder' | 'game_folder_unusable' | 'no_version_check_file' | 'engine_missing' | 'engine_down' | 'no_public_address' | 'realm_port_taken' | 'game_port_taken' | 'memory_limit_reached' | 'backup_failing' | 'all_servers_stopped'
// 'backup_failing': the last backup failed, or the backup folder cannot be written.
// '*_port_taken': the port cannot be opened yet. Sanctuary tries again every 5 seconds.
Modes = { edition: 'classic' | 'expansion', progression: 'ladder' | 'non_ladder', character_mode: 'softcore' | 'hardcore' }
Difficulty = 'normal' | 'nightmare' | 'hell'
Server = { gsid: number, name: string, healthy: boolean, accepting_games: boolean, stopped: boolean, games: number, game_slots: number, players: number,
           engine: { name, version } | null, last_report_at: string | null,
           dclone: { total_sales: number, sales_since_activation: number, activations: number, last_activation_at: string | null, threshold: number | null } }
Game = { id, gsid, name, description, modes: Modes, difficulty: Difficulty, has_password: boolean, created_at,
         max_players: number, players: { character_id, character_name, class: number, level: number }[] }
Account = { id, name, created_at, online: boolean, banned: boolean, characters: number, chat_moderator: boolean }
AccountDetails = Account & { cd_keys: number,   // CD keys it logged in with that a ban can cover, at most 8
                             character_list: Character[], bans: Ban[] }
Character = { id, name, account_id, account_name, class: number, level: number, modes: Modes, highest_difficulty: Difficulty,
              dead: boolean, in_game: string | null, banned: boolean }
CharacterDetails = Character & { created_at, updated_at,
                                 experience: number,          // 0 when it could not be read from the save
                                 progression: number,         // header byte 0x25: acts completed over all difficulties, 0 to 15 in Expansion
                                 last_saved_at: string | null, // when the newest save was stored
                                 bans: Ban[], saves: { version: number, created_at, reason: string, size: number }[] }
Ban = { id, target: { kind: 'account' | 'character', id, name } | { kind: 'ip', network }, reason, created_at,
        expires_at: string | null, lifted_at: string | null,
        cd_keys: number }   // CD keys banned along with it, for as long as it is in force
AuditEntry = { id: number, occurred_at, action, target_type, target_id, target_name: string | null, reason: string | null }
PlayerEvent = { id: number, occurred_at, kind: 'account_created' | 'login' | 'login_refused' | 'logout' | 'password_changed'
                | 'password_change_refused' | 'character_created' | 'character_deleted' | 'character_converted'
                | 'game_created' | 'game_joined'
                | 'character_expired',
                account_id: string | null, account_name: string | null,   // null: no such account; the typed name is not kept
                character_name: string | null, game_name: string | null, address: string | null }
```
Class numbers are the game's: 0 Amazon, 1 Sorceress, 2 Necromancer, 3 Paladin, 4 Barbarian, 5 Druid, 6 Assassin.

### Load over time
Sanctuary looks at the computer every 10 seconds and keeps the last 24 hours in memory only (8,640 looks): a restart empties it, and the first look comes 10 seconds after the start. `Metrics` holds the looks of the range, oldest first, and no more than 360 points: when the range has more looks, every run of equal length is averaged into one point (the games' memory is averaged over the looks that report it) and stamped with the run's last time; `interval_seconds` is then the length of a point (10 for `1h`, 60 for `6h`, 240 for `24h` once that much has been kept). Nothing is read from PostgreSQL.
```ts
Metrics = { interval_seconds: number,
            pc_memory_total_mb: number,       // the computer's memory; 0 before the first look
            memory_limit_mb: number,          // worker.memory_limit_mb, for a line in the games' graph
            samples: { at: string,            // RFC 3339, UTC
                       cpu_percent: number,           // the whole computer, 0 to 100
                       sanctuary_cpu_percent: number, // Sanctuary and all it started (game engines, PostgreSQL), as a share of the whole computer, 0 to 100
                       sanctuary_memory_mb: number,   // the same processes: private memory on Windows, resident elsewhere
                       games_memory_mb: number | null,// what the game engines report, as `Overview.game_memory_mb`
                       pc_memory_mb: number }[] }     // in use on the whole computer
```

## Changing
| Request | Effect |
|---|---|
| `POST /api/kicks` `{account_id}` or `{character_id}`, `{reason}` | Ends the sessions within a few seconds. The engine saves a kicked character as for any lost connection |
| `POST /api/bans` `{target: {kind, id} or {kind: 'ip', network}, reason, expires_at, cd_keys?: bool}` | Bans and kicks. `cd_keys`, only for an account (else 400 with field `cd_keys`), also bans the CD keys it logged in with: a login with one is refused as banned until the ban ends or is lifted |
| `POST /api/bans/{id}/lift` `{reason}` | Lifts a ban |
| `POST /api/accounts/{id}/password` `{password, reason}` | Sets a new game password |
| `POST /api/accounts/{id}/chat-moderator` `{moderator: bool}` | The account moderates every chat channel, or no longer does. Reaches somebody online within a few seconds |
| `POST /api/characters/{id}/restore` `{version, reason}` | Writes that save again as the newest one. 409 `character_in_use` while in a game |
| `POST /api/import/accounts` `{name, password_hash}` | Creates an account as a player's own sign-up would. `name` follows the realm's rules (2 to 15 letters, digits and `-_.[]`; 400 with field `name`). `password_hash` is 40 hex digits: Battle.net's X-SHA-1 of the lowercased password, which is what the realm stores for a player who typed that password (it is **not** standard SHA-1; PvPGN keeps the same value as `pass_hash`). It is sealed with the credential key like any other and never logged or audited (400 with field `password_hash`). `{id, name}`. 409 `account_exists` (compared regardless of case). Audit action `import_account`, with the name |
| `POST /api/import/characters` `{account, save}` | Adds a character to the account named `account` (404 `not_found`). `save` is the base64 of a 1.14d `.d2s` file, at most 64 KB. It is checked as the realm checks every save it reads: size (and that it equals the length in the header), signature, version 0x60 (1.10 and later, as the realm writes it), checksum, character name, class (Druid and Assassin only with the Expansion bit), level 1 to 99. A failure is 400 `invalid_save` with the `field` that failed: `size`, `signature`, `version`, `checksum`, `name`, `class`, `level`; a body that is not base64 is 400 `invalid_request`, field `save`. Name, class, level, Classic or Expansion, ladder, hardcore, died, title progression and the portrait are read from the header, the experience from the stats section. The file is stored byte for byte as the character's first save (version 1, no lease); the engine reads it when the character first enters a game. `{id, name, class, level, warnings: ImportWarning[]}`; `warnings` is empty when nothing was found (see [Warnings of an import](#warnings-of-an-import)). 409 `name_taken` (all accounts, regardless of case), `too_many_characters` (`max_characters_per_account`), `ladder_closed` (a ladder character while a season is being reset). Audit action `import_character`, with the character name and the account |
| `POST /api/servers/{gsid}/name` `{name}` | Renames a logical server |
| `POST /api/shutdown` `{gsid?, action, when?, at?}` | Plans a restart or stop of all of Sanctuary, or with `gsid` of one logical server; see below. `action`: `restart`, `stop`, for all of Sanctuary only `update` (see Updates below), or for a stopped server `start` (at once, no `when`). 400 with field `at` or `when`; 409 `shutdown_planned` (a server while all of Sanctuary is planned), `shutdown_underway`, `server_stopped`. 409 `no_update_ready` (an `update` without a checked download). Audit actions `update`, `restart`, `stop`, `restart_server`, `stop_server`, `start_server`, and `server_stopped` when a server's stop takes effect |
| `DELETE /api/shutdown` `{gsid?}` | Cancels that plan and tells the players. 404 when there is none. Audit action `cancel_shutdown` or `cancel_shutdown_server` |

### Warnings of an import
The import always succeeds when the file passes the checks above and is stored as it came. Afterwards the admin is told what the engine would do with the player's carried items (inventory, stash, cube, belt and worn items). The control role writes the file to a temporary folder, runs the engine's own `check-save --items` on it (the program and the game folder the game workers use; 60 s at most) and deletes the file. That command makes the same load a game makes: it rebuilds every item record and compares it byte for byte with the saved one, and one difference keeps the whole list unloaded, so the player would join the game with no items at all. There is no partial result: the engine loads all records or none.

```ts
ImportWarning =
  | { code: "items_not_loadable", records: number } // read, but the engine would keep none of the `records` item records
  | { code: "items_unreadable" }                    // the item section cannot be read as items at all
  | { code: "items_unchecked", reason: "no_game_folder" | "no_engine" | "check_failed" } // no answer was had
```

An empty `warnings` means the engine loaded the carried items in the check; it says nothing of the rest of the file. `items_unchecked` is not a verdict: the game folder is not set, the engine program is not there, or it failed or was too slow (the log says which); the items may or may not load. A save that fails the header checks is refused before this (400 `invalid_save`), and one that the engine refuses for another reason (for example a mode that does not fit its flags) also comes back as `check_failed`.

### What an import does not check
Only the header and the experience are read here; the rest of the file (quests, waypoints, NPC introductions, skills, items, mercenary, golem) is **not** parsed or rewritten, so nothing in it is dropped or changed. Of all that, only the player's carried items are checked, by the engine (below); quests, waypoints, skills, the mercenary's and golem's items and the corpse are not checked at all, and whatever the engine makes of them is decided when the character enters a game. If the stats section does not read as expected, the character is still imported and its experience is stored as 0 (the log says so); only the ladder uses it. The ladder bit of the file decides ladder or non-ladder, so a ladder save needs an open season. The checksum only detects damage and does not prove a file came from the game.

### Planned restarts and stops
`when` is `now` (every game concerned is ended and saved), `at` (a time `at`, RFC 3339, from 1 minute to 7 days ahead; no new
games in the last minute) or `wait` (no new games from now on; it happens when no game runs, and after 1 hour at the latest;
running games can still be joined). One plan per server; choosing again replaces it, and a plan for all replaces every plan.
The plans are held in memory: if Sanctuary stops for another reason, they are gone. A **stopped** server is stored in the
database and stays stopped until it is started, also after a restart; its name and Diablo Clone progress stay.

Players read "Server shutting down in 5 minutes." in their games and in the lobby 30, 25, 20, 15, 10, 9 to 1 minutes before,
and every second of the last 20. A plan made with less to go says its time at once. With `wait` they are first told that no new
games are opened. A cancellation is told once. For one server, only its games are told; the lobby too when no other server
takes games.

## Ladder seasons and removed characters
| Request | Answer |
|---|---|
| `GET /api/ladder` | `Ladder` |
| `GET /api/ladder/board?season=&edition=&mode=` | The best 100 of one board, `LadderEntry[]`. `edition` is `classic` or `expansion`, `mode` is `softcore` or `hardcore`. Without `season`, the running one. `season` is the number shown as "Ladder N" |
| `POST /api/ladder/reset` `{without_backup: bool}` | `{}` at once; `running` and `last_reset` tell the outcome. A backup is made, ladder games end, then the running ladder is closed in one step: every ladder character becomes non-ladder and the standings are kept. 409 `reset_running`, or `backup_confirmation_needed` with the owner's own database and `without_backup` false. Audit action `ladder_reset`, target `ladder_season` with the number of the ladder that ended and its name ("Ladder 0") |
| `GET /api/accounts/{id}/removed` | The deleted and expired characters of an account, the latest 100, `Removed[]` |
| `POST /api/characters/{id}/bring-back` `{reason}` | Gives a removed character back to its account as last saved. 409 `name_taken` or `character_limit`. Audit action `bring_back_character` |

```ts
Ladder = { season: { number: number, started_at: string },  // shown as "Ladder N"; 0 on a realm that never reset: the unofficial first ladder, and the reset starts Ladder 1
           next_reset: string | null,   // null: the next ladder starts only by hand
           running: boolean,            // a reset is under way
           last_reset: { at: string,    // the last attempt since the program started
                         failed: null | 'backup_confirmation_needed' | 'backup_failed' | 'games_did_not_end' | 'unavailable' } | null,
                         // failed: the season did not change
           backups: boolean,            // false with the owner's own database
           past: { number: number, started_at: string, ended_at: string }[] }
LadderEntry = { rank: number, name: string, class: number, level: number, experience: number, dead: boolean }
Removed = { id, name, class: number, level: number, modes: Modes, dead: boolean, removed_at: string,
            expired: boolean,           // false: the player deleted it
            name_taken: boolean }       // it cannot be brought back while true
```

## Updates
Sanctuary asks GitHub only when the owner clicks. A build without a release address and key has `supported: false` and the pages show nothing.

| Request | Answer |
|---|---|
| `GET /api/update` | `Update` |
| `POST /api/update/check` `{}` | Fetches the latest release's `update.json` and signature and answers when done, `Update`. 404 without updates; 409 `update_busy`, `update_planned` |
| `POST /api/update/download` `{}` | Starts downloading the installer and answers at once, `Update`; `GET` tells the progress. 409 `no_update_ready` (nothing to download), `update_busy`, `update_planned`. Audit action `download_update` |
| `POST /api/update/dismiss` `{}` | Forgets the last attempt's failure and the last outcome, `Update` |
| `POST /api/shutdown` `{action: 'update', when, at?}` | Installs it, planned like a restart, with the same warnings. When its time comes no new games are opened, every game server saves its games and ends its engine, a backup is made (not with your own database server), the installer is checked again and the update helper is started. Any failure up to there opens the game servers again, tells the players "The shutdown was cancelled." and sets `failure`. Audit action `update_failed` |

```ts
Update = { supported: boolean,
           installable: boolean,     // false on Linux: the pages name the package to install by hand
           current: string,          // this program's version
           phase: 'idle' | 'checking' | 'up_to_date' | 'available' | 'downloading' | 'ready',
           available: { version: string, notes: string, size: number | null, files: string[] } | null,
                                     // size: of the installer; files: the Linux packages
           received: number,         // bytes of the download so far
           problem: 'no_connection' | 'no_release' | 'bad_signature' | 'wrong_file' | 'no_space' | 'cannot_write' | null,
           failure: 'servers_silent' | 'backup_failed' | 'wrong_file' | 'helper_missing' | 'helper_failed' | null,
                                     // why the last installation attempt did not happen
           installing: boolean,
           outcome: { from: string, to: string | null, result: 'installed' | 'nothing-changed' | 'put-back' | 'broken' | 'underway',
                      reason: string | null, at: string } | null }
                                     // what the update helper reported, until dismissed; 'underway': it ended midway
```
The outcome of the helper is written to the audit log once: `update_installed` or `update_failed`.

## Backups
| Request | Answer |
|---|---|
| `GET /api/backups` | `Backups` |
| `POST /api/backups` | Makes a backup now and answers `Backups` once it is complete. 409 `backups_not_supported` |
| `POST /api/backups/{name}/restore` | `{}` at once. The roles then stop as for a restart, a backup of the present state is made, database and credential key are restored (the settings file is not) and the roles start again. `last_restore` tells the outcome. 404 for a name that is not in the list; 409 `backups_not_supported` or `backup_from_newer_version` |

```ts
Backups = { supported: boolean,        // false with the owner's own database: items is empty
            folder: string, keep: number,
            items: { name: string, created_at: string, version: string, size: number, newer: boolean }[],   // newest first
            last_restore: { name: string, at: string, failed: boolean } | null }   // null: none since the program started
```

## Settings
| Request | Answer |
|---|---|
| `GET /api/settings` | `{settings: Settings, restart_needed: bool, config_file: string, overridden: string[], included: {setting, folder: string, found_on_pc: bool}[]}`. `overridden` lists keys that an environment variable fixes. `included` lists the folder settings (`game_dir`, `version_check_dir`) that nobody needs to fill in: they are unset and Sanctuary has the files all the same, from the `game` folder beside the programs or, with `found_on_pc`, from this computer's own Diablo II (for the version check file `folder` is then Sanctuary's own copy). The pages leave those fields out |
| `PUT /api/settings` `Settings` | Checks and writes the configuration file, keeping its comments. Same answer. 400 names the `field` |
| `POST /api/restart` | Restarts the roles at once with the new settings. Running games end after their saves. The pages use `/api/shutdown` |
| `GET /api/startup` | `{"supported": bool, "enabled": bool}`: whether Sanctuary, with its game servers, starts together with the computer. Not supported when it does not run as a Windows service |
| `PUT /api/startup` `{enabled}` | Switches that on or off at once, without a restart. Same answer. 409 `startup_not_supported` where it is not supported |
| `POST /api/stop` | Stops Sanctuary completely, after the saves. The app window then offers to start it again. The app window asks here when closing it is set to stop Sanctuary |

```ts
Settings = {
  realm_name: string, realm_description: string, motd: string, allow_account_creation: boolean, max_characters_per_account: number,
  player_history_days: number,        // at least 1
  ladder_season_months: number | null, // 1 to 1200; null: a new ladder season starts only by hand
  ladder_reset_without_backup: boolean, // the clock may start a season without a backup, with the owner's own database
  character_expiry_days: number | null, // 1 to 36500; characters not played for this long are removed; null: never
  game_creations_per_hour: number,    // games one address may create per hour; 0: no limit; default 20
  game_dir: string | null,            // the owner's Diablo II 1.14d folder
  version_check_dir: string | null,   // folder with the owner's CheckRevision.mpq
  check_game_version: boolean,        // refuse a client that is not an unchanged 1.14d game; default true
  check_cd_keys: boolean,             // refuse missing or impossible CD keys and keys in use; default false
  advertised_address: string | null,  // public IPv4 address given to players; null = the address they connected to
  realm_port: number, game_port: number,  // only the port of network.realm_bind and ingress_bind; 1 to 65535,
                                          // different, and none of Sanctuary's other ports
  game_servers: number,               // servers with GSIDs 1 to this number; at least 1, default 1
  max_games: number,                  // games at once over all servers; max_games / game_servers (rounded up)
                                      // must be at most 64; default 64
  soj_threshold: number,              // Stones of Jordan per Diablo Clone activation; 0 = off; default 100,
                                      // an UNVERIFIED placeholder, not the original game's figure
  players_command: boolean,            // any player may use /players in a game; default false
  memory_limit_mb: number,            // for all game engines together; at least 256
  backup_folder: string | null,       // backup.folder; null = Sanctuary's own folder
  backup_keep: number                 // backup.keep: newest backups that stay; at least 1.
                                      // Both are unused with the owner's own database
}
```

What closing the app window does is not part of this API: the window program keeps that setting for the person at the computer.
