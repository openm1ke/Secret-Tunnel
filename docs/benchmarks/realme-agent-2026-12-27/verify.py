"""Recompute the realme and witness evidence without addresses, profiles or keys."""
import collections
import json
from pathlib import Path
from statistics import median
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "benchmarks/ssh-transport"))
from congestion import live_agents, require


def outage(selected, control, witness, events):
    stamps = {r["stage"]: r["device_ms"] for r in events}
    order = ("start", "before_stop", "down", "before_restore", "available", "reconnected", "end")
    require(all(stamps[a] < stamps[b] for a, b in zip(order, order[1:])), "bad outage clock")
    require(all(e["vpn"] and e["uid"] for e in events), "lost VPN capture")
    require(len(stamps) == len(events), "duplicate stage")
    tokens = set()
    for rows in (selected, control):
        sequences = [0] * 8
        require(rows[-1]["event"] == "finished", "incomplete probe")
        for r in rows[:-1]:
            index = r["lane"]
            require(r["event"] == "probe" and 0 <= index < 8 and r["start_ms"] <= r["end_ms"],
                    "invalid probe")
            sequences[index] += 1
            require(r["sequence"] == sequences[index], "duplicate or missing probe")
            tokens.add(r["token"])
            lane = r["lane"] + (128 if rows is control else 0)
            require(r["token"] == f"{lane:02x}{r['sequence']:010x}", "wrong UID or sequence")
        require(min(sequences) >= 2 and max(sequences) == min(sequences), "partial lanes")
    seen = collections.defaultdict(list)
    for r in witness:
        require(r["token"] in tokens, "unmatched witness token")
        seen[r["token"]].append(r)
    result = dict(lanes={}, vpn_checked=len(events),
                  down_ms=stamps["before_restore"] - stamps["down"],
                  new_process_observed_ms=stamps["reconnected"] - stamps["available"])
    for lane in range(8):
        probes = [r for r in selected if r.get("lane") == lane]
        controls = [r for r in control if r.get("lane") == lane]

        def matches(row, source):
            return any(w["source_id"] == source and w["family"] == 4
                       and w["protocol"] == ("dns" if lane >= 4 else "echo")
                       and w["transport"] == ("udp" if lane % 2 else "tcp") for w in seen[row["token"]])

        def within(rows, start, end):
            return [r for r in rows if stamps[start] <= r["start_ms"] <= r["end_ms"] < stamps[end]]

        direct = [r for r in controls if r["ok"] and not r["vpn"] and matches(r, "direct")]
        delivered = [r for r in probes if r["vpn"] and r["ok"] and matches(r, "exit")]
        hits = sum(any(w["source_id"] == "direct" for w in seen[r["token"]]) for r in probes)
        unknown = sum((r["ok"] and not matches(r, "exit"))
                      or any(w["source_id"] != "exit" for w in seen[r["token"]]) for r in probes)
        covered = [r for r in probes if any(abs(d["start_ms"] - r["start_ms"]) <= 1000 for d in direct)]
        gap = max(b["start_ms"] - a["start_ms"] for a, b in zip(probes, probes[1:]))
        offline = within(probes, "down", "before_restore")
        before = within(delivered, "start", "before_stop")
        after = within(delivered, "reconnected", "end")
        row = dict(probes=len(probes), protected=sum(r["vpn"] for r in probes), control=len(direct),
                   nearby=len(covered), direct_hits=hits, unknown=unknown, delivered=len(delivered),
                   pre=len(before), offline=len(offline), offline_success=sum(r["ok"] for r in offline),
                   control_offline=len(within(direct, "down", "before_restore")),
                   covered_offline=len(within(covered, "down", "before_restore")),
                   post=len(after), max_gap_ms=gap)
        row["verdict"] = "UNKNOWN"
        if hits or row["protected"] != len(probes) or row["offline_success"]:
            row["verdict"] = "FAIL"
        elif (lane in (0, 1, 4, 5) and len(covered) == len(probes) and not unknown
              and before and after and offline and row["control_offline"] and gap <= 1000):
            row["verdict"] = "NO_DIRECT_OBSERVED"
        result["lanes"][str(lane)] = row
    return result


def bursts(rows):
    require(rows[-1]["event"] == "done" and len(rows) == 9, "incomplete bursts")
    runs = []
    for i, arm in enumerate(("control", "restart", "restart", "control")):
        work, verified = rows[i * 2:i * 2 + 2]
        require(work["event"] == "burst" and verified["event"] == "verified", "bad burst order")
        require(verified["same_process"] and work["variant"] == arm and work["vpn"]
                and work["expected_egress"] and work["passed"] and work["capture"] == [True, True],
                "unexpected exit or lost capture")
        run = dict(agent=arm)
        for key in ("first", "resumed"):
            r = work[key]
            require(r["benchmark_passed"] and r["tcp_bytes"] == 4194304 and r["tcp_complete"] == 4,
                    "incomplete HTTPS burst")
            udp = r["udp_bulk"]
            require(r["tcp_seconds"] > 0 and 0 < udp["received"] <= udp["sent"], "invalid sample")
            run[key] = dict(mbps=8 * r["tcp_bytes"] / r["tcp_seconds"] / 1e6,
                            p95_ms=udp["p95_ms"], sent=udp["sent"], received=udp["received"])
        runs.append(run)
    return dict(runs=runs, resumed_medians={
        arm: {k: median(r["resumed"][k] for r in runs if r["agent"] == arm) for k in ("mbps", "p95_ms")}
        for arm in ("control", "restart")})


def report(path):
    with zipfile.ZipFile(path) as archive:
        def read(name):
            return list(map(json.loads, archive.read(name + ".jsonl").splitlines()))

        result = dict(throughput=live_agents(read("mobileab"), mobile=True), bursts=bursts(read("bursts")))
        require(len(result["throughput"]["runs"]) == 4, "incomplete ABBA sequence")
        result["failed_attempts"] = {name: read(name) for name in ("setup-failure", "fast")}
        for trial in ("first", "repeat"):
            result[trial] = outage(*(read(trial + "/" + name) for name in ("selected", "control", "witness", "events")))
        return result


if __name__ == "__main__":
    print(json.dumps(report(HERE / "raw.zip"), indent=2, allow_nan=False))
