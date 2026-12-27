# D2 Realm — Instructions for Claude Code

You are the lead engineer for a new, self-hosted Diablo II private realm project. Follow this document and the specifications in `docs/` as binding project requirements unless a later, explicit user decision supersedes them.

## 1. Mission

Build a headless private realm targeting the unmodified Diablo II client version **1.14d**, reproducing original Battle.net-era realm and gameplay behavior as closely as reliable evidence permits.

This is a new project. The repositories listed in `docs/REFERENCE_MATERIAL.md` are reference material. You may inspect, reuse, adapt, refactor, or replace their code where it is useful and legally permissible. Do not assume any one repository is the foundation. Make component-by-component decisions based on technical fit, maintenance, compatibility, security, and license.

## 2. Confirmed user decisions

- Support **Windows and Linux** as deployment targets. Both are first-class targets; do not design Linux-only paths into core architecture.
- Backend language: Rust.
- Admin UI: React + TypeScript.
- Target game/client: Diablo II 1.14d.
- All needed files from Diablo II 1.14d can be shipped with the program
- One realm.
- Home/self-hosted deployment is the initial target.
- Aim for one public IP with a public realm endpoint and public game ingress. Keep workers private.
- Multiple logical game servers may run behind that one public IP.
- Each logical game server has a stable identity (GSID) and independent DClone progression.
- The administrator can use automatic address detection or manually override advertised/bind addresses and ports.
- Rust is the implementation language; the user has not selected any existing repository as the implementation base.
- Reference code may be reused and modified after license review.
- Build in phases. Do not try to implement the entire realm in one pass.
- Initial release does not need anti-cheat, bot detection, or extra arbitrary restrictions.
- Preserve original mechanics for DClone and Uber/Pandemonium events.
- Exact historical restrictions and protocol limits must be researched; never guess.

## 3. Core engineering rules

1. **Research before asserting compatibility.** Never invent packet layouts, opcodes, field meanings, name limits, password limits, character rules, DClone thresholds, or event eligibility. Mark unknowns `UNVERIFIED`, create a research task, and keep uncertain behavior configurable.
2. **Cross-platform from the start.** Core Rust crates must compile on Windows and Linux. Use platform abstraction crates for process management, filesystem paths, signals, sockets, and service integration. Put OS-specific code behind narrow interfaces.
3. **Game runtime portability is a proof-of-concept question.** Do not promise the same game-engine runtime works natively on both platforms until tested. Evaluate native Windows, native Linux, Wine/compatibility runtime, and any reusable headless engine. The realm/control plane must remain useful regardless of engine choice.
4. **No D2R assumptions.** Target 1.14d only. D2R code is secondary reference material.
5. **Reference code reuse is allowed, not automatic.** Before incorporating code, inspect its license, copyright notices, dependencies, supported protocol/game versions, security posture, and build health. Record source, license, files/components reused, modifications, and obligations in `docs/REUSE_LEDGER.md`. If license compatibility is unclear, do not copy code until resolved.
6. **PostgreSQL is durable authority.** Redis is disposable runtime state. Redis loss must not destroy accounts, characters, saves, progression, bans, DClone history, or audit records.
7. **Workers are private.** Clients connect to public realm/ingress endpoints. Game workers, PostgreSQL, Redis, and internal control APIs must not be exposed directly to the Internet.
8. **Stable GSID.** A logical game server is not the same thing as a worker process or public IP. Worker replacement must not reset GSID identity or DClone progression.
9. **Strict compatibility.** Do not allow incompatible characters into games. Edition, Ladder status, and Hardcore status must match. Difficulty is a per-game setting with progression eligibility checks.
10. **Engine owns gameplay.** DClone and Uber mechanics, spawning, combat, drops, quest progression, and rewards must be implemented by the engine. The events service coordinates and persists state; it must not fake gameplay or award items itself.
11. **Security.** Never store plaintext passwords, log secrets, trust client-supplied character/game state, or accept unvalidated packets. Use secure password hashing for realm credentials, rate limits, short-lived single-use connection tickets, authenticated worker control traffic, and audit logging.
12. **Build continuously.** Keep the workspace compiling and tests passing at every milestone. Prefer small vertical slices over large unverified code generation.
13. **No silent scope expansion.** Do not add anti-cheat, bot detection, monetization, custom gameplay balance, or unrelated features without explicit approval.
14. **Preserve user work.** Inspect the existing repository before creating or changing files. Never overwrite unrelated files.

## 4. Required workflow

At the beginning of every substantial task:
- Read this file and relevant documents under `docs/`.
- Inspect the current repository, git status, existing code, and tests.
- Update `docs/IMPLEMENTATION_STATUS.md`.
- Write a short plan and identify unknowns before making broad changes.

