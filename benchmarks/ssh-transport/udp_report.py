"""Summarize checked UDP burst files. Timing unit is one complete 32-packet group."""

import argparse
import json
import random
from pathlib import Path
from statistics import median


def summarize(path):
    groups = {}
    for line in path.read_text().splitlines():
        row = json.loads(line)
        key = row["size"], row["repeat"], row["build"], row["group"]
        if key in groups or row["received"] != 32 or row["ns"] <= 0:
            raise ValueError(f"Duplicate or incomplete burst {key}")
        groups[key] = row["ns"] / 1000
    expected = {(size, repeat, build, group) for size in (160, 1200)
                for repeat in range(10) for build in ("base", "candidate") for group in range(101)}
    if groups.keys() != expected:
        raise ValueError("Missing or unexpected burst")
    result = {}
    for size in (160, 1200):
        times = {}
        for build in ("base", "candidate"):
            # Exclude the first, warm-up burst of each new SOCKS association.
            runs = [sorted(groups[size, repeat, build, i] for i in range(1, 101))
                    for repeat in range(10)]
            times[build] = dict(p50_us=[median(run) for run in runs],
                                p95_us=[run[94] for run in runs])
        stats = {}
        for metric in ("p50_us", "p95_us"):
            base, candidate = [times[k][metric] for k in ("base", "candidate")]
            delta = [100 * (b / a - 1) for a, b in zip(base, candidate)]
            rng = random.Random(20261227)
            boot = sorted(median(rng.choices(delta, k=len(delta))) for _ in range(10000))
            stats[metric] = dict(base=median(base), candidate=median(candidate),
                                 change_pct=median(delta), ci95_pct=[boot[249], boot[9749]])
        result[size] = stats
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    print(json.dumps({f.name: summarize(f) for f in parser.parse_args().files}, indent=2))
