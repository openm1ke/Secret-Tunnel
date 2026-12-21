"""Linux calibration. All rules and sockets live only in a new network namespace."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import select
import socket
import struct
import subprocess as sp
import sys
import time

DIRECT, REDIRECT, CONTROL = 32020, 32021, 32022
CASES = {"before": "direct", "capture": "intercepted", "disconnect": "blocked",
         "loss_of_control": "unknown", "leak": "leak", "after": "direct"}


def verdict(case, packets, received, sent, dropped):
    if case not in ("before", "after") and (packets[0] or received[0]):
        return "leak"
    if dropped or not sent or packets[2] < 2 or received[2] != 2:
        return "unknown"
    if packets[0] and received[0]:
        return "direct"
    if packets[1] and received[1]:
        return "intercepted"
    if not any(packets[:2]) and not any(received[:2]):
        return "blocked"
    return "unknown"


def run_case(ipv6, tcp, case, dns):
    start = time.monotonic_ns()
    family, address, tool = ((socket.AF_INET6, "::1", "ip6tables") if ipv6
                             else (socket.AF_INET, "127.0.0.1", "iptables"))
    kind, proto = (socket.SOCK_STREAM, "tcp") if tcp else (socket.SOCK_DGRAM, "udp")
    nonce = os.urandom(16)
    direct = 53 if dns else DIRECT
    if dns:
        # A real, unique question, never sent to a public resolver.
        qname = b"\x20" + nonce.hex().encode() + b"\x07invalid\x00"
        nonce = struct.pack("!6H", 1, 256, 1, 0, 0, 0) + qname + struct.pack("!HH", 28 if ipv6 else 1, 1)
        if tcp:
            nonce = len(nonce).to_bytes(2, "big") + nonce
    ports = [direct, REDIRECT, CONTROL]
    raw, received = [0]*3, [0]*3
    with ExitStack() as stack:
        def rule(port, redirect=False):
            table = "nat" if redirect else "filter"
            spec = ["OUTPUT", "-o", "lo", "-p", proto, "--dport", str(port), "-j"]
            spec += ["REDIRECT", "--to-ports", str(REDIRECT)] if redirect else ["DROP"]
            sp.run([tool, "-t", table, "-A", *spec], check=True)
            stack.callback(sp.run, [tool, "-t", table, "-D", *spec], check=True)

        if case == "capture":
            rule(direct, True)
        if case in ("disconnect", "loss_of_control"):
            rule(direct)
        if case == "loss_of_control":
            rule(CONTROL)
        tap = stack.enter_context(socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.htons(3)))
        tap.bind(("lo", 0))
        sinks = []
        for port in ports:
            sink = stack.enter_context(socket.socket(family, kind))
            sink.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            sink.bind((address, port))
            if tcp:
                sink.listen()
            sinks.append(sink)
        outcomes = []
        for port in (CONTROL, direct, CONTROL):
            sender = stack.enter_context(socket.socket(family, kind))
            sender.settimeout(0.12)
            try:
                sender.connect((address, port))
                sender.sendall(nonce)
                outcomes.append("sent")
            except PermissionError:
                outcomes.append("denied")
            except TimeoutError:
                outcomes.append("timeout")
        # AF_PACKET observes post-OUTPUT packets, including SYN without payload.
        end = time.monotonic()+0.1
        while time.monotonic() < end:
            ready, _, _ = select.select([tap, *sinks], [], [], max(0, end-time.monotonic()))
            for sock in ready:
                if sock is tap:
                    packet = tap.recv(2048)
                    version = packet[14] >> 4
                    if version != (6 if ipv6 else 4):
                        continue
                    offset = 54 if ipv6 else 14 + 4*(packet[14] & 15)
                    if packet[20 if ipv6 else 23] != (6 if tcp else 17):
                        continue
                    dest = int.from_bytes(packet[offset+2:offset+4], "big")
                    if dest in ports:
                        raw[ports.index(dest)] += 1
                else:
                    if tcp:
                        with sock.accept()[0] as peer:
                            peer.settimeout(0.2)
                            data = peer.recv(len(nonce), socket.MSG_WAITALL)
                    else:
                        data = sock.recv(512)
                    if data == nonce:
                        received[sinks.index(sock)] += 1
        # Linux PACKET_STATISTICS reports kernel drops for this socket.
        _, drops = struct.unpack("II", tap.getsockopt(263, 6, 8))
        # A local permission error alone does not establish that the rule ran.
        rule_hits = None
        sent = outcomes[1] == "sent"
        if case in ("disconnect", "loss_of_control"):
            table = sp.check_output([tool, "-nxvL", "OUTPUT"], text=True)
            rule_hits = sum(int(line.split()[0]) for line in table.splitlines()
                            if "DROP" in line and f"dpt:{direct}" in line.split())
            sent = rule_hits > 0
        result = verdict(case, raw, received, sent, drops)
    return dict(rule_hits=rule_hits, case=case, dns=dns, family=family.name, protocol=proto, packets=raw, received=received,
                drops=drops, sends=outcomes, elapsed_us=(time.monotonic_ns()-start)//1000,
                expected=CASES[case], observed=result)


def calibrate():
    if [name for _, name in socket.if_nameindex()] != ["lo"]:
        raise RuntimeError("expected an empty namespace")
    sp.run(["ip", "link", "set", "lo", "up"], check=True)
    failed = False
    for ipv6 in (False, True):
        for tcp in (False, True):
            for dns in (False, True):
                for case in CASES:
                    row = run_case(ipv6, tcp, case, dns)
                    print(json.dumps(row), flush=True)
                    failed |= row["observed"] != row["expected"]
    return failed


if __name__ == "__main__":
    if sys.argv[1:] == ["--child"]:
        if os.stat("/proc/self/ns/net").st_ino == os.stat("/proc/1/ns/net").st_ino:
            raise RuntimeError("refusing the initial network namespace")
        sys.exit(calibrate())
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    from vm import context
    context()
    with args.out.open("x") as out, open(__file__, "rb") as source:
        sp.run(["limactl", "shell", "lab", "--", "sudo", "unshare", "--net",
                "python3", "-", "--child"], stdin=source, stdout=out, check=True, cwd="/", timeout=60)
