# Project Brief

## Objective
Build a self-hosted, headless private realm for the unmodified Diablo II 1.14d client, reproducing original Battle.net-era realm and gameplay behavior as closely as reliable evidence allows.

## Target users and deployment
The realm owner runs the software on their own Windows or Linux machine. Windows and Linux are both supported deployment targets. The user has a working 1.14d installation on their development PC and server PC for compatibility testing. We shipped with needed game files.

## In scope
- BNCS/MCP-compatible realm functionality for the target client.
- Account authentication and management.
- Channels and chat.
- Character creation, selection, deletion and management.
- Game creation, listing, password protection and joining.
- Classic/Expansion, Ladder/Non-Ladder, Hardcore/Softcore separation.
- Normal/Nightmare/Hell game difficulty.
- One realm and multiple logical game servers behind one public IP.
- Private game workers behind public ingress.
- Persistent characters, saves, inventories and progression.
- Admin web UI, configuration, monitoring, logs and moderation.
- Battle.net-like SOJ/DClone behavior.
- Original expansion Uber/Pandemonium event behavior.
- Configurable and documented compatibility restrictions.
- Windows and Linux deployment and operational documentation.

## Not in initial scope
- Anti-cheat, bot detection or automated bot punishment.
- D2R support.
- Multiple realms or federation.
- Custom balance changes.
- Monetization.
- Kubernetes, Kafka or complex cloud infrastructure.
- Arbitrary restrictions not supported by evidence.

## Fidelity categories
Every rule must be classified as one of:
1. Client/protocol requirement.
2. Verified original Battle.net behavior.
3. Historical behavior not yet verified.
4. Optional policy chosen by this realm administrator.

Do not present category 3 or 4 as category 2. Unknowns must be tracked.
