"""Recompute the live route measurements offline. No credentials or SSH needed."""
import json
import statistics
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parents[2] / "benchmarks/ssh-transport"))
from synchronized import p95, report, summarize


def require(ok):
    if not ok:
        raise ValueError("Incomplete recording or unexpected workload")


def compare(series):
    stats = {}
    for rows in series:
        require([r["event"] for r in rows[:4]] == ["ready"] * 3 + ["verified"])
        jobs = [r for r in rows if r["event"] == "load"]
        require([r["i"] for r in jobs] == list(range(12)))
        streams = {r["region"]: r["packets"] for r in rows if r["event"] == "voice"}
        require(set(streams) == {"stock", "agent", "paced"})
        for key in streams:
            m = summarize(rows, key)
            require(m["sent"] == m["received"] == 2100 and len(m["speeds"]) == 4)
            values = stats.setdefault(key, dict(mbps=[], p95=[], control=[], cpu=[], rss=[]))
            values["mbps"].extend(m["speeds"])
            host, = [r for r in rows if r["event"] == "host" and r["region"] == key]
            samples = host["rows"]
            t = (samples[-1]["ms"] - samples[0]["ms"]) / 1000
            values["cpu"].append((samples[-1]["ticks"] - samples[0]["ticks"]) / host["hz"] / t * 100)
            values["rss"].append(max(s["rss"] for s in samples) / 1048576)
        for job in jobs:
            begin = min(b["end_ms"] - 1000 * b["seconds"] for b in job["loads"])
            end = max(b["end_ms"] for b in job["loads"])
            for h, packets in streams.items():
                samples = [p["rtt_ms"] for p in packets if begin <= p["sent_ms"] <= end]
                require(bool(samples))
                field = "p95" if h == job["region"] else "control"
                stats[job["region"]][field].append(p95(samples))
    return {k: {m: round(statistics.median(v), 3) for m, v in data.items()}
            for k, data in stats.items()}


def build():
    with zipfile.ZipFile(ROOT / "raw.zip") as z:
        def read(name):
            return list(map(json.loads, z.read(name + ".jsonl").splitlines()))

        result = {}
        for tag in ("sync1", "chain1", "chain2", "chain3", "legs2"):
            rows = read(tag)
            rows[0].setdefault("pps", 50)
            result[tag] = report(rows, ("fr", "de"))
        for r in rows:
            if r["event"] == "leg":
                first, last = r["rows"][0]["tcp"], r["rows"][-1]["tcp"]
                require(first["bytes_sent"] < last["bytes_sent"])
                result.setdefault("legs", {})[r["region"]] = {
                    k: last.get(k, 0) - first.get(k, 0)
                    for k in ("bytes_sent", "bytes_retrans", "reord_seen")}
        require(set(result["legs"]) == {"fr", "de", "ru"})
        for prefix, count in (("trial", 3), ("gated", 3)):
            runs = [read(prefix + str(n + 1)) for n in range(count)]
            result[prefix] = compare(runs)
            result[prefix + "_runs"] = [compare([run]) for run in runs]
            result[prefix + "_limited_bytes"] = [
                next(row["rows"][-1]["channel_pacing"]["limited_bytes"] for row in run
                     if row["event"] == "samples" and row["region"] == "paced")
                for run in runs]
        phone = read("android")
        workloads = [r for r in phone if r["event"] == "workload"]
        require([r["region"] for r in workloads] == ["de", "fr", "fr"])
        require(phone.index(workloads[1]) < next(i for i, r in enumerate(phone)
                                                 if r["event"] == "chain_configured")
                < phone.index(workloads[2]))
        for row in workloads:
            require(row["capture"] == [True, True] and row["vpn"] and row["expected_egress"]
                    and row["benchmark_passed"] and row["passed"] and row["tcp_complete"] == 4
                    and row["tcp_bytes"] == 16777216)
        result["android"] = workloads
        for row in workloads:
            for field in ("udp_bulk", "udp_idle"):
                require(row[field]["sent"] == row[field]["received"] > 0)
        base = [v for tag in ("sync1", "chain1", "chain2", "chain3", "legs2")
                for v in result[tag].values()]
        require(all(v["sent"] == v["received"] for v in base))
        result["totals"] = dict(
            mac_udp=sum(v["received"] for v in base) + 6 * 3 * 2100,
            mac_tcp=sum(v["tcp_bytes"] for v in base) + 6 * 12 * 1048576,
            phone_tcp=sum(v["tcp_bytes"] for v in workloads),
            phone_udp=sum(v["udp_bulk"]["received"] + v["udp_idle"]["received"] for v in workloads))
    return result


if __name__ == "__main__":
    actual = build()
    if sys.argv[1:] == ["--print"]:
        print(json.dumps(actual, indent=2))
    else:
        require(actual == json.loads((ROOT / "summary.json").read_text()))
        print("OK")
