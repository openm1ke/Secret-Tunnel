"""Recompute the paired comparisons with python3 summary.py."""
from collections import defaultdict
import json
from pathlib import Path
from statistics import median
from zipfile import ZipFile

data = defaultdict(list)
with ZipFile(Path(__file__).with_name("raw.zip")) as archive:
    for name in sorted(archive.namelist()):
        if not name.endswith(".jsonl"):
            continue
        for line in archive.read(name).splitlines():
            r = json.loads(line)
            if name.startswith("data/control/"):
                if r["event"] == "udp":
                    data["Linux " + r["case"], r["burst"], name.split("/")[2][-1]].append(r)
                continue
            if name.startswith("data/"):
                continue
            label = "Realme" if name.startswith("phone") else r.get("platform", "WAN")
            which = "I" if name in {"phone.jsonl", "mobile.jsonl", "wan1.jsonl", "wan2.jsonl"} else "II"
            if name in {"wan3.jsonl", "wan4.jsonl"} and r["client"] in {"A", "Q"}:
                data["WAN II Q", r["burst"], r["client"]].append(r)
                if r["client"] == "Q":
                    continue
            data[label + " " + which, r["burst"], r["client"]].append(r)


def metrics(rows):
    t = sorted(x for r in rows for x in r["rtt_ms"])
    rss = [r["end"]["VmRSS"] for r in rows if "VmRSS" in r.get("end", {})]
    return [median(r["mbps"] for r in rows), median(t),
            t[(95 * len(t) - 1) // 100], t[(99 * len(t) - 1) // 100],
            median(rss) if rss else None]


def cell(x, base, mode):
    if x is None:
        return "—"
    relative = f" ({100 * (x / base - 1):+.1f}%)" if mode != "A" and base else ""
    return f"{x:.2f}" + relative


print("| Стенд | Пакетов | Режим | Мбит/с | p50 мс | p95 мс | p99 мс | RSS КиБ | Получено |")
print("|---|---:|---|---:|---:|---:|---:|---:|---:|")
for (name, burst, mode), rows in sorted(data.items()):
    ref = metrics(data[name, burst, "A"])
    cells = [cell(x, base, mode) for x, base in zip(metrics(rows), ref)]
    counts = "/".join(str(sum(r[k] for r in rows)) for k in ("received", "sent"))
    print("| " + " | ".join([name, str(burst), mode, *cells, counts]) + " |")
