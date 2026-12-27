# Compatibility and Protocol Research Plan

## Target
Unmodified Diablo II 1.14d client. Do not mix D2R assumptions into this specification.

## Research tracks

### Realm protocol
- BNCS connection and authentication handshake.
- MCP connection/session behavior.
- Required packets, opcodes, field encodings and sequencing.
- Account creation/login behavior.
- Character list/create/delete/select behavior.
- Chat, channels, friends/whispers if in scope.
- Game listing, create and join.
- Version checks and client compatibility.

### Game protocol
- D2GS handshake and packet framing.
- Client-to-server and server-to-client packet meanings.
- Join ticket/address flow.
- Game lifecycle and disconnect behavior.
- Character load/save handoff.
- Multiplayer state synchronization.

### Compatibility rules
Research and document exact:
- Account name length and allowed characters.
- Password length/encoding and authentication behavior.
- Character name length and allowed characters.
- Game name and password limits.
- Channel name restrictions.
- Reserved names and bad-word handling.
- Case sensitivity and normalization.
- Classic/Expansion, Ladder/Non-Ladder and Hardcore/Softcore separation.
- Difficulty progression requirements.
- Character deletion and recovery semantics.

### Gameplay events
- SOJ sale event source and DClone progression semantics.
- GSID/server scope and eligible-game behavior.
- Uber/Pandemonium key, portal, mini-boss, organ and reward mechanics.

## Evidence standard
For each rule, record:
- Claim.
- Classification: protocol-required / verified Battle.net / unverified historical / optional realm policy.
- Source URL or repository path.
- Exact source location (file, symbol, packet, test, page).
- Version applicability.
- Confidence: high / medium / low.
- Date reviewed.
- Implementation/test consequence.

Prefer packet captures from the user's own 1.14d client and controlled local experiments, source code with clear version applicability, and multiple independent corroborating references. Community posts can guide investigation but should not alone establish exact server behavior.

## Test fixture policy
Store sanitized protocol fixtures with:
- Capture source and date.
- Client version.
- Direction and connection phase.
- Redaction notes.
- Expected parser result.
Do not commit account credentials, public IPs, personal data
