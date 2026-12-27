# ADR 0010: Sanctuary Is One Installed Program

Status: Accepted 2026-12-26 (owner's request: no Docker, "just a program that gets installed")

## Context
Phase 0 planned five programs, Redis, and Docker Compose for the data services. That is a lot to install and run on a home PC. Redis has no upstream Windows build: its own documentation points Windows users to [Memurai](https://redis.io/docs/latest/operate/oss_and_stack/install/archive/install-redis/install-redis-on-windows/), a partner product. PostgreSQL's Windows archive is [offered for inclusion in other installers](https://www.postgresql.org/download/windows/).

## Decision
- One executable, `sanctuary-server`, runs every role in one process. `--only <role>` runs a single role, for a small cluster.
- **One visible window.** The server (`sanctuary-server`), PostgreSQL and the engine run hidden, without console windows. The app `Sanctuary` opens one window with the admin pages. Closing it leaves the realm running unless the person at that PC chose that it stops Sanctuary or hides to the notification area; stopping is also a button on the pages. On Windows an installation runs the server as a service, on Linux as a systemd unit.
- The roles stay separate crates and talk only through `realm-internal-api`, so the boundaries in `ARCHITECTURE.md` remain.
- Sanctuary carries PostgreSQL 19, creates its cluster at first start, and starts and stops it. An owner who has a PostgreSQL server can configure its URL instead.
- **No Redis.** Everything it would hold is short-lived. Tickets and the list of running games live in the control role, sessions and chat in the realm role. After a restart, workers report their games again and players log in again.
- The game engine is a separate executable that Sanctuary starts as a child process (ADR 0001).
- Docker is not needed to install, run, develop or test Sanctuary. Only the rig that runs the retail client away from the owner's desktop uses it.

## Consequences
- An installation is one folder: the server, the window app, PostgreSQL, the engine, and the admin pages.
- Restarting Sanctuary ends sessions, unused tickets and running games. Characters keep their last committed save.
- Sanctuary is responsible for PostgreSQL updates. Moving to another major version needs a data upgrade step, which does not exist yet.
- Redis can return behind the control role if one machine is ever too small.
