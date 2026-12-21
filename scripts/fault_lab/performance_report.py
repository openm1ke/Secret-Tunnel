"""Recompute descriptive statistics from the original JSONL files, including failures."""

import argparse
import json
import math
import statistics
from collections import Counter, defaultdict
from pathlib import Path

if __package__:
    from . import recovery_report, soak
else:
    import recovery_report
    import soak


def stats(values):
    data = sorted(v for v in values if v is not None)
    n = len(data)
    if not n:
        return {"n": 0}
    out = {
        "n": n,
        "min": data[0],
        "max": data[-1],
        "mean": statistics.mean(data),
        "p50": statistics.median(data),
        "sd": statistics.stdev(data) if n > 1 else None,
    }
    for p in (90, 95, 99):
        if n >= {90: 10, 95: 20, 99: 100}[p]:
            out[f"p{p}"] = data[math.ceil(n * p / 100) - 1]
    return {k: round(v, 5) if isinstance(v, float) else v for k, v in out.items()}


def rate(success, total):
    return {"ok": success, "n": total, "rate": success / total if total else None}


def events(rows, key):
    return [r for r in rows if r["event"] == key]


def first(rows, key):
    return next((r for r in rows if r["event"] == key), {})


def recover(rows):
    result = recovery_report.summarize(rows)
    result["dual_control"] = any("hits6" in r for r in rows)
    result["harness_error"] = first(rows, "harness_error").get("code")
    result["load1"] = first(rows, "fault").get("load1")
    return result


def recovery_summary(group):
    fields = (
        "alarm_ms",
        "detected_ms",
        "schedule_ms",
        "wait_ms",
        "transport_ms",
        "data_ms",
        "recovery_ms",
        "first_failed_probe_ms",
        "observed_outage_ms",
        "after_return_ms",
        "release_ms",
        "load1",
    )
    status = Counter(r["delivery"] for r in group)
    case = group[0]["case"]
    complete = [r for r in group if r["delivery"] == "PASS"]
    out = dict(
        success=rate(status["PASS"], len(group)),
        delivery=status,
        capture=Counter(r["direct_check"] for r in group),
        dual_control=sum(r["dual_control"] for r in group),
        stop=Counter(r.get("stop", "UNKNOWN") for r in group),
        peak_published=max(r.get("peak_published", 0) for r in group),
        retries=Counter(str(r.get("retries", "unknown")) for r in group),
        first_cause=Counter(r["causes"][0] for r in group if r.get("causes")),
        errors=Counter(r["harness_error"] for r in group if r["harness_error"]),
        **{k: stats(r.get(k) for r in group) for k in fields},
    )
    if case in (
        "healthy",
        "baseline",
        "jitter",
        "loss",
        "rtt",
        "brief",
        "pause20",
        "downlink",
        "dns",
    ):
        # A retry during a reversible fault is a cost proxy, not a population FPR.
        out["reconnected"] = rate(
            sum(bool(r.get("retries")) for r in complete), len(complete)
        )
        if case == "healthy":
            out["false_positive_rate"] = out["reconnected"]["rate"]
    return out


