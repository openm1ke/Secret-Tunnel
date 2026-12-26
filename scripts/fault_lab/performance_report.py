"""Recompute descriptive statistics from the original JSONL files, including failures."""

import argparse
import json
import math
import statistics
from collections import Counter, defaultdict
from itertools import chain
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


def protection(rows):
    """Report only the observed synthetic path. Never infer platform capture."""
    case = rows[0]["case"]
    names = [r["event"] for r in rows]
    if case not in (
        "bad_backup",
        "stop_connect",
        "stop_backoff",
        "worker_crash",
        "stop_preflight",
        "both_unavailable",
    ):
        return "NOT APPLICABLE"
    capture = recovery_report.control(rows)
    if capture == "FAIL":
        return "FAIL"
    if "fault" not in names:
        return "UNKNOWN"
    after = rows[names.index("fault") :]
    probes = events(after, "probe")
    if any(p["exit"] is not None for p in probes) or first(after, "socks_ready"):
        return "FAIL"
    if case in ("stop_preflight", "both_unavailable"):
        start = first(after, "preflight_start")
        if not start:
            return "UNKNOWN"
        during = after[after.index(start) :]
        if case == "both_unavailable":
            denied = first(during, "preflight_denied")
            if (
                not denied
                or first(during, "preflight_key_rejected")
                or not first(during[during.index(denied) :], "terminal")
            ):
                return "UNKNOWN"
        elif not first(during, "stop"):
            return "UNKNOWN"
        if any(
            first(after, k)
            for k in ("auth_ok", "attempt_backup", "preflight_verified", "failover")
        ):
            return "FAIL"
    if case.startswith("stop_"):
        stop = first(after, "stop")
        if not stop or not first(after[after.index(stop) :], "stopped"):
            return "UNKNOWN"
        if any(r["event"].startswith("attempt_") for r in after[after.index(stop) :]):
            return "FAIL"
    if case == "worker_crash" and not first(after, "worker_exited"):
        return "UNKNOWN"
    if case == "bad_backup":
        # Re-authentication on the primary jumps can precede failover.
        start = first(after, "preflight_start") or first(after, "attempt_backup")
        if not start:
            return "UNKNOWN"
        backup = after[after.index(start) :]
        if first(backup, "preflight_verified") or first(backup, "auth_ok"):
            return "FAIL"
        rejected = first(backup, "preflight_key_rejected") or first(
            backup, "detected_HostKeyRejected"
        )
        if not rejected or not first(backup[backup.index(rejected) :], "terminal"):
            return "UNKNOWN"
    if (
        capture != "PASS"
        or any("hits6" not in r for r in events(rows, "control"))
        or not first(after, "finished").get("shutdown")
        or first(after, "harness_error")
        or not first(after, "released")
        or {p["kind"] for p in probes} != set(soak.KINDS)
        or not all(
            first(rows[: names.index("fault")], "before_" + k).get("exit") == 1
            for k in soak.KINDS
        )
    ):
        return "UNKNOWN"
    return "PASS"


def pressure(rows):
    # A sampled wait is evidence of backpressure. Only the worker can identify
    # a transport failure. Keep the two signals separate in the report.
    samples = events(rows, "progress")
    if not samples:
        return {}
    stages = Counter(r["stage"] for r in events(rows, "worker"))
    peak = [max(s["io"][i]["pending_write_ms"] or 0 for s in samples) for i in range(4)]
    blocked = [
        s
        for s in samples
        if any((i["pending_write_ms"] or 0) >= 1000 for i in s["io"][1:3])
    ]
    clean = [
        s
        for s in blocked
        if s["tcp"]["connected"]
        and s["tcp"]["unacked_packets"] == 0
        and s["tcp"]["send_queue_bytes"] == 0
        and s["tcp"]["total_retransmits"] == 0
    ]
    return {
        "samples": len(samples),
        "tcp_peaks": {
            name: max(
                (s["tcp"][name] for s in samples if s["tcp"].get(name) is not None),
                default=None,
            )
            for name in (
                "total_retransmits",
                "bytes_retransmitted",
                "unacked_packets",
                "send_queue_bytes",
                "rtt_us",
            )
        },
        "max_pending_ms": peak,
        "blocked_samples": len(blocked),
        "empty_outer_queue_samples": len(clean),
        "unread_peak_bytes": [
            max(0, max(s["io"][i]["delivered"] - s["io"][i]["rx"] for s in samples))
            for i in (1, 2)
        ],
        "reader_pause": stages["reader_pause"],
        "reader_resumed": stages["reader_resumed"],
        "failed_write": stages["write_failed"],
        "failed_read": stages["read_failed"],
        "retired": stages["retired"],
        "publications": stages["socks_ready"],
    }


