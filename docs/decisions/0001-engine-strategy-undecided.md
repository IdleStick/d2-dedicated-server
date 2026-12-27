# ADR 0001: Keep Game Engine Strategy Undecided

Status: Superseded by ADR 0011

## Context
The game simulation/runtime is the highest-risk part of the project. A native Rust engine offers control but requires substantial implementation of world simulation, maps, collision, monsters, combat, skills, items, quests, saves and multiplayer protocol behavior. An existing headless runtime may reduce time but can introduce platform, licensing and maintenance constraints.

## Decision
Keep the realm, ingress, control plane, persistence and events independent of the engine. Define an engine adapter API and perform a proof-of-concept comparison before selecting the runtime.

## Consequences
- Do not build engine-specific assumptions into realm domain models.
- Worker capability negotiation must identify engine/version.
- Document platform-specific runtime support separately.
- Record final selection in a superseding ADR after testing.
