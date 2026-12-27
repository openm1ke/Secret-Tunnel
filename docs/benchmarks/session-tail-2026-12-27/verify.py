"""Recompute the realme guard and latency measurements without host access."""
import json
import math
from pathlib import Path
import runpy
import statistics
import zipfile

HERE = Path(__file__).resolve().parent
lab = runpy.run_path(str(HERE.parent / "realme-idle-2026-12-27" / "verify.py"))
require = lab["require"]


def metrics(rows):
    for row in rows:
        lab["verify_run"](row, False)
    parts = [row[name] for row in rows for name in ("first", "resumed")]
    samples = [s for part in parts for s in part["udp_bulk"]["samples"]]
    rtt = sorted(s["rtt_ms"] for s in samples if s.get("rtt_ms") is not None)
    require(len(samples) == len(rtt), "missing DNS response")
    summary = dict(mib=len(parts) * 4, dns=len(samples),
                   median=round(statistics.median(rtt), 1),
                   p95=round(rtt[math.ceil(0.95 * len(rtt)) - 1], 1),
                   peak=round(max(rtt), 1),
                   mbps=round(8 * sum(p["tcp_bytes"] for p in parts)
                              / sum(p["tcp_seconds"] for p in parts) / 1e6, 2))
    for leg in ("ru", "fr"):
        series = [lab["counters"](row[leg]["rows"]) for row in rows]
        summary[leg] = dict(retx=sum(x["retx"] for x in series),
                            peak_unsent=max(x["peak_unsent"] for x in series),
                            longest_ack_pause=max(x["ack_plateau_ms"] for x in series))
    return summary


def report(archive):
    def read(name):
        return list(map(json.loads, archive.read(name + ".jsonl").splitlines()))

    result = {}
    all_rows = []
    for order in ("abba", "baab"):
        rows = read(order)
        all_rows.extend(rows)
        require([r["arm"] for r in rows] == [
            "control" if c == "a" else "full-agent" for c in order], "incorrect order")
        result[order] = {arm: metrics([r for r in rows if r["arm"] == arm])
                         for arm in ("control", "full-agent")}
    result["overall"] = {arm: metrics([r for r in all_rows if r["arm"] == arm])
                         for arm in ("control", "full-agent")}
    result["windows"] = [lab["verify_run"](r, False) for r in all_rows]
    controls = read("phone-controls")
    require([r["network"] for r in controls] == ["WIFI", "CELLULAR"], "missing network")
    for record in controls:
        data = record["data"]
        require(data["passed"] and not data["vpn"] and data["udp_dns_replies"] == 8
                and data["https_status"] == 200, "missing positive control")
    require(any(r["stage"] == "failed" for r in read("handoff")), "missing failed attempt")
    events = read("h2")
    selected = events[-1]["data"]
    require(events[-1]["stage"] == "selected_capture" and selected and
            all(state == [True, True] for _, state in selected), "lost capture")
    path = [r for r in events if r["stage"] != "predecessors"]
    order = []
    for i, net in enumerate(("WIFI", "CELLULAR", "WIFI")):
        if i:
            order.append(net + "-switch")
        order.extend(net + "-" + k for k in
                     ("process", "dns", "dns-time", "traffic", "ipv6", "continuity"))
    require([r["stage"] for r in path] == order + ["finished", "selected_capture"], "handover sequence")
    for row in path:
        stage, data = row["stage"], row["data"]
        if stage.endswith("-dns"):
            require(data["passed"] and data["vpn"] and data["system_resolved"]
                    and data["udp"]["received"] == data["tcp"]["received"] == 1, "DNS failed")
        if stage.endswith("-traffic"):
            require(data["passed"] and data["vpn"] and data["exit_verified"]
                    and data["https_status"] == 200 and data["udp_dns_replies"] == 8, "wrong exit")
        if stage.endswith("-ipv6"):
            require(data["verified"] and data["vpn"] and data["status"] == 200, "IPv6 egress")
        if stage.endswith("-continuity") or stage == "finished":
            require(data is True, "unexpected restart")
    require(events[-2]["stage"] == "predecessors" and events[-2]["data"]["alive"] == 0,
            "agent remained after stop")
    result["handover"] = dict(capture=len(selected), samples=read("agent-counts"))
    result["outage"] = lab["outage"](*(read(k) for k in ("selected", "control", "witness", "events")))
    for lane in ("0", "1", "4", "5"):
        require(result["outage"]["lanes"][lane]["verdict"] == "NO_DIRECT_OBSERVED", "IPv4 leak control")
    return result


if __name__ == "__main__":
    with zipfile.ZipFile(HERE / "raw.zip") as archive:
        print(json.dumps(report(archive), indent=2, allow_nan=False))
