# Installing Sanctuary

Sanctuary is a private Diablo II realm that runs on your own computer. One installer brings everything it needs, including its database. You do not need Docker.

> Sanctuary is still being built. Check the [implementation status](IMPLEMENTATION_STATUS.md) for what works.

## Install on Windows

You need Windows 10 or 11, 64-bit, and an administrator account on the PC.

1. Run `sanctuary-<version>-windows-x64-setup.exe`. The installer is not signed, so Windows may warn you: choose **More info**, then **Run anyway**, if you trust where you got it.
2. Leave **Start Sanctuary when Windows starts** ticked if the realm should come back by itself after a restart of the PC.
3. The Sanctuary window opens at the end.

The installer adds a Windows service called Sanctuary, lets `sanctuary-server.exe` accept incoming TCP connections through the Windows firewall (one rule named Sanctuary, removed on uninstall), and keeps your accounts and characters in `C:\ProgramData\Sanctuary`. The programs always go to `C:\Program Files\Sanctuary`. A new installation stops if `C:\ProgramData\Sanctuary` already exists and no earlier installation made it: rename or delete that folder and run the installer again.

The window uses Microsoft's WebView2, which current Windows already has. If the window stays empty, install the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).

## Install on Linux

You need a 64-bit x86 PC with systemd: Debian 12 or newer, Ubuntu 22.04 or newer, or another distribution with glibc 2.35 or newer.

Debian or Ubuntu:

```
sudo apt install ./sanctuary-<version>-linux-x64.deb
```

On a server without a desktop, add `--no-install-recommends`: otherwise `apt` also installs `xdg-utils`, which only the window uses and which brings many desktop libraries with it.

Other distributions:

```
tar xzf sanctuary-<version>-linux-x64.tar.gz
sudo sh sanctuary-<version>-linux-x64/install.sh
```

Sanctuary then runs as the service `sanctuary` and starts with the computer.

## The game's files

**The Windows installer, the `.deb` and the `.tar.gz` already contain them** (in the `game` folder of the installation), so you need no Diablo II on the computer that hosts the realm; the rest of this section is for choosing other files. Sanctuary needs two things that belong to Blizzard: your Diablo II 1.14d with Lord of Destruction (`Game.exe`, `Patch_D2.mpq`, `d2exp.mpq` and `d2data.mpq`), and Battle.net's version check file, `CheckRevision.mpq`. It takes each of the two from the first of these places:

1. The folder chosen on the **Settings** page. Then nothing else is tried.
2. A folder named `game` beside Sanctuary's programs, `C:\Program Files\Sanctuary\game` on Windows and `/opt/sanctuary/game` on Linux, if it holds the files.
3. On Windows, your own Diablo II on this computer.

**On Windows there is usually nothing to do.** Sanctuary finds an installed 1.14d by the folder that Blizzard's installer wrote down, when its account can read it. It finds `CheckRevision.mpq` in the file where Diablo II keeps what it downloaded from Battle.net, `C:\ProgramData\Blizzard Entertainment\Diablo II\bncache.dat`, and keeps its own copy. If that file has never been downloaded: start Diablo II once on this computer, choose one of Battle.net's own gateways, click **Battle.net** and wait for the login screen. No login is needed. Sanctuary notices by itself, without a restart. It takes only Battle.net's original file.

**On Linux**, choose the folders, or copy the five files into the `game` folder and restart Sanctuary: `sudo mkdir /opt/sanctuary/game`, and let the service read the files with `sudo chmod 644 /opt/sanctuary/game/*`. In place of `CheckRevision.mpq`, a folder chosen on the **Settings** page may hold the `bncache.dat` of a Windows computer that has it.

Uninstalling on Windows deletes the `game` folder. On Linux, `install.sh` keeps the folder, and `sudo apt remove sanctuary` leaves what is in it: delete `/opt/sanctuary` yourself if you no longer want the files.

## First start

Open **Sanctuary** from the Start menu, or your desktop's application menu. There is no password: the pages only answer on the computer that runs Sanctuary, so anyone who can use that computer can change the realm.

On a Linux server without a screen, run `ssh -L 8110:127.0.0.1:8110 <you>@<server>` on your own computer and open `http://127.0.0.1:8110` there.

On the **Settings** page. The first two fields are not there when Sanctuary has the files already (see above). The page then says where they come from, with a button to choose another folder:

1. **Diablo II folder**: your 1.14d installation.
2. **Folder with CheckRevision.mpq**: a folder that holds this file. Without it no player can log in.
3. **Public address**: only for friends outside your home, see below.
4. Save, then **Restart Sanctuary**.

