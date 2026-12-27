> **Evidence appendix to [REFERENCE_AUDIT.md](../REFERENCE_AUDIT.md): Protocol crates, clientless client and D2R repositories.**
> Read-only source review on 2026-12-26 at the pinned commits. Citations are `repository/path:line` at those commits.
> Where this appendix and REFERENCE_AUDIT.md differ, REFERENCE_AUDIT.md is newer. Not legal advice.

# Protocol reference audit (read-only; nothing built or run)

Date reviewed: 2026-12-26. Paths are relative to the local audit clones. Version applicability is 1.14d unless stated.
"claimed" = stated in docs/comments, not confirmed by me in source or by execution.

Path aliases: **P** = `5andr0_d2-proto`, **DS** = `jaenster_d2-dedicated-server`, **R** = `DS/apps/realmd`,
**L** = `jaenster_libd2`, **C** = `jaenster_d2-clientless`, **RV** = `jaenster_redivivus/Source`.

**Source independence warning.** DS, L, C and RV are all by the same author (jaenster), and P cites DS, L and RV as
sources (`P/PROVENANCE.md`, `P/NOTICE.md`). "Two sources" below is therefore often not two independent observations.
RV (commit 7210c05, a decompilation of the 1.14d client) is the closest thing to ground truth here, since it is the
client's own code; I added it where it settles a row. Only the game join is backed by a packet capture from the owner's
client ([Phase 1, step 1](phase1-step1-retail-client.md)).

## 0. Headline findings

1. Client hardcodes the game port: `RV/D2Net/Src/Client.cpp:87` `ntohs(4000)`; MCP_JOINGAME carries an IP and no port
   (`P/spec/mcp/mcp_server.toml:127`). All logical GS behind one IP must share TCP 4000 and be routed by token.
   realmd does this (`R/d2cs.zig:1137`, `DS/README.md` ingress diagram).
2. **Settled 2026-12-26:** a fully unmodified 1.14d client passes the version check on Sanctuary with Blizzard's own
   `CheckRevision.mpq` ([record](phase1-realm-play.md)). Before that the sources disagreed: `R/bncs.zig:424-426,515-518` speaks of "the real **bypassed** 1.14d client", `DS/docs/DEPLOY.md:105`
   starts the client with an injected DLL and `--bypass-checkrev` (`DS/docs/FLAGS.md:28`), while `DS/docs/STATUS.md:3-4`
   and `DS/REALMD.md:103` claim an unmodified retail client works. 
3. Character-name rules are enforced by the client UI, not by realmd (server checks only 1..15, `R/d2cs.zig:631`).
4. d2-proto's live fixtures come from the authors' own protocol-only driver, not from a 1.14d client.

## 1. d2-proto (commit 749f382, AGPL-3.0-or-later, Rust)

### Crates (`P/Cargo.toml`, each `crates/*/Cargo.toml`)
| Crate | Purpose | External deps | 1.14d vs D2R/extension |
|---|---|---|---|
| d2-bits | bit/byte readers and writers | none | shared (includes D2R Huffman item codes) |
| d2-bnet | BNCS, MCP, BNFTP, UDP, auth, **client** realm session (features `client`/`server`) | none | 1.14d; MCP 0xE2/0xE3 are private extensions |
| d2-gs | D2GS messages both directions, framing, Huffman compression, feature codecs, open TCP/IP session | crc32fast, serde/serde_json (opt) | mostly 1.14d; `d2r*.rs`, `spec/d2gs/d2r_*.toml`, mod packets are extensions |
| d2-items | item bitstream (D2GS 0x9C/0x9D and .d2s) | none | 1.14d + `d2r_item*` |
| d2-save | .d2s v96 and D2R v97-105, conversion | none | both |
| d2-tables | loads installed game tables (SaveTables) | none | both |
| d2-mpq | read-only MPQ (incl. PKWARE explode port) | flate2 =1.1.11 | 1.14d |
| d2-realm | D2CS/D2GS/D2DBS/bnetd control links, **decode only** | none | PvPGN/realmd-style links, not client protocol |
| d2-compat | rules fitting later-build tables to 1.14d | none | D2R-to-1.14d |
| d2-mod | data patches, wasmi Wasm and native plugins | serde, toml, wasmi, thiserror | project feature, irrelevant |
| d2-realm-tls | TLS 1.3 + channel binding for CAP_REALM_PROOF | rustls, rustls-pure, ed25519-dalek, rcgen | project extension (D2R login proof), irrelevant |
| tools/d2hero, xtask | test-character CLI; code generator | serde*, toml, regex | - |

There is no realm **server** state machine: `session.rs`/`realm.rs` are client side. The server side is codecs only
(S->C encoders, C->S decoders).

### Spec format
TOML is the source; `cargo xtask gen` produces **both** Rust codecs/tests and `.ksy` from it. It is not
TOML -> ksy -> Rust: `.ksy` is documentation only (`P/spec/README.md:1-12`). Two forms: a Kaitai-subset-as-TOML
(layout specs, with extensions such as runtime tables) and a custom message catalogue for D2GS
(`P/spec/d2gs/catalogue.toml`). Generated files are committed; `cargo xtask check` diffs them.

