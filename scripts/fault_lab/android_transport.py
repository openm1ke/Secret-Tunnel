"""Opt-in passive monitoring of the running Android client. No UI or VPN changes."""

import argparse
import json
import re
import subprocess
import threading
import time
from pathlib import Path

METRICS = [
    "at_ms",
    "bytes_rx",
    "bytes_tx",
    "tcp_errors",
    "tcp_cancelled",
    "tcp_slow",
    "tcp_probe_errors",
    "udp_received",
    "udp_flow_credit",
    "udp_tx_attempts",
    "udp_receive",
    "udp_send",
    "udp_slots",
    "udp_byte_budget",
    "udp_credit_stall_events",
    "receive_slot_rejections",
]
HEARTBEAT = [
    "acknowledged",
    "probes",
    "timeouts",
    "last_ack_age_ms",
    "last_payload_age_ms",
    "p95_rtt_ms",
]
TCP = [
    "at_ms",
    "total_retransmits",
    "bytes_retransmitted",
    "send_queue_bytes",
    "rtt_us",
    "rto_us",
    "unacked_packets",
    "not_sent_bytes",
    "congestion_window_bytes",
]


def counters(data, keys):
    if not isinstance(data, dict):
        return {}
    return {key: data[key] for key in keys if type(data.get(key)) is int}


def parse(line):
    prefix, brace, tail = line.partition("{")
    if not brace:
        return None
    try:
        data = json.loads(brace + tail)
    except (ValueError, RecursionError):
        return None
    if not isinstance(data, dict):
        return None
    if not prefix:
        result = dict(side="tcp", **counters(data.get("outer_tcp"), TCP))
    else:
        match = re.fullmatch(
            r"(client|server) send_q=([0-9]{1,20}) receive_q=([0-9]{1,20}) ", prefix
        )
        if not match:
            return None
        result = dict(
            side=match[1],
            send_q=int(match[2]),
            receive_q=int(match[3]),
            heartbeat=counters(data.get("heartbeat"), HEARTBEAT),
            **counters(data, METRICS),
        )
    return result if "at_ms" in result else None


def collect(adb, seconds, out):
    def pid():
        value = subprocess.run(
            adb + ["shell", "pidof", "dev.secrettunnel.android"],
            check=False,
            capture_output=True,
            timeout=10,
        ).stdout.strip()
        return value.decode() if value.isdigit() else None

    initial = pid()
    if not initial:
        raise RuntimeError("Start the main Secret Tunnel app first")
    command = adb + [
        "logcat",
        "--pid=" + initial,
        "-T",
        "1",
        "-v",
        "raw",
        "-s",
        "SecretTunnelTcp:I",
        "SecretTunnelDiag:I",
    ]
    with (
        out.open("x") as stream,
        subprocess.Popen(
            command, stdout=subprocess.PIPE, text=True, errors="replace"
        ) as proc,
    ):
        start = time.monotonic()
        timer = threading.Timer(seconds, proc.terminate)
        timer.start()
        count = 0
        try:
            for line in proc.stdout:
                sample = parse(line)
                if sample:
                    count += 1
                    print(json.dumps(sample), file=stream, flush=True)
        finally:
            timer.cancel()
            proc.terminate()
            elapsed = time.monotonic() - start
            same = pid() == initial
            print(
                json.dumps(
                    {
                        "event": "end",
                        "samples": count,
                        "elapsed": elapsed,
                        "same_process": same,
                    }
                ),
                file=stream,
            )
        if not count or not same or elapsed < seconds:
            raise RuntimeError(
                "Incomplete observation. Retain the output for diagnosis."
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--seconds", type=int, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 7200:
        parser.error("Choose a duration between 1 and 7200 seconds")
    collect(["adb", "-s", args.serial], args.seconds, args.out)
