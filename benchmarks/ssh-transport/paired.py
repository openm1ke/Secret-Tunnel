"""Summarize an isolated single/dual comparison. No pooling across workloads."""

import argparse
import json
import random
from pathlib import Path
from statistics import median


def summarize(folder):
    pairs = {}
    conditions = set()
    for path in sorted(folder.glob("*.json")):
        if path.name.endswith(".config.json"):
            continue
        if path.name.endswith(".failure.json"):
            raise ValueError(f"Failed attempt: {path.name}")
        row = json.loads(path.read_text())
        conditions.add(tuple(row[k] for k in (
            "route", "scenario", "queue", "tcp_streams", "tcp_budget_kib",
            "voice_lead_seconds", "per_direction_mbps", "added_one_way_delay_ms",
            "window_bytes", "cipher",
        )))
        pair = pairs.setdefault(row["repetition"], {})
        mode = "dual" if row["dual"] else "single"
        voice = row["voice_during_tcp"]
        priority = row["samples"][-1]["priority_bytes"]
        if (mode in pair or row["tcp_budget_kib"] != 64 or row["bridge_errors"]
                or not voice["sent"] or not voice["received"]
                or (row["dual"] and (not priority or min(priority) <= 0))
                or (not row["dual"] and priority is not None)):
            raise ValueError(f"Invalid comparison: {path.name}")
        pair[mode] = dict(tcp_mbps=row["tcp_mbps"], p95_ms=voice["p95_all_received_ms"],
                          sent=voice["sent"], missing=voice["sent"] - voice["received"])
    if len(conditions) != 1 or any(len(p) != 2 for p in pairs.values()):
        raise ValueError("Require complete pairs with identical settings")
    result = {"pairs": pairs, "n": len(pairs)}
    for metric in ("tcp_mbps", "p95_ms"):
        changes = [100 * (p["dual"][metric] / p["single"][metric] - 1) for p in pairs.values()]
        rng = random.Random(20261227)
        boot = sorted(median(rng.choices(changes, k=len(changes))) for _ in range(10000))
        result[metric] = {
            "single": median(p["single"][metric] for p in pairs.values()),
            "dual": median(p["dual"][metric] for p in pairs.values()),
            "paired_change_pct": median(changes),
            "bootstrap_95_pct": [boot[249], boot[9749]],
        }
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    print(json.dumps(summarize(parser.parse_args().folder), indent=2))