### Coverage (counted by parsing the TOML)
| Protocol | C->S | S->C | Notes |
|---|---|---|---|
| BNCS | 42 body layouts (49 named ids) | 43 (46 ids) | ids without a case are empty bodies |
| MCP | 19 (17 classic + 0xE2/0xE3) | 25 (23 classic + 2) | several "unnamed" 0x08-0x10 layouts from client reads |
| BNFTP | 1 request layout | 1 reply layout | version 1 protocol (`bnftp.rs:13`) |
| UDP | `bnet_udp.toml` 5 message types + `storm_packet.toml` header | (same files, ungated) | |
| D2GS | 103 ids: 96 typed, 4 unused, 3 size0 | 146 ids: 130 typed, 13 unused, 3 size0 | only 28 of 249 entries carry a `source` field (20 s2c, 8 c2s) |

"typed" means every field is named, not that semantics are verified.

### Save and item support
.d2s v96: head (765 bytes: header, quests, waypoints, NPC intros), "gf" stats, "if" skills, player/corpse/merc/golem
item lists (`P/spec/save/head.toml`, `skills.toml`, `char_stats.toml`, `item_lists.toml`; `spec/README.md` "D2R saves"
and run-time table sections). Item bitstream `spec/items/item.toml` (`server` param selects save vs packet form).
Field widths need the installed `itemstatcost.txt`, `itemtypes.txt`, `weapons/armor/misc.txt`; no tables are embedded.

### Tests and fixtures
- BNCS/MCP: hand-built byte-exact and round-trip tests (`d2-bnet/tests/bnet_wire.rs`, `realm_wire.rs`,
  `bnet_session.rs` with a scripted server). Synthetic.
- D2GS: generated per-message wire tests from packed synthetic values; `tests/fixtures/d2gs_live*.txt` are recorded
  frames captured with `examples/d2gs_live_driver.rs` (`tests/d2gs_live_frames.rs:1-2`). So C->S frames there are the
  project's own encoder output, **not** evidence of real client behaviour. The server they were captured from is not
  named in the fixtures (inferred: a real 1.14d engine behind realmd; confidence low).
- `d2-realm/tests/fixtures/realm_control_live.txt`: one realmd<->GS control session from redis keys (not client traffic).
- Auth vectors: outputs of bncs.py and BNCSUtil run as black boxes (`P/PROVENANCE.md`); PvPGN Docker harness.
- Game-file tests are skipped unless `D2_PROTO_GAME_DIR` / `D2_SERVER_TEST_DATA` / `D2_PROTO_SAVE_DIR` are set.
- No captures labelled with the metadata our test-fixture policy requires (source, date, client version, redaction).

### PROVENANCE.md / NOTICE.md (where facts come from)
MIT: D2MOO (tables/rules), Redivivus (behaviour), blacha/diablo2 (Huffman vectors), bncs.py + pefile (Lockdown
CheckRevision port), MephisTools diablo2-protocol and libd2 (S2C lengths, `spec/d2gs/s2c_lengths_sources.md`, 14
overrides), DS realmd (BNCS/MCP/BNFTP layouts "checked against" it, pinned b661cace), d2s-rs and halbu (D2R saves).
ISC: @dschu012/d2s (cross-check only). zlib: blast.c. Facts/black box: BNETDocs (no explicit content licence),
PvPGN (GPL, black box), BNCSUtil (LGPL, black box), StormLib notes, forum/community docs.
PROVENANCE calls itself "a working inventory, not legal advice"; the D2MOO/Redivivus row is still verdict **review**,
and it states the goal is to relicense to MIT (also `P/deny.toml:1-3,31-32`, decision dated 2026-12-10, not done).
D2MOO and Redivivus are decompilation-derived; their MIT notices cannot grant rights in Blizzard's own expression.

### deny.toml, unsafe, no_std, build
- `deny.toml`: licence check only; permissive allow list + AGPL exceptions for own crates; targets
  x86_64-pc-windows-msvc and x86_64-unknown-linux-gnu. No advisories/bans sections.
- No `unsafe` in library crates (only `d2-mod/examples/wasm_guest_mod.rs`); no `#![forbid(unsafe_code)]` seen; no
  `no_std`. Edition 2024, toolchain pinned 1.99.1 (`rust-toolchain.toml`). ~160 lock entries.
- Builds without game files by inspection (only test fixtures are `include_str!`-ed; data read at run time). **Not
  built by me.** No CI workflow in the clone, so Windows+Linux health is unverified.
- `publish = false` on all crates: consumption is by git rev.

## 2. Realm protocol facts for 1.14d

Status: **2+** = two or more sources agree; **1** = single; **X** = conflict.
Class: PR = protocol-required (client behaviour), RP = realm/server policy, UH = unverified historical.
Confidence H/M/L.

