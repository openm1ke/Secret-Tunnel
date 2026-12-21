"""Summarize JSONL without treating unfinished attempts as successes."""
import argparse
from collections import Counter, defaultdict
import gzip
import json
import math
from pathlib import Path
from statistics import median

PHASES = {
    "tcp": ("start", "tcp_connected"),
    "after_tcp_before_auth": ("tcp_connected", "auth_start"),
    "exec_ack": ("exec_queued", "exec_ack"),
    "before_auth": ("start", "auth_start"),
    "auth": ("auth_start", "auth_ok"),
    "open": ("open_start", "open_confirmed"),
    "exec_to_data": ("exec_queued", "agent_data"),
    "mux_open": ("mux_open_start", "mux_open_confirmed"),
    "mux_handshake": ("mux_exec_queued", "stmux_ready"),
    "ready": ("start", "stmux_ready"),
    "socks": ("start", "socks_ready"),
}


def stats(values):
    data = sorted(values)
    return dict(n=len(data), median_ms=median(data)/1000,
                p95_ms=data[math.ceil(0.95*len(data))-1]/1000, max_ms=data[-1]/1000)


def summarize(rows):
    attempts = defaultdict(dict)
    outcomes = {}
    groups = {}
    boots, ready = set(), set()
    for row in rows:
        event = row.get("event")
        if event == "boot_start":
            boots.add(row["boot"])
        if event == "ready":
            ready.add(row["boot"])
        if "attempt" not in row:
            continue
        key = row.get("boot"), row["attempt"]
        marks = attempts[key]
        if "case" in row:
            groups[key] = "-".join(map(str, row["case"][:2]))
        if row.get("core_us") is not None:
            marks.setdefault(event, row["core_us"])
        if "observed" in row:
            outcomes[key] = row["observed"]
    counts = defaultdict(Counter)
    samples = defaultdict(lambda: defaultdict(list))
    for key, marks in attempts.items():
        group = groups.get(key, "first" if key[1] == 0 else "repeat")
        counts[group][outcomes.get(key, "unfinished")] += 1
        for phase, (begin, end) in PHASES.items():
            if begin in marks and end in marks:
                samples[group][phase].append(marks[end]-marks[begin])
    return {"boots": len(boots), "not_ready": len(boots-ready), "outcomes": counts,
            "completed_phases": {group: {k: stats(v) for k, v in data.items()}
                                 for group, data in samples.items()}}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("raw", type=Path)
    path = parser.parse_args().raw
    with (gzip.open(path, "rt") if path.suffix == ".gz" else path.open()) as f:
        print(json.dumps(summarize(map(json.loads, f)), indent=2))
