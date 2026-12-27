# Pandemonium event with the real client

Run on 2026-12-26 on Windows 11, with two unmodified 1.14d clients and d2-server `42cb37c`. Keys, organs and stronger charms were put into copies of the test characters' saves outside the game. No such tool is part of Sanctuary.

## Where the rules come from

The 1.14d client cannot prove them. Its `Game.exe` has the monsters, the summoning helpers and the reward, but the two cube recipes and the three bosses' decisions are empty functions (Redivivus, `Redivivus/Server/PandemoniumEvent.h`). d2-server and Redivivus fill them in with the same numbers, and they are related, so their agreement is not independent evidence. How close this is to Battle.net is `UNVERIFIED`.

## Results

| Checked | Real client | d2-server's own test, with the owner's 1.14d files |
|---|---|---|
| Three keys in the cube, in Hell Harrogath, open a red portal; each further set opens another | Yes. The keys are used up. Three portals were never on the screen together | Passes: each of the three places once |
| The same in the Hell Rogue Encampment or in Nightmare Harrogath | Nothing opens and the keys stay | Passes |
| Entering Matron's Den | Yes. Lilith was not found | Passes: every boss is in its place |
| The three lesser bosses drop their organs | Not tried | Passes: Lilith the horn, Duriel the eye, Izual the brain |
| Three organs open Uber Tristram, once per game | Yes. A second set is refused and stays | Passes |
| Mephisto, Diablo and Baal are there and fight | Yes, with their summoned monsters | Passes |
| The death of all three gives one Hellfire Torch, and one Standard of Heroes per player | Not reached: the test characters could not win | Passes |
| Used keys and organs are gone from the save | Yes | - |

## Noticed, no fault shown

- Skeletons gathered in large piles, more than the 30 (15 beside another boss) at which Mephisto stops. He counts only around the player he is after, so what an earlier fight left elsewhere comes on top. Not measured.
- The three great bosses regain life in spite of "Prevent Monster Heal". d2-server exempts them on purpose.

## Not covered

- Where the keys drop (the Countess, the Summoner, Nihlathak) and how often.
- Classic characters.
- The fight to its end with the real client.
