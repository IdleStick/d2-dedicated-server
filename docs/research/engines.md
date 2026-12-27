> **Evidence appendix to [REFERENCE_AUDIT.md](../REFERENCE_AUDIT.md): Redivivus, D2MOO and libd2.**
> Read-only source review on 2026-12-26 at the pinned commits. Citations are `repository/path:line` at those commits.
> Where this appendix and REFERENCE_AUDIT.md differ, REFERENCE_AUDIT.md is newer. Not legal advice.

# Engine reference audit (read-only; nothing built or run)

Repos: `R` = jaenster_redivivus@7210c05, `M` = thephrozenkeep_D2MOO@4c74633, `L` = jaenster_libd2@d34d7a7. Paths are repo-relative. "claimed" = stated by the repo, not confirmed in source or CI logs. CI results were read with `gh` on 2026-12-26. Confidence: **H** read in code, **M** inferred, **L** guess.

## 0. Headline
Redivivus is no longer only a decompiled client. It ships a **headless 1.14d game-server library with a plain C API and realm callbacks**, building natively on Linux x86_64/arm64 and on Windows (mingw). `R/Redivivus/Server/include/redivivus/server.h`, `R/docs/server-api.md`, `R/cmake/server-library.cmake`. This is the strongest engine candidate found. Main caveats: 7 games per process, no DClone trigger, decompiled memory-unsafe code facing the network, upstream declares online play out of scope (`R/CONTRIBUTING.md:177-180`, `R/README.md:14`), and the copyright position (section 9).

## 1. Redivivus: build, toolchain, portability

### "Shipped Game.exe recovered as C++ that builds"
- Byte match: claimed 14,887/14,887 with VC++2005 SP1 on branch `byte-match` (`R/README.md` "Byte matching"; `R/docs/build-targets.md` "VC8"). **Not verifiable here**: the oracle (`asm_matching/`) is not on main and the clone is shallow main. GitHub release `v0.1.0` is titled "Every function identical to 1.14d" (claim).
- Main is explicitly no longer byte-identical or VC8-buildable; behaviour, wire and save are meant to stay 1.14d (`R/docs/build-targets.md` "VC8"; `R/CONTRIBUTING.md` "rules on main"). It deliberately fixes 1.14d crash/exploit bugs.
- "Builds": **supported by CI**. Latest main runs of `build` and `linux` are green. `R/.github/workflows/build.yml`: mingw-i686 (build only), mingw-x86_64 server+tests under wine, macOS, iOS, MSVC x86/x64 debug (build only). `R/.github/workflows/linux.yml`: x86_64+arm64 build, ctest including a server test that plays joins over TCP with a fake client, no-SDL link check, slim-container start.
- Per-function `.cpp.map` files map lines to 1.14d addresses (`R/README.md` License).
- Scale: ~691k lines of .cpp under Source/.

### Toolchain
- Reference: mingw-w64 i686 GCC 13, C++17, CMake >=3.24, Ninja (`R/CMakeLists.txt:1-27`; `R/docs/build-targets.md` "Windows i686"). 32-bit is the reference; code assumes the MSVC x86 ABI (`R/CMakeLists.txt` header, `:~180`).
- x86-64 Windows: `cmake/mingw-x86_64.cmake`; README claims 7 pointer-width casts remain.
- MSVC: VS2022 17.8+/2026, cl or clang-cl, debugging only (`R/CMakePresets.json`). Presets: `msvc-x86-{debug,release}`, `msvc-x64-{debug,release}`, `clangcl-x86`, `clangcl-x64`, and server presets `msvc-x86-server-debug`, `msvc-x64-server-debug`, `clangcl-x86-server`, `clangcl-x64-server` (target `d2host`). No Linux presets; use `-DCMAKE_TOOLCHAIN_FILE=cmake/linux-clang.cmake -DREDIVIVUS_SERVER=ON`.
- Build flags include `-w -fms-extensions -fwrapv`, default no optimisation: "An optimising build type changes code generation of decompiled code that may lean on undefined behaviour; treat one as an experiment" (`R/CMakeLists.txt`, CMAKE_BUILD_TYPE comment).

