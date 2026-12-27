#!/bin/sh
# Installs or updates Sanctuary from the unpacked .tar.gz. Run with sudo.
set -e
here=$(cd "$(dirname "$0")" && pwd)
if [ -d /run/systemd/system ] && systemctl is-active --quiet sanctuary.service; then
    systemctl stop sanctuary.service
fi
install -d -m 0755 /opt/sanctuary
# The game folder holds the owner's copy of the game's files: it stays, as it is.
find /opt/sanctuary -mindepth 1 -maxdepth 1 ! -name game -exec rm -rf {} +
# Run as root, this makes root the owner of every new file.
cp -R "$here/sanctuary/." /opt/sanctuary/
install -D -m 0644 "$here/sanctuary.service" /etc/systemd/system/sanctuary.service
install -D -m 0644 "$here/sanctuary.desktop" /usr/share/applications/sanctuary.desktop
sh "$here/postinst"
