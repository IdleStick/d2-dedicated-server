#!/bin/bash
# Container entry point: starts the unmodified client copy on a private virtual display.
rm -f /tmp/.X1-lock
Xvfb :1 -screen 0 1024x768x24 >/dev/null 2>&1 &
sleep 1; openbox >/dev/null 2>&1 &
[ -d "$WINEPREFIX" ] || wineboot -i >/dev/null 2>&1
mkdir -p /home/player/saves
key='HKCU\Software\Blizzard Entertainment\Diablo II'
wine reg add "$key" /v InstallPath /d 'Z:\game\' /f >/dev/null
wine reg add "$key" /v NewSavePath /d 'Z:\home\player\saves\' /f >/dev/null
# The Battle.net server the client dials, instead of its gateway list.
wine reg add "$key" /v BNETIP /d "$BNETIP" /f >/dev/null
# The virtual display has no 3D acceleration.
wine reg add 'HKCU\Software\Wine\Direct3D' /v renderer /d gdi /f >/dev/null
cd /game && exec wine Game.exe -w -ns
