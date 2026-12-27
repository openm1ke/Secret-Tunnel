"""Simultaneous SSH exit measurements. No profile, DNS or routing changes."""
import argparse
import concurrent.futures as cf
import json
import math
import statistics
import time
from pathlib import Path

import matrix

STAGES = ("both", "left", "right", "both", "right", "left", "both", "both")
SIZE = 512 * 1024


def run(routes, pps, emit):
    """Use two existing check_route listeners and their remote loopback responders."""
    if not __debug__:
        raise RuntimeError("Enable Python assertions for matrix payload validation")
    if len(routes) != 2 or len({p[0] for p in routes.values()}) != 2:
        raise ValueError("Two distinct SOCKS listeners required")
    if any(not 1 <= port <= 65535 for ports in routes.values() for port in ports):
        raise ValueError("Invalid port")
    with cf.ThreadPoolExecutor(6) as pool:
        start = time.monotonic() + 1.5
        emit(event="ready", pps=pps, size=SIZE)
        voices = {h: pool.submit(matrix.voice, socks, "127.0.0.1", udp, 34, start,
                                 packets_per_second=pps, start_at=start)
                  for h, (socks, tcp, udp) in routes.items()}
        for i, stage in enumerate(STAGES):
            time.sleep(max(0, start + 1 + 4 * i - time.monotonic()))
            for job in voices.values():
                if job.done():
                    job.result()
                    raise RuntimeError("UDP schedule ended before loads")
            jobs = {}
            for side, (socks, tcp, udp) in routes.items():
                if stage in ("both", side):
                    jobs[side] = [pool.submit(matrix.tcp_load, socks, "127.0.0.1", tcp, SIZE)
                                  for _ in range(2)]
            for side, pending in jobs.items():
                loads = [job.result(timeout=12) for job in pending]
                for load in loads:
                    load["end_ms"] = 1000 * (load.pop("finished_monotonic") - start)
                emit(event="load", region=side, stage=stage, i=i, loads=loads)
        for side, future in voices.items():
            emit(event="voice", region=side, **future.result())
    emit(event="closed")


def p95(values):
    return sorted(values)[math.ceil(.95 * len(values)) - 1] if values else None


def summarize(rows, region):
    if (not rows or rows[-1]["event"] != "closed" or
            any(r["event"] == "failed" for r in rows)):
        raise ValueError("Failed or unfinished measurement")
    local = [r for r in rows if r.get("region") == region]
    voice, = [r for r in local if r["event"] == "voice"]
    packets = voice["packets"]
    if (len(packets) != voice["sent"] or
            sum(p["rtt_ms"] is not None for p in packets) != voice["received"]):
        raise ValueError("Inconsistent UDP totals")
    loads = [r for r in local if r["event"] == "load"]
    windows = []
    for row in loads:
        bodies = row["loads"]
        if [b["bytes"] for b in bodies] != [SIZE, SIZE] or any(b["seconds"] <= 0 for b in bodies):
            raise ValueError("Incomplete TCP workload")
        begin = min(b["end_ms"] - 1000 * b["seconds"] for b in bodies)
        end = max(b["end_ms"] for b in bodies)
        if not (0 <= begin < end <= packets[-1]["sent_ms"]):
            raise ValueError("TCP workload outside UDP schedule")
        windows.append((begin, end))
    if not windows or len(set(r["i"] for r in loads)) != len(windows):
        raise ValueError("Missing or repeated TCP workload")
    speeds = [16 * SIZE / (end - begin) / 1000 for begin, end in windows]
    during, outside = [], []
    for p in packets:
        loaded = any(a <= p["sent_ms"] <= b for a, b in windows)
        if p["rtt_ms"] is not None:
            (during if loaded else outside).append(p["rtt_ms"])
    if not during or not outside:
        raise ValueError("No control or load responses")
    return dict(sent=voice["sent"], received=voice["received"], tcp_bytes=2 * SIZE * len(loads),
                tcp_mbps=statistics.median(speeds), speeds=speeds, loaded_received=len(during),
                p95_loaded_ms=p95(during), p95_outside_ms=p95(outside))


def report(rows, sides=("left", "right")):
    ready, = [r for r in rows if r["event"] == "ready"]
    result = {}
    for alias, side in zip(("left", "right"), sides, strict=True):
        expected = [i for i, stage in enumerate(STAGES) if stage in ("both", alias)]
        actual = [r["i"] for r in rows if r["event"] == "load" and r["region"] == side]
        if expected != actual:
            raise ValueError("Incomplete stage schedule")
        result[side] = summarize(rows, side)
        if result[side]["sent"] != 34 * ready["pps"]:
            raise ValueError("Incomplete packet schedule")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for side in ("left", "right"):
        parser.add_argument("--" + side, nargs=3, type=int, metavar=("SOCKS", "TCP", "UDP"), required=True)
    parser.add_argument("--pps", type=int, choices=[8, 50], default=50)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    with args.out.open("x") as out:
        def emit(**row):
            print(json.dumps(row), file=out, flush=True)

        try:
            run(dict(left=args.left, right=args.right), args.pps, emit)
            result = report(list(map(json.loads, args.out.read_text().splitlines())))
        except BaseException as error:
            emit(event="failed", reason=type(error).__name__)
            raise
    print(json.dumps(result, indent=2))
