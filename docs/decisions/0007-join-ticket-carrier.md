# ADR 0007: Join Ticket Carried in the Token and Hash Fields

Status: **Accepted 2026-12-26 (owner delegated the decision).**

## Context
The architecture requires a random, short-lived, single-use route ticket, carried by the real protocol mechanism. The 1.14d join reply gives the client an IPv4 address, a 16-bit token and a 32-bit game hash. The client copies token and hash into its first game packet (`0x68`), along with the character name and class. There is no other field available.

`d2-dedicated-server` uses only the 16-bit token, from a counter. `d2-gateway` uses the game id as the token and sends a hash of zero. Both can be guessed.

## Decision
- Fill token and hash with 48 random bits. That value is the client-visible ticket, and it keys the route held in memory by the control role.
- Ingress redeems the ticket at the control role, which uses it up atomically and checks the character name and class. Ingress then rewrites both fields to the values the engine expects.
- Tickets expire after a short time. Ingress limits failed attempts per source address.
- Workers accept connections only from ingress.

## Consequences
- 48 bits is enough only together with short expiry and rate limiting.
- The packet is not encrypted, so someone who can observe the player's network could still race the client. The original protocol has the same limit.
- Restarting Sanctuary invalidates pending joins only. Players try again.
