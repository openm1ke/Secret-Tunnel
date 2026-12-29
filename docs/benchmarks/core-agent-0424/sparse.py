"""Run from repository root with the scheduler change present. Uses scratch builds."""
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile

BASE = 'ad69d453a02ce8da431414a21d9a67134665fbdb'
SOURCE = Path('stream-mux/src/scheduler.rs')
PROBE = """
    #[test]
    fn bench_sparse() {
        let mut q = Scheduler::default();
        let mut f = frame(1, Kind::Data, true, 160);
        let start = Instant::now();
        for i in 0..2_000_000u32 {
            f.frame.id = i % 1000 + 1;
            q.push(std::hint::black_box(f));
            f = q.next().unwrap();
            q.complete(f.frame.id, Some(true), None);
        }
        println!("elapsed {}", start.elapsed().as_nanos());
    }
"""


def build(root, label, source):
    path = root / SOURCE
    body, last, tail = source.rpartition('}')
    assert last and not tail.strip() and 'mod tests {' in body
    path.write_text(body + PROBE + '}\n')
    output = subprocess.check_output([
        'cargo', 'test', '--locked', '--release', '--lib', '--no-run',
        '--message-format=json', '--manifest-path', str(root / 'stream-mux/Cargo.toml'),
        '--target-dir', str(root / 'target'),
    ], text=True)
    binary, = [r['executable'] for r in map(json.loads, output.splitlines()) if r.get('executable')]
    shutil.copy(binary, root / label)


def main():
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        shutil.copytree('stream-mux', root / 'stream-mux', ignore=shutil.ignore_patterns('target'))
        base = subprocess.check_output(['git', 'show', f'{BASE}:{SOURCE.as_posix()}'], text=True)
        build(root, 'A', base)
        build(root, 'D', SOURCE.read_text())
        runs = {'A': [], 'D': []}
        for label in 'ADDADAAD' * 2:
            text = subprocess.check_output([root / label, 'bench_sparse', '--nocapture'], text=True)
            result, = [int(s.split()[1]) for s in text.splitlines() if s.startswith('elapsed ')]
            runs[label].append(result)
            print(label, 'elapsed', result)
        a, d = map(statistics.median, runs.values())
        print(f'A {a} ns, D {d} ns, {100 * (d / a - 1):+.2f}%')


if __name__ == '__main__':
    main()
