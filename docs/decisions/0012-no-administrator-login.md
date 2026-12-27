# ADR 0012: No administrator login

Status: Accepted 2026-12-26 (owner's request: "i dont think we need a login/password for admin or the program")

## Context
The specification asks for administrator accounts, roles and permissions, for a realm with several people running it. Sanctuary is one program on one person's computer, and its window shows the admin pages.

## Decision
- No administrator accounts, setup screen, login or roles. Whoever can use the computer can manage the realm.
- The pages and their API answer only on a loopback address. Another address in `[admin] bind` is a configuration error.
- Web pages from elsewhere must not be able to use the API through the owner's browser. So `Host` must name this computer, a foreign `Origin` is refused, and every change needs the header `X-Sanctuary: 1`.
- The audit log records what was changed, when and why. It cannot say who did it.

## Consequences
- Other people with an account on the same computer can manage the realm too.
- The realm cannot be managed from another computer. Remote desktop or an SSH tunnel to the loopback port still works.
- Managing it over the network later would need accounts again. The migration would add tables, not change existing ones.
