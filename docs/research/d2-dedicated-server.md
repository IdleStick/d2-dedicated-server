> **Evidence appendix to [REFERENCE_AUDIT.md](../REFERENCE_AUDIT.md): jaenster/d2-dedicated-server and companions.**
> Read-only source review on 2026-12-26 at the pinned commits. Citations are `repository/path:line` at those commits.
> Where this appendix and REFERENCE_AUDIT.md differ, REFERENCE_AUDIT.md is newer. Not legal advice.

# Source audit: jaenster/d2-dedicated-server and companions

**Date:** 2026-12-26. **Method:** read-only source reading. Nothing from the repos was built or run; no images were fetched. The one external read was `gh release view v0.6.2` (public release notes).

**Refs:** `d2ds/` = `jaenster_d2-dedicated-server` @ b7212d7 (MIT, Zig, 354 files). Paths without a prefix are relative to `d2ds/`.

**Labels:** **[src]** read in source. **[inf]** inferred from source, not executed (confidence given). **[claimed]** README or doc statement not confirmed in code. Line numbers marked `~` are approximate (±10).

## 0. Headlines

1. **Session-authentication weakness in `realmd`** at HEAD; details withheld (§8.1).
2. **No DClone at all** (§7). Ubers exist only in the wine/DLL `d2gs`.
3. The `d2gs` DLL is plain Win32. Native Windows looks plausible but is unproven. `realmd` and `d2ingress` are POSIX-only (§2).
4. Redis is the authority for unflushed saves and locks, which conflicts with our rule (§5).
5. "1.14d-native" is not a Mach-O to ELF conversion. It is an in-process Mach-O loader, i386 Linux only, and needs the Mac binary (§1.3).
6. Game-server join validation is disabled: `enforce_join = false` (`apps/d2gs/engine/realm.zig:399`).

## 1. Architecture

### 1.1 Components
| Component | Role |
|---|---|
| `apps/realmd` | BNCS, MCP and BNFTP on 6112; health, admin API and web UI on 8080; char flush; fleet |
| `apps/d2ingress` | public 4000; routes by game token to a GS |
| `apps/d2gs` | DLL injected into 1.14d `Game.exe` (wine) |
| `apps/d2gs-native` | Mac 1.14d Mach-O mapped into a Linux process |
| `apps/d2gs-redivivus` | host for `libredivivus_server` (recovered source) |
| `apps/d2host` | pre-1.14 engines (1.06b–1.13c); own Fog/D2Net DLLs; does not save characters back (`docs/STATUS.md:63-68`) |
| `packages/` | `realm-proto`, `realm-infra`, `realm-store`, `gs-{store,seats,health,reap}`, `resp`, `obs`, `clock`, `d2{engine,fog,net}`, `macho`, `darwin` |
| `webui/`, `tools/`, `deploy/` | React UI; test and packaging tools; Docker/compose |

- There is **no `packages/bncs-auth`**, although `README.md:292` claims one. Codecs are in the dependency libd2 (`jaenster_libd2/packages/bnet/src/`: `xsha1`, `cdkey`, `checkrev`, `mcp`, `realm`, `protocol`, `bnftp`; `.d2s` in `packages/formats/src/d2s.zig`).
- Dependencies (`build.zig.zon:1-38`): `pg` (karlseguin/pg.zig @0ccd7d9, lazy), `libd2` v0.7.0 (@89db01d), `clientless` (jaenster/d2-clientless, lazy).
- Topology (`README.md:79-107`): client → realmd:6112 and d2ingress:4000 → GS (4100 behind ingress, `apps/d2gs/d2gs.zig:231-235`). Redis and Postgres sit behind.

### 1.2 `d2gs` (wine + DLL injection)
**Injection** [src]: a proxy `dbghelp.dll` placed beside `Game.exe` (`apps/d2gs/dbghelp.zig`). It forwards the real exports from the system directory (:35-107) and loads our DLL with `--loaddll` (:219-244). Loader-time patches: `--suppress-halt` 0x408a60 (:159-179), `--bypass-checkrev` 0x51e6d0 / 0x51ea70 (:186-204), `--realm-gw` (:206-217), deferred `--d2bs` (:124-152).

