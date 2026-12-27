# ADR 0002: Durable and Ephemeral Storage Boundaries

Status: Accepted. Redis replaced by memory in ADR 0010.

## Decision
PostgreSQL is the durable source of truth. Runtime state is ephemeral and must never be the only copy of anything that matters after a restart.

## Consequences
Account, character, save, progression, GSID, DClone, ban and audit records must survive the loss of all runtime state. Use transactions, unique event IDs, inbox/outbox patterns and versioned character saves.
