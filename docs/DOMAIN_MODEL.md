# Domain Model

## Typed dimensions

Use explicit enums:
```rust
enum Edition { Classic, Expansion }
enum Progression { Ladder, NonLadder }
enum CharacterMode { Hardcore, Softcore }
enum Difficulty { Normal, Nightmare, Hell }
```
Use newtypes for `AccountId`, `CharacterId`, `GameId`, `WorkerId`, `Gsid`, `EventId`, and `RouteTicketId`. Avoid free-form strings for domain identity.

## Main entities
- `Account`: unique realm account identity, password hash, status and timestamps.
- `Character`: account-owned character, class, level, edition, progression, mode, progression state, save version and save payload.
- `LogicalGameServer`: stable GSID, enabled state, event configuration and worker assignment policy.
- `Worker`: process identity, OS, engine implementation/version, supported client version, advertised capabilities, health, capacity and heartbeat.
- `Game`: name, password verifier/secret policy, GSID, worker/session assignment, edition, progression, character mode, difficulty, capacity and lifecycle.
- `RealmSession`: authenticated client session.
- `CharacterLease`: exclusive active ownership, expiry and fencing token.
- `RouteTicket`: short-lived, single-use ingress authorization.
- `GameEvent`: durable event envelope with unique ID and source identity.
- `DCloneProgress`: per-GSID progression, event counter/state and deduplication.
- `Ban`: target type, scope, expiry and reason.
- `PlayerEvent` (table `player_events`): what a player did, when and from which address. Deleted after `realm.player_history_days`; never holds a password, hash or proof. A refused login of an unknown account keeps no name.
- `AdminAuditEntry`: immutable record of a privileged action, its target and reason. There are no administrator identities: the actor is the program, or the player for their own password change.

## Compatibility rules

Character and game must match edition, progression and Hardcore/Softcore mode, unless verified 1.14d behavior proves a documented exception. Difficulty is a game setting and requires progression eligibility validation.

Worker capability declarations must be explicit and tested. The scheduler must never assign a game to a worker that does not advertise support for the exact combination.

## Naming and content restrictions

Account, password, character, game and channel length/character-set rules must be researched for the 1.14d client and original Battle.net behavior. Keep protocol constraints, verified historical restrictions and optional realm policy separate.

Bad-word filtering must be configurable and auditable. Do not claim a list is the original Battle.net list unless supported by evidence.
