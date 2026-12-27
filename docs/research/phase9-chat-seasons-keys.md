# Chat, seasons, expiry and CD keys with two real clients

Run on 2026-12-26, 7:59 to 8:40 PM PST, on Windows 11 with two unmodified 1.14d clients. The server started on the state folder of a build from before these features, which makes it a test of an update too.

| Checked | Result |
|---|---|
| Update | 2 accounts, 3 characters and 40 saves are unchanged, with the same checksum over all saves. Both players log in and find their items. All new settings are off |
| Channels | Whoever opens a channel shows as an operator figure. Kick with a long reason, ban, unban and designate work and are readable |
| `/who`, `/whois`, `/whoami`, `/help` | Readable, no line cut off |
| Squelch and Unsquelch buttons | The aura appears; talk, emotes and whispers stop and come back |
| Chat moderator | The tick changes the player's figure while online. Another operator cannot kick this player, who can kick in the public channel Trade |
| Season started by hand | The player in a ladder game is disconnected and keeps what they stashed last. A player in a non-ladder game plays on. The character is a non-ladder one afterwards, enters non-ladder games, and is in the standings of season 1. The client's ladder board is empty, and a new ladder character plays |
| Restore of a save from before the season's end | The character still enters a non-ladder game |
| Season started by the clock | The warning comes 5 minutes before. A season that was two months overdue at the start was ended once |
| CD key check | The second client with the same keys is refused until the first one leaves |
| Ban with CD keys | Both clients are refused, with the check on and off, and get in after the ban is lifted. No key digest appears in logs, answers or the audit log |
| Expiry | An expired character is refused, is removed at the next start, is in the player history, and plays again after **Bring back** |

## What the client shows

| Situation | Words or picture |
|---|---|
| Kicked or banned from a channel | "You have joined channel: The Void", with an empty list and the number 0. The client does not list itself there |
| In a ladder game when the season ends | Nothing: it is back at the login screen |
| In the lobby with a ladder character when the season ends | "Lost Connection to battle.net." |
| CD key in use | "Your CD key is currently being used by:", then an empty name, and the advice to wait five minutes after an interrupted connection |
| CD key banned | "The CD Key that you installed with has been disabled. Please contact Blizzard Entertainment Technical Support for further assistance." |
| Expired character | "Character Expired" in the list. Choosing it: "The character '…' has not been used enough and has expired." |
| 30 days set | "Expires in 29 days" |

## Limits seen

- The lines about a season's end appear only in the lobby's chat, not in games and not in the lobby before **Enter chat**.
- A client whose network died held its CD key for about 3 minutes, the time after which a silent connection is closed. A client that waits at the login screen holds its key as well.
- The client's screen for a new character always speaks of 10 days and three months. That text is its own.

One fault was found and fixed: the line that the season is ending was replaced by the one that a new season has begun when no ladder game was running, because only one waiting line was kept. Both now appear.

Not tried: a Classic-only client, and a hardcore ladder character.
