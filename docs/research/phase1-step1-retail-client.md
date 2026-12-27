# Phase 1, step 1: retail client against d2-server

Run on 2026-12-26, 12:56 to 1:08 PM PST. Plan: [ENGINE_FEASIBILITY.md, section 6](../ENGINE_FEASIBILITY.md#6-phase-1-proof-of-concept-plan).

## Result

**An unmodified 1.14d client can play on `d2-server`. Rejoining needed a one-line server fix.**

| Pass criterion | Unmodified d2-server | One constant changed |
|---|---|---|
| New character enters the game | Pass | Not repeated |
| Moves, changes area | Pass | Not repeated |
| Fights | Pass: two kills, 36 experience, damage taken | Not repeated |
| Trades with a vendor | Pass: sold a scroll for 1 gold | Not repeated |
| Saves on exit | Pass: 335-byte stub became a 975-byte save | Pass |
| **Rejoins after both programs restart** | **Fail, twice out of two** | Pass: experience, gold, inventory and wounds intact |

## Setup

| Item | Value |
|---|---|
| Client | `Game.exe` 1.14.3.71 from the owner's installation, SHA-256 `631066c1649c4ea9ffe48bf97e24c00bca1f7a6759c21150f1a79982589adaaf`, started with `-w -ns` |
| Client environment | Wine 8.0 on Debian 12, virtual display, own registry and save folder |
| Server | `d2-server` commit `42cb37c`, `serve-tcpip --game-name Sanctuary --difficulty normal` |
| Network | Private container network without Internet access |
| Character | New expansion, softcore Barbarian |

The client ran in a container because other Diablo II clients were in use on the PC. All clients of one Windows account share a registry key and a save folder, so a second one could have changed the owner's settings or characters.

All 26 checked files of the owner's installation had the same SHA-256 before and after. `default.key` was excluded, because the owner's running clients write to it.

## The rejoin failure

**Symptom.** The client stays at "Loading…". The server logs `session 2 closes (Other)` at `multi_peer.rs:2677`, its join deadline.

**Cause.** The client uploads its character in parts of 255 bytes and plays the loading-door animation before the first part and after each full part. That takes 8 frames of 250 ms, or 2 seconds per part (Redivivus, `D2Client/Game/Msg.cpp`, `SendSaveFile` and `LoadingAnimateProgressBar`). The server allows 5 seconds for the whole join (`ADMISSION_TIMEOUT`, `session.rs:34`).

| Character size | Upload time | Within 5 s? |
|---|---|---|
| 335 bytes (never played) | 4 s, measured | Yes |
| 975 bytes (played for three minutes) | 8 s, measured | **No** |
| 8,191 bytes (largest the server accepts) | 66 s, calculated | **No** |

In general the upload takes `2 × (1 + size ÷ 255)` seconds, with the division rounded down. So any character of 510 bytes or more is refused.

**Proof.** The failure happened twice on the unmodified server. With `ADMISSION_TIMEOUT` raised from 5 to 120 seconds and nothing else changed, the same client and save joined. The 120 seconds were for the experiment only. A proper fix would restart the deadline whenever a part arrives, so that silent connections are still dropped quickly.

**Effect on Sanctuary: none.** The client uploads its character only in Open Battle.net and TCP/IP games (Redivivus, `D2Client/Game/Game.cpp`, `InitClientSide`). In realm games the server loads the character; [step 3](phase1-realm-play.md) confirmed this.

The project's own tests did not find this because their scripted client sends all parts at once (`tests/tcpip_host.rs:417`). The newest upstream commit on 2026-12-26 still has the problem. It has not been reported upstream.

## Protocol facts now confirmed by capture

| Fact | Observation |
|---|---|
| Server speaks first | `AF 01` right after the connection opens |
| Address check | The client opens a connection, reads `AF 01` and closes it when the address is entered. It connects again to join |
| Join request `0x68`, 37 bytes | Matches the [layout in our notes](protocol.md): hash 0, token 1, class 4, version `0x0E` |
| Expansion constant in `0x68` | **`0xED5DCC50`.** `d2-proto` says `0xED5FCC50`, which is wrong. Redivivus has the correct value |
| Character name field | Bytes after the terminating zero are leftover memory, not zeros. A parser must ignore them |
| Upload `0x6C` | Id, part length (1 byte), total length (4 bytes), then the data |
| Entry | The client sends `0x6B` after the last part |

## Other observations

- The only file the client created in its own folder was `default.key`.
- On every start the client ran Blizzard's System Survey, which tried to send a hardware report. The isolated network blocked it.
- `d2-server` ends with exit code 0 when the last player leaves a named game, as documented.

## Not covered

- Login, version check and realm play: see [steps 2 and 3](phase1-realm-play.md).
- A client running directly on Windows.
- More than one real client in a game, longer sessions, other classes and other modes.
- Whether combat numbers, drops or monster behaviour match the original.

## Repeating the test

This run used an earlier version of `tools/retail-client-rig` that started d2-server itself. The rig now connects the client to Sanctuary, as described in [steps 2 and 3](phase1-realm-play.md#repeating-the-test).

Pinned commits of this run: d2-server `42cb37c`, d2-proto `749f382`, bnet-crypt-vm `96e7a21`, casc-reader-rs `a8a694f`.
