# ADR 0009: How Workers Reach Persistence

Status: **Accepted 2026-12-26: option 1 (owner delegated the decision).**

## Context
The architecture says a worker acquires the lease and saves "through the persistence contract". It does not say whether a worker connects to PostgreSQL or goes through another service. Workers run the least trusted code in the system: an engine that parses packets from the Internet.

## Options
1. **Workers have no database credentials.** They send saves and events to an authenticated internal endpoint, which applies the checks. A compromised worker can then affect only characters it holds leases for.
2. Workers connect to PostgreSQL directly. This is simpler, but one compromised worker can read or change every account.

## Decision
Option 1. `apps/game-worker` has no database dependency. It answers the engine's store commands itself and sends every save to the control role, which commits it before the engine is told it succeeded.
