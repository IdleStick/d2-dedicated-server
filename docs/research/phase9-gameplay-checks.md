# Key drops, gambling and crafting against the original

Run on 2026-12-26 (PST) on Windows 11, engine checkout with our patch, release build, no network or client. Compared: **T** the tables of the installed 1.14d, **O** the original's code (Redivivus), **E** our engine. The engine's own functions did the work; the test code is in `phase9-tools/`.

## Keys

O: `D2Game/Items/Items/Drop.cpp` (`RollItemToDrop`), `D2Game/Monster/MonsterMode.cpp` (treasure class choice). T: `TreasureClassEx` "Countess (H)" (her item class has 5 picks), "Summoner (H)", "Nihlathak (H)" (5 picks), NoDrop 19, key weight 1. Only the Hell classes contain keys.

E: the boss's level was populated as in a game and the boss killed through the monster-death path, again and again, with a new monster seed each time (the same unit is set alive again).

Chance of at least one key per kill, 1 player against 8 players present when the boss spawned:

| Boss, Hell | Players | Kills | Expected | Observed (95 %) | Verdict |
|---|---|---|---|---|---|
| Countess | 1 | 100,000 | 7.14 % | 7.20 % (7.04–7.36) | matches |
| Countess | 1, magic find 1000 | 40,000 | 7.14 % | 7.16 % | matches |
| Countess | 1, ladder game | 40,000 | 7.14 % | 7.31 % | matches |
| Countess | 8, not partied | 100,000 | 9.80 % | 9.93 % (9.75–10.12) | matches |
| Countess | 8, partied | 100,000 | 9.80 % | 9.86 % | matches |
| Countess | 8, boss spawned with 1 | 100,000 | 7.14 % | 7.05 % | matches |
| Summoner | 1 | 100,000 | 8.61 % | 8.68 % (8.50–8.85) | matches |
| Summoner | 1, magic find 1000 | 40,000 | 8.61 % | 8.46 % | matches |
| Summoner | 1, ladder game | 40,000 | 8.61 % | 8.56 % | matches |
| Summoner | 8, not partied | 100,000 | 12.81 % | 12.87 % (12.66–13.07) | matches |
| Summoner | 8, partied | 100,000 | 12.81 % | 12.65 % | matches |
| Summoner | 8, boss spawned with 1 | 100,000 | 8.61 % | 8.68 % | matches |
| Countess, Summoner | 1, Normal and Nightmare | 20,000 each | 0 | 0 | matches |

Each boss dropped only its own key (pk1, pk2), always of normal quality. Countess champions and minions have other treasure classes without keys (T).

**Nihlathak: not measured.** The test did not find him after populating level 124, a fault of the test set-up as far as known (not of a game). From T and the same code, expected 7.93 % (1 player) and 11.36 % (8).

Seen, not a fault of the keys: the Summoner appeared without the SuperUnique mark in this set-up. His own treasure class is the same as the SuperUnique one, so keys are not affected. Whether a real game marks him is not checked.

Not measured: Countess's minions (killed), Classic (T: the key rows are expansion items, so Classic skips them).

## Gambling

O: `SUNITNPC.cpp` (`GambleGenerateGambleInventory`), `Items.cpp` (`sCalcGamblePrice`), `Drop.cpp` (failed quality). T: `gamble.txt` (125 bases), `DifficultyLevels`.

