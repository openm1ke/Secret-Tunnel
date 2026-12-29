"""Recompute the Markdown tables from the archived probe results."""
import json
from collections import defaultdict
from pathlib import Path
from random import Random
from statistics import median
from zipfile import ZipFile

pairs = defaultdict(list)
streams = defaultdict(list)
with ZipFile(Path(__file__).with_name("raw.zip")) as archive:
    for name in sorted(archive.namelist()):
        if not name.endswith(".jsonl"):
            continue
        stem = Path(name).stem
        for line in archive.read(name).splitlines():
            r = json.loads(line)
            if name.startswith(("pair", "base")):
                if r["seq"] >= 0:
                    for key in r["ms"].keys() - {"X", "F"}:
                        if {"X", "F"} <= r["ms"].keys():
                            pairs[key].append(r["ms"])
                continue
            if name.startswith("data/"):
                if r["event"] != "udp":
                    continue
                _, group, run, _ = name.split("/")
                label, variant = ("Linux +55 ms" if group.endswith("slower") else "Linux"), run[-1]
                keys = group[0] if group[0].isupper() else "T"
            else:
                variant = r["client"]
                label = "Realme" if name.startswith("phone") else r.get("platform", "WAN")
                keys = stem.removeprefix("phone").removeprefix("mobile").removeprefix("wan")[0]
            for key in keys:
                if variant in ("F", key):
                    streams[key, label, r["burst"]].append((variant, r))


def pct(values, q):
    return sorted(values)[(q * len(values) - 1) // 100]


def diff(a, b):
    change = f"{100 * (b/a - 1):+.1f}%" if a else "—"
    return f"{a:.2f} → {b:.2f} ({change})"


print("# Сравнение с F для каждой серии\n")
print("## Парные одиночные запросы на Oblako\n")
print("|Вариант|Пар|p95 X, мс|p50, мс|p95, мс|p99, мс|Дольше X на >30 мс, шт.|")
print("|---|---:|---:|---:|---:|---:|---:|")
for key, rows in sorted(pairs.items()):
    x, f, v = [[row[k] for row in rows] for k in ("X", "F", key)]
    cells = [diff(pct(f, q), pct(v, q)) for q in (50, 95, 99)]
    counts = [sum(a - b > 30 for a, b in zip(samples, x)) for samples in (f, v)]
    print(f"|{key}|{len(rows)}|{pct(x, 95):.2f}", *cells, diff(*counts), "", sep="|")

print("\n## Отдельные запуски с окнами в 1 и 32 пакета\n")
print("|Вариант|Стенд|Окно|Получено/отправлено F → вариант|Мбит/с|p50, мс|p95, мс|p99, мс|")
print("|---|---|---:|---|---:|---:|---:|---:|")
for (key, label, burst), rows in sorted(streams.items()):
    stats, counts = [], []
    for k in ("F", key):
        selected = [r for variant, r in rows if variant == k]
        times = [t for r in selected for t in r["rtt_ms"]]
        counts.append("/".join(str(sum(r[field] for r in selected)) for field in ("received", "sent")))
        stats.append([median(r["mbps"] for r in selected)] + [pct(times, q) for q in (50, 95, 99)])
    print(f"|{key}|{label}|{burst}|{' → '.join(counts)}", *(diff(a,b) for a,b in zip(*stats)), "", sep="|")

print("\n## Разброс скорости при окне 32\n")
print("Соседние запуски образуют пару. Границы по 10 000 выборкам пар с возвращением.\n")
print("|Вариант|Стенд|Пар|Медленнее F|Границы 2,5% и 97,5%|")
print("|---|---|---:|---:|---:|")
for key, label, burst in sorted(streams):
    if burst != 32 or label not in ("Realme", "WAN"):
        continue
    samples = streams[key, label, 32]
    runs = [dict((k, row["mbps"]) for k, row in samples[i:i+2]) for i in range(0, len(samples), 2)]
    rng = Random(27)
    changes = []
    for _ in range(10000):
        chosen = rng.choices(runs, k=len(runs))
        f, m = [median(r[k] for r in chosen) for k in ("F", key)]
        changes.append(100 * (m / f - 1))
    changes.sort()
    slower = sum(r[key] < r["F"] for r in runs)
    print(f"|{key}|{label}|{len(runs)}|{slower}|{changes[249]:+.2f}% … {changes[9749]:+.2f}%|")

print("\n## Разница задержек на Oblako, мс\n")
print("Границы 2,5% и 97,5% по 1000 выборкам блоков из 8 соседних пар с возвращением.")
print("Отрицательное значение означает уменьшение задержки относительно F.\n")
print("|Вариант|p50|p95|p99|")
print("|---|---:|---:|---:|")
for key, rows in sorted(pairs.items()):
    blocks = [rows[i:i+8] for i in range(0, len(rows), 8)]
    rng = Random(27)
    samples = defaultdict(list)
    for _ in range(1000):
        chosen = [r for block in rng.choices(blocks, k=len(blocks)) for r in block]
        f, variant = [sorted(r[k] for r in chosen) for k in ("F", key)]
        for q in (50, 95, 99):
            i = (q * len(chosen) - 1) // 100
            samples[q].append(variant[i] - f[i])
    cells = []
    for values in samples.values():
        values.sort()
        cells.append(f"{values[24]:+.1f} … {values[974]:+.1f}")
    print(f"|{key}", *cells, "", sep="|")
