# Admin UI and Moderation Requirements

## Admin interface
React + TypeScript. Responsive desktop-first dashboard. The admin API has no login and answers only on this computer (`docs/ADMIN_API.md`). Use WebSocket or server-sent events for live updates where useful.

Sections:
- Overview: realm health, worker health, active games/players, resource use and alerts.
- Logical Servers: GSID management, status, event scope, assigned workers and capabilities.
- Workers: OS, runtime/engine version, health, capacity, logs and lifecycle.
- Games: active game list, mode, difficulty, player count and GSID.
- Accounts: lookup, status and account actions.
- Characters: lookup, ownership, mode, progression and save metadata.
- Moderation: bans, kicks, history and reasons.
- DClone: per-GSID progression, event history and current activation status.
- Uber/Pandemonium: event observability; no admin gameplay bypass.
- Configuration: public/private addresses, ports, limits and compatibility policy.
- Logs and audit: searchable structured logs and immutable admin action history.
- System: database, backups, version and diagnostics.

## Moderation actions
Keep separate:
- Kick character/session.
- Kick all sessions for account.
- Ban character.
- Ban account.
- IP ban (only if justified and with privacy controls).
- Temporary/permanent ban.
- Unban.

Every privileged action records actor (the program, or the player for their own password change), target, action, reason, timestamp, expiry and relevant request metadata. Do not expose password hashes or secrets in admin screens. Kicks should not require a server restart.

## Access
There are no administrator accounts, roles or passwords (owner's decision). Whoever can use the computer that runs Sanctuary can manage it, so the admin address must be a loopback address. Players keep their game accounts and passwords.