### 2.1 Transport
| Fact | St | Sources | Class/Conf |
|---|---|---|---|
| First byte 0x01 for BNCS, sent again on MCP connection; 0x02 BNFTP | 2+ | `P/crates/d2-bnet/src/frame.rs:12,14`; `R/bncs.zig:355-364`; `C/src/main.zig:1109,1325`; `RV/D2MCPClient/Src/McpConnect.cpp:463` | PR/H |
| BNCS port 6112, hardcoded in client | 2+ | `RV/Bnclient/BnSend.cpp:1616`; `P/.../session.rs:47`; `R/bncs.zig:46` | PR/H |
| MCP address and port come from SID_LOGONREALMEX reply (port in network order); may be 6112 (realmd muxes on byte after 0x01: 0xFF = BNCS) | 2+ | `P/spec/bncs/bncs_server.toml:375`; `R/bncs.zig:364,1512-1545`; `C/src/main.zig` (rr[16..22]) | PR/H |
| D2GS port 4000, hardcoded in client | 2+ | `RV/D2Net/Src/Client.cpp:87`; `P/crates/d2-gs/src/open_game.rs:21`; `C/src/main.zig:903` | PR/H |
| BNCS frame `FF id len16` (len incl. 4); MCP frame `len16 id` (incl. 3) | 2+ | `P/.../frame.rs:1-4`; `R/d2cs.zig` header comment | PR/H |

### 2.2 BNCS login
| Fact | St | Sources | Class/Conf |
|---|---|---|---|
| Order: 0x50 AUTH_INFO -> 0x51 AUTH_CHECK -> (0x3D CREATEACCOUNT2) -> 0x3A LOGONRESPONSE2 -> 0x40 QUERYREALMS2 -> 0x3E LOGONREALMEX -> MCP; 0x25 PING interleaved; then 0x0A ENTERCHAT / 0x0C JOINCHANNEL for chat | 2+ (order claimed from live runs) | `DS/REALMD.md:99`; `C/src/game/realm.zig:21-27`; `P/.../session.rs:5-16` | PR/M |
| AUTH_INFO: product "D2XP"/"D2DV", platform "IX86", version byte 0x0E | 2+ | `P/.../bncs_client.rs:15,19`; `C/src/main.zig` AUTH_INFO builder; `R/bncs.zig:500-508` | PR/H |
| AUTH_CHECK: client token, exe version, exe hash, key count, spawn, per key {len, product, public, unknown, 20-byte hash}, exe info, owner | 2+ | `P/spec/bncs/bncs_client.toml:498,532`; `R/bncs.zig:538-573` | PR/H |
| Version challenge is the server's choice: real bnet `CheckRevision.mpq` + base64; PvPGN/realmd default `ver-IX86-1.mpq` + A/B/C formula | 2+ / **X** | `P/.../hash.rs:171`, `auth/revision.rs:202-209`; `R/bncs.zig:515-533` | confirmed: the unmodified client accepts `CheckRevision.mpq` ([record](phase1-realm-play.md)). realmd says the modern one crashes its "bypassed" client's UI |
| Known PvPGN-default answer for 1.14d: exe version 0x010E0300, "Game.exe 05/31/16 19:02:24 3618792" (valid only for that exact formula) | 1 | `P/.../auth/revision.rs:208-209` | UH/M |
| CD keys: 16-char (boxed) and 26-char (digital) forms; realmd does not validate them | 2+ | `P/.../auth/cdkey.rs:1-9`; `C/README.md`; `R/bncs.zig:556-578` | RP/H |
| Password: hash = X-SHA-1(lowercased password); logon proof = X-SHA-1(clientToken, serverToken, hash); CREATEACCOUNT2 sends the single hash | 2+ | `P/.../hash.rs:101-113`; `L/packages/bnet/src/xsha1.zig:95-109`; `RV/Bnclient/BnSend.cpp:105-115` | PR/H. X-SHA-1 is weak: store it only wrapped/protected; an argon2 hash of the password is impossible because the server never sees it |
| SID_LOGONREALMEX "password" is the literal `password`; realmd ignores it | 2+ | `P/.../hash.rs:116`; `C/src/game/realm.zig:73`; `R/bncs.zig` onLogonRealm | PR/H |
| LOGONRESPONSE2: 0 ok, 1 no account, 2 bad password, 6 closed (+reason string) | 1 (0/1/2 also in C) | `R/bncs.zig:580-586`; `C/src/main.zig` | PR/M |
| CREATEACCOUNT2: 0 ok; "exists" = 4 per BNETDocs list, realmd answers 1 | **X** | `P/.../bncs_server.rs:80-90` vs `R/bncs.zig` onCreateAccount (~789) | M |
| Gateway list: `HKCU\Software\Battle.net\Configuration`, value `Diablo II Battle.net gateways` (multi-string): version, two-digit index of the chosen one, then address, time zone and name of each, at most 99. The game stops with an error if the count does not fit. A server's `bnserver-D2DV.ini` replaces the list if its version is higher. `BNETIP` overrides the chosen address. An added entry can be chosen in the client and logs in | 1; client: RV | tried with the client; `RV/Bnclient/BNetGW.cpp`, `BnSend.cpp` (`GetBnetIp`) | PR/H |
| The client keeps what it downloads over BNFTP in `%ProgramData%\Blizzard Entertainment\Diablo II\bncache.dat`: header 0x2c, signature `BN3\x1a`, hash and block tables (encrypted), then entries, each a 0x144-byte header (own size, header CRC-32 at 0x0C, data CRC-32 at 0x10, name at 0x40) and the data whole. `CheckRevision.mpq` is downloaded and cached during the version check, before any login; an entry with the same file time is not downloaded again. The file is opened without sharing, thrown away above 10 MB | 1; client: RV | `RV/Bnclient/Cache.cpp`, `Cache.h`, `BnDownload.cpp` (`InitiateFileDownload`), `net_sid.cpp` (AUTH_INFO); compared with the owner's cache | PR/H |

