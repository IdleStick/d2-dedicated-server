#!/bin/bash
# Drives the client inside its container. Coordinates are pixels of the 1024x768 display.
# drive.sh shot NAME | click X Y | key KEY... | type TEXT
case $1 in
  shot) import -window root "/out/$2.png" ;;
  click) xdotool mousemove "$2" "$3"; sleep .15; xdotool mousedown 1; sleep .08; xdotool mouseup 1 ;;
  key) shift; for k in "$@"; do xdotool keydown "$k"; sleep .06; xdotool keyup "$k"; sleep .1; done ;;
  type) xdotool type --delay 90 "$2" ;;
  *) echo "unknown step: $1" >&2; exit 2 ;;
esac
