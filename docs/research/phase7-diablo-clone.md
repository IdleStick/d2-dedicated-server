# Diablo Clone with the real client

Run on 2026-12-26 on Windows 11, with two unmodified 1.14d clients, d2-server `42cb37c` and a threshold of 3 sales chosen for the test. The original threshold is not known ([R7](../OPEN_QUESTIONS_AND_RISKS.md#3-research-backlog)).

The two test characters were prepared outside the game: a tool put Stones of Jordan into copies of their saves, set level 90 and unlocked Hell. No such tool is part of Sanctuary.

| Checked | Result |
|---|---|
| Selling a Stone to a merchant counts once | Yes. The seller's save is committed in the same step, and the sold ring is gone from it |
| All games of the server hear of it | Yes, "1 Stones of Jordan Sold to Merchants" in the original client's own words |
| The count survives a clean stop and start | Yes: 1 before, 1 after, and the next sale made it 2 |
| The third sale starts the event | Yes. The open Expansion Hell game showed "Diablo Walks the Earth"; an open Normal game on the same server showed only the count |
| The counter starts again afterwards | Yes: 0 since the last activation, 3 in total, 1 activation |
| Each GSID counts for itself | Yes: a sale on GSID 2 made it 1 there and changed nothing on GSID 1. Only one GSID was running at a time in this check |

## The clone itself

A second run on the same day, with a threshold of 2, from the sale to the reward:

| Checked | Result |
|---|---|
| After "Diablo Walks the Earth", the clone takes the place of a super unique monster | Yes: it stood where Eldritch the Rectifier belongs when a player came near. It fought and died like any monster |
| It drops the Annihilus | Yes. The charm was picked up, is in the committed save, and was there in the next game |
| Another activation while the same game is open | The realm counts it (3 activations, 7 sales in total). The game that already had its clone gets neither a second one nor the message again. Whether the original repeats it is `UNVERIFIED` |

d2-server's own 12 Diablo Clone tests also pass with the owner's 1.14d game files, read only.

## Fault found and fixed

With `gsids = [1, 2]`, every new game went to GSID 1. `Directory::games_on` counted games per worker process, which hosts all GSIDs, so the counts always tied and the lowest number won. It also made all servers share the slots of one. Games are now counted per GSID. With two GSIDs at the same time, two games now land on different ones ([record](phase9-combined-run.md)).

## Not covered

- The clone at other super unique monsters than Eldritch.
- A crash between two sales, and a sale reported twice, with real clients. Both have PostgreSQL tests.
- Classic games and Nightmare.
