"""Recompute the realme results offline. Run with Python 3 and assertions enabled."""
import json
import math
from pathlib import Path
from statistics import median

if not __debug__:
    raise SystemExit("Assertions required")

root = Path(__file__).parent
records = json.loads((root / "measurements.json").read_text())


def payload(data):
    assert data["vpn"] and data["passed"] and data["exit_verified"]
    assert data["https_status"] == 200 and data["udp_dns_replies"] == 8


def dns(data):
    assert data["vpn"] and data["passed"] and data["system_resolved"]
    assert data["udp"]["received"] == data["tcp"]["received"] == 1


def load(phases):
    rtt = []
    sent = size = seconds = 0
    for part in phases:
        assert part["benchmark_passed"] and part["tcp_complete"] == 4
        assert part["tcp_bytes"] == 4 * 1024**2
        seconds += part["tcp_seconds"]
        size += part["tcp_bytes"]
        udp = part["udp_bulk"]
        replies = [x["rtt_ms"] for x in udp["samples"] if "rtt_ms" in x and x["rtt_ms"] is not None]
        assert len(replies) == udp["received"] <= udp["sent"]
        sent += udp["sent"]
        rtt.extend(replies)
    p95 = sorted(rtt)[math.ceil(.95 * len(rtt)) - 1]
    return (f"{size / 1024**2:g} MiB {8 * size / seconds / 1e6:.2f} Mbps "
            f"DNS {len(rtt)}/{sent} median {median(rtt):.1f} p95 {p95:.1f} ms")


rates = {}
for build in ("before", "after", "final"):
    routes = records[build]
    assert [r["route"] for r in routes] == ["de", "ru-fr"]
    for row in routes:
        assert row["phase"] == "done" and "failure" not in row and row["same_process"]
        if build == "final":
            assert row["stopped"]
        samples = row["samples"]
        assert len(samples) > 5 and all(v is True for _, v in samples)
        dns(row["before"])
        assert row["after"] == {"system": True, "udp": 1, "tcp": 1}
        for key in ("burst", "repeat"):
            payload(row[key])
        stats = row["idle"]
        cpu = stats["cpu_ms"] / stats["seconds"]
        slices = stats["switches"] / stats["seconds"]
        rates[build, row["route"]] = cpu
        print(build, row["route"], f"{cpu:.2f} ms/s {slices:.2f} slices/s",
              len(samples), "checks", load(row[k][p] for k in ("burst", "repeat")
                                          for p in ("first", "resumed")))
for route in ("de", "ru-fr"):
    print(route, f"CPU change {100 * (rates['final', route] / rates['before', route] - 1):.1f}%")

controls = records["control"]
assert [r["network"] for r in controls] == ["WIFI", "CELLULAR"]
for entry in controls:
    info = entry["data"]
    assert info["passed"] and not info["vpn"]
    assert info["https_status"] == 200 and info["udp_dns_replies"] == 8

events = records["handoff"]
assert not any(e["stage"] == "failed" for e in events)
timeline = [e for e in events if e["stage"] != "predecessors"]
expected = []
for i, network in enumerate(("WIFI", "CELLULAR", "WIFI")):
    if i:
        expected.append(network + "-switch")
    expected.extend(network + "-" + k for k in
                    ("process", "dns", "dns-time", "traffic", "ipv6", "continuity"))
assert [e["stage"] for e in timeline] == expected + ["finished", "selected_capture"]
for entry in timeline:
    stage, data = entry["stage"], entry["data"]
    if stage.endswith("-dns"):
        dns(data)
    elif stage.endswith("-traffic"):
        payload(data)
        if stage == "CELLULAR-traffic":
            print("cellular", load([data["first"], data["resumed"]]))
    elif stage.endswith("-ipv6"):
        assert data["verified"] and data["vpn"] and data["status"] == 200
    elif stage.endswith("-continuity") or stage == "finished":
        assert data is True
    elif stage == "selected_capture":
        assert data and all(sample == [True, True] for _, sample in data)
        print(len(data), "capture checks during handover")
    elif stage.endswith(("-switch", "-process", "-dns-time")):
        print(stage, data)
assert records["settled"][-1]["marked_agents"] == 0
assert all(records["cleanup"].values()) and records["cleanup"]["primary"]
assert set(records["agents"]) == {"ru", "fr", "de"}
for agent in records["agents"].values():
    assert agent["version"] == "0.4.17" and agent["same_binary"] and agent["access_restored"]
print("Test processes gone, access and VPN restored")
