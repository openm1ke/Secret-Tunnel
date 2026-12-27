"""Measure checked UDP bursts through two running, isolated check_route instances."""

import argparse
import json
import socket
import struct
import time
from pathlib import Path

from matrix import socks, target


def burst(proxy, remote, size, groups, emit):
    # The fixture echoes from the guest loopback. Never contact an Internet host.
    header = bytes(3) + target("127.0.0.1", remote)
    control, relay = socks(proxy, 3, bytes([1]) + bytes(6))
    with control, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
        if relay[0] != "127.0.0.1":
            raise ValueError("Expected local relay")
        udp.connect(relay)
        for group in range(groups + 1):
            # Reject delayed, duplicated, misrouted or corrupt replies.
            packets = [header + struct.pack("!II", group, i) + bytes(size - 8) for i in range(32)]
            frames = set(packets)
            start = time.perf_counter_ns()
            for frame in packets:
                udp.send(frame)
            deadline = start + 2_000_000_000
            try:
                while frames:
                    remaining = (deadline - time.perf_counter_ns()) / 1e9
                    if remaining <= 0:
                        raise TimeoutError
                    udp.settimeout(remaining)
                    frames.remove(udp.recv(65535))
            finally:
                emit(group=group, received=32 - len(frames), ns=time.perf_counter_ns() - start)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", type=int, nargs=2, required=True, metavar=("SOCKS", "ECHO"))
    parser.add_argument("--candidate", type=int, nargs=2, required=True, metavar=("SOCKS", "ECHO"))
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    with args.out.open("x") as stream:
        for repeat in range(10):
            for size in (160, 1200):
                for label in (("base", "candidate") if repeat % 2 == 0 else ("candidate", "base")):
                    def emit(**fields):
                        row = dict(repeat=repeat, size=size, build=label, **fields)
                        print(json.dumps(row), file=stream, flush=True)

                    burst(*getattr(args, label), size, 100, emit)


if __name__ == "__main__":
    main()
