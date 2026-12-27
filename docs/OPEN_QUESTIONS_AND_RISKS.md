# Open Questions and Risks

Written in Phase 0 on 2026-12-26. It records contradictions in the specification, unverified behaviour, risks, and decisions only the owner can make. Update it when an item is resolved.

## 1. Owner decisions

On 2026-12-26 the owner asked for the project to be built without further approval stops. The recommended option was taken for each open decision. Any of them can still be changed.

| # | Decision | Taken |
|---|---|---|
| D1 | Run an engine derived from decompiled Blizzard code? | Yes, d2-server ([ADR 0011](decisions/0011-d2-server-engine.md)) |
| D2 | AGPL-3.0 for a separate engine process? | Yes, as a separate process. Nothing is linked |
| D3 | Licence of this project | Open source (owner's decision, 2026-12-26): [MIT](../LICENSE), except `tools/engine`, which is AGPL-3.0-or-later like the engine it is built into |
| D4 | Encrypted storage of the legacy password hash? | Yes ([ADR 0006](decisions/0006-legacy-credential-storage.md)) |
| D5 | DClone: a sale counts for all eligible games of the GSID, with a threshold the owner chooses? | Yes, as realm policy. No threshold set means no activation |
| D6 | Docker, Redis | Not used ([ADR 0010](decisions/0010-one-installed-program.md)) |
| D7 | Reverse-engineering source | Redivivus and the projects in `REFERENCE_MATERIAL.md`. `d2-re` is not a source |
| D8 | Scale | Hobby project for now (owner's decision, 2026-12-26): all game servers on one computer. Game servers in other regions, for better ping, were discussed and put off |
| D9 | Blizzard's files in the installer | Yes: one Windows installer carries the five files and nothing else has to be installed (owner's decision, 2026-12-26) |
| D10 | Restart, stop and update | Three choices each: now, at a time, or when the games have ended (1 hour at most), with warnings to the players. Also for a single game server. An update installs only after all game servers have stopped |

## 2. Contradictions and gaps in the specification

| # | Issue | Handling |
|---|---|---|
| S1 | Argon2id is required for credentials, but the client never sends the password | ADR 0006, accepted |
| S2 | "Unmodified client" is required, but the client accepts only version-check code signed by Blizzard | Resolved: it accepts Blizzard's own `CheckRevision.mpq`, which the owner supplies ([record](research/phase1-realm-play.md)) |
| S3 | The engine must own the DClone spawn, but stock 1.14d has no trigger to call | An engine extension is needed whichever engine is chosen. `EngineCapabilities.dclone_activation` makes this explicit |
| S4 | Uber mechanics must be original, but key and organ cube outputs are empty in the stock binary | Every candidate adds its own version. Fidelity must be checked against evidence |
| S5 | Ports are configurable, but the client always uses 6112 and 4000 | The configuration warns about other ports; they work only behind NAT that maps the public ports |
| S6 | Leases are listed under Redis, but must survive Redis loss | ADR 0008, accepted: PostgreSQL |
| S7 | A cryptographically random ticket is required, but the client has only 48 bits to carry it | ADR 0007, accepted |
| S8 | How workers reach the database is not specified | ADR 0009, accepted: no database access |
| S9 | The roadmap places the engine report in Phase 1 and the workspace in Phases 2 and 3, but the Phase 0 goal asks for both now | The goal was followed. Phase 1 will update [ENGINE_FEASIBILITY.md](ENGINE_FEASIBILITY.md) with client tests |
| S10 | Administrator identities belong in PostgreSQL, but are not in the Phase 0 schema list | Dropped: there are no administrator accounts ([ADR 0012](decisions/0012-no-administrator-login.md)) |
| S11 | Not specified: ladder seasons and resets, character expiry, deletion and recovery, hardcore death handling in the realm, friends and whispers | Seasons with resets, and expiry, are settings that the owner asked for on 2026-12-26; both are off at first. A deleted or expired character frees its name, its saves stay in the database, and the owner can bring it back. A dead hardcore character stays in the list and on the ladder but enters no game. Whispers work; friends are left out, because the 1.14d client has no screen for them |
| S12 | One GSID may have several workers, but the scope of "all eligible active games" across them is not described | Modelled as one activation per GSID, delivered through the outbox to every worker of that GSID |
| S13 | The example event envelope shows `gsid` as text, but the stable identity is a small number chosen by the administrator | Implemented as a positive integer everywhere, including JSON |

## 3. Research backlog

Classification follows `COMPATIBILITY_AND_PROTOCOL_RESEARCH.md`. All items are `UNVERIFIED` unless stated.

| # | Question | What is known | Next step |
|---|---|---|---|
| R1 | Which version-check exchange does the retail client accept? | **Verified** with the retail client: BNFTP download of `CheckRevision.mpq`, strict comparison | None |
| R2 | Full login, character and game packet sequence | Agreed by several sources, see [protocol appendix](research/protocol.md). The game join is [confirmed by capture](research/phase1-step1-retail-client.md#protocol-facts-now-confirmed-by-capture), and the whole path works with the retail client ([record](research/phase1-realm-play.md)) | Turn captures into sanitised fixtures |
| R3 | MCP error codes: deleted character not found, account full, account exists | Sources conflict | Observe client behaviour per code |
| R4 | Ladder statistics flag order (hardcore, expansion) | Resolved from the client's code: hardcore 0x20, expansion 0x40 ([protocol](research/protocol.md)) | Check the board with the real client |
| R5 | Difficulty unlock thresholds | Classic 4 and 8, expansion 5 and 10. Two functions in the decompiled client disagree about Hell | Test with prepared saves |
| R6 | Account name minimum length, case rules and reserved names | Maximum 15 in the client | PvPGN comparison; may become realm policy |
| R7 | DClone threshold | Community figure of 75 to 120 rings ([wiki](https://diablo.fandom.com/wiki/%C3%9Cber_Diablo)). No primary source | Keep as policy |
| R8 | DClone counter scope | The same wiki says per server IP, shared by ladder and non-ladder until 2018 | Supports GSID scope. Decide on mode separation |
| R9 | DClone eligibility | Blizzard's `Patch.txt` for 1.10: Hell difficulty realm games, encountered through super unique monsters | Find which monster is replaced, and what happens in games created later |
| R10 | Pandemonium details: portal limits, organ and key drops, eligibility | Implementations agree on Hell and Harrogath, but share ancestry | Compare with game data tables |
| R11 | Does `Game.exe` write to its folder or registry when hosting? | Unknown | Observe on a copy |
| R12 | Does d2-server match original gameplay? | Its own tests pass; no comparison with the original | Side-by-side runs with the original engine |

## 4. Technical risks

| Risk | Severity | Mitigation |
|---|---|---|
| Engines are tested only with scripted clients, which hide real client behaviour. Step 1 found one such bug | High | Test every client-facing feature with the real client, using `tools/retail-client-rig` |
| Engine fidelity is unknown | High | Compare candidates with each other and with the original engine |
| DClone needs changes inside the engine | High | Budget for a small maintained patch or an upstream contribution |
| Weak legacy password scheme | Medium | ADR 0006, rate limits |
| Whoever can use the computer can manage the realm | Low | Accepted by the owner ([ADR 0012](decisions/0012-no-administrator-login.md)) |
| Engines parse untrusted packets | Medium | Unprivileged worker process without database credentials, restart on crash, ingress in front |
| Reference projects change quickly and have one main author each | Medium | Pin commits, keep our contracts independent |
| The original engine is limited to 7 games per process | Medium | Several workers per GSID |
| CGNAT at the home connection | Low, unknown | Diagnose during deployment |
