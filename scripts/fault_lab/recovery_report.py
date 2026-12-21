"""Summarize recovery without confusing a listening port with data delivery."""

import argparse
import collections
import json
import math
from pathlib import Path


def control(rows):
    samples = [r for r in rows if r["event"] == "control"]
    if any(r["hits"] for r in samples):
        return "FAIL"
    if not samples or any(
        r["drops"] or not r["direct"] or not r["observed"] for r in samples
    ):
        return "UNKNOWN"
    calibration = [r for r in rows if r["event"] == "calibration"]
    if len(calibration) != 2 or any(r["hits"] < 4 or r["drops"] for r in calibration):
        return "UNKNOWN"
    # Require coverage before, during and after the traffic under test.
    events = [r["event"] for r in rows]
    if "released" not in events or "fault" not in events:
        return "UNKNOWN"
    start, end = events.index("fault"), events.index("released")
    if "calibration" not in events[:start] or "calibration" not in events[end:]:
        return "UNKNOWN"
    if "control" not in events[:start] or "control" not in events[end:]:
        return "UNKNOWN"
    if events[start:end].count("control") < math.ceil(
        events[start:end].count("probe") / 3
    ):
        return "UNKNOWN"
    return "PASS" if "probe" in events else "UNKNOWN"


def summarize(rows):
    case = rows[0]["case"]
    result = dict(
        case=case,
        delivery="UNKNOWN",
        capture="NOT APPLICABLE",
        strict="NOT APPLICABLE",
        direct_check=control(rows),
    )
    events = [r["event"] for r in rows]
    if "fault" not in events:
        return result
    future = rows[events.index("fault") :]
    origin = future[0]["us"]

    def ms(row):
        return (row["us"] - origin) / 1000 if row else None

    def first(prefix, source=future):
        return next((r for r in source if r["event"].startswith(prefix)), None)

    attempts = [r for r in future if r["event"].startswith("attempt_")]
    causes = [r["event"][9:] for r in future if r["event"].startswith("detected_")]
    ready = first("socks_ready", reversed(future))
    # Use the final attempt only for milestones of a successful connection.
    final = future[future.index(attempts[-1]) :] if attempts and ready else []
    auth = first("auth_ok", reversed(final))
    target = 2 if case == "backup" else 1
    probes = [r for r in future if r["event"] == "probe"]
    missed = next((r for r in probes if r["exit"] is None), None)
    threshold = max(origin, (ready or {}).get("us", 0), (missed or {}).get("us", 0))
    times = {}
    for kind in ("tcp", "udp", "dns"):
        times[kind] = ms(
            next(
                (
                    r
                    for r in probes
                    if r["us"] >= threshold
                    and r["kind"] == kind
                    and r["exit"] == target
                ),
                None,
            )
        )
    complete = max(times.values()) if None not in times.values() else None
    finished = first("finished")
    if finished and finished.get("shutdown"):
        result["delivery"] = "NOT APPLICABLE"
    elif finished:
        result["delivery"] = (
            "PASS" if finished["delivery"] and complete is not None else "FAIL"
        )
    stop = next((r for r in future if r["event"] == "stop"), None)
    released = first("released")
    clean = (
        stop
        and released
        and first("stopped")
        and not first("attempt_", future[future.index(stop) :])
        and not first("socks_ready", future[future.index(stop) :])
    )
    recovery = complete if (causes or missed) and result["delivery"] == "PASS" else None
    active = 0
    peak = 0
    for event in events:
        if event == "socks_ready":
            active += 1
            peak = max(active, peak)
        if event == "retired":
            active -= 1
    result.update(
        peak_published=peak,
        fault_us=origin,
        detected_ms=ms(first("detected_")),
        causes=causes,
        decision_ms=ms(first("retry_scheduled")),
        attempts_ms=list(map(ms, attempts)),
        retries=len(attempts),
        ssh_ms=ms(auth),
        agent_ms=ms(first("probe_complete", final)),
        stmux_ms=ms(first("stmux_ready", final)),
        socks_ms=ms(ready),
        injection_end_ms=ms(first("restored")),
        first_ok_ms=times,
        expected_exit=target,
        recovery_ms=recovery,
        first_failed_probe_ms=ms(missed),
        observed_outage_ms=round(recovery - ms(missed), 3)
        if missed and recovery
        else None,
        stop="PASS" if clean else "UNKNOWN",
        release_ms=round(ms(released) - ms(stop), 3) if clean else None,
    )
    before, after = first("resources_before", rows), first("resources_after")
    if before and after:
        result["resources"] = {
            k: [before[k], after[k]] for k in ("rss_kib", "sockets", "processes")
        }
        result["resources"]["cpu_ms"] = (
            1000 * (after["cpu_ticks"] - before["cpu_ticks"]) / after["hz"]
        )
    if case == "worker_crash":
        result.update(stop="NOT APPLICABLE", released=bool(released))
    return result


def aggregate(samples):
    values = sorted(
        r["recovery_ms"] for r in samples if r.get("recovery_ms") is not None
    )
    n = len(values)
    return dict(
        n=len(samples),
        delivery=dict(collections.Counter(r["delivery"] for r in samples)),
        retries=sum(r.get("retries", 0) for r in samples),
        recovery_n=n,
        **{
            f"p{p}_ms": values[math.ceil(n * p / 100) - 1] if n >= minimum else None
            for p, minimum in [(50, 2), (95, 20), (99, 100)]
        },
    )


def report(folder):
    groups = collections.defaultdict(list)
    for path in sorted(folder.glob("*.jsonl")):
        rows = [json.loads(line) for line in path.read_text().splitlines()]
        row = summarize(rows)
        groups[row["case"]].append(dict(file=path.name, **row))
    if not groups:
        raise ValueError(f"No measurements in {folder}")
    return {
        case: dict(aggregate=aggregate(samples), runs=samples)
        for case, samples in groups.items()
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folders", type=Path, nargs="+")
    args = parser.parse_args()
    summary = {str(f): report(f) for f in args.folders}
    print(json.dumps(summary, indent=2))
    if any(run["delivery"] == "FAIL" or run["direct_check"] == "FAIL"
           or run.get("peak_published", 0) > 1
           for folder in summary.values() for case in folder.values() for run in case["runs"]):
        raise SystemExit(1)
