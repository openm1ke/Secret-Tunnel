"""Recompute paired RU → FR trials offline. Never infer congestion control from a host default."""
import argparse
import json
import math
from pathlib import Path
from statistics import median
import zipfile


def require(condition, message):
    if not condition:
        raise ValueError(message)


# Seconds, UDP associations, packets/s each, TCP streams, bytes/stream, offsets.
SHAPES = {
    "mac1": (6, 1, 50, 2, 524288, (.65, 3.2)),
    "bulk": (9, 1, 8, 4, 1048576, (.65,)),
    "variant": (7, 3, 8, 4, 1048576, (.65, 3.8)),
    "path": (23, 3, 8, 4, 1048576, tuple(.65 + i * 3.45 for i in range(6))),
}
SHAPES["restart"] = SHAPES["variant"]


def measure(profile, socks, tcp, udp, emit):
    """Reuse an existing pinned route and loopback echo-server.py on the exit."""
    import concurrent.futures as cf
    import time
    import matrix

    require(__debug__, "enable Python assertions to check TCP bodies")
    require(all(1 <= port <= 65535 for port in (socks, tcp, udp)), "invalid port")
    seconds, flows, pps, streams, size, offsets = SHAPES[profile]
    with cf.ThreadPoolExecutor(flows + streams) as pool:
        start = time.monotonic() + (2 if profile == "path" else .65)
        voices = [pool.submit(matrix.voice, socks, "127.0.0.1", udp, seconds, start,
                              packets_per_second=pps, start_at=start + i / (pps * flows))
                  for i in range(flows)]
        for i, offset in enumerate(offsets):
            time.sleep(max(0, start + offset - time.monotonic()))
            jobs = [pool.submit(matrix.tcp_load, socks, "127.0.0.1", tcp, size) for _ in range(streams)]
            loads = [job.result(timeout=12) for job in jobs]
            for body in loads:
                body["end_ms"] = 1000 * (body.pop("finished_monotonic") - start)
            emit(event="load", loads=loads, i=i)
        results = [job.result() for job in voices]
        if profile == "path" or flows == 1:
            for voice in results:
                emit(event="voice", **voice)
        else:
            emit(event="voice", sent=sum(v["sent"] for v in results),
                 received=sum(v["received"] for v in results),
                 packets=[p for v in results for p in v["packets"]])


def p95(values):
    require(values, "no received samples")
    return sorted(values)[math.ceil(.95 * len(values)) - 1]


def tcp_stats(rows, cc):
    require(len(rows) >= 3 and rows[0]["event"] == "start" and rows[-1]["event"] == "end"
            and all(r["event"] == "sample" for r in rows[1:-1]), "incomplete socket trace")
    require({r["cc"] for r in rows} == {cc}, "socket algorithm mismatch")
    require(len({r["id"] for r in rows}) == 1, "socket changed")
    end = rows[-1]
    return dict(socket=end["id"], close_code=end["code"], retrans_bytes=end["retrans_bytes"],
                reord_seen=end["reordered"], peak_notsent=max(r["notsent"] for r in rows[1:]))


def android(events):
    _, dns, work = events
    require(all(r["capture"] == [True, True] for r in events), "UID outside VpnService")
    require(dns["vpn"] and dns["passed"] and dns["system_resolved"]
            and dns["udp"]["received"] and dns["tcp"]["received"], "DNS failed")
    require(work["vpn"] and work["expected_egress"] and work["benchmark_passed"]
            and work["passed"] and work["tcp_complete"] == 4 and work["tcp_bytes"] == 16 * 1024**2,
            "incomplete workload or wrong exit")
    idle, bulk = work["udp_idle"], work["udp_bulk"]
    require(all(0 < r["received"] <= r["sent"] <= 48 for r in (idle, bulk)), "invalid DNS counts")
    return dict(mbps=work["tcp_bytes"] * 8 / work["tcp_seconds"] / 1e6,
                idle_p95_ms=idle["p95_ms"], loaded_p95_ms=bulk["p95_ms"],
                loaded_p50_ms=bulk["p50_ms"], sent=idle["sent"] + bulk["sent"],
                received=idle["received"] + bulk["received"], loaded_sent=bulk["sent"],
                loaded_received=bulk["received"])


