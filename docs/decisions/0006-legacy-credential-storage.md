# ADR 0006: Storing Legacy Client Credentials

Status: Accepted 2026-12-26 (owner delegated the decision)

## Context
`CLAUDE.md` requires secure password hashing, and `PERSISTENCE_AND_RECOVERY.md` names Argon2id. The 1.14d client makes that impossible for game logins:

- It never sends the password. It sends `H1 = X-SHA-1(lowercase(password))` once, when the account is created.
- At login it sends `X-SHA-1(client_token, server_token, H1)`.
- To check a login, the server needs `H1` itself. A one-way hash of `H1` cannot verify it.

`H1` is therefore password-equivalent: whoever reads it can log in to this realm. X-SHA-1 is also fast, and client passwords are at most 12 case-insensitive characters, so `H1` is easy to reverse.

## Decision
1. Store `H1` encrypted with an authenticated cipher (AES-256-GCM or XChaCha20-Poly1305). The key is supplied from outside the database, and each record is bound to its account id. A stolen database backup alone then reveals nothing.
2. Record the scheme with each credential (`accounts.credential_scheme`), so it can change without a schema change.
3. Never log `H1`, login proofs or tokens. Keep them out of `Debug` output.
4. Rate-limit logins and account creation per account and per address. (Update 2026-12-27: the per-address limit on account creation was removed.)
5. There are no administrator accounts ([ADR 0012](0012-no-administrator-login.md)), so nothing else needs a password.
6. Tell players to use a password they use nowhere else.

## Consequences
- This is the narrow exception that `PERSISTENCE_AND_RECOVERY.md` allows only through an explicit security ADR.
- Losing the key means every game password must be reset, so the key needs its own backup procedure.
- Someone who controls both the database and the realm host can read `H1`. The protocol does not allow better.

## Implementation
`crates/credentials`: scheme `xsha1-xchacha20poly1305-v1`, XChaCha20-Poly1305 with a random nonce and the account id as associated data. The key is 32 random bytes in a file, created at first start and never overwritten.

On Unix the key file is owner-only. **On Windows it inherits the folder's permissions**, so whoever installs or runs the realm must restrict it: `icacls <file> /inheritance:r /grant:r "<account>:F"`.