### 2.3 MCP
| Fact | St | Sources | Class/Conf |
|---|---|---|---|
| Ids: 01 startup, 02 char create, 03 create game, 04 join, 05 game list, 06 game info, 07 char logon, 0A char delete, 11 ladder, 12 motd, 13 cancel create, 14 create queue (S->C), 16 char rank, 17 char list, 18 upgrade, 19 char list 2 | 2+ (0x14: P only) | `P/spec/mcp/mcp_client.toml` `[enums.mcp]`, `mcp_server.toml`; `L/packages/bnet/src/mcp.zig:22-36` | PR/H |
| Order STARTUP -> CHARLIST2 -> CHARLOGON; inserting MOTD stalls | 2 (same author) | `L/.../mcp.zig:41-44`; `C/src/game/realm.zig:10-11` | PR/M |
| STARTUP body: cookie, status, chunk1[2], chunk2[12], unique name (ticket minus IP/port) | 2+ | `P/spec/mcp/mcp_client.toml:83-107`; `R/d2cs.zig:364-370`; `C/src/main.zig` | PR/H |
| Char create: class u32, flags u16, name strz; reply u32 result | 2+ | `P/spec/mcp/mcp_client.toml:108-119`; `R/d2cs.zig:610-622`; `RV/D2MCPClient/Src/ToMCP.cpp:95-112` | PR/H |
| Class: 0 Ama,1 Sor,2 Nec,3 Pal,4 Bar,5 Dru,6 Asn | 2+ | `P/.../mcp_client.rs:8-16`; `R/d2cs.zig:629-631` | PR/H |
| Flags: hardcore 0x04, died 0x08, expansion 0x20, ladder 0x40 | 2+ (died: client never sends) | `P/.../mcp_client.rs:20-25`; `R/d2cs.zig:77-79,616`; `RV/D2Headers/d2_enums.h:5432-5436`; `P/spec/save/head.toml:31` | PR/H |
| Same bits in statstring; title progression in bits 8-12 | 2+ | `R/d2cs.zig:536-542`; `P/.../statstring.rs:24-27` | PR/H |
| Statstring expansion test in C uses `& 0x04` (the hardcore bit) | **X** | `C/src/game/realm.zig:149` vs rows above | C bug (H) |
| Ladder entry status word: bits 0-3 class, 0x10 died (drawn grey), 0x20 hardcore, 0x40 expansion, 8-12 title progression, 16-23 level. realmd has 0x20/0x40 the other way round and is wrong | 2+; client: RV | `RV/D2Multi/Src/ChatDlg.cpp` (`HandleChatListClick`), `RV/D2Win/Src/D2WinSmack.cpp` (`D2CompGetTitleFromProgress`) | PR/H |
| Ladder: request 0x11 is filter u8, first row u16 (from 0, the client asks 16 rows at a time); filter groups start at 0 (classic HC), 9 (classic SC), 0x13 (expansion HC), 0x1B (expansion SC), each all classes then the 7 classes. Reply 0x11: filter, total u16, chunk length u16, offset u16, then tables of first rank u32, count u32, text size u32, entries of experience u64, status u32, name[16]. Search 0x16 (hardcore u32, expansion u32, name) is answered with 0x11; all zeroes shows "Player is not on the ladder", so an empty page is not answered | client: RV | `RV/D2MCPClient/Src/ToMCP.cpp` (`ReceiveLadderData`, `SendRequestLadderData`, `SendCharRank`), `RV/D2Multi/Src/ChatDlg.cpp` | PR/H |
| Char list 2: req u32 count; reply u16 requested, u32 total, u16 n, {u32 expiry, name, statstring} | 2+ | `P/spec/mcp/mcp_server.toml:310`; `R/d2cs.zig:400-416`; `C/src/main.zig` | PR/H |
| Char logon: name; reply u32. 0 ok, 0x46 not found, 0x7B expired. The client goes on after any other code, 0x7A ("logon failed" in P) included, so refuse with 0x46 | 2+; client: RV | `P/.../mcp_server.rs:33-52`; `R/d2cs.zig:559-566` | PR/M |
| Char delete: u16 reqid, name; reply reqid, u32 (0 ok). Not found = 0x49 (P) vs realmd sends 1 | **X** (failure code) | `P/.../mcp_server.rs:36`; `R/d2cs.zig:1202-1229` | M |
| Char create results: 0 ok, 0x14 exists, 0x15 invalid; client only treats 0x14 specially. Account full: P says 0x14, realmd sends 0x15 | 2+ / **X** (full) | `P/.../mcp_server.rs:24-26`; `L/.../mcp.zig:46-66`; `R/d2cs.zig:644-646` | PR/H |
| Create game: u16 reqid, u32 flags, u8 (always 1), u8 level diff (0xFF = none), u8 max players, name, password, description | 2+ | `P/spec/mcp/mcp_client.toml:120-151`; `R/d2cs.zig:767-781`; `RV/D2Multi/OOGUtilities.cpp:1843-1855`, `ToMCP.cpp:129-152` | PR/H |
| Difficulty in flags bits 12+: Normal 0, NM 0x1000, Hell 0x2000 | 2+ | `P/.../mcp_client.rs:29-32`; `R/d2cs.zig:773`; `RV/D2Multi/OOGUtilities.cpp:1855` | PR/H |
| Create reply: reqid, u16 token, u16 0, u32 result. With result 0 the token must not be 0, or the client waits for ever ([record](phase1-realm-play.md)). 0 ok, 0x1E invalid name, 0x1F exists, 0x20 servers down, >0x20 generic, 0x6E dead HC | 2+ | `P/spec/mcp/mcp_server.toml:111`, `mcp_server.rs:27-37`; `R/d2cs.zig:49-58`; `L/.../mcp.zig:83-92` | PR/H |
| Join: reqid, name, password. Reply: reqid, u16 token, u16 0, IPv4[4] (network order), u32 game hash (realmd sends 0), u32 result | 2+ | `P/spec/mcp/mcp_server.toml:127`; `R/d2cs.zig:1137-1141`; `C/src/main.zig` | PR/H |
| Join results: 29 bad password, 2A no game, 2B full, 2C level, 71 hc/sc mix, 73 need NM, 74 need Hell, 78 classic->exp, 79 exp->classic, 7D ladder mismatch | 2+ | `P/.../mcp_server.rs:30-49`; `L/.../mcp.zig:115-132`; `R/d2cs.zig:63-72` | PR/H |
| Join 0x73 = "LoD game from a Classic client" | **X** | `C/src/main.zig:307` vs above | C likely stale (M) |
| Join dead HC = 0x6F (P defines only 0x6E) | 2 | `L/.../mcp.zig:121`; `C/src/main.zig:305` | M |
| Game list: req reqid, u32 filter, search. Reply one game per packet: reqid, u32 id, u8 players, u32 status, name, desc; end status 0xFFFFFFFE | 2+ | `P/spec/mcp/mcp_server.toml:152`; `R/d2cs.zig:1146-1196` | PR/H |
| Game info: reqid, name. Reply: reqid, u32 status, uptime, u8 level, u8 leveldiff, u8 max, u8 n, u8 class[16], u8 level[16], desc, n names; unknown status 0xFFFFFFFF | 2+ | `P/spec/mcp/mcp_server.toml:178-236`; `R/d2cs.zig:1231-1290` | PR/H |
| Difficulty unlock thresholds (progression >=): classic NM 4 / Hell 8; expansion NM 5 / Hell 10 | 1 (cites client addresses) | `R/d2cs.zig:81-90` | UH/M; verify in RV before relying |