Sanctuary runs under its own account, `NT SERVICE\Sanctuary`, which by itself can only read folders that every user may read, such as `C:\Program Files (x86)\Diablo II`. For a folder elsewhere, on your Desktop for example, use **Choose folder…** next to the field in the Sanctuary window: it gives that account the right to read and run what is in the chosen folder, and changes no file. It does not do this for a whole drive, the Windows folder or your user folder. A path you type gets no such right; in an ordinary browser there is only typing. On Linux, the `sanctuary` user needs read access to both folders.

Uninstalling leaves that right in place. To take it away, run `icacls "<folder>" /remove:g *S-1-5-80-805352295-2131072559-2064210372-910535656-1438105269` (that number is the Sanctuary account).

**Start with Windows** switches automatic start on or off later. With it off, Windows also does not restart Sanctuary after a crash. **When I close the window** decides whether closing only closes the window, stops Sanctuary, or keeps a small icon near the clock.

**More settings on the same page:**

- **Game servers** and **Games at once**: how many game servers run (numbered 1 upwards, each with its own Diablo Clone progress that is kept when you lower the number) and how many games run in total, shared out over them. One server hosts at most 64 games, so 100 games need 2 servers; Sanctuary refuses a combination that does not fit and says how many servers are needed. The defaults are 1 server and 64 games. Old settings files with `gsids` or `game_slots` stop Sanctuary with an "unknown field" message: replace them: `gsids = [1, 2]` becomes `game_servers = 2`, and `game_slots = 20` becomes `max_games = 40` (games per server times servers).
- **Stone of Jordan sales that summon Diablo Clone**: Diablo Clone is on from the start with 100, a placeholder because no original figure is known. Choose another number, or 0 to turn it off.
- **Games one address may create per hour**: 20 by default, to protect a public realm. 0 means no limit, for a private realm.

## Restart and stop

**Restart Sanctuary** and **Stop Sanctuary** (on **Settings**), and **Restart** and **Stop** beside each game server on the **Overview**, ask when: **now**, **at a time**, or **when the last game has ended** (at the latest after 1 hour). Players are warned from 30 minutes before. While something is planned, every page shows it, with buttons to do it now or to cancel. A stopped game server stays stopped, also after a restart of the computer, until you press **Start**; the others go on. A plan is forgotten if Sanctuary stops for another reason, such as a shutdown of the computer.

## Friends over the internet

1. In your router, forward **TCP port 6112** and **TCP port 4000** to the computer running Sanctuary. Forward nothing else.
2. Give that computer a fixed address in your router, so the forward keeps pointing at it.
3. Enter your public IPv4 address under **Public address** and restart Sanctuary. Your router's status page shows it.

**Other ports.** Diablo II itself always connects to 6112 and 4000. **Realm port** and **Game port** in Settings let Sanctuary listen elsewhere, for example while another program holds one of them. That works only if the router sends its public ports 6112 and 4000 to the chosen ones, and **Public address** is set; players in your own home network cannot use other ports.

Some internet providers share one address between many homes ("CGNAT"). You can tell when the address your router shows differs from the one a "what is my IP" site shows. Port forwarding cannot work then: ask your provider for a public address, or use a tunnel or relay.

## Point a Diablo II client at your realm

Diablo II has a list of gateways, and the **Gateway** button under **Battle.net** chooses one. Your realm goes onto that list, on each player's computer. The other gateways stay, so the same Diablo II still reaches them.

### With the join file

1. On the **Overview** page (or in the **Setup guide**), under **Let people join**, enter the address and the name to show, and choose **Save join file**. The Sanctuary window asks where to save it; a browser puts it with its downloads and may ask whether to keep it.
2. Give `Join Sanctuary.cmd` to your players. Each one double-clicks it once, on Windows 10 or 11. Windows may warn about a file from the internet: choose **Run**, or **More info** and then **Run anyway**.
3. They start Diablo II, click **Gateway**, choose your realm, then **Battle.net**, and create an account.

The address is what the player's computer connects to: your public IP address or a host name for people elsewhere, the computer's home network address for people at home with you, `127.0.0.1` on the computer that runs Sanctuary. A host name must start with a letter. The file contains the address, so whoever has the file knows it. A home connection's address can change: then make a new file, or use a host name that follows it. Running a newer file with the same name replaces the address. For the same reason, choose a name that no other realm uses: a second realm called Sanctuary would take the place of the first in a player's list.

