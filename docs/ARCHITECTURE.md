# Architecture

> Where this document says Redis, read "memory of the control or realm role". Superseded in part by [ADR 0010](decisions/0010-one-installed-program.md) (one installed program, runtime state in memory instead of Redis) and [ADR 0011](decisions/0011-d2-server-engine.md) (d2-server as the engine).

## High-level design

```text
                     Diablo II 1.14d clients
                         |             |
                    Realm TCP      Game TCP
                         |             |
                      Realm         Ingress
                         |             |
                +--------+-------------+--------+
                |           Control plane       |
                | realm core / scheduler / admin|
                | events / worker registry      |
                +--------+-------------+--------+
                         |             |
                    PostgreSQL       Redis
                    durable truth    ephemeral state
                                       |
                                private worker network
                                  |           |
                               Worker A    Worker B
                               Engine      Engine
                               adapter     adapter
```

Start as a modular monolith where that reduces operational overhead. Split processes when isolation, independent scaling, or fault containment justifies it. The logical boundaries must exist even if some components initially share a process.

## Components

### Realm
Owns BNCS/MCP client-facing sessions, account lifecycle, chat/channel state, character selection/creation, game directory and join authorization. Does not simulate gameplay.

### Ingress
Public game connection endpoint. Validates a short-lived, single-use route ticket and proxies the client connection to the assigned private worker/game session. Does not own gameplay rules.

### Control
Admin API, configuration, logical server and worker lifecycle, worker registration, health, capacity, scheduling, metrics and audit.

### Game worker
Hosts one or more game sessions through an engine adapter. Advertises capabilities and capacity. Sends gameplay events and versioned character saves through defined interfaces.

### Events
Consumes durable gameplay events. Owns SOJ event ledger and DClone progression per GSID. Coordinates activation across eligible games. Tracks Uber/Pandemonium event observability, while engine owns gameplay.

### Engine API
Stable engine-neutral contract. It must isolate realm/control plane from the chosen game runtime. Include capability negotiation, game lifecycle, player admission/removal, character load/save, event emission, DClone activation request, health and shutdown.

## Engine strategy is undecided

Investigate at least:
- Native Rust simulation.
- Existing compatible headless runtime supervised by Rust.
- Windows-native runtime.
- Linux-native runtime.
- Wine or another compatibility layer where appropriate.

Compare using a proof of concept:
- 1.14d client compatibility.
- Multiplayer behavior and protocol coverage.
- Headless operation.
- Save/load correctness.
- Determinism and crash recovery.
- Mode isolation and concurrent games.
- DClone and Uber mechanics fidelity.
- Performance/capacity.
- Windows/Linux support.
- Operational complexity, licensing and maintenance.

Do not select an engine because it is written in Rust. The realm, ingress, control, persistence and event services should remain engine-independent.

## Logical game server and worker

A logical game server (`GSID`) is a durable identity for game grouping, event scope and configuration. A worker is a process/host that executes game sessions. A GSID can have one or more workers. Worker replacement must not reset GSID state. A worker can serve only GSIDs and mode capabilities explicitly assigned to it.

## Networking

Initial suggested defaults (verify against actual client/runtime):
- Realm: TCP 6112.
- Game ingress: TCP 4000.
- Workers: private interfaces only.
- PostgreSQL/Redis/internal control endpoints: private only.

The public realm and ingress may share one public IP. Advertised address and bind address are separate configuration fields. Support automatic detection plus manual overrides. Avoid unsafe automatic router configuration. Document port forwarding and CGNAT.

## Game join sequence

1. Client authenticates with realm.
2. Realm lists games compatible with selected character and policy.
3. Client requests a join.
4. Realm checks account status, character ownership, mode compatibility, difficulty progression, password and capacity.
5. Scheduler selects healthy worker assigned to the target GSID and capable of the game's modes.
6. Realm creates a cryptographically random, short-lived, single-use route ticket bound to account, character, game, GSID, worker and expiry.
7. Client connects to ingress and presents the ticket using the actual verified protocol mechanism. Do not invent a packet field.
8. Ingress atomically consumes ticket and proxies traffic to worker.
9. Worker acquires character lease and loads latest committed save.
10. Worker persists checkpoints and clean-leave saves through persistence contract.
11. Crash recovery resumes from last committed save and prevents stale writes.

## Cross-platform design

- Keep domain logic and protocol code platform-neutral.
- Isolate process supervision, signals, service registration, path resolution, file locking and platform-specific networking.
- Use `std::path::PathBuf`, not hard-coded separators.
- Use environment/config paths appropriate to Windows and Linux.
- Test builds on both OSes in CI.
- Record runtime-specific support separately from Rust service support.
