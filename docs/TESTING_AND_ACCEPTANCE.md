# Testing and Acceptance

## Continuous integration
Run Windows and Linux CI jobs. Test Rust services on both. Add integration tests with PostgreSQL. Record runtime/game-engine platform support separately.

Required checks:
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```
Add frontend lint/typecheck/test/build checks.

## Test layers
- Unit: domain rules, compatibility, validation, event progression.
- Protocol: parsers/serializers and sanitized 1.14d fixtures.
- Integration: realm, database, scheduler, ingress and worker contracts.
- Failure: restart of the program, worker crash, duplicate event, stale save, expired ticket.
- Compatibility: real 1.14d client smoke tests with user-supplied game installation.
- Cross-platform: Windows and Linux build/run checks.
- Security: malformed packets, replayed tickets, brute-force throttling, privilege checks, secret redaction.

## Acceptance gates
1. Workspace builds on Windows and Linux.
2. Realm protocol behavior is supported by fixtures and actual 1.14d client tests.
3. Character/game compatibility matrix is enforced.
4. Character saves survive worker restart without stale overwrite.
5. Duplicate SOJ events do not double-count.
6. DClone progression is isolated per GSID and survives restart.
7. Ingress routes clients to private workers without exposing worker ports.
8. Admin actions are permission-checked and audited.
9. Backup/restore procedure is tested.
10. Any unverified behavior is clearly documented and not falsely advertised as Battle.net fidelity.
