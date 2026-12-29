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


def probe(folder, version, n):
    runs = []
    for path in folder.glob('*' + version + '.jsonl'):
        values = {}
        for r in rows(path):
            assert r['packets'] == 4096
            label = f"{r['kind']}{r['size']}"
            for field in ('allocs', 'bytes', 'ns'):
                values[label + '_' + field] = r[field]
        assert len(values) == 18
        runs.append(values)
    assert len(runs) == n
    return runs


def ssh(version):
    files = sorted((root / 'perf').glob('[1-8]' + version + '/*-core1.jsonl'))
    assert len(files) == 4
    return [metrics(f) for f in files]


def hops(v, level):
    path, = (root / 'perf' / ('hops' + v)).glob(f'*-core{level}.jsonl')
    data = rows(path)
    assert data[-1]['tcp_ok'] and data[-1]['calibrated']
    repeat = [r for r in data if r['event'] == 'repeat']
    assert len(repeat) == 25 and all(r['verified'] == 1 for r in repeat)
    return {f'core{level}_repeat_mbps': median(r['mbps'] for r in repeat)}


def section(title, a, b):
    print(f'\n### {title}\n')
    print('| Показатель | До | После | Изменение |')
    print('|---|---:|---:|---:|')
    table(a, b)


for root, version in [(Path('final'), 'S'), (Path('.'), 'U')]:
    print(f'\n## D → {version}')
    for folder in sorted((root / 'samples').iterdir()):
        section(folder.name, probe(folder, 'D', 8), probe(folder, version, 8))
    section('SSH, один переход', ssh('D'), ssh(version))
    section('SSH, несколько переходов', [
        {**hops('D', 2), **hops('D', 3)}
    ], [{**hops(version, 2), **hops(version, 3)}])

    sent = received = 0
    for path in sorted((root / 'perf').rglob('*.jsonl')):
        if path.parent.name == 'faults':
            continue
        data = rows(path)
        assert data[-1]['tcp_ok'] and data[-1]['completed'], path
        for r in data:
            if r['event'] == 'udp':
                sent += r['sent']
                received += r['received']
    print(f'\nUDP по всем сериям, получено {received} из {sent}.')

print('\n## Пилот')
for version in 'MPU':
    section('D → ' + version, probe(Path('comparison'), 'D', 8),
            probe(Path('comparison'), version, 8))

print('\n## Один агент S, меняется только клиент')
cross = Path('final/perf/cross')
manifests = [rows(f)[0] for f in cross.rglob('*.jsonl')]
assert len(manifests) == 8 and len({m['agent_sha256'] for m in manifests}) == 1
for version in 'DS':
    expected = rows(next(Path('final/perf').glob('[1-8]' + version + '/*.jsonl')))[0]
    files = sorted(cross.glob('[1-8]' + version + '/*.jsonl'))
    assert len(files) == 4 and all(rows(f)[0]['sha256'] == expected['sha256'] for f in files)
assert manifests[0]['agent_sha256'] == expected['agent_sha256']
section('Клиент D → S, один переход', *[
    [metrics(f) for f in sorted(cross.glob('[1-8]' + v + '/*.jsonl'))] for v in 'DS'
])

print('\n## Три перехода, включая дополнительные повторы')


def repeat3(version):
    paths = sorted(Path('final/perf').glob('hops' + version + '/*-core3.jsonl'))
    paths += sorted(Path('final/perf/three').glob('*' + version + '/*-core3.jsonl'))
    assert len(paths) == 3
    runs = []
    for path in paths:
        data = rows(path)
        repeat = [r for r in data if r['event'] == 'repeat']
        assert data[-1]['tcp_ok'] and data[-1]['calibrated']
        assert len(repeat) == 25 and all(r['verified'] == 1 for r in repeat)
        rates = [r['mbps'] for r in repeat]
        total = sum(r['bytes_each'] for r in repeat)
        elapsed = sum(r['seconds'] for r in repeat)
        runs.append({'median_mbps': median(rates), 'total_mbps': total * 8 / elapsed / 1e6})
    return runs


section('Медианы трёх серий', repeat3('D'), repeat3('S'))
