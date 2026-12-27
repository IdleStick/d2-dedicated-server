# Reference Audit

Phase 0 audit of the supplied reference repositories. Reviewed 2026-12-26 at the commits below.

**Method.** Source was read at pinned commits; README claims were checked against code and marked *claimed* where they could not be confirmed. Only `d2-server` was built and run, inside an isolated container (see [ENGINE_FEASIBILITY.md](ENGINE_FEASIBILITY.md)). No reference code has been copied into this repository.

**Evidence appendices** with `file:line` citations:
[protocol](research/protocol.md) · [d2-dedicated-server](research/d2-dedicated-server.md) · [d2-server and d2-gateway](research/d2-server-gateway.md) · [Redivivus, D2MOO, libd2](research/engines.md)

This document states licence facts. It is not legal advice.

## 1. Summary

1. Two independent headless engines for 1.14d exist, plus a decompiled one. The project does not need to write a game simulation from scratch.
2. No reference proves that an **unmodified retail 1.14d client** can log in to a private realm. This is the most important open question (section 5).
3. **Stock 1.14d contains no DClone trigger.** Counting ring sales and starting the event was Battle.net server behaviour. Only the client display code exists in the binary.
4. Stock 1.14d also cannot run the Pandemonium event by itself: the key and organ cube outputs are empty functions in the shipped binary.
5. The most capable Rust code is AGPL-3.0-or-later. The most capable MIT code is Zig, or is derived from a decompilation of Blizzard's program.
6. No reference stores characters the way this project requires. Realm, ingress, control and persistence should be our own code.

## 2. Repositories