### 2.4 D2GS logon
| Fact | St | Sources | Class/Conf |
|---|---|---|---|
| Server greets `AF xx` unframed: 01 = compressed + length-prefixed, 00 = raw | 2+ | `P/.../open_game.rs:34-38`; `C/src/game/session.zig:10-21`; `RV/D2Net/Src/Server.cpp:537-545` | PR/H |
| 0x68, 37 bytes: u32 game hash @1, u16 token @5, u8 class @7, u32 version 0x0E @8, u32 product const @12 (0xED5DCC50 LoD, 0x2185EDD6 classic; P has 0xED5FCC50, disproved by [capture](phase1-step1-retail-client.md)), u32 0x91A519B6 @16, u8 locale @20, char name[16] @21 | 2+ (classic const: P only) | `P/spec/d2gs/client_command.toml:61-95`, `d2gs.rs:157-198`, `open_game.rs:25-31`; `C/src/game/session.zig:183-196` | PR/H |
| Naming inconsistency: catalogue calls the u32 `token` and the u16 `game_id` | - | `P/spec/d2gs/catalogue.toml:1553-1566` vs `client_command.toml` | note |
| Client then sends 0x6B (join act); ordering depends on server dialect | 1 | `C/src/main.zig:1708-1800`, `session.zig:345-365` | M |
| 0x67 new game: name[16], type, class, template, difficulty, client name[16], arena, flags, 3 bytes (open TCP/IP path) | 1 | `P/spec/d2gs/catalogue.toml:1536-1551` | PR/M |