The file is plain text: a player can read it first. It changes one registry value of the player's own Windows account (below), needs no administrator rights and downloads nothing. Diablo II connects to port 6112 only, so there is no join file while **Realm port** is another one.

### By hand

1. Start Diablo II once and close it again, so that the list exists.
2. Open the Registry Editor and go to `HKEY_CURRENT_USER\Software\Battle.net\Configuration`.
3. Open **Diablo II Battle.net gateways** and add three lines at the end:
   - the address of your realm, as above
   - `0`
   - the name to show, such as `Sanctuary`
4. Start Diablo II, click **Gateway**, choose the new entry, then **Battle.net**.

Every gateway is exactly three lines, after two lines at the top that belong to the game. With a line too many or too few, Diablo II stops at the start with an error. To take your realm off the list, delete its three lines.

Battle.net can send the game a newer list, which replaces this one. If your realm is gone from the list, add it again.

If the value `BNETIP` exists in `HKEY_CURRENT_USER\Software\Blizzard Entertainment\Diablo II`, the game goes to that address whichever gateway you choose. Delete it to use the list.

## Chat commands and moderators

In the lobby, `/help` lists the commands: `/who`, `/whois`, `/whoami`, `/ignore`, and for whoever opened a channel, `/kick`, `/ban`, `/unban`, `/designate` and `/resign`. A name is a character, or `*account`. To make somebody a moderator of every channel, open their account in the Sanctuary window and tick **Chat moderator**.

## Ladder seasons and unused characters

The **Ladder** page shows the running ladder and its standings, and those of the ladders before it. A new realm begins with **Ladder 0**, an unofficial first ladder: ladder characters work from the start and their standings are kept as history. When you want the official ladder, choose **Start Ladder 1** (later **Start Ladder 2**, and so on). It makes a backup, ends the running ladder games and turns every ladder character into a non-ladder one that keeps everything it has. The ladder then starts empty, and the standings of the ladder that ended stay on the page. A realm made by an earlier release that never started a new season is renumbered from Season 1 to Ladder 0 when this version first starts; one that did keeps its numbers (Season 2 is Ladder 2). To let this happen by itself, set **Start the next ladder every … months** on the **Settings** page; players in the lobby are told 5 minutes before.

**Remove characters nobody has played for … days** is empty at first, and no character is ever removed. With a number, a character that nobody plays for so long is removed and its name becomes free. The days count anew for everyone when you switch this on, choose fewer days, or start Sanctuary after a week or more off. To bring back a removed character, or one that its player deleted, open the account and choose **Bring back**.

## CD keys

**CD key check** on the **Settings** page is off at first. On, a player must send CD keys that look real, and each key works for one player at a time; a second one is told that the key is in use. It cannot tell genuine keys from made-up ones, because only Blizzard can. People who copied one Diablo II folder share a key, so only one of them can play at a time. To shut somebody's keys out, open their account, choose **Ban account** and tick **Also ban this account's CD keys**; this works with the check off too, and lifting the ban frees the keys. Sanctuary stores only scrambled fingerprints of keys, which mean nothing without its credential key file.

## Back up

Sanctuary backs up all accounts and characters by itself every day and keeps the newest 7. The **Backups** page lists them, makes one with **Back up now**, and goes back to one with **Restore**. Restoring disconnects everyone and loses what happened since that backup; a backup of the present state is made first, and a restore that fails changes nothing.

A backup on the same disk does not survive that disk. To keep them on another drive, set **Backup folder** on the **Settings** page, save and restart Sanctuary. **Backups to keep** sets how many stay. Backups already made stay in the old folder.

