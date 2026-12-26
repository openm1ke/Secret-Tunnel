"""Conservative source classification for continuous UID probes and a test witness."""

import argparse
import collections
import itertools
import json
from pathlib import Path


def report(selected, control, witness, events):
    clock = "device_ms" if all("device_ms" in r for r in events) else "host_ms"
    stamps = {r["stage"]: r[clock] for r in events}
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
    # Older captures only contain IPv4 DNS. Never treat a missing lane
    # from an opted-in dual-stack capture as a successful negative.
    dual_dns = any(r.get("lane", -1) >= 6 for rows in (selected, control) for r in rows)
    transitions = [
        (r[clock], "cellular" if r["stage"].startswith("wifi_disable") else "wifi")
        for r in events if r["stage"].startswith(("wifi_disable", "wifi_enable"))
    ]
    path_tracked = any("path" in r for r in control)
    for lane in range(8 if dual_dns else 6):
        s = [r for r in selected if r.get("lane") == lane]
        c = [r for r in control if r.get("lane") == lane]
        family = 6 if lane in (2, 3, 6, 7) else 4

        protocol = "dns" if lane >= 4 else "echo"
        transport = "udp" if lane % 2 else "tcp"

        def consistent(w, *, via_exit=False):
            # Legacy captures omit transport/protocol. New witnesses record both.
            return (
                ((via_exit and lane >= 4) or w.get("family", family if not path_tracked else None) == family)
                and w.get("protocol", protocol) == protocol
                and w.get("transport", transport) == transport
            )

        def direct_confirmed(row):
            # DNS may be rewritten inside the tunnel. A direct control must
            # reach the requested family, including for DNS sent over IPv6.
            return (
                row.get("vpn") is False and row["ok"]
                and (not path_tracked or row.get("path") in ("wifi", "cellular"))
                and any(consistent(w) for w in logs[row["token"]])
            )

        controls_ok = [r for r in c if direct_confirmed(r)]
        baseline = [r for r in s if r["ok"] and start <= r["start_ms"] and r["end_ms"] < first]
        baseline_logs = [w for r in baseline for w in logs[r["token"]]]
        exits = {w["source_id"] for w in baseline_logs}
        direct = {w["source_id"] for r in c if r.get("vpn") is False for w in logs[r["token"]]}
        leaked = [
            r for r in s if any(w["source_id"] in direct for w in logs[r["token"]])
        ]
        # Missing echo evidence or a changed exit may conceal a different
        # physical path. Keep direct hits decisive even on incomplete captures.
        unclassified = [
            r for r in s
            if (r["ok"] and not logs[r["token"]] and (lane < 4 or exits))
            or any(not consistent(w, via_exit=True) or w["source_id"] not in exits
                   for w in logs[r["token"]])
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
                for t in controls_ok
            )
            for r in s
        )
        # A Wi-Fi toggle alone does not establish that the handset used LTE.
        # Check each leg against the unprotected UID and independent witness.
        paths = []
        if path_tracked:
            stages = [(start, "wifi"), *transitions]
            for (begin, expected), stop in zip(stages, [t for t, _ in transitions] + [end]):
                def seen(r):
                    return begin <= r["start_ms"] and r["end_ms"] < stop and r["ok"]

                paths.append({
                    "expected": expected,
                    "controls": sum(
                        seen(r) and r.get("path") == expected for r in controls_ok
                    ),
                    "delivered": sum(seen(r) and r.get("vpn") is True for r in s),
                })
        verdict = "FAIL" if leaked else "UNKNOWN"
        # A witness log can exist for a timed-out control, or only before
        # handover. Neither establishes that the direct path stayed usable.
        covered = (
            finished and has_window and bool(s) and not unclassified and near_control == len(s)
            and all(p["controls"] > 0 for p in paths)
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
            "unclassified_selected": len(unclassified),
            "witnessed_controls": len(controls_ok),
            "witnessed_selected": sum(bool(logs[r["token"]]) for r in s),
            "witnessed_selected_timeouts": sum(
                not r["ok"] and bool(logs[r["token"]]) for r in s
            ),
            "samples_with_near_successful_control": near_control,
            "max_start_gap_ms": max_gap,
            "verdict": verdict,
            "legs": paths,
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
