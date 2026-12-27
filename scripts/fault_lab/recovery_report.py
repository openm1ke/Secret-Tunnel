"""Summarize recovery without confusing a listening port with data delivery."""

import argparse
import collections
import json
import math
from pathlib import Path


def control(rows):
    samples = [r for r in rows if r["event"] == "control"]
    if any(r["hits"] or r.get("hits6") for r in samples):
        return "FAIL"
    if not samples or any(
        r["drops"] or not r["direct"] or not r["observed"] for r in samples
    ):
        return "UNKNOWN"
    calibration = [r for r in rows if r["event"] == "calibration"]
    if len(calibration) != 2 or any(
        r["hits"] != 4 or r["drops"] or not r["direct"] or not r["observed"]
        for r in calibration
    ):
        return "UNKNOWN"
    if any("hits6" in r for r in samples + calibration):
        if any(
            not r.get("observed6") or "hits6" not in r for r in samples + calibration
        ):
            return "UNKNOWN"
        if any(r["hits6"] != 4 for r in calibration):
            return "UNKNOWN"
    # Require coverage before, during and after the traffic under test.
    events = [r["event"] for r in rows]
    soak = "soak_start" in events
    marker = "soak_start" if soak else "fault"
    if "released" not in events or marker not in events:
        return "UNKNOWN"
    start, end = events.index(marker), events.index("released")
    if "calibration" not in events[:start] or "calibration" not in events[end:]:
        return "UNKNOWN"
    if "control" not in events[:start] or "control" not in events[end:]:
        return "UNKNOWN"
    if soak:
        rounds = [i for i in range(start, end) if events[i] == "round"]
        return (
            "PASS"
            if rounds
            and all(
                "control" in events[i:j] for i, j in zip(rounds, rounds[1:] + [end])
            )
            else "UNKNOWN"
        )
    pending = 0
    for event in events[start:end]:
        if event == "probe":
            pending += 1
            if pending > 3:
                return "UNKNOWN"
        elif event == "control":
            pending = 0
    return "PASS" if not pending and "probe" in events[start:end] else "UNKNOWN"


def summarize(rows):
    case = rows[0]["case"]
    result = {
        "case": case,
        "delivery": "UNKNOWN",
        "capture": "NOT APPLICABLE",
        "strict": "NOT APPLICABLE",
        "direct_check": control(rows),
    }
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
    if case in {"baseline", "healthy", "brief", "pause20", "downlink", "dns", "rtt", "jitter", "loss"}:
        # A new owner can still deliver every probe after a transient fault.
        # Exclude retirement due to an explicit stop from this separate check.
        running = future[:next((i for i, row in enumerate(future) if row["event"] == "stop"), len(future))]
        result["unexpected_reconnect"] = any(
            row["event"].startswith(("attempt_", "detected_", "retired", "failover", "socks_ready"))
            for row in running
        )
    ready = first("socks_ready", reversed(future))
    # Use the final attempt only for milestones of a successful connection.
    final = future[future.index(attempts[-1]) :] if attempts and ready else []
    auth = first("auth_ok", reversed(final))
    target = 2 if case in ("backup", "blackhole_backup", "both_down") else 1
    probes = [r for r in future if r["event"] == "probe"]
    missed = next((r for r in probes if r["exit"] is None), None)
    threshold = max(origin, (ready or {}).get("us", 0), (missed or {}).get("us", 0))
    times = {}
    kinds = ("tcp", "udp", "dns")
    if case == "both_down" or "before_tcp6" in events:
        kinds += ("tcp6", "udp6")
    for kind in kinds:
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
    if case == "both_down":
        # A late success alone says nothing about the period of joint outage.
        blocked, restored = first("both_blocked"), first("restored")
        before = {r["event"] for r in rows[:events.index("fault")] if r.get("exit") == 1}
        interval = [
            r for r in future
            if blocked and r["us"] >= blocked["us"]
            and (not restored or r["us"] < restored["us"])
        ]
        denied = [r for r in interval if r["event"] == "probe"]
        attempt = first("attempt_backup", interval)
        retried = attempt and first("retry_scheduled", interval[interval.index(attempt) + 1:])
        if any(r["exit"] is not None for r in denied):
            result["outage"] = "FAIL"
        elif (
            restored and retried and {r["kind"] for r in denied} == set(kinds)
            and all("before_" + k in before for k in kinds)
            and first("attempt_backup", future[future.index(restored) + 1:])
            and ready and ready["us"] >= restored["us"]
        ):
            result["outage"] = "PASS"
        else:
            result["outage"] = "UNKNOWN"
    stop = first("stop")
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
    # The worker emits detected_* AFTER retiring and stopping the handle.
    # Record the earliest indication separately, excluding the final shutdown.
    alarm = first("watchdog") or first("retired") or first("detected_")
    alarm_ms = ms(alarm) if causes else None

    def delta(end, begin):
        return round(end - begin, 3) if None not in (end, begin) else None

    result.update(
        alarm_ms=alarm_ms,
        schedule_ms=delta(ms(first("retry_scheduled")), alarm_ms),
        wait_ms=delta(ms(attempts[0]), ms(first("retry_scheduled")))
        if attempts
        else None,
        transport_ms=delta(ms(first("stmux_ready", final)), ms(attempts[-1]))
        if final
        else None,
        data_ms=delta(recovery, ms(ready)),
        after_return_ms=delta(recovery, ms(first("restored")))
        if case in ("silent", "long", "brief", "pause20", "downlink", "readdress", "both_down")
        else None,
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
        case: {"aggregate": aggregate(samples), "runs": samples}
        for case, samples in groups.items()
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folders", type=Path, nargs="+")
    args = parser.parse_args()
    summary = {str(f): report(f) for f in args.folders}
    print(json.dumps(summary, indent=2))
    if any(
        run["delivery"] == "FAIL"
        or run["direct_check"] == "FAIL"
        or (run["case"] == "both_down" and
            (run.get("outage"), run["delivery"], run["direct_check"], run.get("stop")) != ("PASS",) * 4)
        or run.get("unexpected_reconnect")
        or run.get("peak_published", 0) > 1
        for folder in summary.values()
        for case in folder.values()
        for run in case["runs"]
    ):
        raise SystemExit(1)
