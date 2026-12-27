> **Evidence appendix to [REFERENCE_AUDIT.md](../REFERENCE_AUDIT.md): 5andr0/d2-server and d2-gateway.**
> Read-only source review on 2026-12-26 at the pinned commits. Citations are `repository/path:line` at those commits.
> Where this appendix and REFERENCE_AUDIT.md differ, REFERENCE_AUDIT.md is newer. Not legal advice.

# Audit: 5andr0/d2-server (42cb37c) and 5andr0/d2-gateway (377638e)

Read-only source audit. Nothing was built or run. "claimed" = stated in docs, not confirmed by me. Paths are relative to each repo; `S/` = 5andr0_d2-server, `G/` = 5andr0_d2-gateway, `P/` = 5andr0_d2-proto (749f382, the pinned rev). `game/` = S/crates/d2-server-game/src, `drlg/` = S/crates/d2-server-drlg/src.

## 0. Decision-critical findings
1. **No evidence an unmodified retail 1.14d client works.** All tests drive a scripted client built on their own codec (S/ADDITIONS.md:241). G/README.md:129: "Stock retail sign-in is unverified". P/crates/d2-bnet/src/bncs_client.rs:266-267 describes the keyless AuthCheck as what "the C# launcher" sends.
2. **D2GS game port has no secret.** JoinGame token == game ID (G/src/realm/gateway/games.rs:989-992; S/src/realm.rs:1620-1623), `game_hash: 0` (games.rs:652). `matches_realm_logon` requires token/game id/version/constants/class/name only (game/session.rs:165-183). During the 60 s vouch window (S/src/realm.rs:58, 2323-2325) anyone who reaches port 4000 and knows the character name can claim the seat. The comment at S/src/realm.rs:1620 assumes a public edge that mints its own token and rewrites it; neither repo provides that edge. Our `ingress` must. (Source-inferred; high confidence.)
3. **`bnet-crypt-vm` is linked into d2-server and has no licence** (no `license` key in its Cargo.toml, no LICENSE file), plus an opaque 15 KB bytecode blob `assets/ownership.wvm`. Linked at S/Cargo.toml:571, used at game/realm_proof.rs:38. Not listed in S/NOTICE.md or S/deny.toml.
4. **SoJ/DClone scope is store-wide per mode partition, not per GSID** (S/src/realm/store/soj.rs:176-184).
5. **Gateway stores a password-equivalent XSha1 verifier** (G/src/realm/gateway/bncs/accounts.rs:46-55, 76-90; admitted in G/README.md:125-128). No login rate limit or bans found.
6. **Any player can run `/players 1..8` in any mode, realm games included** (game/character/live_world_social_cmds.rs:183, 311-354). Not original closed-realm behaviour.

## 1. Architecture

| Crate | .rs lines (of which test/vector files, by filename) | Role |
|---|---|---|
| S/crates/d2-server-data | 19k (3.5k) | MPQ/CASC, tables, seeds |
| S/crates/d2-server-drlg | 103k (67k) | map generation, rooms, collision |
| S/crates/d2-server-game | 397k (175k) | world, monsters, items, quests, sessions, transports |
| S/src (crate d2-server) | 21k (3k) | realm host, CLI, serve-control, tcpip |
| S/tests | 71k | TCP end-to-end |
| G/src + tests | 14k + 2k | BNCS, MCP, store |

External git crates: d2-proto (bits, bnet, compat, gs, items, mod, mpq, realm, realm-tls, save, tables), casc-reader, bnet-crypt-vm (S/Cargo.toml:557-575). Edition 2024, rustc 1.93+, toolchain 1.99.1 (S/rust-toolchain.toml). No tokio/async: std threads.

