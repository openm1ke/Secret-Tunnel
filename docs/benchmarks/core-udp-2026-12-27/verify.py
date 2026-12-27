"""Recompute the live portion of summary.json offline from this run's packet logs."""

import json
import math
import random
import zipfile
from pathlib import Path
from statistics import median

ROOT = Path(__file__).parent
BUILDS = ("current", "next")


def require(ok, label):
    if not ok:
        raise ValueError(label)


def verify_pair(row):
    packets = row["voice"]["packets"]
    require(len(packets) == row["sent"] == row["voice"]["sent"] == 150, "UDP schedule")
    require(sum(p["rtt_ms"] is not None for p in packets)
            == row["received"] == row["voice"]["received"], "UDP receipt")
    loaded = [p for p in packets if row["begin_ms"] <= p["sent_ms"] <= row["end_ms"]]
    delays = sorted(p["rtt_ms"] for p in loaded if p["rtt_ms"] is not None)
    require(len(loaded) == row["loaded"] and len(delays) == row["loaded_ok"] > 0, "UDP overlap")
    require(round(delays[math.ceil(.95 * len(delays)) - 1], 3) == row["p95_ms"], "UDP p95")
    streams = row["tcp"]
    require([s["bytes"] for s in streams] == [524288, 524288], "TCP lengths")
    speed = 8 * sum(s["bytes"] for s in streams) / max(s["seconds"] for s in streams) / 1e6
    require(round(speed, 3) == row["mbps"], "TCP rate")


def summarize(events, checks):
    order = [(n, build) for n in range(4) for build in BUILDS[::1 if n % 2 == 0 else -1]]
    pairs = [r for r in events if r["event"] == "pair"]
    require([(r["n"], r["build"]) for r in pairs] == order, "AB/BA order")
    require([r["event"] for r in events] ==
            ["ready"] * 2 + ["pair"] * 8 + ["end"] * 2 + ["observer_stopped"], "session lifecycle")
    for row in pairs:
        verify_pair(row)
    result = {}
    for build in BUILDS:
        phases = [c for c in checks if c["build"] == build]
        require(len(phases) == 4 and "start_ms" in phases[0], "startup")
        require(sorted(c["phase"] for c in phases[1:] if c["passed"]) ==
                ["dns_tcp", "dns_udp", "tls_https"], "DNS and HTTPS")
        ready, end = [e for e in events if e.get("build") == build and e["event"] != "pair"]
        require(ready["event"] == "ready" and end["heartbeats"] > 0, "heartbeat")
        rows = [r for r in pairs if r["build"] == build]
        result[build] = dict(
            bytes=sum(s["bytes"] for r in rows for s in r["tcp"]),
            heartbeat_acks=end["heartbeats"], drops=end["drops"], server_drops=end["server_drops"],
            median_mbps=median(r["mbps"] for r in rows),
            median_loaded_p95_ms=median(r["p95_ms"] for r in rows),
            **{k: sum(r[k] for r in rows) for k in ("sent", "received", "loaded", "loaded_ok")})
    for metric in ("mbps", "p95_ms"):
        base, candidate = [[r[metric] for r in pairs if r["build"] == b] for b in BUILDS]
        changes = [100 * (y / x - 1) for x, y in zip(base, candidate)]
        rng = random.Random(20261227)
        boot = sorted(median(rng.choices(changes, k=len(changes))) for _ in range(10000))
        result[metric] = dict(paired_change_pct=median(changes), ci95_pct=[boot[249], boot[9749]])
    return result


if __name__ == "__main__":
    with zipfile.ZipFile(ROOT / "raw.zip") as archive:
        runs, probes = [[json.loads(line) for line in archive.read(name).splitlines()]
                        for name in ("prod.jsonl", "checks.jsonl")]
    require(len(runs) == 26 and len(probes) == 16, "incomplete or unexpected sessions")
    expected = json.loads((ROOT / "summary.json").read_text())["production"]
    for region in ("fr", "de"):
        actual = summarize([r for r in runs if r["region"] == region],
                           [c for c in probes if c["region"] == region])
        require(actual == expected[region], region)
        print(region, "OK")
