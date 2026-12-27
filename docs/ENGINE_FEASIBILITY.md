# Engine Feasibility

Status: Phase 0 findings and Phase 1, step 1, 2026-12-26. **No engine has been selected** ([ADR 0001](decisions/0001-engine-strategy-undecided.md) stands). Phase 1 ends in a decision record.

Background and licence detail: [REFERENCE_AUDIT.md](REFERENCE_AUDIT.md).

## 1. Short answers

| Question | Answer | Basis |
|---|---|---|
| Can an existing engine run 1.14d games? | **Yes.** Two run today | Tested here; observed here |
| Without a graphical desktop? | **Yes** for d2-server. The original `Game.exe` needs a hidden window (Xvfb on Linux) | Tested; observed |
| Several games at once? | **Yes.** d2-server up to 64 per process; the original engine 7 | Tested with concurrent games; source |
| All required modes? | The code supports every combination per game. **Mixed modes in one process are not proven** | Source |
| Windows and Linux? | d2-server: both build, Linux tested here. Original engine: Linux through Wine, native Windows unproven | Tested; upstream CI; source |
| Can the code be adapted? | Technically yes. It depends on owner decisions about AGPL and decompiled code | [Decisions D1, D2](OPEN_QUESTIONS_AND_RISKS.md#1-decisions-needed-from-the-owner) |
| Does the **unmodified retail client** work with any of them? | **Yes for playing on d2-server** in TCP/IP mode, except that rejoining needs a one-line server fix. Realm login is not proven | [Tested here](research/phase1-step1-retail-client.md) |

## 2. Evidence gathered in this phase

### 2.1 d2-server, built and run here
Commit `42cb37c`, compiled from source with Rust 1.99 in a Debian container. The tests ran with **no network, no display and all capabilities dropped**. Only `Patch_D2.mpq`, `d2exp.mpq` and `d2data.mpq` from the owner's 1.14d installation were mounted, read-only.

| Check | Result |
|---|---|
| Linked libraries | Only libc, libm and libgcc. No graphics libraries |
| Reads the owner's 1.14d archives | Pass |
| One game serves several clients over TCP | Pass |
| Games follow one another in one process | Pass |
| Concurrent games, each ended without affecting the others | Pass |
| Character survives every save trigger and process restarts | Pass |
| Two characters play in Act 1 through the realm path, across a restart | Pass |
| Ring sale starts the clone event in two Hell games, and across two processes; stale save rejected | Pass (4 tests) |
| Pandemonium event, end to end | Pass |

SHA-256 of the three archives and `Game.exe`, and the total size of the installation, were identical before and after.

**What this does not prove.** The clients in these tests are scripted and written by the same authors, on the same protocol library. The tests show that the server is headless and self-consistent. They do not show that Blizzard's client accepts it, or that gameplay matches the original.

**The real client was tested afterwards**, in Phase 1, step 1. Blizzard's unmodified 1.14d client joined, walked, fought, traded and saved. Rejoining with a played character failed: the client uploads its character slowly and the server gives up after 5 seconds. With that one limit raised it worked. Realm games do not upload characters, so Sanctuary should not be affected. [Full record](research/phase1-step1-retail-client.md).

### 2.2 Original engine, observed here
Containers from an existing `d2-dedicated-server` deployment were present on the development PC. Read-only inspection showed the original `Game.exe` running under Wine with Xvfb. Each instance used about 125 MB of memory. Processor use was about 1% per instance at first and 25 to 100% a few minutes later. That stack's Redis was stopped at the time, so these processor figures are not representative.

### 2.3 Client requirements, from source
- The client checks that version-check code is signed by Blizzard. See the [audit, section 5](REFERENCE_AUDIT.md#5-can-an-unmodified-114d-client-connect).
- It always connects to port 4000 for games, so every game behind one public IP goes through one ingress.

## 3. Options

| | A. d2-server | B. Original `Game.exe` with the `d2gs` DLL | C. Redivivus server library | D. Write our own |
|---|---|---|---|---|
| Fidelity | Unknown; a port of C | **Highest**: the original code | High; recovered code with bug fixes | Unknown |
| Windows | Yes (upstream CI) | Plausible, unproven | Builds; joins never tested there | Yes |
| Linux | **Yes, tested here** | Through Wine | Yes (upstream CI) | Yes |
| Games per process | 64 | 7 | 7 | Our choice |
| DClone | Present; wrong scope for us | Must be added | Must be added | Must be written |
| Pandemonium | Present | Added by the DLL | Added by the project | Must be written |
| Memory safety with untrusted packets | Rust | Original 32-bit code | C++ recovered from a binary | Rust |
| Legal position | AGPL, and derived from a decompilation | MIT DLL plus the owner's own game copy | Decompiled code under an MIT label | Cleanest |
| Effort for us | Low to medium | Medium | Medium | **Years.** The simulation in A is about 220,000 lines without tests |

Not considered further: the "1.14d-native" build of d2-dedicated-server (needs the Mac game binary, 32-bit Linux only, one game), and older engines such as 1.13c (wrong version).

## 4. Recommendation

Test **A as the lead candidate and B as the fallback and fidelity reference**. Keep the engine in a separate process behind `realm-engine-api`.

- A is the only option already shown to run headless on Linux here that also ships for Windows. It isolates games in threads and has a clean store protocol that our control plane can implement on PostgreSQL.
- B runs Blizzard's own code from the owner's own copy. That makes it the best yardstick for A, and it largely avoids the AGPL and decompilation questions.
- Do not write an engine (D) unless A and B both fail.

Neither candidate is ready to use unchanged:

| Gap | A | B |
|---|---|---|
| DClone progress per GSID | Scoped by mode and store. Needs a patch, or one store per GSID | Missing entirely |
| Join security | Expects an ingress that replaces the token | Join check is disabled. Needs an ingress and a patch |
| Save authority | Compare-and-swap through a store we would provide | Writes to Redis. Its store layer must be replaced |
| Behaviour that differs from Battle.net | Any player could use `/players`: our patch turns the command in the game's chat off; the realm takes it and passes it on only when the owner sets `worker.players_command` | Several default patches need review |
| Lifetime | Exits after a fixed number of games. Our supervisor must restart it | Restart on crash |

## 5. What must be built in any case

Realm (BNCS/MCP), ingress with secure tickets, control plane and scheduler, PostgreSQL persistence with leases and versioned saves, the engine adapter and worker supervision, per-GSID DClone coordination, and the admin interface. No reference component meets the project's rules for these.

## 6. Phase 1 proof-of-concept plan

Work on **copies** of the game folder. Run third-party code in containers or a virtual machine. Record each run: date, client hash, commands, result.

| Step | Test | Passes when |
|---|---|---|
| 1 | Unmodified retail client joins `d2-server serve-tcpip` through the game's own TCP/IP menu. No login or version check is involved | Character enters, moves, fights, trades with a vendor, saves and rejoins. **Done 2026-12-26:** passed, but rejoining needs a server fix ([record](research/phase1-step1-retail-client.md)) |
| 2 | Unmodified retail client logs in to a private realm, using Blizzard's original signed version-check archive supplied by the owner. Capture the traffic | Login, character list and chat lobby work without changing the client. **Done 2026-12-26:** passed ([record](research/phase1-realm-play.md)) |
| 3 | Full realm path: create a character, create a game, join on port 4000 through a test proxy that replaces token and hash | A second client joins the same game. ADR 0007 is confirmed or changed. **Done 2026-12-26:** passed through Sanctuary itself; ADR 0007 is confirmed ([record](research/phase1-realm-play.md)) |
| 4 | Option B on native Windows, with a copy of the installation and no Wine | Game created and joined. File and registry writes are recorded |
| 5 | The same character save through A, B and single player | Differences are listed and explained |
| 6 | All eight mode combinations at three difficulties, mixed in one process | Capabilities are recorded per engine |
| 7 | Kill the engine during play; disconnect during a save | No save older than the last commit is ever restored. **Partly done 2026-12-26:** server killed during play |
| 8 | Option A on native Windows, repeating steps 1 and 3 | Same result as on Linux. **Done 2026-12-26** for step 3: the engine ran natively on Windows 11 |

**Stop conditions.** If step 2 fails with every legitimate version-check archive, stop and ask the owner: the "unmodified client" requirement would need to change. If step 1 fails for A, move to B.

**Deliverable.** An update to this document, sanitised packet fixtures, and an ADR that supersedes 0001.

## 7. Limitations of this report

- The real client was tested only under Wine, not directly on Windows.
- Upstream CI results were read, not reproduced.
- Only 10 selected tests of d2-server were run, not its full suite.
- Capacity was measured only with two clients: about 70 MB of memory per game ([record](research/phase1-realm-play.md#memory)).