def desktop(events, profile, variant):
    *loads, voice, mux = events
    seconds, flows, pps, parallel, size, offsets = SHAPES[profile]
    count = seconds * flows * pps
    require(len(loads) == len(offsets), "incomplete windows")
    packets = voice["packets"]
    require(len(packets) == voice["sent"] == count and
            sum(p["rtt_ms"] is not None for p in packets) == voice["received"], "bad UDP counts")
    samples = mux["samples"]
    if variant:
        initial = samples[0]["tcp_flight"]["effective_bytes"]
        require(initial == {"control": 1048576, "startup": 262144, "restart": 1048576}[variant], "wrong initial budget")
    windows, elapsed, loaded, idle = [], 0, [], []
    for i, load in enumerate(loads):
        bodies = load["loads"]
        require(load["i"] == i and len(bodies) == parallel and
                all(x["bytes"] == size and x["seconds"] > 0 for x in bodies), "wrong TCP workload")
        start = min(x["end_ms"] - 1000 * x["seconds"] for x in bodies)
        end = max(x["end_ms"] for x in bodies)
        require(start >= 0 and (not windows or start >= windows[-1]["end_ms"]), "overlapping loads")
        elapsed += end - start
        rtts = [p["rtt_ms"] for p in packets if start <= p["sent_ms"] <= end]
        windows.append(dict(start_ms=start, end_ms=end, mbps=8 * size * parallel / (end - start) / 1000,
                            p95_ms=p95([x for x in rtts if x is not None]), probes=len(rtts)))
        loaded.extend(rtts)
    for p in packets:
        if not any(w["start_ms"] <= p["sent_ms"] <= w["end_ms"] for w in windows):
            idle.append(p["rtt_ms"])
    observed = [v for v in loaded if v is not None]
    return dict(mbps=8 * size * parallel * len(windows) / elapsed / 1000,
                idle_p95_ms=p95([v for v in idle if v is not None]), loaded_p95_ms=p95(observed),
                loaded_p50_ms=median(observed), sent=count, received=voice["received"],
                loaded_sent=len(loaded), loaded_received=len(observed), windows=windows,
                limited_bytes=max(s["channel_pacing"]["limited_bytes"] for s in samples))


