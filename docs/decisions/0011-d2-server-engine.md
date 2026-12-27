# ADR 0011: Use d2-server as a Separate Engine Process

Status: Accepted 2026-12-26 (the owner delegated the open decisions D1 and D2). Supersedes ADR 0001.

## Context
Phase 1 step 1 showed the owner's unmodified 1.14d client playing on [d2-server](https://github.com/5andr0/d2-server): joining, moving, fighting, trading and saving ([record](../research/phase1-step1-retail-client.md)). It is a native Rust server for Windows and Linux, and its realm mode lets another program own characters and saves.

## Decision
- The engine is d2-server at a pinned commit, built by `tools/build_engine.py`.
- It is AGPL-3.0. Sanctuary starts it as a separate program and talks to it over a local socket. We link nothing from it and copy nothing from it into Sanctuary. Changes to the engine are patches in `tools/engine`, under its licence; `SOURCE.md` beside the built engine states them.
- Anyone who distributes an installation that contains the engine must also offer its source and licence, as the AGPL requires.
- Everything outside `apps/game-worker` stays independent of the engine.

## Consequences
- d2-server is a reimplementation based on decompiled code. How closely it matches the original game is not fully verified (R12).
- A new engine version can change the store protocol. The worker recognises the engine's scripts by hash and refuses unknown ones.
