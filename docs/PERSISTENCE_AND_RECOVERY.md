# Persistence and Recovery

## Data ownership

PostgreSQL is the durable source of truth for:
- Accounts and password hashes.
- Characters and save data.
- Inventories and progression (whether embedded in save blobs or normalized).
- Logical game servers and durable configuration.
- DClone state and event inbox/outbox.
- Bans, audit records and the player history.
- Character leases ([ADR 0008](decisions/0008-character-lease-authority.md)).

The PostgreSQL that Sanctuary runs has two roles. The superuser `sanctuary` only creates, renames and watches databases, from the database `postgres`; the realm's database belongs to `sanctuary_realm`, which has no special rights and does all the work in it, backup and restore included, so that SQL from a made-up backup cannot run programs on the computer.

Memory holds what is runtime-only ([ADR 0010](decisions/0010-one-installed-program.md) replaced Redis):
- Sessions and presence.
- Worker heartbeats.
- Active game directory.
- Ephemeral route tickets.
- Notifications/pub-sub.

All of it must be reconstructible. Never make memory the only copy of durable state.

## Character safety
- Only one active worker may own a character at a time.
- Lease acquisition/renewal must use expiry and fencing/version semantics.
- Every save includes the expected previous version.
- Reject stale writes and stale fencing tokens.
- A worker crash must never permit an old save to overwrite a newer committed save.
- Define periodic checkpoint, clean leave, disconnect, crash and shutdown semantics.
- Test crash/restart and concurrent-login scenarios.
- Do not invent the game save format. Research and validate the selected engine's actual format.

## Event durability
Use transactional outbox/inbox:
1. Record event with globally unique ID.
2. Persist receipt and processing state.
3. Apply progression update transactionally.
4. Enforce uniqueness to make retries idempotent.
5. Publish activation only after commit.
6. Allow consumers to safely retry.

## Credentials
Use Argon2id or a currently recommended password hashing scheme for realm credentials. If legacy client authentication requires a protocol-specific proof, isolate it and document the compatibility/security tradeoff. Never store plaintext or reversible credentials unless a verified protocol requirement makes a narrowly scoped exception unavoidable; such an exception requires an explicit security ADR. Never log credentials, proofs, tickets or session secrets.