def summarize(rows, profile):
    mobile = profile == "android"
    if mobile:
        sequence = ["start", "captured", "dns", "workload", "tcp"]
    else:
        require(rows and rows[-1] == {"event": "done"}, "unfinished trial")
        rows = rows[:-1]
        sequence = ["ready"] + ["load"] * len(SHAPES[profile][-1]) + ["voice", "mux", "tcp"]
    tuning = {"variant": "startup", "restart": "restart"}.get(profile)
    arms = ("control", tuning) if tuning else ("cubic", "bbr")
    runs = []
    for offset in range(0, len(rows), len(sequence)):
        part = rows[offset:offset + len(sequence)]
        require([r["event"] for r in part] == sequence, "missing or failed event")
        first = part[0]
        group, cc, variant = first["group"], first["cc"], first.get("variant")
        require(all((r["group"], r["cc"], r.get("variant")) == (group, cc, variant)
                    for r in ([first, part[-1]] if mobile else part)), "mixed sessions")
        require(group == len(runs) // 2, "out of order group")
        arm = arms[(group + len(runs)) % 2]
        require((cc, variant) == (("cubic", arm) if tuning else (arm, None)),
                "expected counterbalanced pairs")
        tcp = tcp_stats(part[-1]["rows"], cc)
        require(not runs or tcp["socket"] > runs[-1]["socket"], "reused socket")
        metrics = android(part[1:-1]) if mobile else desktop(part[1:-1], profile, variant)
        runs.append(dict(pair=group, arm=arm, **tcp, **metrics))
    require(runs and len(runs) % 2 == 0, "missing pair")
    return aggregate(runs, arms, mobile, True)


def aggregate(runs, arms, mobile, telemetry):
    result = {}
    for arm in arms:
        subset = [r for r in runs if r["arm"] == arm]
        medians = ["mbps", "idle_p95_ms", "loaded_p95_ms", "loaded_p50_ms"]
        totals = ["sent", "received", "loaded_sent", "loaded_received"]
        if telemetry:
            medians.append("peak_notsent")
            totals.extend(["retrans_bytes", "reord_seen"])
        result[arm] = {k: median(r[k] for r in subset) for k in medians}
        result[arm].update({k: sum(r[k] for r in subset) for k in totals})
        if not mobile:
            result[arm]["windows"] = [
                {k: median(r["windows"][i][k] for r in subset) for k in ("mbps", "p95_ms")}
                for i in range(len(subset[0]["windows"]))
            ]
    return dict(medians_and_totals=result, runs=runs)


def live_agents(rows, mobile=False):
    """Match the isolated binaries over the existing SSH service, with no socket override."""
    require(rows and rows[-1] == {"event": "done"}, "unfinished agent trial")
    sequence = (["ready", "captured", "dns", "workload", "verified"] if mobile
                else ["ready", "load", "load", "voice", "mux"])
    arms = ("control", "restart")
    runs = []
    for offset in range(0, len(rows) - 1, len(sequence)):
        part = rows[offset:offset + len(sequence)]
        require([r["event"] for r in part] == sequence, "incomplete agent trial")
        first = part[0]
        group = len(runs) // 2
        arm = arms[(group + len(runs)) % 2]
        require(first["agent_verified"] and first["jumps"] == 1
                and first["group"] == group and first["variant"] == arm, "wrong agent or route")
        if mobile:
            require(part[-1]["same_process"], "changed agent")
            metrics = android(part[1:-1])
        else:
            metrics = desktop(part[1:], "restart", arm)
        runs.append(dict(pair=group, arm=arm, **metrics))
    require(runs and len(runs) % 2 == 0, "missing agent pair")
    return aggregate(runs, arms, mobile, False)


def live_path(events):
    sequence = ["ready"] + ["load"] * 6 + ["voice"] * 3 + ["leg"] * 2 + ["mux", "done"]
    require([r["event"] for r in events] == sequence and events[0]["pinned"], "incomplete live path")
    voices = events[7:10]
    probes = [p for v in voices for p in v["packets"]]
    require(len(probes) == sum(v["sent"] for v in voices) == 552, "wrong probe count")
    result = dict(sent=len(probes), received=sum(p["rtt_ms"] is not None for p in probes),
                  max_ms=max(p["rtt_ms"] for p in probes if p["rtt_ms"] is not None))
    for leg in events[10:12]:
        samples = [r["tcp"] for r in leg["rows"]]
        require(samples and all("rtt" in r and "bytes_sent" in r for r in samples), "missing leg")
        require(samples[-1]["bytes_sent"] - samples[0]["bytes_sent"] >= 24 * 1024**2, "short trace")
        # Linux ss omits zero-valued retransmission and reordering counters.
        result[leg["region"]] = {
            "max_rtt_ms": max(s["rtt"] for s in samples),
            "peak_notsent": max(s.get("notsent", 0) for s in samples),
            **{k: samples[-1].get(k, 0) - samples[0].get(k, 0) for k in ("bytes_retrans", "reord_seen")},
        }
    require("ru" in result and "fr" in result, "need both legs")
    windows = []
    for load in events[1:7]:
        bodies = load["loads"]
        require(len(bodies) == 4 and all(b["bytes"] == 1048576 for b in bodies), "wrong live workload")
        start = min(b["end_ms"] - 1000 * b["seconds"] for b in bodies)
        end = max(b["end_ms"] for b in bodies)
        rtts = [p["rtt_ms"] for p in probes if start <= p["sent_ms"] <= end and p["rtt_ms"] is not None]
        windows.append(dict(mbps=8 * 4194304 / (end - start) / 1000, p95_ms=p95(rtts), probes=len(rtts)))
    result["windows"] = windows
    return result


def report(path):
    with zipfile.ZipFile(path) as data:
        def read(name):
            return [json.loads(line) for line in data.read(name + ".jsonl").splitlines()]

        result, sockets = {}, {}
        telemetry = read("telemetry")
        require(telemetry[-1]["event"] == "done", "missing listener shutdown")
        for sample in telemetry:
            if "id" in sample:
                sockets.setdefault(sample["id"], []).append(sample)
        for name in ("mac1", "bulk", "android", "variant", "restart"):
            rows = read(name)
            trial = summarize(rows, name)
            for event in rows:
                if event["event"] == "tcp":
                    observed = event["rows"]
                    require(sockets.pop(observed[0]["id"], None) == observed,
                            "unmatched or repeated socket")
            result[name] = trial
        require(set(sockets) == {1}, "unexpected extra connections")
        result["calibration"] = tcp_stats(sockets[1], "cubic")
        result["path"] = live_path(read("path"))
        result["directssh"] = live_agents(read("directssh"))
        result["final"] = live_agents(read("final"))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--archive", type=Path)
    action.add_argument("--measure", choices=SHAPES)
    parser.add_argument("--ports", type=int, nargs=3, metavar=("SOCKS", "TCP", "UDP"))
    args = parser.parse_args()
    if args.archive:
        print(json.dumps(report(args.archive), indent=2, allow_nan=False))
    elif not args.ports:
        parser.error("--measure needs --ports")
    else:
        def emit(**kw):
            print(json.dumps(kw, allow_nan=False), flush=True)

        try:
            measure(args.measure, *args.ports, emit=emit)
        except Exception as error:
            emit(event="failed", reason=type(error).__name__)
            raise