- Tick: 40 ms frame (game/tick.rs:9, 68-72); pacing in game/frame_pacing.rs. Commands applied in arrival order at frame boundary (S/ADDITIONS.md / README claim).
- serve-realm concurrency: router thread (S/src/realm/live_pool.rs:105-107), one frame thread per game (:307), world-builder threads that prebuild a spare (:362, :406), control loop polling the store (20 ms, S/src/realm.rs:60). One TCP listener and one GSID shared.
- Games per process: `--game-slots` 1..64 concurrent (live_pool.rs:22); admission-probe max 2 (realm.rs:54). Lifetime budget `--game-count` within IDs 1..65534; **host exits once budget is used up and last game closes** (S/ADDITIONS.md "Legacy realm") so it needs a supervisor/restart.
- Seats: 1..8 per game (S/src/main.rs usage ~:110). Defaults are game-count/slots/seats = 1.
- Other limits: 128 replies/inputs per peer (game/session.rs:37, game/multi_peer/peer.rs:32); vouch 60 s; unjoined game closes after 1,500 frames (claimed); serve-tcpip/serve-control host one game at a time.

## 2. Simulation completeness
Overall: far more complete than "alpha" suggests; code is a port of Redivivus `d2host` (decompilation-derived; "reference halt", "native" wording throughout). Verdicts below are from code presence + existing tests, **not** from running them or comparing to the real game.

Gap markers: no `todo!`/`unimplemented!` hits; gaps are `Halt("...not modelled")` (13 non-test `Halt(` sites) and `unported(...)` log-and-skip events (game/monster/combat.rs:2752). No gap list in ADDITIONS.md.

| System | Status | Evidence |
|---|---|---|
| Map generation, all acts | Implemented (claimed exact) | test asserts all levels 1..=136 (game/world/ubers_tests.rs:181, 206-211, ignored without data); drlg/preset_resources/{act1_town,act45,maze,outdoor_grid}. |
| Monsters and AI | Implemented | 148-row AI dispatch (game/monster/general_ai_table.rs); my grep found a handler name for every non-empty `main` entry; fallback `AiOutcome::Unported` (monster/ai.rs:226-230, 763-766). Act 1-5, boss, pet, hire, uber modules. |
| Skills, 7 classes (+Warlock native) | Implemented, edge gaps | game/monster/skill_{ama,sor,nec,pal,bar,druid,ass}.rs; unsupported-function fallbacks logged ("skill do function outside the ported ... sets", "unsupported charge release function", player sequence table only Jab/Impale). |
| Combat formulas | Implemented, fidelity unverified | monster/{combat,hit,damage,defense,poison,experience,durability}.rs with `*_vectors.rs` (vectors presumably from reference port, not from retail capture). |
| Items, drops, TC, affixes, runewords, sockets | Implemented | item/{tc,drop,generate,affix,runeword,socket}.rs; ladder exclusions item/cube.rs:593, item/runeword.rs:59-62, item/generate.rs:173. Item serialization has a logged gap "item serialization (affix stat lists)" (character/live_world.rs:1636); unrestorable item lists are "kept as saved" (live_world.rs:2506). |
| Horadric Cube | Implemented | item/cube.rs (recipes table-driven; cow, uber, red portal special outputs :242-250, :816-822). |
| Quests acts 1-5 | Mostly implemented | quest/a1q2..a5q6, act45_live.rs. Unmodelled: post-Diablo "leave server" branch and Pandemonium Fortress InitLevel (game/egress/quests.rs:281, 306). a1q1 (Den) presumably in act1.rs/simple.rs (not checked). |
| NPC trade / gamble / repair / identify / imbue / respec | Implemented | character/live_world_npc.rs:1795, 1866; client ids 0x32-0x38 (character/live_world.rs:3758-3765); npc/{store,price,rolls}.rs; tests/support/realm_live_world_npc*.rs. |
| Waypoints | Implemented | character/waypoint.rs; packet 0x49 (in_game_dispatch.rs table ~:145). |
| Hirelings | Implemented | hire/resurrect/equip: live_world.rs:3762-3765, item/hireling.rs, monster/ai_hire.rs, merc_load.rs. |
| Parties, hostility, loot permission, mute | Implemented | character/live_party.rs:350-392. |
| Player trade | Implemented | character/live_trade.rs, paired_trade.rs. |
| PvP, ears | Implemented | monster/pvp.rs:15-39. |
| Corpses | Implemented | character/live_world_corpse*.rs, item/corpse.rs. |
| Hardcore death | Implemented | status 0x08 set on save (live_world_social_cmds.rs:1466 test); dead HC refused (character.rs ~5398-5403, save_transfer.rs:387-389). |
| Death penalty | Implemented | monster/combat.rs:4707-4726. |
| Difficulty / title progression | Implemented | admission thresholds 4/8 classic, 5/10 expansion (save_transfer.rs:400-406; character.rs ~5404-5416); progression updated live (live_world.rs:3458, 4742). |
| /players scaling | Extra, non-original | see finding 6. |
| Cow level | Implemented (claimed) | drlg/preset_resources/act45/cow.rs; cube::COW_PORTAL. Cow King eligibility rule not checked. |
| Client commands 0x01-0x66 | All named slots have handlers or fixed OK/BadParams | game/in_game_dispatch.rs:74-175. |

