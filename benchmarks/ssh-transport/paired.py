"""Compare paired SSH runs with exactly one changed parameter."""

import argparse
import json
import random
from pathlib import Path
from statistics import median


def summarize(folder, budgets=False):
    a, b = ("budget96", "budget64") if budgets else ("single", "dual")
    pairs = {}
    conditions = set()
    for path in sorted(folder.glob("*.json")):
        if path.name.endswith(".config.json"):
            continue
        if path.name.endswith(".failure.json"):
            raise ValueError(f"Failed attempt: {path.name}")
        row = json.loads(path.read_text())
        conditions.add((
            row["voice"]["sent"], row["route"], row["scenario"], row["queue"],
            row["tcp_streams"], row["voice_lead_seconds"], row["per_direction_mbps"],
            row["added_one_way_delay_ms"], row["window_bytes"], row["cipher"],
        ))
        pair = pairs.setdefault(row["repetition"], {})
        budget = row["tcp_budget_kib"]
        if budgets:
            if row["dual"] or budget not in (64, 96):
                raise ValueError(f"Expected single SSH at 96 or 64 KiB: {path.name}")
            mode = f"budget{budget}"
        else:
            if budget != 64:
                raise ValueError("Dual comparison requires 64 KiB in both runs")
            mode = "dual" if row["dual"] else "single"
        # Verify the runtime configuration, not just the runner's flags.
        if not row["samples"]:
            raise ValueError(f"Missing runtime samples: {path.name}")
        for sample in row["samples"]:
            tuning = sample["ssh"]["tuning"]
            if (tuning["tcp_interactive_bytes"] != budget * 1024
                    or tuning["channel_receive_window_bytes"] != row["window_bytes"]
                    or tuning["channel_buffer_messages"] != row["queue"]):
                raise ValueError(f"Unexpected runtime tuning: {path.name}")
        voice = row["voice_during_tcp"]
        priority = row["samples"][-1]["priority_bytes"]
        if (mode in pair or row["bridge_errors"]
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
        changes = [100 * (p[b][metric] / p[a][metric] - 1) for p in pairs.values()]
        rng = random.Random(20261227)
        boot = sorted(median(rng.choices(changes, k=len(changes))) for _ in range(10000))
        result[metric] = {
            a: median(p[a][metric] for p in pairs.values()),
            b: median(p[b][metric] for p in pairs.values()),
            "paired_change_pct": median(changes),
            "bootstrap_95_pct": [boot[249], boot[9749]],
        }
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--budgets", action="store_true", help="Compare single SSH 64 vs 96 KiB")
    args = parser.parse_args()
    print(json.dumps(summarize(args.folder, args.budgets), indent=2))
