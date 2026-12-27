"""Recalculate the archived handover checks without a device or production access."""
import json
import math
from pathlib import Path


def require(condition, label):
    if not condition:
        raise ValueError(label)


def verify(report):
    controls = report["control"]
    require([x["network"] for x in controls] == ["WIFI", "CELLULAR"], "controls")
    for row in controls:
        v = row["data"]
        require(v["passed"] and not v["vpn"] and v["https_status"] == 200 and
                v["udp_dns_replies"] == 8, "pre-run control")
    for name in ("overlap", "observer_error"):
        require(any(r["stage"] == "failed" for r in report[name]), name)
    rows = iter(report["handover"])

    def take(name):
        row = next(rows)
        require(row["stage"] == name, name)
        return row["data"]

    windows = []
    for i, net in enumerate(("WIFI", "CELLULAR", "WIFI")):
        prefix = net + "-"
        switched = take(prefix + "switch") if i else 0
        process = take(prefix + "process")["seconds"]
        dns = take(prefix + "dns")
        require(dns["vpn"] and dns["passed"] and dns["system_resolved"] and
                dns["udp"]["received"] == dns["tcp"]["received"] == 1, prefix + "dns")
        require(0 <= switched <= process <= take(prefix + "dns-time"), "timeline")
        v = take(prefix + "traffic")
        require(v["passed"] and v["vpn"] and v["dns"] and v["exit_verified"] and
                v["https_status"] == 200 and v["udp_dns_replies"] == 8, prefix + "IPv4")
        if i < 2:
            for phase in ("first", "resumed"):
                w = v[phase]
                require(w["benchmark_passed"] and w["tcp_bytes"] == 4 * 1024**2 and
                        w["tcp_complete"] == 4 and w["tcp_seconds"] > 0, "bulk TCP")
                speed = w["tcp_bytes"] * 8 / w["tcp_seconds"] / 1e6
                require(math.isclose(speed, w["tcp_mbps"], rel_tol=1e-5), "throughput")
                bulk = w["udp_bulk"]
                times = sorted(x["rtt_ms"] for x in bulk["samples"] if x["rtt_ms"] is not None)
                require(len(bulk["samples"]) == bulk["sent"] == bulk["received"] ==
                        len(times) > 0 and min(times) >= 0, "DNS replies")
                p95 = times[math.ceil(0.95 * len(times)) - 1]
                require(math.isclose(p95, bulk["p95_ms"]), "p95")
                windows.append((net, phase, round(speed, 2), round(p95, 1), len(times)))
        exit6 = take(prefix + "ipv6")
        require(exit6["vpn"] and exit6["status"] == 200 and exit6["verified"] and
                not exit6["error"], prefix + "IPv6")
        require(take(prefix + "continuity") is True, "agent continuity")
    require(take("finished") is True, "completion")
    samples = take("selected_capture")
    require(len(samples) == 67 and all(s == [True, True] for t, s in samples), "capture")
    require(all(0 < b[0] - a[0] < 1.28 for a, b in zip(samples, samples[1:])), "sample gap")
    require(next(rows, None) is None, "trailing events")
    return windows


if __name__ == "__main__":
    path = Path(__file__).with_name("measurements.json")
    results = verify(json.loads(path.read_text(encoding="utf-8")))
    for result in results:
        print(*result)
    print("DNS under load", sum(row[-1] for row in results))