**Server start** [src]: `DllMain` (`apps/d2gs/d2gs.zig:418-572`) starts `serverThread` (:298-416): health, a fixed `Sleep(3000)`, port patch, reaper, autosave, hooks, bootstrap, tick loop. The DLL drives the engine's own QServer (`apps/d2gs/engine/server.zig`): `QSERVER_CreateAndInit` 0x52b7a0, `TickAllGames` 0x52fc20, `HandleAnyIncomingPacket` 0x52cfe0, `DispatchAndCleanup` 0x52fd90, `GAME_CreateBattleNetGame` 0x530930, `SetupAsBnetServer` 0x52c0e0, `GenerateToken` 0x52c170, `TXT_InitTxtFiles` 0x619300, others; bootstrap :233-261, tick :265-279. Bootstrap sets per-IP unlimited and anti-hack off.

**What is patched** [src] (absolute VAs, base 0x400000):
| Area (`apps/d2gs/…`) | Sites |
|---|---|
| headless (`headless.zig:23-62`, `ExitProcess` hook :79-103) | 0x601349, 0x6019F0, 0x5186d0, 0x43BF60, 0x4F585A, 0x4F98E0, 0x44C990, 0x5066C0, 0x438D8B, 0x5041BC, 0x438560, 0x439210, 0x4565E0, 0x44F017, 0x44F28B, 0x4FB1E0, 0x609AA0, 0x505550, 0x600B80, 0x5137E0, 0x5136F0 |
| game port | 0x52b7bf (`gsport.zig:11`) |
| room init / item roll | 0x542b40 (`roominit.zig:16`); `itemroll.zig:31,68` |
| autosave / reaper | 0x52d45d, 0x52d46b (`autosave.zig:34-71`); 0x52fe59, 0x52fe6a (`gamereap.zig:20-37`) |
| game loop | 0x451C2A, 0x4FA663 (`gameloop.zig:13-14`) |
| join / rejoin | 0x5301f1, 0x53f2dc, 0x52c6d5..0x52c72d (`joindiag.zig:11-134`); 0x52c70c (`rejoin.zig:20,241`) |
| realm gateway | 0x518190, 0x518850 (`realmgw.zig:20-103`) |
| crash / halt / multi-instance | 0x408a60, 0x403e90 (`halt_hook.zig:9-77`); 0x6091E5 (`gamecrashfix.zig:12`); 0x4F5623 (`multiinstance.zig:9`) |
| compression / checkrev / exp | 0x52b3b9 (`nocompress.zig:18`); `checkrev_patch.zig:12-47`; 0x57e4fa (`expmod.zig:14`) |
| other | `poolgrow.zig:273`, `pkttrace.zig`, `srvtrace.zig:1697-1702`, `ubers.zig:251-263`, `ladderitems.zig:13`, `arena.zig:212`; `clock` redirects `GetTickCount`/`timeGetTime` imports (`d2gs.zig:434-441`) |

The feature registry (`engine/feature.zig:48-71`) enables by default: crash, halt_hook, gamecrashfix, multiinstance, srvdiag, stats, srvtrace, cainfix, ubers. The rest are flag-gated (headless, checkrev, nocompress, clientdiag, ladderitems, arena, expmod, omnivision, mapunits, mapreveal).

**Display** [src]: an X server is needed under wine. `deploy/gs-entrypoint.sh:25-35` starts Xvfb. `deploy/Dockerfile` (gs stage, ~280-300) says the engine needs a window or `WinMain` bails; an earlier comment there says no Xvfb, so the comments contradict each other. Nothing is drawn.

**Game files** [src] (`tools/make-minimal.sh:70-101`): `Game.exe`, `D2.LNG`, `binkw32.dll`, `SmackW32.dll`, `ijl11.dll`, `d2data.mpq` and `d2exp.mpq` (graphics stripped), `Patch_D2.mpq`, plus stub `d2char/d2music/d2sfx/d2speech/d2Xmusic/d2Xtalk/d2Xvideo`. Missing stubs crash [claimed, `docs/native-vs-wine.md` ~239-242].