### Targets
`d2.exe`/`diablo2` (client), `d2host` (server exe), `redivivus_server` / `_static` (library), tests, plus opt-in tools (`R/cmake/server-library.cmake`). Server-only build is first class (`REDIVIVUS_SERVER=ON`; macro `D2_TARGET_SERVER`).

### Proprietary libs
- Client only: Bink, Smacker, IJL via generated import libs (`R/3rdparty/implibs/`), FFmpeg shims on 64-bit (`R/docs/building-x64.md`), stubs elsewhere (`R/3rdparty/modernstubs/`). They are not in the repo.
- Storm and Fog are reconstructed in-tree (`R/Source/Storm`, `R/Source/Fog`).
- Server: Linux module list is `Fog Game Storm D2Hell D2Lang D2Net D2Game D2CMP D2Common` (`R/cmake/linux-server.cmake`); no SDL/X11/audio, only libc/libm/libstdc++/libgcc_s (checked in `linux.yml` "The server links no SDL"). Needs the user's 1.14d MPQs at run time (`D2_MPQ_DIR`).
- Vendored: libbacktrace, zlib, zstd, crashy, blast, MoreFiles, stb, doctest (own licences in `3rdparty/*`; `crashy` has no LICENSE file in the listing: check).

### Linux port
- Server: 64-bit (x86_64, arm64), clang+lld, headless, via a `Win32Posix` compatibility layer (`R/cmake/linux-server.cmake`). Release tarball contents in `linux.yml` "Pack".
- Client: SDL3 + OpenGL, x86_64/arm64 AppImage (release `linux-0.1.0`, pre-release, published 2026-12-26, i.e. hours old; README's "no builds are distributed" is out of date).
- So the Linux port is **very new** (M: maturity risk).

### Server code and separability
- Game logic: `R/Source/D2Game/` (`Game/Server.cpp` create/join/loop/destroy), network `R/Source/D2Net/Src/Server.cpp`, `R/Source/Fog/Src/QServer/`.
- Separable: yes, proven by the CI server build that omits D2Client's module. (Headers for `SGAMEDATA`/callback table are filed under `D2Client/` only as a layout artefact.)
- Host loop/API: `R/Redivivus/Server/ServerHost.cpp`, `ServerApi.cpp`, `ServerRealm.cpp`. 25 frames/s, all games on one thread (`R/docs/server-api.md` "Stats").
- TCP 4000: `R/Source/D2Net/Src/Server.cpp:537-545` `QSInit(..., 4000, ...)`, greets 0xAF01; `R/Source/Fog/Src/QServer/QServer98.cpp:245` `CreateSocketOnline`; client connects `R/Source/D2Net/Src/Client.cpp:87`. Library: `listen_port` configurable, optional IPv6 front, `raw_stream`.

### Realm contract offered by the library (server.h; docs/server-api.md "The realm contract")
`validate_join`, async `load_character` -> `rd_character_deliver(.d2s)`, `save_character`, `character_unchanged`, `release_character`, `on_player_enter/leave/update`, `on_ladder_update`, `on_game_close`, `on_join_refused`, `on_player_chat`, `on_tick`; `rd_game_create[_ex]` (difficulty, expansion, hardcore, ladder, max_players, seed), `rd_game_close/list/get`, `rd_player_kick/message`, stats. Save cadence 8192 frames (~5.5 min) and empty-game idle 300000 ms, both configurable. One server per process (globals).
**Not in the API**: SoJ-sale event, DClone trigger, world-event broadcast, item/kill events, save versioning/leases.
Gotcha: engine default is **1 connection per IP** and a reconnect ban; behind an ingress proxy set `connections_per_ip = -1` (`server-api.md` "The listener"). This disables the engine's per-IP limit, so ingress must rate-limit.
The claimed consumer `jaenster/d2-dedicated-server` (also cloned in refs, not audited here) is a Zig realm linking this library.

## 2. Multiple games and realm hooks
- Token table 1024 slots: `R/Source/D2Game/Game/Server.cpp:101`.
- **Effective cap 7 games/process**: Fog `D2POOL_MAX_SYSTEMS = 8` (`R/Source/D2Headers/D2OriginalLimits.h:48`), one global pool (`R/Source/Fog/Memory.cpp:780`), one per game (`Server.cpp` `CreateBattleNetGame`, ~3255-3345, `InitPoolSystem`; limit check `Memory.cpp:688`). `RD_ENGINE_MAX_GAMES 7` (`server.h:121-124`). Scale = many processes, distinct ports, behind ingress. Raising it means widening a fixed array in a layout-sensitive struct (`R/Source/Fog/Fog.h:~270`) (M: feasible, untested).
- 8 players/game (`R/Source/D2Headers/D2MaxPlayers.h`; overridable at build, keep 8).
- D2GS callback table `D2BattleNetEventCallbackTable`, 0x68 bytes: `R/Source/D2Client/D2BattleNetEventCallbackTable.h:80-107`: fpCloseGame, fpLeaveGame, fpGetDatabaseCharacter, fpSaveDatabaseCharacter, fpServerLogMessage, fpEnterGame, fpFindPlayerToken, fpSaveDatabaseGuild, fpUnlockDatabaseCharacter, fpUpdateCharacterLadder, fpUpdateGameInformation, fpReserved2_systemMsg, fpSetGameData, fpRelockDatabaseCharacter, fpLoadComplete, fpGetDatabaseFileTime (+reserved slots, never referenced). Registered by `InitAsBnetServer` (`Server.cpp:383-391`, sets `IsBattleNetServer`). **No SoJ or DClone slot.** (H)
- Ladder flag: `ARENAFLAG_Ladder` -> `pGame->eGameType` (`Server.cpp:3303, 3389`); `nLadder` (`:3295`).
- `R/Source/D2Server/` is a reconstruction of the **1.00** D2Server.dll host (realm<->GS "GTM" packets), not linked into Game.exe (`D2Server.h:1-8`). Useful history only.

## 3. DClone / Stone of Jordan in 1.14d
**Present in the binary (client display side):**
- Packet 0x5A (40 bytes, system/event message), handler `HandleEventMessagePacket`, `R/Source/D2Client/UI/Text.cpp:3330+`:
  - type 15 (0x0F): `sprintf(str 0xE43, nMessageValue)` 
  - type 17 (0x11): `sprintf(str 0x2AFC, nMessageValue)` (count; SoJ-sold message, M: string text lives in the .tbl, not in the exe; not read)
  - type 18 (0x12): `str 0x2AFD`, environment change, screen shake, sound 0x1220 ("Diablo walks the earth", M on text)
- D2MOO names these `EVENTTYPE_JORDANSTONES` (0x11) and `EVENTTYPE_DIABLOCLONE` (0x12): `M/source/D2CommonDefinitions/include/D2Constants.h:465-487`. This corroborates the mapping (H).
- Monster 333 `MonsterUnitDiabloClone` (`R/Source/D2Headers/d2_enums.h:4135`); 705 UberDiablo (`:4471`). 333 is referenced only for behaviour: sprite cache `D2CMP/Src/SpriteCache.cpp:351`, shield flag `D2Common/Units/Units.cpp:2262`, death/skill dispatch `D2Game/Monster/MonsterMode.cpp:1486`. Exclusions by literal 0x14d: `D2Game/Unit/SUnitDmg.cpp:2105`, sQuestFxKillMonstersAroundBoss 0x005dfd21.

**Server-side broadcast primitive:** `QServerBroadcastPlayerMessage(nMsgType, dwEventPayload, pszMessage)` 0x0052f4c0, `R/Source/D2Game/Game/Server.cpp:2548-2596`: all games; type 1 sends 0x5A type **0x0F** with a value, else a chat line. Only xref is `QServerPlayerMessageThread` (MCP xref 0x0052f731); `CreatePlayerMessageThread` (`:2650`) has no caller in the tree. `PlayerMsg.cpp:2564 BroadcastEventMessage` sends any 0x5A to one game.

**Absent (H for the source tree, M-H for the binary: searched source, strings, and `0x14d` immediates via MCP):**
- No code emits 0x5A type 0x11 or 0x12. All senders use other types (Server.cpp:951,1346,2571,3105,3141; PlayerTrade.cpp:1409; PlayerScreen.cpp:36; PlayerMsg.cpp).
- No SoJ sale counting, no thresholds, no stage state, no SoJ strings in the exe.
- No code that spawns monster 333 or converts/replaces a super unique with it. No game flag for "DClone pending".
- Therefore thresholds, counting, eligibility (expansion/ladder/HC/difficulty), which monster is replaced, effect on late-created games: **not determinable from this code. It was Battle.net / Blizzard game-server behaviour** (or in a part of the server not shipped in Game.exe). Community accounts must be treated as UNVERIFIED. D2MOO (1.10f) has the same gap (only drop/AI handling).
- Correction to in-tree comments: `Umod.h:41` / `Monsters.cpp:1628,1722` say `nBossNo==0x25` is "Diablo clone". `nBossNo` is the SuperUnique id and 37 = `SUPERUNIQUE_LORD_DE_SEIS` (`d2_enums.h:14191`). Do not use it as DClone evidence (H).

**Consequence for the project:** "engine performs the actual spawn" cannot be met by reuse. A DClone trigger must be written inside the engine (SoJ-sale hook in the vendor sell path, broadcast 0x11/0x12, spawn/replace logic for 333 in each eligible game) from external behavioural evidence. It is new design, not recovery. The existing 333 AI/drop data would then be used by the engine (M: verify spawn-by-class works and Annihilus drops from data).

## 4. Uber / Pandemonium in 1.14d
**What Game.exe has vs not** (`R/Redivivus/Server/PandemoniumEvent.h:1-20`; consistent with code, H): the monsters, unique mods, minion spawners, Diablo action chooser, cube output names (`D2Common/Txt/Cube.cpp:362-369`) and the torch reward exist; the **two cube outputs are empty functions** (`D2Game/Quests/A1Q4.cpp:1702-1720`, 0x00565a90/0x00565aa0 return 0 in client builds), the three uber prime-evil thinks are empty, and boss spawn objects are held back without spawning. So **stock 1.14d single player / TCP-IP cannot run the event**; it was realm-side.

**Redivivus adds it** (its own code, not recovered; off by default; `rd_server_config.pandemonium_event=1`): `R/Redivivus/Server/PandemoniumEvent.cpp`, `PandemoniumRules.h`. Implemented conditions: Hell + standing in Harrogath (`InHellHarrogath`), keys open one of levels 133-135 once each per game, organs open Uber Tristram once per game; overlapping portals relocated (deliberate deviation). No ladder or realm check in that code (cubemain row flags may still gate). Fidelity to Blizzard's realm behaviour is **unverified**.
- Torch/Standard reward (recovered, works): `D2Game/Monster/Ai/QuestsFX.cpp:450-512` `UberTristramCheckDeathAndDropLoot` 0x005e0070: when all three ubers die, unique `cm2 ` (Hellfire Torch) once, `std ` (Standard of Heroes) per client in game. The header comment there calling them "Key-of-Destruction / Shield" is wrong; flag variable names are swapped too (0x2C0 sets `bUberDiablo`).
- Keys/organs drops: data-driven treasure classes (not verified; needs the MPQ tables).
- Ladder gating mechanisms that exist generically: cube recipe `nLadder` (`D2Game/Player/PlayerTrade.cpp:1101`), ladder runewords (`D2Game/Items/ItemMode.cpp:5064`), ladder-only uniques (`D2Game/Items/Items/Drop.cpp:513`). Whether the key/organ rows set ladder: check cubemain.txt.
- Expansion: levels/monsters are expansion data (M).

D2MOO: has uber AI, preset spawn and death handling behind `D2MOO_WITH_UBERS` (1.11+, default OFF) (`M/CMakeLists.txt:36`, `M/source/D2Game/src/UNIT/SUnit.cpp:~1200-1260`, `QuestsFX.cpp:174-185`). Useful cross-check.

## 5. Mode / join rules (engine)
Old-header path, `R/Source/D2Game/Player/PlayerSave.cpp:1129-1170` (versions 0x47-0x60):
- expansion mismatch 0x18 (exp char, classic game) / 0x17; dead HC 0x15; HC in SC 0x14; SC in HC 0x13.
- progression `n=(flags>>8)&0x1F`: Hell needs n>=8 else 0x12; Nightmare needs n>=5 (expansion) else 0x11, or n>=4 (classic). Note Hell test has no expansion variant here (n>=8 only).
`CalcGetFlags`, `R/Source/D2Game/Player/PlayerSave2.cpp:594-655`:
- expansion mismatch 8/9; HC codes 10/0xB/0xC.
- **Hell: n>=10 expansion, n>=8 classic (0xE); Nightmare: n>=5 expansion, n>=4 classic (0xD).**
- Realm only (`IsBattleNetServer`, `:606-624`): ladder. A save with status 0x40 and filetime newer than `fpGetDatabaseFileTime` (ladder season cutoff) is refused in a non-ladder game (0x19); any other character is refused in a ladder game (0x1A). The library hardcodes the cutoff to 0 (`R/Redivivus/Server/ServerRealm.cpp:467-472`), not configurable: any ladder character with a nonzero filetime passes, so season resets are the realm's job.
- The two functions disagree on the Hell threshold; which applies to which save version needs a live test before the realm encodes it.
Join packet checks: `Game/Server.cpp:763-820` `IsValidChecks` (name, language<14, name not in use, token, class<7, then `fpFindPlayerToken`).
Level restriction: only a client create-game field (`D2Multi/OOGUtilities.cpp:2259-2275`, default 4) and list display (`:390-403`, clamp 1..99). **No engine enforcement found**: the realm (MCP) must enforce it (M). Client-side difficulty gate by progression: `OOGUtilities.cpp:248-263`.
`rd_game_params` has no level restriction.

## 6. Name and password rules
| Item | Rule | Evidence (R) |
|-|-|-|
|Char name, client create|2-15; letters; at most one `-` or `_`, not first/last|`D2Launch/Src/MainMenus.cpp:5344-5363` (key filter), `:5376-5415`|
|Char name, local save/enum|2-15, not ending `-`, not starting `_`|`D2Launch/Src/CharSel.cpp:816-823`|
|Char name, game server|<=15; A-Z a-z plus `' - _`, separators not first/last/consecutive (several allowed)|`D2Game/Game/Server.cpp:686-748`, `:768-815`|
|Account name (BNet login box)|edit max 0x10 (15 chars, M); ASCII 0x21-0x7E except `" # % * , / < > ? \`|`MainMenus.cpp:5228-5231`, `:5075-5101`|
|Account password|edit max 0xD (13); any char|`MainMenus.cpp:5232-5237`, `:5115-5117`; change-password form accepts 1..13 and account 1..50 `:5425-5445`|
|Game name|<=15|edit max 0x10 `D2Multi/OOGUtilities.cpp:2246,2250`; `server.h:113`|
|Game password|<=15|`OOGUtilities.cpp:2175,2250`; `server.h:114`; `ServerApi.cpp:728-730`|
|Game description|<=31|`OOGUtilities.cpp:2253` (0x20; variable is mislabelled "password"); `server.h:115`|
Server is looser than the client for char names: enforce the client rule in the realm. Server-side Battle.net account/password rules (min length, reserved names) are **not** in the client.

## 7. D2MOO
- Target **1.10f** (`M/README.md` "Versions"; default `D2_VERSION_MINOR 10`, `M/source/D2CommonDefinitions/include/D2BuildInformation.h:3-6`). Optional ordinal/version switches to 1.11+ and uber content, not a 1.14d reimplementation; `D2.Detours.patches/1.14d/` holds only the debugger patch.
- MIT (`M/LICENSE`); README legal: "intended for non-commercial use only. However it uses a permissive license (MIT)..." (contradictory wording: raise it).
- Completeness: D2Common (~136k lines) and D2Game (~151k) substantial; Fog, Storm, D2Net, Game largely stubs/interfaces; it patches original DLLs (D2.Detours, Windows, Win32) and README says only D2Common is drop-in ("not guaranteed to be bugfree"). CI green (Windows). No standalone or Linux server.
- Value: structure layouts, names, second reading of logic (e.g. 0x5A types, `gpD2EventCallbackTable` `M/source/D2Game/include/GAME/Game.h:274`).

## 8. libd2
- Zig 0.17, v0.7.0. Works (claimed, golden tests in CI `zig build test` green): **map generation** cell-exact for captured seeds, Nightmare only per-cell (`L/docs/VERIFICATION.md`). Item generation: tables + traced rolls. `game`, `net`: "not against a live server" (same file).
- Runtime sim: `L/packages/game/src/gameserver.zig:260 GameInstance` (`tick :690`, `handleCommand :1226`), transport-independent. Many self-declared gaps (quest timers, room activation, delete queue, monster timers, missiles: `:734-970`; `ai.zig:5`, `combat.zig:18`, `skill.zig:14`). **No runnable game server** in this repo; only app is `apps/drlg-server` (HTTP map JSON). Not a compatible engine today.
- C ABI: `drlg`, `item`, `itemdraw`, `net`, `pathfinding`, `util` (`packages/*/src/capi.zig`). **No C ABI for `game`.** Rust crate `L/packages/rust/libd2` (0.1.0-rc.1) builds via `build.rs` invoking `zig` (needs Zig 0.17+ on PATH; no Windows-MSVC target in `zig_target_for`, only `*-windows-gnu`/gnullvm: blocker for an MSVC Rust toolchain).
- CI `test` on main is failing: job `go test` (run 49363574890); zig, cargo, npm, dotnet jobs passed.
- Licence MIT for Zig source; `LICENSE` note excludes `packages/*/src/blobs` and `src/maps` (Blizzard-derived). **The carve-out omits `packages/data/src/excel/*.txt` (Blizzard's 1.14d excel tables, ~3.7 MB package, embedded per README)**.
- "Clean-room": **not credible in the legal sense**. Its own docs say ported from "the reconstructed 1.14d Game.exe (Ghidra session ...); every ported function cites its 1.14d address" (`packages/game/README.md:9`, drlg README:8), same author and same Ghidra work as Redivivus. It is a rewrite in another language from a decompilation, not a two-team clean room.

## 9. Copyright: facts to put to the owner (not legal advice)
- `R/LICENSE`: MIT, "Copyright (c) 2026 the Redivivus contributors". `R/README.md`: "it is the shipped 1.14d program, reverse-engineered function by function and rebuilt"; `.cpp.map` files "part of this work under the same license... credit Redivivus"; "Diablo and Blizzard Entertainment are trademarks... not affiliated". `R/CONTRIBUTING.md`: "no contribution may add game assets, extracted data files or copyrighted content from the original".
- `M/README.md` Legal: non-commercial intent + MIT; Blizzard trademarks/copyright notices; no association.
- `L/LICENSE`: MIT for source; blobs "DERIVED FROM Blizzard game data and are NOT covered".
- Fact: an MIT notice grants only the rights its authors hold in their own contribution. It cannot license Blizzard's copyright in the original program or data. Redivivus describes itself as that program reconstructed, so the MIT label does not by itself establish a right to copy, modify or distribute it.
- Raise with owner: (1) is running a server derived from a decompilation acceptable to them; (2) never distribute binaries/containers of it, and whether to vendor its source into the project repo at all (recommend not: fetch separately, keep out of tree, record in REUSE_LEDGER as "licence unresolved" per CLAUDE.md rule 5); (3) Blizzard EULA/Battle.net terms on reverse engineering and emulated servers, and takedown history of private realm projects; (4) public exposure (home IP) raises profile; (5) Redivivus and libd2 CI download Blizzard data from a third-party host (`R/.github/workflows/build.yml` `RD_TEST_DATA_URL` files.typeguru.nl): do not copy that into this project's CI; (6) `R/docs/building.md:12-17` points to a tool downloading installers from Blizzard's servers: use the owner's installs instead.

## 10. Verdicts
| Repo | Verdict | Reason |
|-|-|-|
|Redivivus|**Run out of process** (pinned commit, thin host; adapt via a small fork only for DClone), subject to the section 9 decision|Only 1.14d engine with a working headless server, realm callbacks, Windows+Linux; unsafe code and legal status argue for process isolation and not linking it into Rust realm services|
|D2MOO|**Reference only**|1.10f, Windows DLL patching, not a server|
|libd2|**Reference only** (possibly reuse `net`/`drlg`/`save` for test tooling, after licence review)|No running server, partial sim, Zig build dependency, embeds Blizzard tables|

### Option: headless Redivivus server on Windows and Linux
**Already there**: server library + `d2host`, realm callbacks, game create/close, config ports, Linux native x86_64/arm64, Windows mingw 32/64-bit, Pandemonium (opt-in, own code), CI join tests (Linux/macOS).
**Missing**:
1. A realm host: Rust FFI wrapper over `server.h` (small, ~1-2 kLoC, M) plus worker supervision. `d2host` alone refuses every join.
2. DClone: entirely (hook for SoJ sale, event out, trigger in, spawn logic). Medium, needs a fork and behavioural research (M: days-weeks of engine work, evidence gathering unbounded).
3. Level restriction, ladder-season cutoff, save leases/fencing, richer events: realm side or small patches.
4. Windows: join scenarios never run in CI on Windows (`server-api.md`: POSIX only; 64-bit Windows passes engine tests under Wine only; 32-bit and MSVC are build-only). MSVC server builds are debug-oriented; production Windows means mingw artifacts.
5. A real stock 1.14d client joining through our BNCS/MCP to this library has **not** been verified here (CI uses a fake client). This should be the first spike.
**Risks**: (a) decompiled C++ parsing untrusted packets, `-w`, UB acknowledged; run unprivileged, sandboxed, crash-restart, halts terminate the whole process and all its games (`server-api.md` "Halts"); (b) 7 games/process, single thread; (c) very fast-moving upstream (>1200 PRs, Linux release same day), single main author (M), out-of-scope for online use so fixes for realm needs will not be accepted; (d) 64-bit fidelity vs 32-bit original: prefer testing both; save compatibility is claimed only; (e) legal.
**Suggested spike**: build `d2host`+test on the server PC (Windows mingw and Linux/WSL), run the server test with the owner's MPQs, then join with the stock client through a minimal realm stub.

## Not verified
Nothing built/run; byte-match claim; string-table texts; MPQ data (drop tables, cubemain flags, monstats 333); Win32 runtime; d2-dedicated-server; binary-level proof of the DClone absence beyond searches listed.
