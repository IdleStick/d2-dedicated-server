# Cross-Platform and Deployment

## Platform commitment
Windows and Linux are first-class targets for the Rust realm, ingress, control and event services. The game engine/runtime may have different support levels; report that separately and do not imply parity before tests pass.

## Windows
Investigate:
- Native executable/service installation.
- Windows Service integration or documented foreground process mode.
- Firewall rule guidance.
- Configuration and data directories.
- Process supervision and graceful shutdown.
- File locking and permissions.
- Optional Docker Desktop deployment where supported.

## Linux
Investigate:
- Native binary installation.
- `systemd` unit files.
- Firewall and port-forwarding guidance.
- Configuration and data directories.
- Process supervision and graceful shutdown.
- File permissions and service user.
- Docker Compose deployment.

## Docker
> There is no Docker deployment: the owner chose one installed program ([ADR 0010](decisions/0010-one-installed-program.md)). The text below is the original specification.

Docker Compose is an optional deployment route, not a mandatory prerequisite. Keep game runtime integration flexible because a container may not be the best way to run every 1.14d runtime. Never expose PostgreSQL, Redis or worker ports publicly.

## Address configuration
Separate:
- Public advertised realm address.
- Public advertised ingress address.
- Local bind address.
- Private worker address.
- Realm and ingress ports.

Support auto-detection with manual override. Show detected values and warnings in the admin UI. Do not assume UPnP. Document manual router forwarding. If CGNAT prevents inbound connections, explain tunnel/relay or public IP options.

## Backups and upgrades
Provide:
- Database backup and restore instructions.
- Character data backup.
- Configuration backup.
- Schema migrations with rollback/forward strategy.
- Versioned worker/engine compatibility.
- Safe upgrade and maintenance mode.
