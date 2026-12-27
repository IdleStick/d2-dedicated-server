# Implementation Roadmap

Claude Code must work in these phases and keep the project buildable.

## Phase 0 — Repository and reference audit
- Inspect user-provided repositories and related code.
- Record license, language, target version, build status, architecture, protocol coverage, known gaps and reuse candidates.
- Create `REUSE_LEDGER.md`.
- Do not copy code before license review.
- Research protocol and game runtime options.
- Use the user's 1.14d installation for getting and committing game assets

Deliverable: audit report, research backlog and engine feasibility plan.

## Phase 1 — Engine feasibility spike
Build the smallest possible end-to-end test for candidate engine approaches:
- Start/stop headless game runtime.
- Connect a 1.14d client if possible.
- Create/join a game.
- Verify character load/save.
- Verify worker process lifecycle.
- Evaluate Windows and Linux.
Document what works, what fails and the remaining unknowns.

Deliverable: `docs/ENGINE_FEASIBILITY.md` and an ADR. Do not lock architecture prematurely.

## Phase 2 — Workspace and platform foundation
- Cargo workspace and app/crate skeleton.
- Configuration model and OS path abstraction.
- Structured logging and health endpoints.
- PostgreSQL migrations and Redis local development.
- Windows/Linux CI.
- Docker Compose optional local dependencies.

Deliverable: compiling cross-platform skeleton.

## Phase 3 — Domain, persistence and contracts
- Typed IDs and mode enums.
- Compatibility policy module.
- Character lease and versioned save API.
- Worker registration and capability model.
- Engine API contracts.
- Durable event inbox/outbox.

Deliverable: unit/integration tests for invariants.

## Phase 4 — Realm protocol
- Implement BNCS/MCP behavior using verified protocol research.
- Account and character lifecycle.
- Channels/chat and game directory.
- Real-client compatibility tests.

Deliverable: client can authenticate and use realm functions covered by scope.

## Phase 5 — Game runtime and ingress
- Implement selected engine adapter.
- Worker lifecycle and health.
- Public ingress route-ticket flow.
- Game create/list/join path.
- Private worker networking.
- Save/recovery integration.

Deliverable: real 1.14d client can join a game and safely persist character state.

## Phase 6 — Logical server fleet and modes
- Multiple GSIDs.
- Worker scheduling and capability constraints.
- Mode separation and difficulty eligibility.
- Capacity and failure handling.

Deliverable: multiple logical servers behind one public IP with correct compatibility.

## Phase 7 — Events
- SOJ sale event emission.
- Idempotent durable processing.
- Independent DClone state per GSID.
- Engine activation and multi-game behavior.
- Uber/Pandemonium mechanics verification and observability.

Deliverable: event behavior validated against 1.14d mechanics.

## Phase 8 — Admin, moderation and operations
- Admin API/UI.
- Server/worker/game dashboards.
- Accounts/characters/moderation.
- DClone and Uber status.
- Audit logs, backups and configuration.
- Windows/Linux installation and upgrade documentation.

Deliverable: manageable home-hosted realm.

## Phase 9 — Hardening and release
- Load and soak tests.
- Security review.
- Failure/recovery drills.
- Cross-platform release packaging.
- User documentation and troubleshooting.
- Explicit known limitations.

Deliverable: versioned release candidate.