def soak_summary(rows):
    start = first(rows, "soak_start")
    end = first(rows, "soak_end")
    rounds = events(rows, "round")
    controls = recovery_report.control(rows)
    seconds = start.get("seconds", 0)
    full = bool(
        seconds
        and end.get("duration", 0) >= seconds
        and first(rows, "finished")
        and not first(rows, "harness_error")
    )
    mixed = sum(len({r[k] for k in soak.KINDS if r[k] is not None}) > 1 for r in rounds)
    wrong = sum(
        any(r[k] not in (None, r["expected"]) for k in soak.KINDS) for r in rounds
    )
    checkpoints = {
        r["elapsed"] for r in rounds if r["elapsed"] % 150 in soak.CHECKPOINTS
    }
    expected = {s for s in range(seconds) if s % 150 in soak.CHECKPOINTS}
    missing = sorted(expected - checkpoints)
    counts = Counter(r["event"] for r in rows)
    active = peak = 0
    for r in rows:
        active += (r["event"] == "socks_ready") - (r["event"] == "retired")
        peak = max(active, peak)
    passed = (
        full
        and first(rows, "finished").get("delivery")
        and not missing
        and not wrong
        and peak == 1
        and active == 0
        and counts["released"] == 1
        and controls == "PASS"
        and counts["agent_kill"]
        == counts["switch"]
        == counts["limited"]
        == seconds // 150
    )
    resources = events(rows, "resources")
    return {
        "reaped": sum(r.get("reaped", 0) for r in resources),
        "status": "PASS" if passed else "FAIL" if end else "INCOMPLETE",
        "seconds": seconds,
        "end": end,
        "controls": controls,
        "missing": missing,
        "mixed": mixed,
        "wrong": wrong,
        "peak_published": peak,
        "rounds": len(rounds),
        "counts": counts,
        "per_kind": {
            k: rate(sum(r[k] == r["expected"] for r in rounds), len(rounds))
            for k in soak.KINDS
        },
        "client": {
            k: {
                "first": resources[0][k],
                "last": resources[-1][k],
                "peak": max(r[k] for r in resources),
            }
            for k in ("fds", "rss_kib", "sockets", "threads", "processes", "cpu_ticks")
            if resources
        },
    }


def tcp_ok(mode, row):
    expected = min(64, row["count"]) if mode == "limit" else row["count"]
    return row["accepted"] == row["verified"] == expected


def benchmark(rows):
    mode = rows[0]["case"]
    capture = first(rows, "capture")
    packets = capture.get("packets")
    verdict = (
        "NOT APPLICABLE"
        if mode == "direct"
        else (
            "FAIL"
            if packets and packets > 2
            else "PASS"
            if packets == 2
            and capture.get("before")
            and capture.get("after")
            and capture.get("drops") == 0
            else "UNKNOWN"
        )
    )
    trials = events(rows, "repeat")
    good = [r for r in trials if tcp_ok(mode, r)]
    profiles = events(rows, "profile")
    profiles_by_stage = {r["stage"]: r for r in profiles}
    cost = {}
    for role in ("clients", "agents"):
        a = profiles_by_stage.get("repeat_start", {}).get(role, [])
        b = profiles_by_stage.get("repeated", {}).get(role, [])
        if len(a) == len(b) == 1 and a[0] and b[0]:
            delta = {
                k: b[0][k] - a[0][k]
                for k in ("syscw", "syscr", "read_chars", "write_chars", "cpu_ticks")
            }
            delta["cpu_ms"] = 1000 * delta["cpu_ticks"] / a[0]["hz"]
            cost[role] = delta
    levels = events(rows, "tcp")
    return {
        "completed": bool(first(rows, "finished").get("completed")),
        "error": first(rows, "harness_error").get("code"),
        "capture": verdict,
        "env": first(rows, "env"),
        "owner_ms": [r["start_ms"] for r in events(rows, "owner")],
        "restored_agents": {
            str(r["count"]): len(r["agents"])
            for r in profiles
            if r["stage"] == "restored"
        },
        "peer_survived": bool(first(rows, "peer_survived"))
        if mode == "multi"
        else None,
        "restart": first(rows, "restart"),
        "tcp_ok": bool(levels) and all(tcp_ok(mode, r) for r in levels + trials),
        "tcp": [
            {
                "count": r["count"],
                "verified": r["verified"],
                "accepted": r["accepted"],
                "mbps": r["mbps"],
                "errors": Counter(r["errors"]),
                "open_ms": stats(r["open_ms"]),
                "transfer_ms": stats(r["transfer_ms"]),
            }
            for r in levels
        ],
        "udp": [
            {
                "burst": r["burst"],
                "loss": r["sent"] - r["received"],
                "sent": r["sent"],
                "mbps": r["mbps"],
                "jitter_ms": r["jitter_ms"],
                "rtt_ms": stats(r["rtt_ms"]),
            }
            for r in events(rows, "udp")
        ],
        "repeated": {
            "success": rate(len(good), len(trials)),
            "mbps": stats(r["mbps"] for r in good),
            "open_ms": stats(v for r in good for v in r["open_ms"]),
            "cost": cost,
        },
        "resources": {
            role: {
                k: stats(p[k] for r in profiles for p in r[role] if p)
                for k in ("fds", "rss_kib", "threads")
            }
            for role in ("agents", "clients")
        },
        "held": [
            {
                "count": r["count"],
                "agents": len(r["agents"]),
                "agent_sockets": [p["sockets"] for p in r["agents"] if p],
                "active": [m.get("active") for m in r["mux"]],
            }
            for r in profiles
            if r["stage"] == "held"
        ],
        "remaining_agents": len(profiles_by_stage["stopped"]["agents"])
        if "stopped" in profiles_by_stage
        else None,
    }


