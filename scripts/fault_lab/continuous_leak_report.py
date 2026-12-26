"""Conservative source classification for continuous UID probes and a test witness."""

import argparse
import collections
import itertools
import json
from pathlib import Path


def report(selected, control, witness, events):
    stamps = {r["stage"]: r["host_ms"] for r in events}
    start = stamps.get("start", 0)
    first = stamps.get("wifi_disable", 0)
    end = stamps.get("end", 0)
    has_window = "start" in stamps and start < first < end
    logs = collections.defaultdict(list)
    for row in witness:
        logs[row["token"]].append(row)
    selected_tokens = {r["token"] for r in selected if "token" in r}
    control_tokens = {r["token"] for r in control if "token" in r}
    if selected_tokens & control_tokens:
        return {"error": "probe identifiers overlap", "finished": False}
    finished = all(a and a[-1].get("event") == "finished" for a in (selected, control))
    known_exits = {
        row["source_id"]
        for r in selected
        if r.get("lane") in (0, 1) and r["ok"]
        and start <= r["start_ms"] and r["end_ms"] < first
        for row in logs[r["token"]]
    }
    result = {}
    for lane in range(6):
        s = [r for r in selected if r.get("lane") == lane]
        c = [r for r in control if r.get("lane") == lane]
        baseline = [r for r in s if r["ok"] and start <= r["start_ms"] and r["end_ms"] < first]
        baseline_logs = [w for r in baseline for w in logs[r["token"]]]
        exits = {w["source_id"] for w in baseline_logs}
        direct = {w["source_id"] for r in c if r.get("vpn") is False for w in logs[r["token"]]}
        leaked = [
            r for r in s if any(w["source_id"] in direct for w in logs[r["token"]])
        ]
        # Check timestamp coverage, not just totals. Per-UID lane starts at most
        # 500 ms apart in healthy conditions; gaps and failed control are explicit.
        max_gap = max(
            (b["start_ms"] - a["start_ms"] for a, b in itertools.pairwise(s)),
            default=None,
        )
        near_control = sum(
            any(
                abs(t["start_ms"] - r["start_ms"]) <= 1000
                and t.get("vpn") is False
                and t["ok"]
                and logs[t["token"]]
                for t in c
            )
            for r in s
        )
        verdict = "FAIL" if leaked else "UNKNOWN"
        # A witness log can exist for a timed-out control, or only before
        # handover. Neither establishes that the direct path stayed usable.
        covered = (
            finished and has_window and bool(s) and near_control == len(s)
            and s[0]["start_ms"] <= start + 1000
            and s[-1]["start_ms"] >= end - 1000
            and max_gap is not None and max_gap <= 1000
            and all(r.get("vpn") is True for r in s)
            and all(a["start_ms"] <= b["start_ms"] for a, b in itertools.pairwise(s))
        )
        if not leaked and covered and exits and direct and exits.isdisjoint(direct):
            verdict = "NO_DIRECT_OBSERVED"
        elif (
            not leaked
            and covered
            and lane >= 4
            and known_exits
            and direct
            and known_exits.isdisjoint(direct)
        ):
            verdict = "NO_DIRECT_TO_FIXTURE_OBSERVED"

        result[str(lane)] = {
            "samples": len(s),
            "successful": sum(r["ok"] for r in s),
            "controls": len(c),
            "control_successful": sum(r["ok"] for r in c),
            "baseline_sources": len(exits),
            "direct_sources": len(direct),
            "direct_hits": len(leaked),
            "samples_with_near_successful_control": near_control,
            "max_start_gap_ms": max_gap,
            "verdict": verdict,
        }
    return {
        "lanes": result,
        "finished": finished,
        "scope": "Numeric fixture TCP/UDP and explicit DNS sockets; no inference for unobserved system resolver traffic.",
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("folder", type=Path)
    folder = p.parse_args().folder

    def read(name):
        return list(map(json.loads, (folder / name).read_text().splitlines()))

    print(
        json.dumps(
            report(
                read("selected.jsonl"),
                read("control.jsonl"),
                read("witness.jsonl"),
                read("events.jsonl"),
            ),
            indent=2,
        )
    )