| Repository | Commit | Language | Target version | Licence | Build evidence |
|---|---|---|---|---|---|
| [5andr0/d2-server](https://github.com/5andr0/d2-server) | `42cb37c` | Rust | 1.14d (also D2R data) | AGPL-3.0-or-later | Built and run by us on Linux; upstream Windows release CI is green |
| [5andr0/d2-gateway](https://github.com/5andr0/d2-gateway) | `377638e` | Rust | 1.14d | AGPL-3.0-or-later | No CI; not built |
| [5andr0/d2-proto](https://github.com/5andr0/d2-proto) | `749f382` | Rust | 1.14d plus D2R extensions | AGPL-3.0-or-later | No CI; compiled by us as a dependency of d2-server |
| [5andr0/bnet-crypt-vm](https://github.com/5andr0/bnet-crypt-vm) | `96e7a21` | Rust | D2R only | **None** | Compiled as a dependency of d2-server |
| [5andr0/d2r-client](https://github.com/5andr0/d2r-client) | `a2b1442` | Rust | D2R assets, speaks the 1.14d protocol | AGPL-3.0-or-later | Upstream Windows release CI is green |
| [5andr0/d2r-engine](https://github.com/5andr0/d2r-engine) | `91d1b15` | Rust | D2R only | AGPL-3.0-or-later | No CI |
| [jaenster/d2-dedicated-server](https://github.com/jaenster/d2-dedicated-server) | `b7212d7` | Zig | 1.14d and seven older engines | MIT | Upstream CI is green (v0.6.2) |
| [jaenster/redivivus](https://github.com/jaenster/redivivus) | `7210c05` | C++ | 1.14d decompilation | MIT text (see section 4) | Upstream Windows and Linux CI is green |
| [jaenster/libd2](https://github.com/jaenster/libd2) | `d34d7a7` | Zig | 1.14d | MIT, data files excluded | Upstream `test` workflow fails on main (Go job) |
| [jaenster/d2-clientless](https://github.com/jaenster/d2-clientless) | `1d890a7` | Zig | 1.14d | **None** | Upstream CI is failing |
| [jaenster/d2mac-linux](https://github.com/jaenster/d2mac-linux) | `313fa1c` | Zig | 1.14d Mac client | MIT | Not checked |
| [jaenster/d2bs-wine](https://github.com/jaenster/d2bs-wine) | `3844e60` | Zig | 1.14d client | **None** | Not checked |
| [ThePhrozenKeep/D2MOO](https://github.com/ThePhrozenKeep/D2MOO) | `4c74633` | C++ | **1.10f**, not 1.14d | MIT | Upstream Windows CI is green |

`5andr0/d2-dedicated-server` and `5andr0/redivivus` are forks with no commits of their own. They were 21 and 803 commits behind upstream, and the first lacks two upstream security releases. Use the `jaenster` originals.

PvPGN ([pvpgn/pvpgn-server](https://github.com/pvpgn/pvpgn-server), C++, GPL-2.0) was checked briefly as the historical realm implementation. It is useful for comparing BNCS/MCP behaviour. It has no 1.14d game server.

## 3. Capability comparison

| Question | d2-server (Rust) | d2-dedicated-server, `d2gs` on 1.14d | Redivivus server library |
|---|---|---|---|
| What runs the game | Reimplementation, ported from Redivivus | The original `Game.exe` with an injected DLL | Recovered 1.14d source, compiled natively |
| Headless | Yes, no graphics dependency (run by us) | Yes, but needs a window: Xvfb with Wine | Yes, no X11 or SDL (upstream CI) |
| Concurrent games per process | 1 to 64 slots, one thread each | 7 (engine memory-pool limit) | 7, on one thread |
| Players per game | 8 | 8 | 8 |
| Linux | Yes (run by us) | Through Wine | Yes, x86_64 and arm64 (upstream CI) |
| Windows | Yes (upstream release CI) | DLL is plain Win32; native use is unproven | Built with mingw; joins are never tested on Windows |
| Mode combinations | All, set per game | All, set per game; mixing not documented as tested | All, set per game |
| Character load/save | Classic `.d2s`, compare-and-swap commit through a store protocol | `.d2s` through engine callbacks, Redis first | `.d2s` through a C callback API |
| DClone | Optional `--soj-threshold`; scope is per mode, **not per GSID** | None | None |
| Pandemonium event | Yes | Yes, added by the DLL | Yes, opt-in, added by the project |
| Unmodified retail client proven | TCP/IP play: yes, [run by us](research/phase1-step1-retail-client.md). Realm play: no | *Claimed*; code refers to a bypassed client | No. Scripted client only |
| Licence | AGPL-3.0-or-later | MIT for the DLL; runs the owner's `Game.exe` | MIT text on decompiled code |

Realm-side coverage:

| Area | realmd (Zig) | d2-gateway (Rust) | d2-proto (Rust codecs) |
|---|---|---|---|
| BNCS | About 45 packet ids, real chat | 17 ids; one channel, no chat, whispers or friends | 42 client and 43 server layouts |
| MCP | 15 ids, ladder data | 15 ids, empty ladder, no expansion upgrade | 19 client and 25 server layouts |
| BNFTP | Yes | No | Layout only |
| D2GS | Only the logon packet, in the ingress | None | 103 client and 146 server ids |
| Version and CD-key checks | Accepted without verification | Accepted without verification | Client-side answers |
| Durable store | Redis first, PostgreSQL behind it | One key/value table | Not applicable |

## 4. Licence and reuse position

| Licence situation | Repositories | Consequence |
|---|---|---|
| MIT, original work | d2-dedicated-server (own code), d2mac-linux, casc-reader-rs | May be adapted with the notice kept |
| MIT label on decompilation-derived work | Redivivus, D2MOO, libd2 | The label covers the authors' contribution. It cannot license Blizzard's copyright in the original program. Facts only, unless the owner decides otherwise |
| AGPL-3.0-or-later | d2-server, d2-gateway, d2-proto, d2r-client, d2r-engine | Linking makes our binaries AGPL. Network users of a modified version must be offered its source |
| No licence | bnet-crypt-vm, d2-clientless, d2bs-wine | No permission to copy, modify or redistribute |

Points the owner needs to know:

- **d2-server is itself a port of Redivivus**, so the decompilation question also applies to it. Its AGPL text does not settle that question.
- d2-server depends on `bnet-crypt-vm`, which has no licence and contains an opaque bytecode file. Our build replaces it with `tools/engine/bnet-crypt-vm`, so it is not in what we distribute.
- The author of the AGPL repositories has recorded an intention to move to MIT (2026-12-10). It has not happened. Asking is cheap and could change the reuse options.
- The published `d2-dedicated-server` container images include stripped Blizzard game data. Do not use or redistribute them. Mount the owner's own installation instead.
- Several upstream CI jobs download Blizzard data from a third-party host. Ours must not.

## 5. Can an unmodified 1.14d client connect?

**Unverified, and the references conflict.** `d2-dedicated-server` claims it in its documentation, but its code calls the tested client "bypassed" and offers a `--bypass-checkrev` client patch. `d2-gateway` states that stock sign-in is unverified.

The client's own code explains why (Redivivus, `Source/Bnclient/BnDownload.cpp:187-250` and `Source/D2Hell/D2HellRoot.cpp:104`). At login it downloads an archive named by the server, extracts a library from it, and requires that library to carry a valid Authenticode signature from Blizzard Entertainment, Inc. It then runs the library to compute the version answer.

| Option | Assessment |
|---|---|
| Serve Blizzard's original, genuinely signed version-check archive, supplied by the owner and never committed | **Preferred.** Keeps the client unmodified. Must be tested first |
| Patch the client or its launcher | Breaks the "unmodified client" requirement |
| Sign our own library with a self-made certificate that names Blizzard | **Rejected.** It impersonates another company, and would need clients to trust that certificate |

## 6. Verified facts that shape the design

| Fact | Evidence | Design consequence |
|---|---|---|
| The client always dials TCP **6112** (realm) and TCP **4000** (game) | Redivivus `BnSend.cpp:1616`, `D2Net/Src/Client.cpp:87`; two other sources | Public ports are fixed. Only NAT can remap them. The MCP port is configurable |
| The join reply carries an IPv4 address, a 16-bit token and a 32-bit hash. The client repeats token **and** hash in its first game packet | Redivivus `D2MCPClient/Src/ToMCP.cpp:409-417`, `D2Client/Game/Msg.cpp:199` | Ingress can use a **48-bit random single-use ticket**. Both reference realms use weaker, guessable tokens |
| The client sends a legacy X-SHA-1 hash of the lowercased password, never the password | d2-proto `hash.rs:101`, libd2 `xsha1.zig:95`, Redivivus `BnSend.cpp:105` | Argon2id of the password is impossible for game logins ([ADR 0006](decisions/0006-legacy-credential-storage.md)) |
| Passwords are effectively case-insensitive, at most 12 characters | Redivivus `MainMenus.cpp:5234` | Rate limiting and lockout matter more than usual |
| Character names: 2 to 15 letters with at most one `-` or `_`, not first or last | Redivivus `MainMenus.cpp:5344-5391`; Blizzard's `Patch.txt` confirms the one-separator rule | Engines accept looser names, so the realm must enforce this |
| Game name and password 15, description 31, channel 31, at most 8 players | Redivivus `OOGUtilities.cpp:1849-1851` and others | Enforced by the realm |
| Character flags: hardcore `0x04`, dead `0x08`, expansion `0x20`, ladder `0x40` | Three sources agree | Protocol mapping for Phase 4 |
| The world event applies to **Hell difficulty realm games** and involves super unique monsters | Blizzard `Patch.txt`, 1.10 section | The only primary source found for DClone eligibility |

Character limits come from the client's own edit boxes. Server-side Battle.net rules for account names (minimum length, reserved names, filters) were not found and stay `UNVERIFIED`.

## 7. Verdict per component

| Component | Verdict | Reason |
|---|---|---|
| d2-server, `serve-realm` mode | **Run out of process: lead engine candidate** | Headless on both systems, per-game threads, clean store protocol. Needs a retail-client test and the owner's licence decision |
| d2-dedicated-server `d2gs` DLL | **Run out of process: fidelity reference and fallback engine** | Uses the original game code. Windows operation is unproven |
| Redivivus server library | **Hold** | Technically strong, but the plainest case of running decompiled code |
| d2-dedicated-server `d2ingress` | **Reimplement the idea in Rust** | Sound token-rewriting design; Linux only, and tickets need to be stronger |
| realmd | Reference only | Useful protocol behaviour. Linux only, and its Redis-first saves and session handling conflict with our rules |
| d2-gateway | Test rig only | Quickest way to exercise d2-server |
| d2-proto | Reference only, unless AGPL is accepted | Best Rust codecs available |
| libd2 | Reference for hashes and codecs | MIT code, but not a clean-room work as described |
| D2MOO | Reference only | Targets 1.10f; good structure documentation |
| d2-clientless | External test tool only if licensed | Ask the author to add a licence |
| bnet-crypt-vm, d2r-client, d2r-engine, d2bs-wine | Avoid | D2R-only or unlicensed |

## 8. What was not verified

- No packet capture from the owner's own client exists yet. Every protocol row rests on source code.
- "Two sources agree" is often weak: four of the repositories share one author, and d2-proto cites them.
- Gameplay fidelity of any engine against original 1.14d behaviour.
- Third-party dependency source code.