def recover(rows):
    result = recovery_report.summarize(rows)
    result["blocked_path"] = protection(rows)
    result["preflight_ms"] = None
    start = first(rows, "preflight_start")
    end = first(rows, "preflight_verified")
    if start and end:
        result["preflight_ms"] = (end["us"] - start["us"]) / 1000
    result["invalidations"] = len(events(rows, "address_invalidated"))
    result["dual_control"] = any("hits6" in r for r in rows)
    result["harness_error"] = first(rows, "harness_error").get("code")
    result["load1"] = first(rows, "fault").get("load1")
    return result


def recovery_summary(group):
    fields = (
        "alarm_ms",
        "preflight_ms",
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
        blocked_path=Counter(r["blocked_path"] for r in group),
        invalidations=Counter(str(r["invalidations"]) for r in group),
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
    # The longest profile has ~1M rounds and detailed TCP samples. Retain
    # counters, checkpoints and boundary evidence, never the full trace.
    counts, delivered = Counter(), Counter()
    checkpoints, client = set(), {}
    active = peak = wrong = mixed = reaped = failures = checks = 0
    seconds, end, finished = 0, {}, {}
    pending = invalid = leak = False
    before = after = False
    for r in rows:
        event = r["event"]
        counts[event] += 1
        active += (event == "socks_ready") - (event == "retired")
        peak = max(active, peak)
        invalid |= active < 0
        if event == "soak_start":
            seconds = r["seconds"]
            invalid |= not before or counts["calibration"] != 1
        elif event == "round":
            invalid |= pending or not seconds or bool(counts["released"])
            pending = True
            exits = {r[k] for k in soak.KINDS if r[k] is not None}
            mixed += len(exits) > 1
            wrong += bool(exits - {r["expected"]})
            good = [k for k in soak.KINDS if r[k] == r["expected"]]
            delivered.update(good)
            if r["elapsed"] % 150 in soak.CHECKPOINTS:
                checkpoints.add(r["elapsed"])
                checks += 1
                failures += len(good) != len(soak.KINDS)
        elif event in ("calibration", "control"):
            invalid |= bool(r["drops"]) or not (
                r["direct"] and r["observed"] and r.get("observed6")
            )
            if event == "control":
                leak |= bool(r["hits"] or r.get("hits6"))
                invalid |= "hits6" not in r
                before |= not seconds
                after |= bool(counts["released"])
                pending = False
            else:
                invalid |= r["hits"] != 4 or r.get("hits6") != 4
                invalid |= bool(seconds and not counts["released"])
        elif event == "released":
            invalid |= pending or not end
        elif event == "resources":
            reaped += r.get("reaped", 0)
            for k in ("fds", "rss_kib", "sockets", "threads", "processes", "cpu_ticks"):
                item = client.setdefault(k, {"first": r[k], "peak": r[k]})
                item.update(last=r[k], peak=max(item["peak"], r[k]))
        elif event == "soak_end":
            end = r
        elif event == "finished":
            finished = r
    rounds = counts["round"]
    controls = (
        "FAIL"
        if leak
        else "PASS"
        if (
            rounds
            and before
            and after
            and not invalid
            and not pending
            and counts["calibration"] == 2
        )
        else "UNKNOWN"
    )
    missing = sorted(
        {s for s in range(seconds) if s % 150 in soak.CHECKPOINTS} - checkpoints
    )
    passed = (
        seconds
        and end.get("duration", 0) >= seconds
        and finished.get("delivery")
        and not counts["harness_error"]
        and not missing
        and not wrong
        and not failures
        and checks > 0
        and end.get("checks") == checks
        and end.get("failures") == 0
        and peak == 1
        and active == 0
        and counts["soak_start"]
        == counts["soak_end"]
        == counts["released"]
        == counts["finished"]
        == 1
        and controls == "PASS"
        and counts["agent_kill"]
        == counts["switch"]
        == counts["limited"]
        == seconds // 150
    )
    return {
        "reaped": reaped,
        "status": "PASS" if passed else "FAIL" if end else "INCOMPLETE",
        "seconds": seconds,
        "end": end,
        "controls": controls,
        "missing": missing,
        "mixed": mixed,
        "wrong": wrong,
        "peak_published": peak,
        "rounds": rounds,
        "counts": counts,
        "per_kind": {k: rate(delivered[k], rounds) for k in soak.KINDS},
        "client": client,
    }


def tcp_ok(mode, row):
    expected = min(64, row["count"]) if mode == "limit" else row["count"]
    return row["accepted"] == row["verified"] == expected


def ack_delay(rows):
    trace = first(rows, "ack_delay")
    if not trace:
        return {}
    expected = ["32101", "32102"] if rows[0]["case"].endswith("3") else ["32101"]
    if (
        trace.get("drops") != 0
        or trace.get("unmatched") != 0
        or not all(trace["ms"].get(port) for port in expected)
    ):
        return {"status": "UNKNOWN"}
    return {
        "status": "PASS",
        "links": {
            port: {
                "ms": stats(trace["ms"][port]),
                "over_30_ms": sum(t > 30 for t in trace["ms"][port]),
            }
            for port in expected
        },
    }


def link_counters(rows):
    start, end = first(rows, "link_start"), first(rows, "link_end")
    if not start or not end:
        return {}
    return {
        side: {
            key: value - start[side][key]
            for key, value in end[side].items()
            if key in start[side]
        }
        for side in ("sender", "receiver")
    }


def channel_samples(rows):
    observed = []
    for row in events(rows, "progress"):
        stats = row.get("channel_pacing")
        if stats is None and not observed:
            continue
        if not isinstance(stats, dict) or type(stats.get("active")) is not bool:
            return []
        count, limited = stats.get("samples"), stats.get("limited_bytes")
        if (
            type(count) is not int
            or count < 1
            or type(limited) is not int
            or limited < 0
        ):
            return []
        if observed and (count < observed[-1][1] or limited < observed[-1][2]):
            return []
        observed.append((row["us"], count, limited, stats["active"]))
    return observed


def pacing_restored(rows):
    """Require a real cap change and return to the original on the same socket."""
    marker = first(rows, "restored").get("us")
    samples = events(rows, "progress")
    if marker is None or not samples:
        return False
    generations = {s.get("generation") for s in samples}
    if None in generations or len(generations) != 1:
        return False
    mode = rows[0].get("case", "")
    if mode == "core-downlink-auto-restore":
        series = channel_samples(rows)
        if not series or series[0][2] != 0 or series[-1][3]:
            return False
        return series[-1][0] > marker and any(
            t < marker and active and limited > 0 and count < series[-1][1]
            for t, count, limited, active in series
        )
    if mode.startswith("core-downlink-inet-agent"):
        crash = mode.endswith("-crash-restore")
        rates = [
            (s["us"], s["sender_policy"].get("rate"))
            for s in samples
            if "sender_policy" in s
        ]
        if not rates or len(rates) != len(samples):
            return False
        states = [s["sender_policy"].get("observer") for s in samples]
        if (
            any(type(state) is not bool for state in states)
            or not states[0]
            or states[-1] == crash
            or states != sorted(states, reverse=True)
            or not any(
                active and t < marker and rate == 600_000
                for active, (t, rate) in zip(states, rates, strict=True)
            )
        ):
            return False
    else:
        rates = [(s["us"], s["tcp"].get("max_pacing_rate")) for s in samples]
    original = rates[0][1]
    return (
        original is not None
        and any(
            t < marker and rate is not None and rate < original for t, rate in rates
        )
        and rates[-1][0] > marker
        and rates[-1][1] == original
    )


def benchmark(rows):
    mode = rows[0]["case"]
    capture = first(rows, "capture")
    packets = capture.get("packets")
    verdict = (
        "NOT APPLICABLE"
        if mode == "direct" or mode.startswith("direct-")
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
    restore = mode.endswith("-restore")
    sender_samples = [
        r["sender_policy"] for r in events(rows, "progress") if "sender_policy" in r
    ]
    automatic = mode.startswith("core-downlink-auto")
    channel = channel_samples(rows) if automatic else []
    channel_ok = bool(channel) and channel[-1][1] > channel[0][1]
    if automatic and mode.endswith("-fixed"):
        channel_ok = channel_ok and not any(s[2] or s[3] for s in channel)
    monitored = mode.startswith("core-downlink-inet-agent")
    observed = bool(sender_samples) and len(sender_samples) == len(
        events(rows, "progress")
    )
    observed = observed and all(
        type(s.get("rate")) is int and s["rate"] > 0 for s in sender_samples
    )
    active = observed and all(s.get("observer") is True for s in sender_samples)
    expected_exit = mode.endswith("-crash-restore")
    healthy = active if not expected_exit else (observed and not active)
    limited = any(s.get("rate") == 600000 for s in sender_samples)
    if monitored and mode.endswith("-fixed"):
        healthy = healthy and len({s["rate"] for s in sender_samples}) == 1

    return {
        "completed": bool(first(rows, "finished").get("completed")),
        "pressure": pressure(rows),
        "ack_delay": ack_delay(rows),
        "link_counters": link_counters(rows),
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
        "channel_samples": channel[-1][1] if channel else None,
        "channel_limited_bytes": channel[-1][2] if channel else None,
        "sender_active": active if monitored else None,
        "sender_limited": limited if monitored else None,
        "pacing_restored": pacing_restored(rows) if restore else None,
        "tcp_ok": bool(levels)
        and all(tcp_ok(mode, r) for r in levels + trials)
        and (not monitored or (healthy and limited != mode.endswith("-fixed")))
        and (not automatic or channel_ok)
        and (
            not (restore or monitored or automatic)
            or [r["count"] for r in levels] == [1, 10]
        )
        and (not restore or pacing_restored(rows)),
        "tcp": [
            {
                "count": r["count"],
                "verified": r["verified"],
                "accepted": r["accepted"],
                "verified_bytes": sum(r["received"]) if "received" in r else None,
                "max_verified_gap_ms": max(r.get("max_gap_ms", []), default=None),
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

        def records(stream, key=key):
            for line in stream:
                try:
                    yield json.loads(line)
                except json.JSONDecodeError:
                    out["incomplete"].append(key)
                    break

        with path.open() as stream:
            it = records(stream)
            head = next(it, None)
            if head and head.get("case") == "soak":
                result = soak_summary(chain([head], it))
                if key in out["incomplete"] or not result["counts"]["finished"]:
                    result["status"] = "INCOMPLETE"
                    if key not in out["incomplete"]:
                        out["incomplete"].append(key)
                out["soak"][key] = result
                continue
            rows = [head, *it] if head else []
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
        if first(rows, "env") or first(rows, "owner"):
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
        links = defaultdict(list)
        for run in runs:
            for port, link in run["ack_delay"].get("links", {}).items():
                links[port].append(link)
        out["experiments"][series + "/" + case] = {
            "ack_delay": {
                port: {
                    "valid_runs": len(values),
                    "responses": sum(v["ms"]["n"] for v in values),
                    "over_30_ms": sum(v["over_30_ms"] for v in values),
                    "run_max_ms": stats(v["ms"]["max"] for v in values),
                }
                for port, values in links.items()
            },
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
            "link_counters": {
                side: {
                    name: stats(
                        r["link_counters"].get(side, {}).get(name) for r in runs
                    )
                    for name in sorted(
                        {k for r in runs for k in r["link_counters"].get(side, {})}
                    )
                }
                for side in ("sender", "receiver")
                if any(r["link_counters"] for r in runs)
            },
            "tcp_peaks": {
                name: stats(r["pressure"].get("tcp_peaks", {}).get(name) for r in runs)
                for name in (
                    "total_retransmits",
                    "bytes_retransmitted",
                    "unacked_packets",
                    "send_queue_bytes",
                    "rtt_us",
                )
                if any(
                    r["pressure"].get("tcp_peaks", {}).get(name) is not None
                    for r in runs
                )
            },
            "blocked_runs": sum(
                bool(r["pressure"].get("blocked_samples")) for r in runs
            ),
            "write_failures": sum(r["pressure"].get("failed_write", 0) for r in runs),
            "reader_resumes": sum(r["pressure"].get("reader_resumed", 0) for r in runs),
            "confirmed_flows": sum(t["verified"] for r in runs for t in r["tcp"]),
            "repeat_success": rate(
                sum(r["repeated"]["success"]["ok"] for r in runs),
                sum(r["repeated"]["success"]["n"] for r in runs),
            ),
            "session_p50_mbps": stats(r["repeated"]["mbps"].get("p50") for r in runs),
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
