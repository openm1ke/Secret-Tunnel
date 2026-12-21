"""Bracket UI observations with numeric Android transport counters. No device I/O."""

import argparse
import itertools
import json
from pathlib import Path

FIELDS = (
    "bytes_rx",
    "bytes_tx",
    "udp_received",
    "tcp_errors",
    "tcp_cancelled",
    "tcp_slow",
    "udp_credit_stall_events",
    "udp_receive",
    "udp_send",
    "udp_slots",
    "udp_byte_budget",
    "receive_slot_rejections",
    "udp_flow_credit",
    "udp_tx_attempts",
    "total_retransmits",
    "bytes_retransmitted",
)


def window(samples, start, end, slack=6500):
    """Report only measured deltas, never interpolate a pause or join across resets."""
    if start >= end:
        return None
    stamps = [s["at_ms"] for s in samples]
    if any(b <= a for a, b in itertools.pairwise(stamps)):
        return None
    left = max((i for i, t in enumerate(stamps) if t <= start), default=-1)
    right = next((i for i, t in enumerate(stamps) if t >= end), None)
    if (
        left < 0
        or right is None
        or start - stamps[left] > slack
        or stamps[right] - end > slack
    ):
        return None
    rows = samples[left : right + 1]
    if any(
        b - a > slack for a, b in zip(stamps[left:right], stamps[left + 1 : right + 1])
    ):
        return None
    delta = {}
    for key in (*FIELDS, "timeouts", "acknowledged"):
        values = [
            s.get("heartbeat", {}).get(key)
            if key in ("timeouts", "acknowledged")
            else s.get(key)
            for s in rows
        ]
        if not all(type(v) is int and v >= 0 for v in values):
            continue
        if any(b < a for a, b in itertools.pairwise(values)):
            return None
        delta[key] = values[-1] - values[0]
    if not delta:
        return None
    return {
        "before_ms": start - stamps[left],
        "after_ms": stamps[right] - end,
        "delta": delta,
    }


def report(trace, transitions, offset):
    valid = bool(
        trace
        and trace[-1].get("event") == "end"
        and trace[-1].get("same_process") is True
        and trace[-1].get("samples") == len(trace) - 1
    )
    # The server clock can differ from both Android and the test host.
    series = {
        side: [s for s in trace if s.get("side") == side] for side in ("client", "tcp")
    }
    groups = []
    last = None
    for row in transitions:
        if "swipes" in row:
            last = row if row.get("vpn") is True else None
        elif "motion" in row and last:
            start, end = last["host_ms"] + offset, row["host_ms"] + offset
            groups.append(
                dict(
                    swipe=last["swipes"],
                    elapsed_ms=end - start,
                    low_motion=row["motion"] < 1.6
                    and row.get("retry") is not None
                    and row["retry"] < 1.6,
                    **{
                        side: window(samples, start, end) if valid else None
                        for side, samples in series.items()
                    },
                )
            )
            last = None
    return {"complete_trace": valid, "device_minus_host_ms": offset, "groups": groups}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    folder = parser.parse_args().folder
    device, host = map(int, (folder / "clock").read_text().split())

    def read(name):
        return [json.loads(s) for s in (folder / name).read_text().splitlines()]

    print(
        json.dumps(
            report(read("trace.jsonl"), read("transitions.jsonl"), device - host),
            indent=2,
        )
    )