def micro(rows):
    groups = defaultdict(list)
    for r in rows:
        if not r["warmup"]:
            key = "/".join(str(r[k]) for k in ("chunk", "buffer", "window", "mux"))
            groups[key].append(r["result"])
    return {
        key: {
            "success": rate(sum("mbps" in r for r in g), len(g)),
            "mbps": stats(r.get("mbps") for r in g),
            "open_ns": stats(r.get("open_ns") for r in g),
            "batches": stats((r.get("stats") or {}).get("batches") for r in g),
        }
        for key, g in groups.items()
    }


def report(folder):
    groups = defaultdict(list)
    experiments = defaultdict(list)
    out = {"soak": {}, "bench": {}, "micro": {}, "incomplete": []}
    files = sorted(folder.rglob("*.jsonl"))
    if not files:
        raise ValueError("no raw measurements")
    for path in files:
        key = path.relative_to(folder).as_posix()
        rows = []
        with path.open() as stream:
            for line in stream:
                try:
                    rows.append(json.loads(line))
                except json.JSONDecodeError:
                    out["incomplete"].append(key)
                    break
        if not rows:
            if key not in out["incomplete"]:
                out["incomplete"].append(key)
            continue
        if "observed" in rows[0] and "packets" in rows[0]:
            out.setdefault("calibration", {})[key] = rate(
                sum(r["expected"] == r["observed"] for r in rows), len(rows)
            )
            continue
        if "attempt" in rows[0]:
            expected = sum("case" in r and "observed" not in r for r in rows)
            out.setdefault("startup", {})[key] = rate(
                sum(bool(r.get("matches")) for r in rows), expected
            )
            continue
        if "mux" in rows[0]:
            out["micro"][key] = micro(rows)
            continue
        case = rows[0]["case"]
        if not first(rows, "finished") and key not in out["incomplete"]:
            out["incomplete"].append(key)
        if case == "soak":
            out["soak"][key] = soak_summary(rows)
        elif first(rows, "env") or first(rows, "owner"):
            result = benchmark(rows)
            out["bench"][key] = result
            # Keep each owner as one observation, including failed launches.
            experiments[(key.split("/")[0], case)].append(result)
        else:
            group = "/".join(
                [key.split("/")[0], rows[0].get("policy", "current"), case]
            )
            groups[group].append(recover(rows))
    out["recovery"] = {k: recovery_summary(g) for k, g in sorted(groups.items())}
    out["experiments"] = {}
    for (series, case), runs in sorted(experiments.items()):
        out["experiments"][series + "/" + case] = {
            "success": rate(
                sum(
                    r["completed"]
                    and r["tcp_ok"]
                    and not r["error"]
                    and r["capture"] in ("PASS", "NOT APPLICABLE")
                    for r in runs
                ),
                len(runs),
            ),
            "start_ms": stats(t for r in runs for t in r["owner_ms"]),
            "udp_rtt_p50_ms": stats(
                u["rtt_ms"].get("p50")
                for r in runs
                for u in r["udp"]
                if u["burst"] == 1
            ),
            "udp_mbps": stats(
                u["mbps"] for r in runs for u in r["udp"] if u["burst"] == 32
            ),
            "lost": sum(u["loss"] for r in runs for u in r["udp"]),
            "sent": sum(u["sent"] for r in runs for u in r["udp"]),
        }
    out["files"] = len(files)
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    print(json.dumps(report(parser.parse_args().folder), indent=2, sort_keys=True))
