# ADR 0008: PostgreSQL Holds Character Leases

Status: Accepted (follows the Phase 0 goal, which lists character leases in the PostgreSQL schema)

## Context
`PERSISTENCE_AND_RECOVERY.md` lists "transient leases/locks" under Redis, and also requires that a stale worker can never overwrite a newer save. If the fencing token lived only in Redis, losing Redis would reset it, and an old worker could then pass the check. `d2-dedicated-server` has this problem: a missing version key accepts any save.

## Decision
- The character lease and its fencing token live in PostgreSQL. The token only ever increases, because lease rows are never deleted.
- A save commits in one transaction that checks the fencing token and the expected version.
- Lease expiry uses the database clock, not worker clocks.
- An expired lease that nobody else has taken may still save. Nothing newer exists, and refusing would lose the player's progress.

## Consequences
Lease renewal writes to PostgreSQL. At home-realm scale this load is negligible.
