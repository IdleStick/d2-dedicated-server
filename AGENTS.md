# Sanctuary: notes for coding agents

Read [CLAUDE.md](CLAUDE.md) first. Its rules apply to every agent, whatever its name. Later decisions of the owner win over it and are listed in [docs/OPEN_QUESTIONS_AND_RISKS.md](docs/OPEN_QUESTIONS_AND_RISKS.md#1-owner-decisions) and [docs/decisions/](docs/decisions/): for example, there is no Redis and no Docker in the product.

## Where to look

| Question | File |
|---|---|
| What works, what was tested, what was not | [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md) |
| How to build, test, package and release | [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) |
| How the parts fit together | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/decisions/](docs/decisions/) |
| What the 1.14d client sends and expects, with sources | [docs/research/protocol.md](docs/research/protocol.md) |
| The API of the admin pages | [docs/ADMIN_API.md](docs/ADMIN_API.md) |
| Whose code is used, under which licence | [docs/REUSE_LEDGER.md](docs/REUSE_LEDGER.md) |

## Checks before a change is done

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
python tools/live_tests.py
cd apps/admin-ui && npm run lint && npm run typecheck && npm test && npm run build
```

## Easy to get wrong

- **A real Sanctuary may be installed on this computer** (Windows service `Sanctuary`, TCP 6112, 4000 and 8110, data in `C:\ProgramData\Sanctuary`). Development servers use other ports and their own `--state-dir`, and are stopped by process id, never by name.
- **Migrations that an installation has run are frozen.** That is 0001 to 0005 since 0.3.0, and each later one from the release that brings it. Changes are new, forward-only migrations.
- **The engine `d2-server` is AGPL** and stays a separate process. Our changes to it live in `tools/engine/d2-server.patch` and are marked there; `python tools/build_engine.py` applies them.
- **Facts about the client come from its own code** (Redivivus, see [docs/REFERENCE_MATERIAL.md](docs/REFERENCE_MATERIAL.md)), never from a guess. What has no source is marked `UNVERIFIED`.
- The admin pages have no password. They answer on loopback only, check `Host` and `Origin`, and take changes only with the header `X-Sanctuary: 1`.
- `cargo` test builds grow to tens of GB in `target/debug`: `cargo clean --profile dev` clears them.
