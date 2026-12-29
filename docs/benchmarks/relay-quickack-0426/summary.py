"""Rebuild the table with python3 summary.py."""
from collections import defaultdict
import json
from pathlib import Path
from statistics import median
from zipfile import ZipFile

data = defaultdict(list)
with ZipFile(Path(__file__).with_name("raw.zip")) as archive:
    for name in archive.namelist():
        if not name.endswith(".jsonl"):
            continue
        for line in archive.read(name).splitlines():
            r = json.loads(line)
            label = r.get("platform", "pilot" if name == "pilot.jsonl" else "WAN")
            data[label, r["burst"], r["client"]].append(r)


def metrics(rows):
    t = sorted(x for r in rows for x in r["rtt_ms"])
    return [median(r["mbps"] for r in rows), median(t),
            t[(95 * len(t) - 1) // 100], t[(99 * len(t) - 1) // 100]]


print("| Стенд | Пакетов | Режим | Мбит/с | p50 мс | p95 мс | p99 мс | Получено |")
print("|---|---:|---|---:|---:|---:|---:|---:|")
for (name, burst, mode), rows in sorted(data.items()):
    ref = metrics(data[name, burst, "R"])
    cells = [f"{x:.2f}" + (f" ({100 * (x / base - 1):+.1f}%)" if mode != "R" else "")
             for x, base in zip(metrics(rows), ref)]
    counts = "/".join(str(sum(r[k] for r in rows)) for k in ("received", "sent"))
    print("| " + " | ".join([name, str(burst), mode, *cells, counts]) + " |")
