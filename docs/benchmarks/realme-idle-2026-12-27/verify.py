"""Recompute the paired observations from the sanitized Android and per-hop logs."""
import json
import math
from pathlib import Path
from statistics import median
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "realme-agent-2026-12-27"))
from verify import outage, require


def counters(rows):
    require(len(rows) >= 2, "short interval")
    values = [r["tcp"] for r in rows]
    def delta(key):
        return int(values[-1].get(key, 0) - values[0].get(key, 0))

    plateau = 0
    start = None
    for row in rows:
        tcp = row["tcp"]
        if not tcp.get("unacked"):
            start = None
        elif start is None or tcp["bytes_acked"] != start["tcp"]["bytes_acked"]:
            start = row
        else:
            plateau = max(plateau, row["ms"] - start["ms"])
    return dict(ack_plateau_ms=plateau, sent=delta("bytes_sent"), retx=delta("bytes_retrans"),
                acked=delta("bytes_acked"), reordered=delta("reord_seen"),
                peak_rtt_ms=max(v["rtt"] for v in values),
                peak_unsent=int(max(v.get("notsent", 0) for v in values)))


def window(run, data):
    require(data["tcp_complete"] == 4 and data["tcp_bytes"] == 4194304
            and data["benchmark_passed"] and data["tcp_seconds"] > 0, "short transfer")
    udp = data["udp_bulk"]
    samples = udp["samples"]
    rtt = sorted(x["rtt_ms"] for x in samples if x["rtt_ms"] is not None)
    require(len(samples) == udp["sent"] and len(rtt) == udp["received"] and rtt
            and udp["p95_ms"] == rtt[math.ceil(0.95 * len(rtt)) - 1], "DNS statistics")
    start = data["start_ms"] - run["phone"]["offset"]
    end = start + data["tcp_seconds"] * 1000
    peak = max(samples, key=lambda p: p["rtt_ms"] or 0)
    summary = dict(mbps=8 * data["tcp_bytes"] / data["tcp_seconds"] / 1e6,
                   p95_ms=udp["p95_ms"], sent=len(samples), received=len(rtt),
                   peak_ms=rtt[-1], peak_start_ms=peak["sent_ms"] - data["start_ms"])
    for leg in ("fr", "ru"):
        clock = run[leg]["clock"]
        rows = run[leg]["rows"]
        lo, hi = start + clock["offset"], end + clock["offset"]
        require(rows[0]["ms"] <= lo and rows[-1]["ms"] >= hi, "missing window")
        summary[leg] = counters([r for r in rows if lo - 65 <= r["ms"] <= hi + 60])
        # Include only samples entirely inside the slowest successful DNS probe,
        # even allowing for the clock calibration round trips.
        margin = (clock["rtt"] + run["phone"]["rtt"]) / 2 + 2
        t = lo + summary["peak_start_ms"]
        inside = [r for r in rows if t + margin <= r["ms"]
                  and r["ms"] + r["cost"] <= t + rtt[-1] - margin]
        if len(inside) >= 2:
            summary[leg]["during_peak"] = counters(inside)
    return summary


def verify_run(run, fixed):
    require(run["verified"] and run["vpn"] and run["passed"] and run["expected_egress"]
            and run["capture"] == [True, True] and run["udp_dns_replies"] == 8,
            "changed agent, egress or capture")
    result = dict(arm=run["arm"], restarts=[r[2] for r in run["trace"] if r[1] == "restart"])
    for leg in ("fr", "ru"):
        rows = run[leg]["rows"]
        require(all(a["ms"] < b["ms"] for a, b in zip(rows, rows[1:])), "clock step")
        result[leg] = counters(rows)
        require(result[leg]["sent"] >= (16 if fixed else 8) * 1024**2, "short socket trace")
    for mode in (["cdn", "fixed"] if fixed else ["cdn"]):
        data = run if mode == "cdn" else run["fixed"]
        require(data["resumed"]["start_ms"] - data["first"]["start_ms"] >=
                data["first"]["tcp_seconds"] * 1000 + 1990, "missing idle")
        result[mode] = {key: window(run, data[key]) for key in ("first", "resumed")}
    return result


def compare(rows, arms, fixed):
    require([r["arm"] for r in rows] == [*arms, *reversed(arms)], "not ABBA")
    runs = [verify_run(r, fixed) for r in rows]
    resumed = {}
    for arm in arms:
        group = [r for r in runs if r["arm"] == arm]
        resumed[arm] = {mode: {k: round(median(r[mode]["resumed"][k] for r in group), 2)
                               for k in ("mbps", "p95_ms")}
                        for mode in (["cdn", "fixed"] if fixed else ["cdn"])}
    return dict(resumed=resumed, runs=runs)


def report(archive):
    def read(name):
        return list(map(json.loads, archive.read(name + ".jsonl").splitlines()))

    result = {}
    for name, a, b, fixed in [
        ("run1", "control", "restart", True),
        ("run2", "restart", "guard", True),
        ("run3", "stock", "clean-agent", False),
        ("run4", "guard", "ramp", True),
        ("run5", "clean-agent", "compare", False),
    ]:
        result[name] = compare(read(name), (a, b), fixed)
    runs = [r for group in result.values() for r in group["runs"]]
    result["totals"] = {leg: {key: sum(r[leg][key] for r in runs)
                              for key in ("sent", "retx", "reordered")} for leg in ("ru", "fr")}
    windows = [window for r in runs for mode in ("cdn", "fixed") for window in r.get(mode, {}).values()]
    result["totals"].update(mib=4 * len(windows), dns_sent=sum(w["sent"] for w in windows),
                            dns_received=sum(w["received"] for w in windows))
    for folder, label in (("", "outage"), ("repeat/", "download_build")):
        result[label] = outage(*(read(folder + k) for k in ("selected", "control", "witness", "events")))
    return result


if __name__ == "__main__":
    with zipfile.ZipFile(HERE / "raw.zip") as archive:
        print(json.dumps(report(archive), indent=2, allow_nan=False))