E: 20,000 gamble windows at each character level 1, 20, 50, 80 and 99 (280,000 items each), made the way the vendor makes them (the test repeats the few lines of `gamble_inventory` in `live_world_npc.rs` around the engine's functions).

| What | Expected | Observed | Verdict |
|---|---|---|---|
| Unique, rolled | 0.05 % (700 of 1.4 million) | 715 | matches |
| Set, rolled | 0.10 % (1,400) | 1,378 | matches |
| Rare, rolled | 10 % (140,000) | 139,515 | matches |
| Exceptional, level 50 / 80 / 99 | 16,573 / 77,381 / 115,679 | 16,554 / 77,275 / 115,539 (all within 1 sd) | matches |
| Elite, level 80 / 99 | 4,224 / 9,652 | 4,163 / 9,754 (about 1 sd) | matches |
| Item level | character level −5 to +4, within 5..99 | as expected | matches |
| Bases offered | every table row up to the item level; first a ring, then an amulet | 25, 101, 125, 125, 125 of the same; no other | matches |
| Price | the original formula | 0 differences in 1.4 million items | matches |

A failed unique becomes rare (or lower) with triple durability, a failed set magic (or lower) with double, as in O. The window is one short when the grid is full (3 of 100,000 windows), also as O would.

Refresh (read in the code, not run): closing the window discards the player's own stock and opening rolls a new one. Not checked: price reductions from items or quests, Classic.

## Crafting

O: `D2Game/Player/PlayerTrade.cpp`, `D2Game/Skills/Items.cpp` (`RollRareAffixes`). T: `cubemain.txt` rows 64–99.

| What | Tries | Result | Verdict |
|---|---|---|---|
| All 36 craft recipes accepted, one crafted output of the same base (also exceptional and elite), item level half character + half item level | 115,200 | 0 wrong | matches |
| Fixed properties and ranges (compared with the same craft without them) | 2,000 per recipe | exactly the table's properties, each from its minimum to its maximum | matches |
| Affix count, item level 1–30 | 28,800 | 1: 40 %, 2/3/4: 20 % each | matches |
| 31–50 / 51–70 / 71+ | 28,800 each | 60/20/20 %, 80/20 %, always 4 | matches |
| Refused: wrong rune, flawless gem, other gem, normal, superior, rare or other base, no jewel, extra jewel | 308 | none accepted | matches |

The ranges of the random affixes themselves and level requirements were not checked.

## Not finished

- Nihlathak's key, the Countess's minions, Classic kills.
- The engine's own tests for these parts were not run. They include `item::drop_tests` (60 recorded treasure-class walks), `item::cube_tests` (22 recorded transmutes, needs the game data) and `npc::tests::installed_gamble_rolls_follow_the_seed_chain`.

No difference from the original was found in what was measured.

## Cow level, mercenaries, player killing: the original's rules

Read in the original's code (Redivivus) only. **Nothing here has been tried on a client or compared with our engine yet.**

### Cow level (`D2Game/Quests/A1Q4.cpp`: `CubeSpecialOutputCowPortal`, `MonsterKilledCallback`)

- Wirt's Leg and a Tome of Town Portal in the cube. It needs Baal finished at that difficulty (Diablo in Classic) and works in the Rogue Encampment only.
- One cow portal per game.
- When the Cow King (superunique 39) dies, the killer and every player in the Moo Moo Farm are flagged for that difficulty. A flagged character cannot open the portal there again. No check was found that stops them entering another player's portal.
- If the killer is already flagged, or has not finished Baal, the handler returns early and nobody is flagged.
- The kill gives 8 extra drops.

### Mercenaries (`D2Game/Unit/SUNITNPC.cpp`: `ProcessMercHire`)

- Kashya hires to a character of level 8 or higher, or one who has completed Sisters' Burial Grounds; that quest also gives a free rogue.
- Qual-Kehk needs Rescue on Mount Arreat. The hire handler has no such check for Greiz or Asheara.
- Level: the buyer's level minus 5 to minus 1, at least 2 (`D2Common/Merc.cpp`).
- Revival costs `min(50000, level*level/2*15)` in integer arithmetic (`GetReviveCost`).

### Player killing (`D2Game/Player/PlayerScreen.cpp`: `PartyScreenToggleHostile`)

- The one declaring must be in town; both must be level 9 or higher; 60,000 ms before declaring on the same player again.
- Hostility covers the target's whole party. Declaring on a member of one's own party leaves the party. Declaring destroys the declarer's pair of town portals.
- Damage between players is multiplied by 17 % (`Unit/SUnitDmg.cpp`). `UNVERIFIED`: a comment there calls the value an experience multiplier.
- Gold lost at death: min(level, 20) % of carried and stashed gold (`Player/Player.cpp`, `sApplyGoldPenaltyOnDeath`); with a player as the killer that amount falls to the ground.
- Death to a player or a player's minion costs no experience.
- The victim drops an ear with their level (`DropEarOnPvpDeath`); name and class on it were not checked.
