# Phase 1, steps 2 and 3: retail client on Sanctuary

Run on 2026-12-26, 1:45 to 2:35 PM PST, on Windows 11. Two unmodified 1.14d clients in containers (same setup as [step 1](phase1-step1-retail-client.md#setup)) played on `sanctuary-server` through its realm and game ports.

## Result

**The whole path works with the unmodified client:** version check, account, login, characters, chat, game list, games with one and two players, saving, and coming back after a server crash.

| Checked with the real client | Result |
|---|---|
| Version check with the owner's `CheckRevision.mpq`, strict comparison | Pass |
| Account creation, login, wrong password | Pass; the client shows its own messages |
| New characters: Expansion, Classic, ladder | Pass |
| Classic character converted to Expansion, then played | Pass |
| Lobby, message of the day, chat channel | Pass |
| Create, list and join games; second player joins from the list | Pass |
| Game with a password: wrong and right password | Pass: "Game name and password don't match", then joined |
| Expansion character joins a Classic game | Refused with the client's own explanation |
| Two players in a game: see each other, chat, party | Pass |
| Save and exit, rejoin | Pass: same character, next save version |
| Idle in a game for more than 5 minutes | Still connected |
| Kick and ban while playing | Disconnected within seconds; the character was saved first; the other player went on |
| Login to a banned account; ban lifted; password set by the owner | "This account is closed."; old password refused, new one accepted |
| Orderly stop during a game | Character saved, engine and database ended, 2 seconds in all |
| Server process killed during a game | Engine ended too; after the restart the lease ran out by itself and the last save was played |

## Faults found and fixed

| What the player saw | Cause | Fix |
|---|---|---|
| "You were disconnected" when creating an account | The client asks for `tos-unicode_USA.txt` and gives up without it | Sanctuary serves its own terms text ([terms.txt](../../apps/realm/src/terms.txt)) unless the owner supplies one |
| "Please Wait" for ever after creating a game | The client waits while the reply holds token 0 with result 0 (Redivivus, `D2Multi/OOGUtilities.cpp`, `PollMCPJoinD2GSPump`) | The reply carries a token that is not 0 |
| Join refused by the engine | Bytes after the character name's terminating zero are leftover memory, and the engine compares the whole field | The ingress clears them |
| Join refused by the engine, second cause | The client sends `0xED5DCC50` as its product constant; the engine's realm mode expects `0xED5FCC50` | The ingress replaces the constant |

The last two are faults of d2-server's realm mode. They have not been reported upstream.

## Known behaviour that is not a fault of the server

- **"Server Down" once on a fresh installation.** After creating an account, a client that has never played on a realm goes straight to character creation without choosing one. It shows "Server Down" and has sent nothing to the realm. OK leads to the character screen, where creating the character works. Setting `Preferred Realm` in the registry beforehand does not avoid it. The pages explain it to the owner.
- The client asks for `bnserver-D2DV.ini`; not having it does no harm.
- The client itself says that inactive accounts and characters expire. Sanctuary deletes neither.
- A game ends as soon as its last player leaves.

## Memory

Private bytes of the engine process on Windows, players in the first town:

| State | Memory |
|---|---|
| No game | 91 MB |
| One game, one or two players | 158 MB |
| Two games | 230 MB |

So a game takes about 70 MB. The rest of Sanctuary took about 22 MB, and PostgreSQL 45 to 84 MB. After a game ends, the engine keeps part of its memory for the next one.

## Not covered

- Hardcore characters, Nightmare, and the classes other than Sorceress, Barbarian and Paladin.
- Trading between players, areas beyond the first town on Sanctuary, and long play.
- More than two clients at once.
- A client that runs directly on Windows, and a player who connects over the Internet.
- Linux as the server.

## Repeating the test

```
rig.sh build
rig.sh up "D:/Diablo II" "<existing output folder>"     # relays to Sanctuary on 16112 and 14000
rig.sh second "<another folder>"                        # a second client
rig.sh drive shot menu                                  # PLAYER=2 rig.sh drive ... for the second one
rig.sh down
```

Sanctuary must advertise the relay's address (`RELAY_IP` in [rig.sh](../../tools/retail-client-rig/rig.sh)) for the realm and for games.
