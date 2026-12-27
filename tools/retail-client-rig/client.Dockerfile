FROM debian:bookworm-slim
RUN dpkg --add-architecture i386 && apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
    wine wine32:i386 wine64 xvfb x11-utils xdotool imagemagick tcpdump socat procps libgl1-mesa-dri:i386 libgl1:i386 openbox >/dev/null
RUN useradd -m player
USER player
ENV WINEPREFIX=/home/player/wine WINEARCH=win32 WINEDEBUG=-all DISPLAY=:1
WORKDIR /home/player
