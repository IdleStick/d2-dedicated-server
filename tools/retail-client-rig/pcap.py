"""Prints the TCP payloads of a rig capture: seconds, client port, direction, flags, length, bytes.

Usage: pcap.py FILE [SERVER_PORT] [MAX_BYTES]    SERVER_PORT 0 = both 6112 and 4000"""
import struct
import sys

LINUX_COOKED = 20  # link header of a capture on "any"
SERVER_PORTS = (6112, 4000)

data = open(sys.argv[1], "rb").read()
wanted = int(sys.argv[2]) if len(sys.argv) > 2 else 0
shown = int(sys.argv[3]) if len(sys.argv) > 3 else 72
offset, start = 24, None
while offset + 16 <= len(data):
    seconds, micros, length, _ = struct.unpack("<IIII", data[offset : offset + 16])
    ip = data[offset + 16 + LINUX_COOKED : offset + 16 + length]
    offset += 16 + length
    if len(ip) < 40 or ip[0] >> 4 != 4 or ip[9] != 6:
        continue
    tcp = ip[(ip[0] & 15) * 4 : struct.unpack(">H", ip[2:4])[0]]
    source, target = struct.unpack(">HH", tcp[:4])
    server = target if target in SERVER_PORTS else source
    if wanted and server != wanted:
        continue
    flags = "".join(c for bit, c in ((2, "S"), (1, "F"), (4, "R")) if tcp[13] & bit)
    body = tcp[(tcp[12] >> 4) * 4 :]
    if not body and not flags:
        continue
    now = seconds + micros / 1e6
    start = start or now
    to_server = target == server
    print(
        f"{now - start:8.3f} {source if to_server else target:5} {'C>S' if to_server else 'S>C'} {server}"
        f" {flags:2} {len(body):5} {body[:shown].hex(' ')}{' ...' if len(body) > shown else ''}"
    )
