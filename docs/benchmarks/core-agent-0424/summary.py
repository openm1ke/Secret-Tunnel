"""Run from the extracted raw directory with Python 3.11+."""
import json
import math
from pathlib import Path
from statistics import median


def rows(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def quantiles(values):
    ordered = sorted(values)
    return {f'p{p}': ordered[math.ceil(len(values) * p / 100) - 1] for p in (50, 95, 99)}


def metrics(path):
    data = rows(path)
    assert data[-1]['tcp_ok'] and data[-1]['calibrated']
    out = {}
    profiles = {}
    for r in data:
        if r['event'] == 'profile':
            # Each later level overwrites held/drained. Check the last level below.
            profiles[r['stage']] = r
        elif r['event'] == 'tcp':
            assert r['verified'] == r['count']
            out[f"tcp{r['count']}"] = r['mbps']
        elif r['event'] == 'short':
            assert len(r['ms']) == 120
            for key, value in quantiles(r['ms']).items():
                out[f"{r['kind']}_{key}"] = value
        elif r['event'] == 'udp' and r['burst'] == 32:
            out['udp_mbps'] = r['mbps']
            out['lost'] = r['sent'] - r['received']
            for key, value in quantiles(r['rtt_ms']).items():
                out['burst_' + key] = value
    assert profiles['held']['count'] == profiles['drained']['count'] == 1000
    repeat = [r for r in data if r['event'] == 'repeat']
    assert len(repeat) == 50 and all(r['verified'] == 1 for r in repeat)
    out['repeat_mbps'] = median(r['mbps'] for r in repeat)
    gigabytes = sum(r['bytes_each'] for r in repeat) / 1e9
    for side in ['clients', 'agents']:
        def sample(stage):
            return profiles[stage][side][0]

        before, after = sample('repeat_start'), sample('repeated')
        for key in ['user', 'system', 'cpu_ticks', 'syscr', 'syscw']:
            delta = after[key] - before[key]
            if key in ['user', 'system', 'cpu_ticks']:
                delta /= before['hz']
            field = 'cpu_s' if key == 'cpu_ticks' else key
            out[f'{side}_{field}'] = delta
        out[side + '_cpu_s_per_GB'] = out[side + '_cpu_s'] / gigabytes
        for key in ['fds', 'sockets', 'threads', 'rss_kib', 'peak']:
            for stage in ['held', 'drained']:
                out[f'{side}_{stage}_{key}'] = sample(stage)[key]
        out[side + '_idle_ticks'] = sample('idle')['cpu_ticks'] - sample('warm')['cpu_ticks']
        assert not any(profiles['stopped'][side])
    out['stop_ms'] = (profiles['stopped']['us'] - profiles['end']['us']) / 1000
    return out


def table(a, b):
    for key in a[0]:
        x, y = [median(t[key] for t in items) for items in (a, b)]
        delta = f'{100 * (y / x - 1):+.2f}%' if x else 'n/a'
        print(f'| {key} | {x:.7g} | {y:.7g} | {delta} |')


def mux_stats(folder, name):
    runs = []
    for path in sorted(Path(folder).glob('*' + name + '.jsonl')):
        values = [r['result']['mbps'] for r in rows(path) if r['mux'] and not r['warmup']]
        assert len(values) == 500
        runs.append({f'mux_{j // 100 + 1}': median(values[j:j + 100]) for j in range(0, 500, 100)})
    assert len(runs) == 8
    return runs


if __name__ == '__main__':
    for folder, count in [('cleanperf', 4), ('perf', 3)]:
        print(folder)
        runs = [[metrics(p) for p in sorted(Path(folder).glob('[1-8]' + c + '/*.jsonl'))]
                for c in 'AD']
        assert all(len(group) == count for group in runs)
        table(*runs)
    for folder, labels in [('mux2', 'AB'), ('mux2', 'AC'), ('finalmux', 'AD')]:
        print(folder, labels)
        table(*(mux_stats(folder, c) for c in labels))


def tails(path):
    data = rows(path)
    assert data[-1]['tcp_ok'] and data[-1]['calibrated']
    out = {}
    rate = []
    for r in data:
        if r['event'] == 'short':
            assert len(r['ms']) == 1200
            for key, value in quantiles(r['ms']).items():
                out[f"{r['kind']}_{key}"] = value
        elif r['event'] == 'tcp':
            assert r['verified'] == r['count'] == 1000
            rate.append(r['mbps'])
    assert len(rate) == 3
    out['tcp1000'] = median(rate)
    return out


if __name__ == '__main__':
    print('tailperf')
    groups = [[tails(p) for p in sorted(Path('tailperf').glob('[1-8]' + c + '/*.jsonl'))]
              for c in 'AD']
    assert all(len(group) == 4 for group in groups)
    table(*groups)


def cross(path):
    out = tails(path)
    levels = [r for r in rows(path) if r['event'] == 'tcp']
    out['admission_ms'] = median(r['admission_ms'] for r in levels)
    out['total_mbps'] = (sum(r['bytes_each'] * r['verified'] for r in levels) * 8e-6
                         / sum(r['seconds'] for r in levels))
    return out


if __name__ == '__main__':
    for agent in 'AD':
        groups = [[cross(p) for p in sorted(Path('tailperf').glob('cross?' + agent + c + '/*.jsonl'))]
                  for c in 'AD']
        assert all(len(group) == 2 for group in groups)
        print('cross, agent', agent)
        table(*groups)


def repeated(folder, pattern, event, count):
    path, = folder.glob(pattern)
    data = rows(path)
    assert data[-1]['tcp_ok'] and data[-1]['calibrated']
    return median(r['mbps'] for r in data if r['event'] == event and r['count'] == count)


if __name__ == '__main__':
    print('retry')
    retry = []
    for label in 'AD':
        fixed = Path('cleanperf', 'retry' + label)
        loss = Path('cleanperf', 'loss' + label)
        rates = {f'{n} SSH, 25 передач': repeated(fixed, f'*-core{n}.jsonl', 'repeat', 1)
                 for n in (2, 3)}
        rates.update({f'lossy {n}': repeated(loss, '*-lossy.jsonl', 'tcp', n) for n in (1, 10)})
        retry.append([rates])
    table(*retry)
