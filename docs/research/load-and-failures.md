# Load and failure drills

Run on 2026-12-26, 2:50 to 3:50 PM PST, on Windows 11 (32 processors). Scripted players, not the retail client.
Server: a release build of about 2:50 PM PST (the backup work was in progress in the tree) with the bundled
`d2-server` and PostgreSQL 19, on ports and a state folder of its own.

The PC was in use: processor load was 17 to 100% from other programs, so timings are only rough. CPU figures per
process are valid. Other programs also took memory (free fell to 0.5 GB at 3:12 PM while our server was idle).

## How to repeat

```
cargo build --release -p sanctuary-server -p realm-scripted-client
sanctuary-server run --config <own realm.toml> --state-dir <temporary folder>
realm-load --realm 127.0.0.1:<port> --game 127.0.0.1:<port> --players 16 --games 4 --seconds 60
```

`realm-load --help` lists the rest (`--per-address`, `--vanish-every`, `--silent`, `--pause`).
The server needs `[worker] game_dir`, and `[realm] version_check_dir` with any file named `CheckRevision.mpq`.
Each player comes from its own loopback address, so that the limits per address act as for separate homes. (The limits on connections and on new accounts per address were removed on 2026-12-27; the drills below were run with them.)
The failures were made by ending the engine, the postmaster or Sanctuary by process id, and by `POST /api/stop`.

## Load

Memory is private MB, before / peak / after. CPU is the average over the sample, idle time included, in percent
of one processor. No run had a failure except the one marked.

| Players / games | Engine MB | Sanctuary MB | PostgreSQL MB | CPU Sanctuary, engine, PostgreSQL | Join to world, median / p95 | Ping median / p95 | PC load |
|---|---|---|---|---|---|---|---|
| 8 / 1 | 106 / 182 / 121 | 13 / 14 / 14 | 91 / 91 / 91 | 3, 5, 0 | 0.12 / 0.16 s | 44 / 88 ms | 91% |
| 16 / 2 | 121 / 272 / 132 | 14 / 18 / 18 | 91 / 93 / 93 | 4, 7, 1 | 0.12 / 0.52 s | 63 / 95 ms | 90% |
| 32 / 8 | 132 / 824 / 153 | 18 / 24 / 22 | 93 / 93 / 93 | 13, 35, 2 | 1.40 / 1.52 s | 47 / 89 ms | 75% |
| 64 / 16, defaults | 153 / 889 / 165 | 22 / 27 / 25 | 93 / 93 / 93 | 12, 37, 2 | 1.29 / 1.56 s | 50 / 86 ms | 45% |
| 64 / 16, `game_slots = 16` | 88 / 1506 / 183 | 5 / 29 / 28 | 49 / 93 / 92 | 19, 57, 3 | 2.45 / 2.72 s | 36 / 76 ms | 35% |
| 15 minutes: 8 / 4, 1 s per game | 85 / 623 / 545 | 5 / 16 / 14 | 49 / 96 / 95 | 91, 161, 4 | 0.57 / 0.88 s | 39 / 76 ms | 63% |

- **What refused first with the defaults of that run:** `game_slots = 8`. The ninth game is refused with `ServersDown` (0x20);
  330 creations were refused that way, everything else worked. With 16 slots all 64 players got in.
- **15 minutes:** 2,296 games and 4,592 joins, no failure, no unanswered ping. No creep: the engine moved between
  160 and 620 MB while games came and went. It still held 545 MB with no game 45 s after the last one (other runs
  returned to 120 to 180 MB). What it holds counts against `memory_limit_mb`.
- **Vanishing without goodbye** (every second departure, 8 players): all came back, no lease or game left.
- **200 silent connections** to each port, from one address or from 200: players at other addresses logged in and
  joined as usual. From one address only 32 (realm) and 16 (game) were held at a time.  (Per-address connection limits removed on 2026-12-27.)

## One home behind one address (32 players, 4 games)

These limits were removed on 2026-12-27; the table is the record of the drill.

| Limit | Seen |
|---|---|
| 5 new accounts per minute | 5 logins, 54 account creations refused (code 9) |
| 32 realm connections | A player holds two in the lobby, so 16 fit. The connection is closed without a message |
| 16 game connections | The 17th is closed before the greeting; the join fails with no message |

## Failure drills (16 players in 4 games)

| Failure | What happened | Newest committed saves | Leases and games afterwards |
|---|---|---|---|
| Engine killed | 16 disconnected; all back in a game after 3.7 s | Kept; all 16 saved again on top | None stuck, none running |
| PostgreSQL killed | **Never recovered** (finding 2). 80 logins closed; `/readyz` says 503; admin stop answers `unavailable` | None lost or rolled back; play after the last commit is lost | See finding 2 and 3 |
| Sanctuary stopped, restarted | 16 disconnected; back after 26 s (about 15 s of that was the drill waiting) | Kept; all saved again | None stuck, none running |
| Sanctuary killed, restarted | Engine ended too; PostgreSQL was taken over. **Back after 62 s** | Kept; all saved again | Leases expired after 60 s; none running |