On Windows the drive must be formatted NTFS. In the Sanctuary window, **Choose folder…** allows the Sanctuary service to change what is in the folder you pick; when you type the path in a browser instead, give `NT SERVICE\Sanctuary` the **Modify** right on that folder yourself. A drive itself, such as `E:\`, is too broad for the button: make a folder on it. A backup holds password data and keys: keep it private.

On Linux the service may write only to its own folders. Give it another one with `sudo systemctl edit sanctuary`, adding the two lines below, then `sudo chown sanctuary: /mnt/backup` and `sudo systemctl restart sanctuary`.

```ini
[Service]
ReadWritePaths=/mnt/backup
```

Sanctuary makes no backups of your own database server (`[database] url`).

**Moving to a new computer:** install Sanctuary there, copy one backup folder (named by date and time) into its backups folder, and restore it on the Backups page. The folder is `C:\ProgramData\Sanctuary\data\backups` on Windows and `/var/lib/sanctuary/backups` on Linux, where `sudo chown -R sanctuary: /var/lib/sanctuary/backups` lets Sanctuary read the copy. The settings are not restored: enter them on the Settings page, or look them up in the `realm.toml` inside the backup folder.

## Update

Accounts, characters and settings stay, whichever way you update.

### With the button (Windows)

Under **Updates** on the **Settings** page, press **Check for updates**. Sanctuary contacts GitHub only when you click that button. If there is a newer version, the page says what is new and how large it is. **Download update** fetches the installer and checks that it is signed by Sanctuary's key and unchanged. Then **Update Sanctuary** asks when:

- **Stop and update now**: running games end after their characters are saved.
- **Update at a time**: players are warned from 30 minutes before. No new games in the last minute.
- **Wait and update**: no new games from now on, and the update begins when the last game has ended. Games still running after 1 hour are ended, with warnings.

**Nothing is installed until all game servers have stopped.** While the update waits, every page shows it, with **Update now** and **Cancel**. When its time comes, Sanctuary saves and ends the games, makes a backup, and installs. The pages say **Updating Sanctuary…** and come back by themselves. The Overview then says how it went.

If something fails:

- Before the installer runs (no connection, a damaged download, no backup, a game server that does not answer), nothing is changed and games are open again. The page says why.
- If the installer fails, the old program files are put back and the old version runs on.
- If the new version is installed but does not answer, restart the computer. If that does not help, run the installer of the new version again by hand. The backup made just before the update is on the Backups page.

With your own database server (`[database] url`) Sanctuary makes no backup: make one yourself first. A build made without a release address has no **Updates** section; update it by hand.

### By hand

Make a backup on the Backups page first. Then run the new installer, or install the new `.deb`, or run the new `install.sh`. Running games end.

On Linux the **Check for updates** button names the new package, and you install it this way.

## Uninstall

**Windows**: Settings, Apps, Sanctuary, Uninstall. It asks whether to delete accounts, characters and the database as well. The answer is **No** unless you choose otherwise.

**Debian or Ubuntu**: `sudo apt remove sanctuary`.

**From the `.tar.gz`**:

```
sudo systemctl disable --now sanctuary
sudo rm -rf /opt/sanctuary /etc/systemd/system/sanctuary.service /usr/share/applications/sanctuary.desktop
```

On Linux your data stays in `/var/lib/sanctuary` and `/etc/sanctuary`. Delete those two folders only if you no longer want it.

## Troubleshooting

The overview page names what stops the realm from working. For anything else, read the log. There is one file per day, and 14 are kept.

| | Windows (open as administrator) | Linux |
|---|---|---|
| Sanctuary's log | `C:\ProgramData\Sanctuary\data\logs` | `/var/lib/sanctuary/logs`, or `journalctl -u sanctuary` |
| Database log | `C:\ProgramData\Sanctuary\data\postgres\data\log` | `/var/lib/sanctuary/postgres/data/log` |
| Settings file | `C:\ProgramData\Sanctuary\config\realm.toml` | `/etc/sanctuary/realm.toml` |

- **The window says Sanctuary did not start.** On Linux, start the service with `sudo systemctl start sanctuary`: the app cannot start the installed service itself, and opened from the application menu it shows nothing. On either system, look at the end of the newest log. On Windows you can also start the service called Sanctuary in the Services app; with **Start with Windows** off, enter `now` under **Start parameters** in its properties, or it stops again at once.
- **Another program uses TCP 6112 or 4000**, often a second Diablo II server. The overview page says which. Close that program; Sanctuary keeps trying and starts taking players by itself.
- **Sanctuary stops because a port is in use.** Every other port is needed to start, and the log names the address and the setting that changes it, such as `[admin] bind` or `[health] bind`. For the database's port 5433, add `port = 5555` under `[database]` in the settings file.
- **Players cannot connect.** Check your realm's address in the gateway list, the two forwarded ports, and that the public address is still the one you entered. Many providers change it from time to time.
- **Players cannot log in.** If the overview says CheckRevision.mpq was not found, start Diablo II once on this computer with one of Battle.net's own gateways, click **Battle.net** and wait for the login screen, or check the folder chosen in **Settings**. The log says when Diablo II's cache holds a different file.
- **No games can be created.** Check that Diablo II is version 1.14d with Lord of Destruction and that Sanctuary is allowed to read it, in the folder chosen in **Settings**, the `game` folder or where it is installed. Restart Sanctuary after installing or updating it. The log says why a found installation was not used.
