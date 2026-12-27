#!/bin/bash
# Runs the unmodified 1.14d client in a container, against Sanctuary running on this computer.
# The client has no Internet access: it reaches only a relay to two local ports of Sanctuary.
#   rig.sh build                         build the client image
#   rig.sh up GAME_DIR OUT [REALM GAME]  copy GAME_DIR into a volume and start relay, capture and client
#                                        (ports of Sanctuary here, by default 16112 and 14000)
#   rig.sh second OUT                    start a second client next to the first
#   rig.sh drive STEP...                 one step of drive.sh; screenshots go to OUT
#                                        (PLAYER=2 rig.sh drive ... for the second client)
#   rig.sh down                          remove containers, network and the game copy
# Sanctuary must advertise RELAY_IP for games.
set -euo pipefail
export MSYS_NO_PATHCONV=1 # Git Bash would rewrite container paths
here=$(cd "$(dirname "$0")" && { pwd -W 2>/dev/null || pwd; })
name=sanctuary-rig
SUBNET=10.77.0.0/24
RELAY_IP=10.77.0.2
start_client() { # NAME OUT
  docker run -d --name "$1" --network $name --cap-drop ALL -e BNETIP=$RELAY_IP -v $name-game:/game \
    -v "$here:/rig:ro" -v "$2:/out" $name-client bash /rig/start-client.sh >/dev/null
}
case ${1:-} in
  build) docker build -t $name-client - < "$here/client.Dockerfile" ;;
  up)
    docker network create --internal --subnet $SUBNET $name >/dev/null
    docker run --rm --network none -v "$2:/orig:ro" -v $name-game:/game debian:bookworm-slim \
      sh -c 'cp -r /orig/. /game/ && chown -R 1000:1000 /game'
    docker run -d --name $name-relay --add-host host.docker.internal:host-gateway --cap-drop ALL $name-client sh -c "
      socat TCP-LISTEN:6112,fork,reuseaddr TCP:host.docker.internal:${4:-16112} &
      exec socat TCP-LISTEN:4000,fork,reuseaddr TCP:host.docker.internal:${5:-14000}" >/dev/null
    docker network connect --ip $RELAY_IP $name $name-relay
    docker run -d --name $name-capture --network container:$name-relay --user root --cap-drop ALL \
      --cap-add NET_RAW --cap-add NET_ADMIN --cap-add DAC_OVERRIDE --cap-add SETUID --cap-add SETGID \
      -v "$3:/out" $name-client sh -c "exec tcpdump -i any -U -w - net $SUBNET > /out/capture.pcap" >/dev/null
    start_client $name-client "$3" ;;
  second) start_client $name-client2 "$2" ;;
  drive) shift; docker exec "$name-client${PLAYER:-}" bash /rig/drive.sh "$@" ;;
  down)
    docker rm -f $name-client $name-client2 $name-capture $name-relay >/dev/null
    docker volume rm $name-game >/dev/null; docker network rm $name >/dev/null ;;
  *) sed -n 's/^#   //p' "$0"; exit 2 ;;
esac