### 2.5 Name and length limits
Client limits are from RV edit boxes; `SetMaxLength(N)` rejects input at `len >= N-1`
(`RV/D2Win/Src/D2WinEditBox.cpp:1019`), so max chars = N-1 (my inference, H).

| Field | Limit | St | Sources | Class/Conf |
|---|---|---|---|---|
| Account name | client UI 15; realmd stores up to 31; min length/charset not found | X (server looser) | `RV/D2Launch/Src/MainMenus.cpp:5230,6511,8308`; `R/state.zig:15` | PR/H (max); min/charset UNVERIFIED |
| Password | client UI 12 (`0xd`); case-insensitive | 1 | `MainMenus.cpp:5234,6515,8312` | PR/H. (`:5417-5428` validator says 1..13 / account 1..50 but the boxes cap first) |
| Character name | 2..15; a-z A-Z plus at most one `-` or `_`, not first or last | 1 for rules; 15 is 2+ | `MainMenus.cpp:5344-5361,5391`; `L/packages/formats/src/d2s.zig:28`; `P/.../d2gs.rs:182`; realmd only 1..15 `R/d2cs.zig:631` | PR/H; server must enforce itself |
| Game name | 15; client title-cases it | 2+ | `RV/D2Multi/OOGUtilities.cpp:1849,1853,2246`; `R/d2cs.zig:759-761` | PR/H |
| Game password | 15; client title-cases it (create and join) | 2 | `OOGUtilities.cpp:850-851,1850,1854,2250` | PR/H |
| Game description | 31 | 1 | `OOGUtilities.cpp:1851,2253` | PR/H |
| Channel name | 31 (server buffer 32) | 2 | `RV/D2Multi/Src/ChatDlg.cpp:4326`; `R/chat.zig:11` | PR/M |
| Max players | 1..8 | 2+ | `P/.../open_game.rs` MAX_PLAYERS; `DS/packages/realm-proto/realm_proto.zig:20-23` | PR/H |

Implementation consequence: compare game names/passwords after the same normalisation the client applies (or
case-insensitively); enforce all limits server-side; keep account min/charset rules configurable.
Some RV symbol names are wrong (the edit box named `...GameNameEditBox` is the password field); I mapped fields by
the values passed to `WideToMultiByte`.

### 2.6 Chat: channels, operators, ignoring

| Fact | St | Sources | Class/Conf |
|---|---|---|---|
| SID_CHATEVENT user flags: 0x02 channel operator, 0x04 speaker, 0x20 squelched; event 0x09 updates a user's flags, its text being the statstring | 2 | [chat flags](https://bnetdocs.org/document/15/chat-flags), [SID_CHATEVENT](https://bnetdocs.org/packet/307); `RV/D2Multi/Src/ComCallback.cpp` | PR/H |
| The client draws an operator figure instead of the character for 0x02 and sorts it first; 0x20 draws the squelch aura and offers the unsquelch button. 0x09 redraws a user already listed | client: RV | `ComCallback.cpp` (`sCreateChannelUser`, `GetUserSortRank`, `UpdateChannelUserList`, `HandleChannelJoin`) | PR/H |
| Typed `/ignore`, `/squelch`, `/unignore`, `/unsquelch` never leave the client, which keeps its own list; the lobby's squelch buttons send `/squelch *account` and `/unsquelch *account` | client: RV | `RV/D2Multi/Src/ChatDlg.cpp` (`HandleChatCommands`), `ComCallback.cpp`, `RV/D2Client/UI/Chat.cpp` | PR/H |
| A private channel's first user is its operator; others only by designation, so without one nobody follows | 2 | [Battle.net channels](https://dans-things.com/ext_documents/DiabloIITechnicalSupport2000/bnet/channels.htm), [chat commands](https://liquipedia.net/starcraft/Ladder/Alternate_IDs/Battle.net/Chat_Commands) | RP/M |
| A channel ban lasts while the operator stays. Sanctuary keeps it while the channel exists (project choice) | 2 | the same two | RP/M |
| How long a squelch lasts (Sanctuary: until logout), where the kicked and banned go (The Void), and the wording of every reply on Battle.net. The client shows all of it well ([record](phase9-chat-seasons-keys.md)) | - | none found | UNVERIFIED |

### 2.7 Ladder seasons and unused characters