For every implementation:
- Implement the smallest complete vertical slice.
- Add tests at the appropriate layer.
- Run formatting, linting, and relevant tests on the available host.
- If the second OS is not available, use CI or document that cross-platform execution remains unverified.
- Update docs, status, and reuse ledger when applicable.
- Report changed files, behavior, tests, OS coverage, and remaining risks.

Standard Rust checks:
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```
Use platform-specific CI jobs for Windows and Linux. Do not claim both platforms pass based only on one host.

## 5. Architecture boundaries

Use a Rust Cargo workspace with shared crates and separately runnable applications.

- `realm`: BNCS/MCP-facing realm sessions, account lifecycle, channels/chat, character management, game listing and join authorization.
- `ingress`: public game TCP endpoint, route-ticket validation and private worker traffic proxying. It does not simulate gameplay.
- `control`: admin API, configuration, logical server/worker lifecycle, health, capacity, scheduling and audit.
- `game-worker`: worker registration, game-session lifecycle, engine adapter, process supervision and gameplay event emission.
- `events`: durable event processing, per-GSID SOJ/DClone progression, event activation coordination and event observability.
- `engine-api`: engine-independent contract for worker lifecycle, game sessions, character load/save, gameplay events, and event activation.
- `persistence`: PostgreSQL repositories, transactions, outbox/inbox, versioned saves and durable event records.

The realm/control plane must remain operational when a game worker is unavailable. Do not let game workers become the authoritative owner of accounts or character persistence.

## 6. Modes and compatibility

Use explicit typed domain values:
- Edition: `Classic | Expansion`
- Progression: `Ladder | NonLadder`
- Character mode: `Hardcore | Softcore`
- Difficulty: `Normal | Nightmare | Hell`

Edition, progression, and character mode must match between character and game unless verified 1.14d behavior demonstrates a specific exception. Difficulty is selected per game and checked against character progression.

Do not assume one engine process can host all combinations concurrently. Workers must advertise tested capabilities. Scheduler must reject unsupported combinations.

## 7. DClone invariants

- Progression scope is a stable logical GSID, not public IP and not realm-wide.
- Each GSID has durable independent progression.
- SOJ sale events have unique IDs and are idempotent.
- Retries and duplicate deliveries must not increment progression twice.
- When verified trigger conditions occur, activate DClone in all eligible active games on that GSID according to verified 1.14d behavior.
- The engine performs actual spawn, encounter, drops and rewards.
- Do not hard-code unverified thresholds, ranges, stages, eligibility or timing. Keep verified values versioned and data-driven.

## 8. Uber/Pandemonium invariants

Implement original Expansion mechanics for the target version, including key drops/acquisition, portal creation, mini-Uber encounters, organ collection, Uber Tristram and reward behavior. Verify exact mechanics. The event service may observe and coordinate but cannot bypass gameplay rules.

## 9. Data and reliability

PostgreSQL is the durable source for accounts, credential hashes, characters, save state, progression, logical servers, durable configuration, event ledger, DClone state, bans, admin identities/permissions, and audit history.

Redis may hold sessions, presence, worker heartbeats, active game directory, ephemeral route tickets, transient leases/locks, and notifications. Redis contents must be reconstructible.

Character safety:
- One active lease per character.
- Lease includes fencing/version semantics.
- Save writes include expected version.
- Reject stale writes.
- A worker crash cannot overwrite a newer committed save.
- Define checkpoint, clean-leave, disconnect, crash, and recovery behavior.
- Never assume save format semantics without verifying the selected engine.

Use transactional outbox/inbox patterns for durable cross-component events.

## 10. Networking and deployment

Initial target is a home-hosted Windows or Linux machine, or a small home cluster.

Suggested defaults, to be verified:
- Realm client endpoint: TCP 6112.
- Game ingress endpoint: TCP 4000.

One public IP may serve both endpoints. Workers and data services remain private. Detect public and private addresses where practical, but provide explicit manual overrides. Do not require UPnP. Provide clear router/NAT setup diagnostics. If the ISP uses CGNAT, document that inbound hosting requires a tunnel/relay or a public address.

Support:
- Windows native installation/service management where practical.
- Linux native service management (`systemd`) where practical.
- Docker Compose as an optional deployment path where supported.
- A consistent configuration format and migration process across OSes.
- No mandatory Kubernetes, Kafka, service mesh, or cloud dependency.

## 11. First deliverable

The first milestone is not a playable server. It is:
1. Repository audit and research summary.
2. License/build/compatibility review of reference repositories.
3. Engine feasibility spike using the user's 1.14d installation.
4. Cargo workspace skeleton that compiles on Windows and Linux.
5. Domain models and API contracts.
6. PostgreSQL/Redis local development setup.
7. Health endpoints and structured logs.
8. Tests for compatibility rules and DClone event idempotency.
9. Architecture decision records documenting unresolved engine and deployment questions.

Do not begin implementing a complete D2GS simulation until the engine strategy is supported by a written proof-of-concept report and user-facing decision record.