## 3. DClone and Uber

### SoJ / Diablo Clone
- Per-game state Idle -> Armed -> Spawned, atomic, shared across acts; one clone per game (S/crates/d2-server-data/src/diablo_clone.rs). Next eligible SuperUnique becomes MonStats 333 (drlg/.../room_population.rs:84, 3694-3795); released back to Armed if placement fails.
- **Standalone** (serve-tcpip): first SoJ sold arms it (Hell + expansion only) (game/character/live_world_clone.rs:142-163). Counter is per game, in memory.
- **Realm**: off unless `--soj-threshold N` (requires `--live-world --write-saves`; src/realm/soj.rs:38-42; live_pool.rs:380-386). Threshold is purely operator-chosen: no built-in default or range; docs give "10" as an example; S/ADDITIONS.md:180-182 says it is "private realm policy" and not evidence of official behaviour. The first sale of a cycle fixes the cycle's threshold (store/soj.rs). No verified retail values anywhere.
- Scope: key `realmd:soj:{expansion<<2|ladder<<1|hardcore}` (store/soj.rs:176-184). All GSIDs on one store share it; all difficulties share it; only populated expansion Hell games announce the walk (soj.rs:127, live_world_clone.rs:156).
- Persistence/idempotency: sale id = 64-bit random game incarnation << 64 | sequence (soj.rs:102-105, 228-236); receipt stored in the hash; ledger update and seller save commit in one EVAL/transaction (store/soj.rs SAVE_WITH_SOJ; G/src/native/soj.rs:110-190; conflicting replay rejected). Receipts never expire. Failed confirmation: seller disconnected, no separate save (realm.rs ~1855-1865). Well-designed and tested (tests/support/realm_live_world_soj.rs:276, 334, 368, 407).
- The sold SoJ is consumed (no buyback) in participating games (ADDITIONS.md:160; live_world_clone.rs:49-62). Not a deviation as far as known: [a community guide](https://d2runewizard.com/uniques/The%20Stone%20of%20Jordan) says the same of a sold Stone. No Blizzard source found; for 1.14d UNVERIFIED. Genuine check = unique "The Stone of Jordan" ring (live_world_clone.rs:66-75).
- Retry/limits: max 64 uncommitted sales (soj.rs:25).
- Annihilus: expected from the clone's data-driven TC; I found no explicit code or test (unverified).
- The "original persistent counter application" (`serve-counter`, game/counter.rs) is **unrelated to SoJ**: a toy increment/status chat app for transport testing.

### Uber / Pandemonium
- Levels 0x85-0x88 and boss placement (drlg/preset_resources/act45/ubers.rs:1-52).
- Cube: 3 keys -> random not-yet-opened mini-uber portal; 3 organs -> Uber Tristram once per game; Hell + Harrogath only (game/world/portal.rs:917-1005). Portal state is per game.
- Uber AI with minion caps (monster/ai_uber.rs:40-75, hard-coded constants from the reference port).
- Reward: after all three Uber deaths drop unique `cm2 ` (Hellfire Torch) + one Standard of Heroes per connected client (monster/umod.rs:765, 1406-1430).
- Organ drops tested (world/ubers_tests.rs:605). Key drops (Countess/Summoner/Nihlathak) are TC data-driven; no dedicated test found. Torch/Anni carry-one referenced (character/live_world_points.rs:1078).
- TCP end-to-end: tests/support/realm_live_world_ubers.rs:297.

## 4. Protocol
- D2GS: greeting `AF 00` (raw) or `AF 01` (Huffman) (game/session.rs:2232; host.rs:454). serve-realm defaults to **raw**, assuming an edge that sends its own greeting; `--huffman` for direct clients (S/ADDITIONS.md "Legacy realm"/admission section). Whether retail 1.14d accepts a raw direct connection: not established. Encoders/decoders live in P/crates/d2-gs.
- serve-tcpip implements the game's own TCP/IP mode (client uploads its save and receives it back in parts; host writes nothing) (S/README "Host a TCP/IP game"). Character data is client-authoritative there: **unsuitable for a closed realm**.
- Join flow: MCP create/join -> gateway enqueues D2GS control packets 0x20/0x21 on `realmd:gsq:<gsid>` (G/src/realm/gateway/games.rs:25-26; scripts/enqueue.lua) -> host `LPOP`s (S/src/realm/store.rs:121-135), loads the save, vouches the seat, replies on `realmd:gsreply:<seq>` -> gateway returns IP + token=game id -> client connects to D2GS (port not carried by MCP: client uses 4000 / same port, S/ADDITIONS.md "Legacy realm").
- Gateway version check: product D2DV/D2XP, version byte 0x0e, modern check-revision answer for "1.14.3.71", no CD keys, exe_version 0 (G/src/realm/gateway/bncs.rs:65-132; P/.../hash.rs:166-179). It sends mpq_filename `ver-IX86-1.mpq` (bncs.rs:88) and accepts only protocol byte 0x01, so no BNFTP (G/src/realm/gateway.rs ~:160). A retail client that requests the MPQ by BNFTP or computes the classic formula would fail (inference; must be tested).
- Real client evidence: none found (grep for stock/retail/real client/capture). d2-proto has capture tools (d2gs_capture_report etc.), not inspected.

## 5. Saves
- Formats: classic .d2s version 0x60 parse/write (P/crates/d2-save; game/character/save_file.rs); 0x5C-0x5F upgraded on first checkpoint with `--write-saves` (S/ADDITIONS.md "Store and saves", old_save.rs); D2R v105 native path. `check-save` checks envelope only.
- serve-realm is **read-only unless `--write-saves`** (S/src/realm.rs:1778-1781).
- Checkpoints: every 8192 frames (~5.5 min), death (realm.rs:2920-2940), leave/disconnect/timeout/stop (realm.rs:2405-2530, 2723+). Terminology: "Periodic/Death/Terminal/Cleanup/Sale/Stash" kinds (realm.rs:1783-1791).
- Fencing: per-seat SaveFence (identity+revision) (realm.rs:1800-1815); store CAS compares revision AND previous bytes, then INCR (src/realm/store.rs:37-63). Stale -> skipped and further writes suppressed. Seller retired on unconfirmed sale.
- No character lease in the game host; single-session enforcement is in the gateway's memory + PG advisory lock (G/src/realm/gateway/bncs/tickets.rs; native/pg.rs:58-66). Revision is not a monotonic fencing token issued per lease, but CAS on bytes prevents an older writer overwriting a newer save.
- Crash: progress since last commit is lost; persistent store errors make the host exit via the pool's error path (soj.rs:154-160 comment). Outbound client gets no durability ack.
- Local mode: temp file + rename with sibling `.lock` (game/character/persistence.rs:262-295, 341, 731-763).
- Store protocol (RESP2 subset): SET [PX], GET, MGET, LPOP, RPUSH, LTRIM, EXPIRE, SADD, SMEMBERS, HGET, INCR, EVAL, D2PAIR.LOAD1/SAVE1/SOJ1. Host keys: `realmd:gs:<gsid>` (heartbeat, 90 s), `realmd:gs`, `realmd:gsq:<gsid>`, `realmd:gsreply:<seq>` (30 s), `realmd:gsev`, `realmd:char:<acct>:<name>`, `realmd:charver:<acct>/<name>`, `realmd:chars:<acct>`, `realmd:dirty`, `realmd:soj:<n>`, `realmd:stash*`, `realmd:entitlements:<acct>` (S/src/realm/store.rs:32-260, 361-420; store/pair.rs:65-140). Gateway only dispatches **byte-identical known script bodies** (G/src/native/dispatch.rs:12, 164-176); unknown rejected. A real Redis would execute the Lua (not tested by me; D2PAIR.* are not Redis commands).

## 6. Modes
- Typed as booleans plus `difficulty: u8` per CREATE (src/realm/wire.rs Create struct, validation ~:110-120); edition for v105.
- Enforcement, gateway: difficulty/dead-HC (games.rs:53-72), expansion/edition/hardcore match and level difference (games.rs:165-200, ~185). Game host, again: expansion, ladder, hardcore, dead, title (game/save_transfer.rs:370-406; character.rs ~5390-5420). Good defence in depth.
- One process mixes modes: yes by design, each game carries its own flags (live_pool per-game state; SoJ scope per create). Exception: `--d2r` native vs 1.14d is per process (S/ADDITIONS.md "Native D2R hosting"). No test I saw runs mixed-mode games concurrently (unverified). Heartbeat does not advertise mode capabilities.
- Classic -> Expansion character conversion: gateway CharUpgrade always returns CHAR_NOT_FOUND (G/src/realm/gateway/mcp.rs:317-320).

## 7. Platform and safety
- OS-specific: Windows registry discovery (d2-server-data, `windows-sys` Registry), ctrlc/console handlers on Windows, nix/rustix signals on Unix (S/Cargo.toml:576-590, 618-624), process priority raise for serve-* (src/main.rs ~:407). Headless: no graphics dependencies seen.
- Linux evidence: scripts/linux-docker.sh, scripts/native-e2e.sh, two cfg(unix) tests; qualification table S/README / ADDITIONS "Platform qualification" (1,623 pass Windows; Linux 1 flaky) = **claimed**. CI is manual, data-free only (S/.github/workflows/d2-server.yml). Gateway has a Dockerfile/compose, no CI.
- `build.rs` (S/build.rs): runs `git rev-parse`/`symbolic-ref` only; reads env D2_SERVER_REVISION; prints cargo directives; no network, no file writes. Third-party build scripts exist: `ring` (via rustls-webpki in S/Cargo.lock) compiles C/asm with `cc`, contradicting the doc claim "No build uses ... a C library". Third-party dependency source not audited.
- `.cargo/config.toml`: forces `build.target = host-tuple`, static CRT on MSVC, and **[patch] to sibling `../d2-proto` and `../casc-reader-rs`** (S/.cargo/config.toml:21-38).
- Files read from an install: `Patch_D2.mpq`, `d2exp.mpq`, `d2data.mpq` (S/crates/d2-server-data/src/archives.rs:259-263), case-insensitive. No Game.exe/DLL loading.
- Writes inside --data-dir: none found in server code (write sites: save/lock staging in persistence.rs, counter save, env-gated `D2_POP_TRACE` log at room_population.rs:2030-2045, tests in temp dirs). Archives opened with `stormlib_rs::MpqArchive::open` (archives.rs:394-400); its open mode was **not verifiable** (crate source not available). Docs claim read-only. Recommend a read-only ACL or a copy of the 3 MPQs. Saves must not be pointed inside the install.
- Runtime network: listeners + one outbound TCP to `--store`. Optional `--mods-dir` executes WASM plugins (wasmi); leave off.
- Dependencies of the sibling crates: casc-reader source was not in refs (unaudited).

## 8. Gateway
BNCS (G/src/realm/gateway/bncs.rs:104-230; ids from P/crates/d2-bnet/src/bncs_client.rs ~:470+):
0x00 null, 0x25 ping, 0x50 auth info, 0x51 auth check, 0x3D create account2, 0x3A logon response2, 0x46 news, 0x40 query realms2, 0x3E logon realm ex, 0x0A enter chat, 0x0B channel list, 0x0C join channel, 0x10 leave chat, 0x22 notify join, 0x1F leave game, 0x0E chat command (ignored), 0x65 friends list (always empty). Anything else from the enum -> connection error; `Other` ignored when signed in.
MCP (gateway/mcp.rs:200-330, 440-480; ids mcp_client.rs:36-127): 0x01 startup, 0x02 char create, 0x03 create game, 0x04 join, 0x05 list, 0x06 info, 0x07 char logon, 0x0A delete, 0x11 ladder data (empty chunk), 0x12 MOTD, 0x13 cancel (no-op), 0x16 char rank (no-op), 0x17 list, 0x18 upgrade (always fail), 0x19 list2, plus extensions 0xE2 acts, 0xE3 terror zones.

- Auth: XSha1 ("broken SHA-1") double-hash; keyless revision check; no NLS/SRP, no password change.
- Account names: 1-31 of [A-Za-z0-9_-], lowercased (bncs/accounts.rs:18-30). Password rules: none server-side (client sends hash).
- Character names: 1-15 of [A-Za-z0-9_-] (realm/wire.rs:3-13); looser than retail; uniqueness is per account for storage (roster change), with "name busy" checked across active games (games.rs:464-469). Global name uniqueness not found (unverified).
- Characters per account: 64 (MAX_CHARACTER_ACTS, P/.../mcp_server.rs:338; gateway/roster.rs:336-338).
- Game: name 1-15 printable, password <=16, description <=32, max players 1..=8 (games.rs:925-938).
- Ladder: flag only; eligibility enforced; no ladder rankings, seasons or reset.
- Chat: single advertised channel "Diablo II USA-1" (bncs.rs:27); join echoes only yourself (:271-289): **no chat, whispers or friends at all**.
- Storage: opaque key/value. redb tables `d2-gateway.values.v1`/`profile.v1` with bincode values (native/disk.rs:11-12); PostgreSQL = `d2_gateway_values_v1(k bytea, v bytea)` + profile marker, one connection, NoTls, database-wide advisory lock per transaction (native/pg.rs:45-70, 141-150). No relational schema, audit log, bans or admin. Store endpoint is loopback-only, unauthenticated (native/listener.rs:32-35, 97).
- Listeners default 127.0.0.1:6112/6113/6380 (main.rs:98-99, 225); `--advertise` needed otherwise.

## 9. Integration seams
A. **serve-control** (S/src/control.rs; JSON lines stdin/stdout). Commands `host{id,listen,seats,game_seed,game{name,difficulty,hardcore,classic,terror_zones,creator}}`, `stop-host{id}`, `status{id}`, `shutdown`, `debug{op: spawn-monster|spawn-corpse|spawn-item|warp|player|monster}` (only `--debug-commands`) (control.rs:485-583). Events `ready{protocol:1,server,data,data_build,load_ms}`, `prepared`, `listening{addr}`, `game`, `player{kind joined|left,seat,name,class,cause}`, `save{name,bytes,reason}`, `host-ended{reason}`, `status`, `debug`, `error{code busy|idle|bind|bad-command|data|internal|debug}`, `bye` (control.rs:88-200; documented README "A warm host"). Clean, but **TCP/IP open mode only: client-owned saves, one game per process, `save` events carry no bytes**. Not usable for a closed realm without forking.
B. **serve-realm + our own store endpoint** (recommended seam). Child process flags: --store --listen --advertise --gsid --game-id --game-count --game-slots --seats --live-world --write-saves --soj-threshold --huffman --game-seed --exit-after --exit-on-input-end (src/main.rs ~:1728-1830). Control in: CREATE_GAME 0x20 / JOIN_GAME 0x21 on gsq. Out: reply 0x20/0x21, UPDATE_GAME_INFO 0x22, CLOSE_GAME 0x23 on `realmd:gsev`, heartbeat on `realmd:gs:<id>`, save CAS scripts, SoJ ledger (src/realm/wire.rs:10-13, 276-340). Stdin is used only as a shutdown signal; stdout is free-text logs. Our Rust control plane can implement this endpoint backed by PostgreSQL, so it remains the persistence authority. Costs: must recognise exact EVAL script bodies (match by hash rather than copying, if licence matters); saves travel as whole .d2s blobs; no kill/kick/ban/list commands; no gameplay event stream (only SoJ and membership); packet layouts follow d2-dedicated-server's D2CS<->D2GS format (MIT).
C. Public edge: a proxy in front of the host that mints per-join tokens and rewrites them (the design S/src/realm.rs:1620 anticipates). Required for finding 2.
D. `--public-d2gs-game ID NAME` + in-protocol list 0x6A (catalogue) exists; not needed.

## 10. Licence facts
- d2-server: `AGPL-3.0-or-later` (S/Cargo.toml:6, 17; all three crates `license.workspace = true`), LICENSE present. d2-gateway: same (G/Cargo.toml). d2-proto workspace: same (P/Cargo.toml:7). bnet-crypt-vm: **no licence**. casc-reader: not inspected.
- S/NOTICE.md: derives from Redivivus `d2host` (MIT, rev 44edd320 ported, 6d28db35 behavioural) - i.e. the whole server is a port; jaenster/d2-dedicated-server (MIT, 2bc7bf2b); D2MOO (MIT). **libd2 is not in d2-server's NOTICE**; it is in d2-proto's (P/NOTICE.md; d2-gs/src/d2gs_s2c_lengths.rs:4-5, d2-bnet/src/hash.rs:7-15). P/NOTICE.md also lists blacha/diablo2, bncs.py, pefile, zlib blast, d2s-rs. G/NOTICE.md: extracted from d2-server d6a271d plus the same notices.
- deny.toml: allow MIT, MIT-0, Apache-2.0 (+LLVM), BSD-2/3, ISC, Zlib, CC0, Unlicense, 0BSD, BSL-1.0, Unicode-3.0/DFS; exceptions for own AGPL crates and bzip2-1.0.6. Header states the authors intend to **relicense to MIT** (decision dated 2026-12-10, "TEMPORARY"). Not done at this commit.
- No per-file licence headers found contradicting these (not exhaustively checked). scripts/licence-texts/MIT.txt is for packaging.
- To raise with owner (not legal advice): (a) linking any of these crates, including d2-proto codecs, puts AGPL obligations on our binary, including source offer to network users; (b) running unmodified/modified binaries as separate processes is a different question, needing the owner's/legal view, and modified versions offered over a network must publish source under AGPL; (c) asking the author about the MIT relicensing timeline could change the answer; (d) unlicensed bnet-crypt-vm = no rights granted on its face; (e) provenance: Redivivus/D2MOO are reverse-engineering works on a Blizzard binary; MIT covers their authors' code only.

## 11. Exercising it
Setup (do in a scratch copy, not the audit clone): sibling directories must be named `d2-proto` (rev 749f382) and `casc-reader-rs` (rev a8a694f; not in refs) beside d2-server. Without them the [patch] fails. Alternative: delete the two [patch] sections; then cargo fetches by rev, but S/Cargo.lock records d2-*/casc-reader as path packages, so drop `--locked`. d2-gateway has no patch and fetches d2-proto by rev.

PowerShell (classic install, ideally a read-only copy of the three MPQs):
```
$env:D2_SERVER_TEST_DATA = 'C:\Program Files (x86)\Diablo II'
cargo run --release --locked -- check-data --data-dir $env:D2_SERVER_TEST_DATA data/global/excel/levels.bin data/local/lng/eng/expansionstring.tbl
cargo test --release --locked --workspace --all-targets -- --include-ignored --test-threads=1
.\scripts\native-e2e.ps1
```
The documented commands (S/ADDITIONS.md "Verify") omit `--workspace`; with a root package that skips the three crates' unit tests (3,542 of ~4,052 `#[test]` attributes live there; 1,656 of them ignored). The claimed "1,623 passed" does not obviously match either scope. Ignored cases need data; some also D2_SERVER_TEST_DATA_D2R[_INSTALL].

Targeted proof tests (all `#[ignore]`, run with `-- --ignored --test-threads=1`):
- Headless host + client join: tests/tcpip_host.rs:683 `created_game_serves_several_direct_clients`; tests/serve_control.rs:504 `games_follow_one_another_in_one_process`.
- Concurrent games: `--test counter_host realm_live_pool_hosts_concurrent_games` (tests/support/realm_live_world_multigame.rs:178).
- Save round trip: tests/counter_host.rs:4279 `persisted_character_survives_every_save_trigger_and_process_restarts`; tests/support/fresh_character_creation.rs:402; realm path tests/support/realm_live_world.rs:1994 `realm_live_world_plays_two_characters_through_the_blood_moor_across_a_restart`.
- Ubers/SoJ: realm_live_world_ubers.rs:297; realm_live_world_soj.rs:368, 407.
- Gateway + host: `$env:D2_SERVER_BIN=...; cargo test --locked --test realm -- --ignored --exact gateway_preserves_owned_character_and_inventory_across_restart` (G/tests/realm.rs:409).
None of these uses the retail client. The first decisive spike is a manual retail 1.14d connection: (1) TCP/IP join against `serve-tcpip`, (2) Battle.net gateway flow against d2-gateway + `serve-realm` (with and without `--huffman`).

## 12. Verdicts
| Component | Verdict | Why |
|---|---|---|
| d2-server game engine (data, drlg, game) | Run out of process (after retail-client spike) | Very broad simulation; AGPL and 600k lines make forking/linking costly. |
| serve-realm host | Run out of process, behind our ingress + store | Clean network seam with CAS saves; needs edge tokens, supervisor, deviations (/players, SoJ scope) need upstream changes or a fork. |
| serve-control | Avoid for realm; reference for child-process protocol | Client-authoritative saves, one game at a time. |
| serve-tcpip | Use as feasibility probe only | Quickest retail-client test. |
| SoJ ledger design | Reference / adapt idea | Good idempotency and atomicity; scope is wrong for per-GSID. |
| D2GS/BNCS/MCP codecs (d2-proto) | Reference only unless AGPL accepted | Useful layouts; unverified against retail by us. |
| d2-gateway BNCS/MCP | Reference only | Minimal, launcher-oriented, no chat/friends/ladder, weak credential storage, KV schema conflicts with our PostgreSQL requirements. |
| d2-gateway as throwaway test rig | Run out of process | Fastest way to exercise serve-realm. |
| bnet-crypt-vm / realm-proof | Avoid | Unlicensed, opaque, irrelevant to stock client (but it is a compile-time dependency of d2-server). |
| D2R native/mods/terror zones | Avoid/ignore | Out of scope (1.14d only). |

## Not verified
Nothing built/run; no retail-client behaviour; gameplay fidelity; most of the 600k lines only sampled by grep/targeted reads; dependency sources (stormlib-rs, casc-reader, ring, etc.); d2-proto codecs only spot-read; history is a shallow single export commit (its subject mentions "ragdoll-physics", unrelated to this repo, so commit messages are not a change record).