| Fact | St | Sources | Class/Conf |
|---|---|---|---|
| At a ladder reset a Ladder character is converted to a non-Ladder character and the ladder starts again | 2 | [Blizzard, D2R patch 2.4](https://news.blizzard.com/en-us/article/23788293/diablo-ii-resurrected-patch-2-4-ladder-now-live) (D2R); [Blizzard, 2012 ladder reset](https://us.diablo3.com/en/blog/4945602/Diablo_II_Ladder_Reset_-_May_2-4_19_2012) (seen only as a search result; the page redirects now) | RP/M |
| Battle.net removed characters after 90 days without play, newly created ones (under two hours played) after 10 days; removed ones could not be recovered. Sanctuary has one number and lets the owner bring a character back (project choice) | 2 | [Blizzard support, "Character Expired"](https://eu.battle.net/support/en/article/131994) (seen only as a search summary; the page needs a login now) | RP/M |
| The character list's expiry is Unix time; the client counts `(expiry - now) / 86400` days and shows a line from 60 days down, highlighted under 15 | client: RV | `RV/D2Launch/Src/CharSel.cpp` | PR/H |
| Character logon answered 0x7B: the client leaves the realm connection and shows a popup that names the character | client: RV | `RV/D2Launch/Src/MainMenus.cpp` | PR/H |
| The engine refuses a realm join when the save's ladder flag differs from the game's ladder setting, so a reset has to clear the flag in the save | 1 | d2-server, `character.rs` (`validate_load`); AGPL, fact only | PR/H |
| The wording of the client's expiry lines and popup | 1 | [seen with the client](phase9-chat-seasons-keys.md) | PR/H |
| Whether Battle.net warned players before a reset | - | none found | UNVERIFIED |

### 2.8 CD keys

| Fact | St | Sources | Class/Conf |
|---|---|---|---|
| A key block of SID_AUTH_CHECK is length, product value, public value, a zero word and a 20-byte hash that includes the private value. One block for Classic, two for Lord of Destruction, Classic first | 2+ | [SID_AUTH_CHECK](https://bnetdocs.org/packet/408); `RV/Bnclient/net_sid.cpp` (`SendAuthCheck`), `BnSend.cpp` (`sPrepareCDKeyHash`; its struct names product and public the other way round) | PR/H |
| Product values: Diablo II 0x06 and 0x07 (16 characters), 0x18 (26); Lord of Destruction 0x0A and 0x0C (16), 0x19 (26). The test values 0x05, 0x09 and 0x0B are refused | 2 | [product keys](https://bnetdocs.org/document/20) | RP/M |
| Replies: 0x200 invalid, 0x201 in use, 0x202 banned, 0x203 wrong product; 0x210 added for the Lord of Destruction key. The client shows a different message for each, per key | 2 | [BNLS protocol](https://files.bnetdocs.org/bnlsprotocolspec.txt); `RV/Bnclient/net_sid.cpp` (`IncomingAuthCheck`) | PR/H |
| For "in use" Battle.net sent the CD key owner name of whoever held the key, which is not the account name. The client accepts an empty one, which is what Sanctuary sends: it keeps no owner names, which are often real names | 2 | [BNLS protocol](https://files.bnetdocs.org/bnlsprotocolspec.txt); `RV/Bnclient/net_sid.cpp` (`IsValidStringTail`) | PR/H |
| Only Blizzard can check the hash. Sanctuary refuses what cannot be a real key and, per connection, a second use; it keeps keyed digests only (project choice) | - | - | - |
| The client's messages for a key in use (with an empty owner name) and for a banned one | 1 | [seen with the client](phase9-chat-seasons-keys.md) | PR/H |
| The client's messages for an invalid key and a wrong product | - | not tried with the client | UNVERIFIED |

## 3. d2-clientless (commit 1d890a7, no licence: `gh api` returns license null)
- **Implemented in source**: version check (modern only; legacy formula gets a placeholder `0xdeadbeef`, so only a
  permissive realm accepts it), account create/login, realm list/logon, MCP char list/create/logon, game list, create,
  join, chat, BNFTP, D2GS logon + 0x6B and stream reading (`src/main.zig`, `src/game/realm.zig`, `session.zig`).
  "Validated against real Battle.net" is claimed only.
- README says it is not a bot and does not stay in game; the tree contains `src/game/bot.zig` (327 lines) and a
  world-model session, so the README is stale. It also names `src/xsha1.zig`/`src/huffman.zig`, which are not in the
  tree (they come from libd2 now, `build.zig.zon`).
- `session.zig:14` supports only AF00 (uncompressed) streams.
- **In game**: README claims entry works; `ci/e2e-game.sh` itself tolerates a missing 0x02 and prints "IN GAME" as
  optional. Not verified by me.
- **CI**: `build-test` and `container` pass; `e2e` fails at "Build realmd" (run 40399709868, 2026-10-26): realmd main
  then pulled libd2 0.6.5 whose `build.zig` uses `b.args`, absent in Zig 0.17.0. So the realm e2e never ran on that
  commit; the six latest runs listed all failed (causes of the older five not checked). `e2e-game` needs a self-hosted
  runner and was skipped.
- **As our external test client**: technically useful (black-box over TCP) with limits: POSIX only (Windows needs
  WSL2/Docker), needs a permissive or modern-challenge realm, AF00 only in the session path, Zig 0.17 toolchain, has
  decoding bugs noted above. No licence means no granted right to copy, modify, vendor or redistribute; do not put it
  in our repo or CI until the author adds a licence (ask; the author licenses sibling repos MIT).

## 4. bnet-crypt-vm (commit 96e7a21, no licence, Rust)
A small bytecode VM running a bundled program (`assets/ownership.wvm`) that verifies the signature in a Battle.net
ClientSdk `cookie.bin`, binds it to the machine (MachineGuid + volume serial), checks expiry/game id, returns
entitlement flags (HD, BETA, ROTW_DLC) and produces a zero-knowledge login proof a server can verify
(`README.md`, `src/lib.rs:2-5,67-87,216-304`, `src/startup.rs:62-111`, `src/server.rs:57-114`). It is a D2R
ownership/entitlement check used by d2r-client (`5andr0_d2r-client/Cargo.toml:46`). 1.14d uses CD keys and no cookie,
so **not relevant**. It handles a user's Battle.net credential and licence status: **avoid**.

## 5. d2r-client / d2r-engine (confirmed superficially)
**d2r-client** (a2b1442, AGPL-3.0-or-later): a from-scratch renderer/client that needs an installed **D2R** and
checks its Battle.net cookie at startup; reads D2R data (CASC, D2R tables and v105 saves). It is not D2R-only on the
wire: it speaks the 1.14d TCP/IP protocol with optional extensions via d2-proto (pinned 749f382,
`Cargo.toml:33-41`), and bnet-crypt-vm. 1.14d relevance: partial (a consumer example of d2-gs/d2-bnet; not a
substitute for the unmodified client). Do not use.
**d2r-engine** (91d1b15, AGPL-3.0-or-later): shared asset/map/animation/render/audio libraries over D2R CASC storage
(casc-reader). From d2-proto it uses only `d2-mod` (`Cargo.toml:59-61`, older rev 7dbefdd). 1.14d relevance: none.

## 6. Other jaenster repos (`gh api`)
| Repo | Relevance / version | Licence |
|---|---|---|
| D2PacketBased | C++ packet-driven client experiment, 1.13d only, last push 2020-07; origin of clientless Huffman tables; negligible | MIT |
| Diablo2PacketsData | fork of blizzhackers packet-reference web app, last push 2022-05; browsing aid; game version not stated in README | none |
| d2-bnftp-archive | archive of files served by real bnet BNFTP (CheckRevision.mpq, ver-IX86-*, etc.) + notes `BNETDOCS-REFERENCE.md`, updated 2026-12-24; useful for facts; files are Blizzard binaries, do not copy into our repo | none |
| agentic-code-license | a licence text ("or MIT") for AI-written code; not protocol-related; watch if jaenster repos adopt it | no detected licence on the repo itself |

## 7. Verdicts
| Component | Verdict | Reason |
|---|---|---|
| d2-proto d2-bnet, d2-gs, d2-items, d2-save, d2-bits, d2-tables | **adapt, only if owner accepts AGPL**; otherwise reference only | best Rust coverage, but AGPL, git-only, young, D2R extensions mixed in |
| d2-proto specs/.ksy | reference only | copying them copies AGPL expression; use to cross-check |
| d2-proto d2-mpq | adapt under same condition | small and self-contained; alternatives exist |
| d2-proto d2-realm | reference only | decode-only control links we will design ourselves |
| d2-proto d2-mod, d2-compat, d2-realm-tls | avoid | project/D2R extensions, out of scope |
| d2-dedicated-server realmd | reference (MIT, reusable with notice) | working realm behaviour; trusting defaults in places (no CD-key or version verification, `R/bncs.zig:538-575`) |
| libd2 | reference / reuse (MIT, except game-data blobs) | codes and hashes |
| redivivus | reference for facts only | decompiled Blizzard code |
| d2-clientless | reference only until licensed | no licence |
| bnet-crypt-vm | avoid | D2R entitlement check |
| d2r-client, d2r-engine | avoid | D2R-oriented, AGPL |

### AGPL facts to raise with the owner (not legal advice)
- Linking d2-proto crates into our Rust binaries makes those binaries a combined work to be licensed AGPL-3.0-or-later.
- Distributing binaries requires offering complete corresponding source; AGPL section 13 also requires offering source
  to users who interact with a **modified** version over a network (remote realm players, admin API users).
- A separate process talking over a socket is generally treated differently from linking; needs the owner's judgement.
- The author states an intent to move to MIT (2026-12-10) but has not; their own inventory still has a "review" item.
  Asking the author for MIT now is a cheap option. Record the decision in `docs/REUSE_LEDGER.md`.

### Can the facts be re-derived without AGPL sources?
Largely yes. Realm: realmd + libd2 (MIT) + redivivus (client side; facts only). D2GS sizes/layouts: MephisTools
diablo2-protocol and libd2 (MIT), RV. Items/saves: D2MOO (MIT), @dschu012/d2s (ISC). Protocol facts are generally
treated as distinct from copyrightable code (P's own PROVENANCE takes that view), but write our own definitions from
those sources and the owner's own captures rather than transcribing P's TOML. Gaps where P is the only source seen:
many BNCS non-login layouts (BNETDocs covers them), parts of the D2GS catalogue field naming, 0x14 create queue.

## Not verified / next checks
Nothing compiled or run. No captures from the owner's client. Priority experiments: (1) unmodified 1.14d client
against a local realm: which version-check challenge passes, and whether any client modification is needed;
(2) capture login -> char create -> game create/join and confirm sections 2.2-2.4; (3) name limits and failure codes;
(4) account name minimum/charset.
