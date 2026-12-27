# ADR 0003: Logical Game Server Identity and DClone Scope

Status: Accepted as project requirement; historical behavior details remain subject to verification.

## Decision
Every logical game server has a stable GSID. DClone progression is stored independently per GSID. The public IP is not the event identity.

## Consequences
Worker replacement must preserve GSID event state. SOJ sale events are idempotent. Trigger conditions and eligible-game rules must be verified before implementation.