## Findings

Fixed on 2026-12-26, about 3:50 to 4:20 PM PST, and proved with `realm-load` on a release build.

1. **Fixed: a join right after a leave could be refused and its new lease marked lost** (7 of 8 joins). A report now
   names the lost lease with its fencing token. 8 players in 2 games with `--pause 0`: 120 joins, none failed, no
   lost lease.
2. **Fixed: a killed PostgreSQL was never started again.** It is now watched while the roles run. Postmaster ended
   with 16 players in games: "back" 3.4 s after "gone" in the log, queries answered 7.3 s after the kill. The 16 saves
   of players who left meanwhile were committed (56 rows before, 72 after, none of the 56 missing). Logins and joins
   worked (16 / 48, none failed). Only the 4 games asked for during the outage were refused (`ServersDown`).
3. **Fixed: stop and restart failed while the database was down.** The audit entry is waited for 5 s, then the action
   goes on and says so in the log. With PostgreSQL's port held by another program, `POST /api/stop` stopped
   Sanctuary with exit code 0 after 52 s (the last saves cannot be committed; the roles are abandoned after 45 s).
   A restart in that state also goes through, but the program then ends with "port is in use", as a start would.
4. **Fixed: an engine could outlive Sanctuary and keep its port.** Reproduced first (16 players, postmaster ended,
   5 s later Sanctuary ended): `d2-server` was still there 2 minutes later, 34 MB, listening, no connection, three
   waiting threads. Likely, not proven: it panics printing a failed save to the closed pipe, so its pool never asks
   the logon router to stop. Windows now ends the engine with Sanctuary (a kill-on-close job object; on Linux
   systemd's `KillMode=mixed`). Same drill: engine gone within 10 s, the next start was ready in 1.1 s and hosted
   8 games.
5. **Open: a game nobody gets into holds a slot for 60 s.** After the hard kill the old leases refused the joins for
   60 s, and the games created for them filled the slots, so others got `ServersDown`.
6. **Fixed: games created all at once passed the memory limit.** 30 games created in the same second took the engine
   to 2,493 MB with a limit of 2048. The allowance for a new game ended when a report showed it, which is before its
   world takes memory; it now lasts 15 s. The same 30 at once: 24 games in the end, engine peak 1,861 MB, no
   disconnects, the others refused with `ServersDown`.

## Defaults

| Setting | Value | Basis |
|---|---|---|
| `GAME_MEMORY_ALLOWANCE` | 90 MB (was 75) | 86 to 89 MB per game with 4 players in 8 or 16 games, with the engine of 2026-12-26. Kept as a margin: it only counts for games of the last 15 s |
| `max_games` (was `game_slots`, per engine) | 64, the engine's most (was 8) | The memory limit decides how many games fit |
| `memory_limit_mb` | 2048 | With one player each, 24 to 26 games fitted (engine 1,861 to 1,949 MB); the next were refused and the running games went on |

## One hour with 81 bots on the server PC

2026-12-27, 10:10 to 11:10 PM PST, commit c414dbb. Retail clients (kolbot) in three virtual machines on the same PC
as Sanctuary (Threadripper 1950X, 32 threads, 64 GB), one player per game, 4 game servers.

| What | Seen |
|---|---|
| Failures | 0 failed joins, 0 crashes, no warning or error in the log |
| Engine memory, 4 engines together | 105 MB without a game before the test; 1,632 MB at the start, 2,221 MB at the end; 269 MB a minute after the last game |
| Memory per game | about 19 MB at the start, 28 MB at the end. The engine before the memory fixes: about 59 MB after an hour with 50 games |
| CPU of Sanctuary | 3.1 to 3.9 threads, at most 4.1 |
| CPU of the whole PC, bots included | 69 to 83%; 90 bots before that: 80 to 84% |
| Creating a game | 1.7 to 1.8 s on average, measured by the bots |

The bots' watchdog removed 6 of the 81 during the hour because the PC's CPU was over its limit. Before the hour, 107
players in 102 to 107 games ran at 1.7 GB without a failed creation or join. The bots' CPU was the limit, not the realm.

## Not covered

The retail client's reaction to the refusals, memory per game with several players on the present engine, Linux, more than one GSID, games of
8 players beyond one, and runs on an idle PC. Why joining slows from 0.1 s to 2.5 s with more players joining at
once was not examined.