**Writes to the install** [src, partial]: the container treats `/game` as read-only, symlinks it into `/work/game` and copies `dbghelp.dll` there (`gs-entrypoint.sh:48-64`). The DLL logs `d2gs_log.txt` into the CWD (`runtime/log.zig:112`). `run-stack.sh:168-172` copies DLLs into a test dir. **Whether `Game.exe` itself writes into its directory or registry was not verified.** Never point this at a pristine install; use a copy.

### 1.3 `d2gs-native`
- `apps/d2gs-native/main.zig` maps the Mac Mach-O at run time (`packages/macho`) and binds its imports to `packages/darwin` shims. No ELF is produced. i386 Linux only (:108-116). No X server needed [claimed, app README].
- `applyPatches` (:162-252): renderer/window/media skips; reaper 0x1ae8f2; token acceptance 0x1a7a26 / 0x1a7a2f; accept version ≥0x0d 0x1a7a5a; raw send 0x2dde12 / 0x2dde1b / 0x2ddd4b. Also QServer install, token resolver and a character load hook fed from memory (`chardb.zig:1-19`; `D2GS_CHAR_SOURCE=file` alternative).
- Default max games 1; always binds 4000 [claimed, app README].
- It does not include the Uber feature [src: grep].

### 1.4 `d2gs-redivivus`
The engine is `libredivivus_server` (decompiled and recovered source) behind a C API, fetched as a CI artifact (`deploy/redivivus.lock`, `deploy/fetch-redivivus.sh`; needs `gh` auth; artifacts expire in 90 days). Config `raw_stream=1`, `connections_per_ip=-1`; default 7 games. `jaenster_redivivus/README.md:11-55` **claims** Linux, macOS and Windows (mingw) builds with 32-bit Windows as the reference. That was not audited. It carries an MIT label but is a reconstruction of Blizzard's program, so the IP risk is high.

### 1.5 Companion repos
- `jaenster_d2mac-linux` (MIT): a Mach-O to ELF converter for a **client**. Needs Xvfb with indirect GLX and VNC; no sound; right-click not distinguished [claimed, `README.md:1-62`]. Not part of the server.
- `jaenster_d2bs-wine` (~1100 lines): a `dbghelp` proxy for client + D2BS (gateway detour, deferred injection). **No LICENSE, so all rights reserved**: reference only, copy nothing.

## 2. Native Windows feasibility for `Game.exe` + DLL

**Win32-only already** [src]:
- DLL and proxy target x86-windows (`build.zig:16-17`); `zig build dlls` builds just these two (`build.zig:319-321`).
- Imports are kernel32 / ws2_32 / psapi: Winsock in `packages/gs-store/gs_store.zig:27-46`, `WSAStartup` in `runtime/feature/health.zig`, `GetTickCount` in `packages/gs-seats/gs_seats.zig:29-40`.
- The proxy's comment says it works beside `Game.exe` on real Windows (`dbghelp.zig:1-3`).
- No Linux syscalls or POSIX calls were found in the DLL sources.

