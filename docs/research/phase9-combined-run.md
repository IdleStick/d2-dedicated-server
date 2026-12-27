# Combined run with two real clients

Run on 2026-12-26, 4:45 to 5:20 PM PST, on Windows 11 with two unmodified 1.14d clients, starting from an empty state folder. The build had everything but the fixes of the security review.

| Checked | Result |
|---|---|
| First start | Comes up without a problem on the overview. Games run from the default `game` folder beside the program |
| Accounts | The terms are shown; a hardcore and a softcore character were made |
| Hardcore | The softcore character is refused in the hardcore game, in the client's own words. The hardcore character died in Hell; it is marked dead, and creating or joining a game does nothing for it any more |
| Two GSIDs at once | The two clients' games were on GSID 1 and 2 and both were played |
| Nightmare | Greyed out for a character that has not finished Normal, open for one that has |
| `/players` switched on | **Did not work**, since fixed. In a Battle.net game the client sends lines that start with `/` to the realm, not to the game server, so the engine never saw it. Now the realm takes the command. In a second run both players in the game read "Players set to 8", a monster gave 81 instead of 18 experience, and another game stayed as it was. With the setting off, the client gets the answer for an unknown command |
| Version check switched off | Both clients log in as before. No changed client was tried |
| Ladder | The board shows the ladder character with rank and experience. Searching finds it; for an unknown name the client says that the player is not on the ladder |
| Player history | 48 entries with time and address. The accounts' passwords are nowhere in the history, the logs, the state folder or a dump of the database |
| Backup and restore | A potion drunk after the backup is back after the restore, and the character plays on |
| Memory limit | At 300 MB the second game is refused; the client shows "Server Down", the overview names the limit |
| A taken game port | The overview names it, logging in still works, and the message goes away once the port is free |
| Stop with both players in a game | Both characters' last saves are committed and no process is left |

To get there quickly, the test characters' saves were edited outside the game (level, experience, finished difficulties). The clients reached the server through a relay, so all addresses in the history were the relay's.

Once, right after a restart of the program, a client's login was refused as a wrong password, and the next try worked. The password was typed by a script, so a lost key is likely; the cause was not looked for.

## Trading between two players

Run on the same day, from 5:50 PM PST, with the same two clients. Each offered an item and some gold; the saves in the database were compared before and after.

| Checked | Result |
|---|---|
| Finished trade | Items and gold change hands on both screens and in both saves, and are right after leaving and joining |
| Cancelled trade | Both have their own things back |
| Item dropped by one and picked up by the other | Only the other one has it |
| One player's connection dies during a trade | First run: that player **lost the offered item**. After the fix, both have their own things |
| The engine is killed during a trade | Both have what they had at their last save. Nothing is doubled |
| Sanctuary is stopped during a trade, tried twice | First run: one player saw **no items** after joining again. After the fix, both have their own things on screen |
| Both connections die during a trade | Both have their own things |

### Faults found and fixed

Both were in the engine, for 1.14d characters only. Both fixes are in `tools/engine/d2-server.patch`.

| What the player saw | Cause | Fix |
|---|---|---|
| Who dropped out of a trade lost what they had offered | The save took the belongings as they lay in the trade window, and a load brings nothing back from there | A save during a trade takes the copy made when the trade opened, as the original does (`GetCopyInventory` and `CopyInventory` in Redivivus) |
| No items on screen after Sanctuary was stopped during a trade. They were still in the save | The stop cancels the trade, which puts the equipment back on with a flag that lasts until the item's next update. The save came first. The engine compares a loaded list with the saved bytes, found the flag gone, and refused the whole list | The comparison allows for such flags. The original loads such a save |