**Wine-specific workarounds** (may be unnecessary or harmful natively): halt suppression, checkrev bypass, gateway registry detour (wine bug 44360), Xvfb, `Z:\` paths, symlink farm, shell entrypoint, `run-stack.sh` (`pgrep`/`pkill`), cloud-specific public-IP detection in `gs-entrypoint.sh`. `docs/DEPLOY.md`'s "native" section still means wine or the Linux native build.

**Risks for a PoC** [inf, medium]:
- Patches use absolute addresses (`runtime/patch.zig:2`; only `engine/server.zig` rebases through `at()`), so forced ASLR would break them.
- Running as a Windows service (session 0) while `WinMain` wants a window is untested.
- Registry keys a normal install has, DEP/compat shims, and several `Game.exe` instances per host need testing.
- `README.md:45,70` declares Windows a non-goal, so no CI covers it.

**Not Windows-capable:** `packages/realm-infra/net.zig:11-17` (libc socket/read/write), `apps/d2ingress/main.zig:112-127` (`poll`, `fcntl`), `apps/realmd/auth.zig:97` (`getentropy`), `apps/realmd/charflush.zig:62` (`usleep`).

**Verdict** [inf, medium-high]: the DLL will probably run natively with a thin launcher and no code rewrite. Windows realm services need a port.

## 3. Protocols

### 3.1 BNCS (`apps/realmd/bncs.zig`)
IDs at ~65-141, dispatch ~441-492, pre-logon allow list ~157-168:

0x00 NULL, 0x05 CLIENTID, 0x06 STARTVERSIONING, 0x07 REPORTVERSION, 0x09 GETADVLISTEX, 0x0a ENTERCHAT, 0x0b GETCHANNELLIST, 0x0c JOINCHANNEL, 0x0e CHATCOMMAND, 0x0f CHATEVENT, 0x10 LEAVECHAT, 0x12 LOCALEINFO, 0x15 CHECKAD, 0x16 CLICKAD, 0x1c STARTADVEX3, 0x1d LOGONCHALLENGEEX, 0x1e CLIENTID2, 0x1f LEAVEGAME, 0x21 DISPLAYAD, 0x22 NOTIFYJOIN, 0x25 PING, 0x26 READUSERDATA, 0x27 WRITEUSERDATA, 0x29 LOGONRESPONSE, 0x2a CREATEACCOUNT, 0x30 CDKEY, 0x31 CHANGEPASSWORD, 0x33 GETFILETIME, 0x34 QUERYREALMS, 0x35 LOGONREALM, 0x36 CDKEY2, 0x3a LOGONRESPONSE2, 0x3d CREATEACCOUNT2, 0x3e LOGONREALMEX, 0x40 QUERYREALMS2, 0x41 QUERYADURL, 0x42 CDKEY3, 0x45 NETGAMEPORT, 0x46 NEWS_INFO, 0x50 AUTH_INFO, 0x51 AUTH_CHECK, 0x53 AUTHACCOUNTLOGON, 0x59 SETEMAIL, 0x5a RESETPASSWORD, 0x5b CHANGEEMAIL, 0x5d REPORTCRASH, 0x65 FRIENDSLIST. (Some are server-to-client only or stubs; per-ID behaviour was not all checked.)

**Login flavour** [src]:
- **OLS / XSha1** (logon type 0). 0x53 has a handler for NLS but D2 uses OLS; there is no SRP implementation that I found.
- `onAuthInfo` (:500) offers `ver-IX86-1.mpq` with a dummy formula (`IX86ver1.mpq` for verbyte ≤9; optional `REALMD_MODERN_CHALLENGE`).
- `onAuthCheck` (:538) **accepts any version, checksum and CD key**; keys are only logged. Also stated at `bncs.zig:5`.
- `onLogon` (~588-642) checks the echoed server token and applies bans after the password.
- `onLogonRealm` (:1512) does not verify the realm password; it mints a session id.

### 3.2 MCP (`apps/realmd/d2cs.zig`, IDs ~29-43 and libd2 `mcp.zig:22-39`)
0x01 STARTUP, 0x02 CHARCREATE, 0x03 CREATEGAME, 0x04 JOINGAME, 0x05 GAMELIST, 0x06 GAMEINFO, 0x07 CHARLOGON, 0x0a CHARDELETE, 0x11 LADDERDATA, 0x12 MOTD, 0x13 CANCELCREATE, 0x16 CHARRANK, 0x17 CHARLIST (pre-1.10), 0x18 CHARUPGRADE, 0x19 CHARLIST2. Dispatch ~326-355. MCP shares port 6112 (protocol selector 0x01).

### 3.3 BNFTP, D2GS, codecs, ports
- **BNFTP:** selector 0x02 (`apps/realmd/bnftp.zig:17-69`), serves `<data_dir>/bnftp/`, 1 MiB max. Filename sanitisation in `getBnftp` was **not verified**: check for path traversal before any reuse.
- **D2GS:** handled by the engine. Realm and ingress only parse GAMELOGON 0x68 (0x65 for 1.07–1.09, `gameedge.zig`) and the 0xAF greeting.
- **Codecs:** libd2 `d2-bnet`; bounds-checked `Reader`/`Writer` in `apps/realmd/proto.zig:13-168`. `packages/realm-proto/protocol.zig:20-31` is the internal pvpgn-like realm↔GS contract (AUTHREQ 0x10 … CREATEGAME 0x20, JOINGAME 0x21 …), not a client protocol.
- **Ports:** 6112 bnet/MCP/BNFTP; 8080 health + admin; 4000 ingress; 4100 GS behind ingress; 8086 GS health (`runtime/feature/health.zig:52`, binds 0.0.0.0, unauthenticated `/stats /metrics /readyz /healthz`); optional embedded game edge (`apps/realmd/gameedge.zig:72-122`, off).

### 3.4 Join token and ingress routing
1. MCP create/join carries a `u16` request id, echoed. Reply: `u16` token, `u16` 0, (join only: IP, hash = 0), `u32` result.
2. Token = `INCR realmd:token:seq % 65535 + 1` (`packages/realm-store/redis.zig:2333-2346`); local fallback counter (`apps/realmd/store.zig` ~905).
3. Route `realmd:troute:<hex token>` (`redis.zig:1560-1563`) = IP[4] + port u16 LE + engine game id u32 LE (~2894-2923), TTL 60 s (`d2cs.zig:150`); written at `d2cs.zig:941` (create) and `:1133` (join).
4. `d2ingress` sends `0xAF00` itself (~756-803), reads GAMELOGON `0x68` = `id(1) hash(4) token(2) …`, token at offset 5 (`main.zig:16-19`), does a non-blocking Redis GET (~495-503), rewrites token → engine game id, dials the GS, strips one GS greeting (`main.zig:28-34`), splices (~808-1000). 15 s setup and 5 s half-close limits [claimed, README].
5. The route is **not deleted on use**: tokens are reusable for 60 s.
6. GS side: realm sends a join notice; `gs_seats` remembers it by character name (TTL 120001 ms, capacity 64, `gs_seats.zig:88-98`).

## 4. Names and limits actually enforced

| Item | Rule | Where |
|---|---|---|
| Account (storage) | `[A-Za-z0-9_-]`, 1..63 | `packages/realm-store/pg.zig` ~480-489 |
| Account (connection/session) | truncated to 31 | `apps/realmd/state.zig:15,118`; `bncs.zig` ~235-240; `gs_seats.zig:50,178` (refuses longer) |
| Account case | `name text primary key`, so likely case-sensitive [inf] | `pg.zig:432-433` |
| Password | server sees only the hash; no rules; admin API accepts empty | `admin.zig` ~725-733 |
| Character | 1..15, class 0..6, classes 5/6 expansion only | `d2cs.zig:631`; libd2 `d2s.zig:28` |
| Character charset/uniqueness | store sanitiser `[A-Za-z0-9_-]`; realm-wide case-insensitive unique | `pg.zig:418-421,526-535`; no D2 rules (leading letter, single `-`/`_`) |
| Characters per account | 16 | `packages/realm-infra/store_types.zig:4` |
| Game name | 1..15; Redis key lowercased, printable ASCII | `d2cs.zig:759`; `redis.zig:634` |
| Game password | **no length check in d2cs**; stored in `[16]`; `""`/`-1` = open; case-sensitive; private games unlisted | `d2cs.zig:951-964`; `state.zig` ~89 |
| Channel | truncated to 32; no charset rules | `apps/realmd/chat.zig:10-11` |

These are this author's choices, **not verified 1.14d rules**. Treat all as UNVERIFIED for our spec.

**Name-length hazard** [inf, medium-low]: 32..63-char accounts can be created but are truncated afterwards. Ban lookup at `bncs.zig:607` may then use a different name from the stored ban, allowing a bypass.

**Ceilings** [src/claimed]:
- **8 players** per game (`packages/realm-proto/realm_proto.zig:13-21`, citing 0x539a30); enforced atomically at join (`d2cs.zig:1107`).
- **7 games** per wine GS process (`d2gs.zig:63`). `docs/PERFORMANCE.md:43-57` explains: Fog has 8 pool managers, one held by the global pool; a 9th raises 0xe0000001. An empty game keeps its slot for the 5-minute reap window (shortened to 5 s when fewer than 2 are free). The `poolgrow` patch is opt-in and "currently faults" (`d2gs.zig` ~349-362).
- Native build: 1 game; admission shortfall unexplained (`docs/native-vs-wine.md` ~139-156).
- In-memory: 1024 sessions, 512 games (`state.zig` ~102-105), 64 seats.

## 5. Characters, saves, leases

**Store** [src]:
- Redis `realmd:char:<acct>:<name>` holds the `.d2s` blob (no TTL), with `charver`, a dirty set and `charlock` (TTL 300 s refreshed; 60 s pending; 240 s unreported) (`docs/redis.md:17-42`).
- Read Redis, then Postgres, warming with `SET NX` (`apps/realmd/store.zig:57-87`). Save: Redis SET + mark dirty.
- Flush worker: every 1 s, batch 16; read version → write PG → compare-and-clear (`charflush.zig:27-60`; `store.zig:633-639`; `redis.zig:1673`).
- Locks: `SET NX PX` (`redis.zig:1720`), compare-and-swap refresh/unlock (~1746-1785); fleet renews and releases orphans (`apps/realmd/fleet.zig:492-515`).
- Postgres `chars(… d2s bytea not null …)` (`pg.zig:391-395`): **latest blob only**, no history, no save version.

**GS side** [src]:
- `putCharFenced` (`packages/gs-store/gs_store.zig:368`, Lua :385): reject if `cur ~= 0 and cur ~= expected`.
- `putCharDurable` (:444-460) parks failed saves in an in-memory queue (lost if the process dies).
- Load/save hooks: `apps/d2gs/engine/realm.zig:80-163,199-283`; a save with no resolvable account is dropped. Autosave ≈20 s (`d2gs.zig:324-338`).

**Stale writes and fencing** [inf, high from the script]:
- This is optimistic version checking, **not a lease-owner fencing token**. The lock owner is not checked at save.
- `cur == 0` accepts anything. After a Redis flush or loss, the version key is gone, so **any stale save is accepted**.
- Non-fenced writers also exist (`gs_store.putChar`, realm `saveCharD2s`).

**Crash behaviour** [inf]: GS crash loses up to the autosave interval (~20 s) plus queued saves; locks expire by TTL. Redis loss loses all unflushed saves (flush lag, or the whole backlog while PG is down), locks, sessions and versions. Delete is refused while the character is in use (`d2cs.zig:1211`).

**Against our rule:** the project states Redis "holds the only copy" between game write and flush and must not evict (`docs/redis.md:37-52`); a save is acknowledged once Redis has it. We require: PG as authority, save acknowledged after the PG commit, `expected_version` in the row, a monotonic lease fence checked in the same transaction. **Redesign; do not port this.**

## 6. Modes

- A game inherits the creator's `.d2s` status bits (hardcore 0x04, expansion 0x20, ladder 0x40) (`d2cs.zig` ~800-815). `charStatus` (:703) **falls back to expansion** when the read fails (~737-750): fails open in the wrong way for strict compatibility.
- Join checks: `joinStatusError` (:739) for edition/HC/ladder; difficulty gates `difficultyError` (:87-101): nightmare ≥4 classic / ≥5 expansion, hell ≥8 / ≥10. Applied at join (and list filtering :751-753). The create path relies on the client's follow-up JOINGAME (comment :829).
- Difficulty from create-flags bits 12-14 (:770-773).
- **One process mixes all modes** [inf, medium]: flags are per game (`packages/d2engine/gameflags.zig:29-37`; `apps/d2gs/realmclient/d2cs.zig:263-316`; `apps/d2gs-native/realm.zig:1048`). No doc claims mixed modes were tested.
- Ladder is only a status bit; there are no seasons (libd2 `d2s.zig:30-33`). `ladderitems` is off by default and called flaky (`engine/feature.zig:61-63`).
- Engine version is per character and routes to a matching fleet (`d2cs.zig` ~567-590; `apps/realmd/version.zig` maps only 1.14.3.71 → 1.14d).

## 7. DClone and Uber

**DClone: not implemented** [src, high]. Greps for dclone, SoJ, "Stone of Jordan", annihilus and "walks the earth" found nothing; `docs/architecture/diablo2.c4:230` says "no Diablo Clone". No SoJ sale detection, counter, threshold, scope or activation. We get nothing here.

**Uber / Pandemonium** (`apps/d2gs/runtime/feature/ubers.zig`, `ubers_ai.zig`, `ubers_policy.zig`):
- Restores realm-only cube outputs for keys (0x565A90) and organs (0x565AA0), Hell + Harrogath only.
- Portals to levels 133/134/135 each once per game, 136 once per game.
- Restores held-back boss presets (sites 0x555A29 / 0x555A85, `ubers.zig:48-56`; monsters 704–709, :199+).
- Boss AI summon additions (0x5F81C0, 0x5E9DF0, 0x5FD200, 0x5E924A).
- Policy rules with tests in `ubers_policy.zig` (~85-102).
- State is per game, in a 256-entry in-process array. No external counter or persistence.
- Torch/Standard drop and key/organ drops are left to the stock engine (`ubers.zig:5-13`) [claimed, not verified].
- Always on in the wine DLL (`engine/feature.zig:66`); absent from native and d2host. "Ported from Charon" (`diablo2.c4:230`).
- Behaviour was not compared with verified Battle.net mechanics.

## 8. Status, performance, security

### Known gaps (`docs/STATUS.md:49-70`) [claimed]
Passworded games untested; verbose join diagnostics on by default; gateway parser problem with two clients; new-empty-game reap race; least-loaded tie handling; native capped at 1 game; fixed init delay; pre-1.14 does not save back; packet 0xB4 model gap.

### Native vs wine (`docs/native-vs-wine.md`) [claimed, not reproduced]
CPU idle 0.22% vs 0.64%, running 0.73% vs 1.52%; RSS ~22 vs ~96 MiB (NAS), 8-10 vs 115-118 MiB (amd64 k3s); join latency indistinguishable (median 3.77 vs 3.85 s); 1 vs 10 processes; 13 vs 524 fds; image 4.39 MB vs 1.04 GB; 20/20 and 120/120 clean rounds. `docs/PERFORMANCE.md` quotes ~300 MiB for wine, which disagrees.

### v0.6.2 fix
Release notes: "An account could be used without its password. realmd could treat a connection as an account it had not logged on to. Now only a successful logon does that." HEAD b7212d7 merges PR #76 (`bncs.zig:726`, "Only a logon sets the connection's account"). The author withheld detail; earlier releases are affected.

### 8.1 MCP session authentication
The review found a session-authentication weakness that is still present at b7212d7. Details are withheld
here because it is unfixed upstream and the project asks for private reporting (`.github/SECURITY.md`);
they were given to the project owner directly. Consequence for us: do not port `realmd` session handling.
MCP sessions need unpredictable, single-use, short-lived credentials bound to the BNCS session.

### Other observations
| Finding | Evidence | Confidence |
|---|---|---|
| GS join validation is observe-only; anyone reaching a GS port can join by game id | `apps/d2gs/engine/realm.zig:398-403` | src |
| Route tokens are only 16 bits and are not single-use | §3.4 | src |
| No Redis AUTH support found; GSes write saves directly, so one compromised GS can overwrite any character | grep; `gs_store.zig` | src/inf |
| Compose uses `realmd/realmd` Postgres credentials | `deploy/` | src |
| Health port (with admin API when configured) binds 0.0.0.0 by default | `config.zig:14,67`; `realmd.zig:287` | src |
| SSO trusted header is spoofable if the port is reachable directly | `admin.zig:55-57,248-253` | src/inf |
| Session cookie lacks `Secure`; no login rate limit | `admin.zig` ~410-430 | src/inf |
| Hand-rolled JSON parsing; game name/description emitted unescaped | `admin.zig:274`, ~480-515 | inf, medium |
| Stored 20-byte XSha1 hash is password-equivalent (OLS property) | §3.1 | inf, high |
| Raw AUTH_CHECK packet including key data is hexdumped to the log | `bncs.zig:539-543` | src |
| Version check ships a DLL the client executes; a Blizzard weak RSA private key is committed and the tool needs a self-signed cert naming "Blizzard Entertainment, Inc." | `apps/realmd/assets/blizzard-weak-signature.pem`; `tools/vermpq/README.md` | src |
| Prebuilt binaries committed | `tools/crtshim/msvcr100d.dll`, `msvcp100d.dll` | src |
| Thread per connection, no cap seen; per-IP limits disabled on GS | `realm-infra/net.zig:178-198` | src/inf |

## 9. Licence and provenance

- `LICENSE`: MIT, "Copyright (c) 2026 jaenster". Keep the notice if anything is reused.
- `LEGAL.md`: the source tree has no Blizzard files and `tools/stub.mpq` is empty, **but published `d2gs` images bake in stripped 1.14d game data** (including `Game.exe` + MPQs, or the Mac binary) downloaded from files.typeguru.nl (`deploy/Dockerfile` gamedata stages), justified as "abandonware" (`LEGAL.md:25-30`). That is redistribution of Blizzard IP: **do not use or publish these images**; our project forbids it.
- `packages/d2net/huffman.zig` is a table taken from the Blizzard binary (per LEGAL.md).
- Code ported from the author's Charon/aether projects (ubers, roominit, drawing, expmod, omnivision, fog…) has no separate licence here; provenance unverified.
- libd2: MIT except blobs and maps derived from Blizzard data; its data package embeds 1.14d excel tables (`jaenster_libd2/README.md:129,155`). Take codecs only, never the data package.
- pg.zig licence not verified locally. clientless licence not verified. D2BS is not included. webui: React 19, Vite etc. (`webui/package.json`).
- Redivivus: MIT label on decompiled code; needs a legal decision.
- `jaenster_d2bs-wine`: no licence.

## 10. Verdicts

| Component | Verdict | Reason |
|---|---|---|
| `realmd` | **Reference, port selectively to Rust** | Useful protocol behaviour, but POSIX-only, weak auth/session design, Redis-as-authority. Do not expose it publicly as is. |
| `d2ingress` | **Adapt (port to Rust)** | Small, sound token-rewrite idea; needs single-use unpredictable tokens and Windows I/O. |
| `d2gs` (DLL) | **Reuse/adapt as a separate Zig-built component, gated on a PoC** | Best engine-adapter candidate and most valuable patch knowledge; replace the Redis/realm client with our worker protocol and enforce joins. |
| `d2gs-native` | Reference only | Needs the Mac binary (user's installs are presumably Windows), i386 Linux only, 1 game. |
| `d2gs-redivivus` | Avoid pending legal review | Decompiled Blizzard program; expiring private artifacts. Technically interesting for portability. |
| `d2host` | Out of scope | We target 1.14d only. |
| `realm-proto` | Reference only | Its internal contract is not ours; reuse the 8-player evidence. |
| `bncs-auth` (really libd2 `d2-bnet`) | **Adapt (port to Rust)** | Small XSha1/codec surface; verify with test vectors. |
| `webui` | Reference only | Tied to the realmd admin API. |
| e2e tools / clientless | **Reuse as external black-box test client** | Lets us test our Rust realm; dev-only. Harness assumes `/tmp`, libc and the Redis contract, and is noted as wedging on Linux CI (`.github/workflows/build.yml` ~243-247). |

**Zig in a Rust workspace:** two toolchains; Zig churns quickly (0.16/0.17, Dockerfile pins "0.17.0"); no Cargo integration, so either separate build step + separate artifacts (preferred: DLL talks to the Rust worker over a socket) or FFI. The DLL must be 32-bit x86 Windows: cross-compile with Zig, or port to Rust (`i686-pc-windows-*`), where the naked-asm and fastcall shims are the costly part.

## 11. Open items
1. PoC: DLL on native Windows with a **copy** of the 1.14d install; observe file and registry writes.
2. Check `getBnftp` path handling.
3. Verify every naming rule, progression threshold and Uber behaviour against the 1.14d binary before adopting.
4. DClone must be designed from scratch; research needed.
