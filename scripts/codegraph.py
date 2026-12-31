#!/usr/bin/env python3
"""Local Graphify AST graph with freshness checks and bounded agent output."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / '.codegraph'
GRAPH = CACHE / 'graphify-out/graph.json'
MANIFEST = CACHE / 'inputs.json'
EXCLUDED = {'target', 'node_modules', '.venv', 'build', 'gen', 'third_party', 'third-party',
            'resources', 'jniLibs', '.serena', '.codegraph', 'graphify-out', '.agents', '.codex'}
EXCLUDED_ROOTS = {'docs', 'site', 'design', 'artifacts', 'output', 'dist'}


def inputs():
    paths = subprocess.check_output(['git', 'ls-files', '-z', '--cached', '--others',
                                     '--exclude-standard'], cwd=ROOT).decode().split('\0')
    result = {}
    for name in sorted(set(paths)):
        path = ROOT / name
        if not name or Path(name).parts[0] in EXCLUDED_ROOTS or EXCLUDED.intersection(Path(name).parts):
            continue
        if path.suffix == '.md' or '.local.' in path.name or not path.is_file() or path.is_symlink():
            continue
        if not path.resolve().is_relative_to(ROOT.resolve()):
            continue
        result[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    # Ignore rules and tool pins affect the graph even when sources don't change.
    for name in ['.gitignore', '.graphifyignore', 'tools/graph/uv.lock']:
        path = ROOT/name
        if path.exists():
            result[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    return result


def environment():
    # No semantic/media pass, model provider, global graph or query telemetry.
    return {**os.environ, 'GRAPHIFY_BACKEND': 'none', 'GRAPHIFY_QUERY_LOG_DISABLE': '1', 'OTEL_SDK_DISABLED': 'true', 'PYTHONUTF8': '1', 'PYTHONIOENCODING': 'utf-8'}


def command(*args):
    uv = shutil.which('uv')
    if not uv:
        raise ValueError('Install uv to use the optional code graph; scripts/dev.py still works without it')
    return [uv, 'run', '--project', str(ROOT/'tools/graph'), '--frozen', 'graphify', *args]


def status():
    current = inputs()
    try:
        old = json.loads(MANIFEST.read_text(encoding='utf-8'))
    except (OSError, ValueError):
        old = {}
    if not isinstance(old, dict):
        old = {}
    fresh = (GRAPH.is_file() and old.get('inputs') == current
             and old.get('root') == str(ROOT) and old.get('schema') == 1)
    if fresh and old.get('digest'):
        fresh = hashlib.sha256(GRAPH.read_bytes()).hexdigest() == old['digest']
    changed = sorted(name for name in set(current) | set(old.get('inputs', {}))
                     if current.get(name) != old.get('inputs', {}).get(name))
    return {'fresh': fresh, 'tracked_inputs': len(current), 'changed_count': len(changed),
            'changed_sample': changed[:10], 'graph': str(GRAPH.relative_to(ROOT)),
            'engine': 'graphifyy 0.9.130; local AST only', 'last_build': old.get('build'),
            'known_parser_warnings': old.get('coverage_warnings', []),
            'coverage_note': 'Parser warnings accumulated since a full build; --force re-evaluates them. AST edges are not compiler proof.'}


@contextmanager
def build_lock():
    # OS-owned locks disappear on crashes; no stale PID/lock-file cleanup needed.
    CACHE.mkdir(exist_ok=True)
    with (CACHE/'build.lock').open('a+b') as handle:
        if os.name == 'nt':
            import msvcrt
            handle.seek(0)
            if not handle.read(1):
                handle.write(b'0'); handle.flush()
            handle.seek(0)
            try:
                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
            except OSError as error:
                raise ValueError('Another graph build is running; retry after it finishes') from error
        else:
            import fcntl
            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError as error:
                raise ValueError('Another graph build is running; retry after it finishes') from error
        try:
            yield
        finally:
            if os.name == 'nt':
                handle.seek(0); msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                fcntl.flock(handle, fcntl.LOCK_UN)


def sibling_graph(snapshot):
    """Only reuse identical snapshots in linked worktrees of this Git repository."""
    listing = subprocess.check_output(['git', 'worktree', 'list', '--porcelain', '-z'], cwd=ROOT)
    for field in listing.decode('utf-8', 'surrogateescape').split('\0'):
        if not field.startswith('worktree '):
            continue
        root = Path(field[9:]).resolve()
        cache = root / '.codegraph'
        if root == ROOT or not cache.is_dir():
            continue
        try:
            manifest = cache / 'inputs.json'
            path = cache / 'graphify-out/graph.json'
            if not all(p.resolve().is_relative_to(root) for p in (manifest, path)):
                continue
            receipt = json.loads(manifest.read_bytes())
            if (not isinstance(receipt.get('build'), dict) or receipt.get('root') != str(root) or receipt.get('schema') != 1
                    or receipt.get('inputs') != snapshot):
                continue
            data = path.read_bytes()
            if hashlib.sha256(data).hexdigest() != receipt.get('digest'):
                continue
            graph = json.loads(data)
            if (not isinstance(graph.get('nodes'), list) or not isinstance(graph.get('edges'), list)
                    or graph.get('input_tokens') or graph.get('output_tokens')):
                continue
            return data, receipt
        except (OSError, ValueError, AttributeError):
            continue


def publish(receipt):
    temporary = MANIFEST.with_suffix('.tmp')
    temporary.write_text(json.dumps(receipt, ensure_ascii=False), encoding='utf-8')
    temporary.replace(MANIFEST)


def ensure_graph(force=False, offline=False):
    if not force and status()['fresh']:
        return
    with build_lock():
        if not force and status()['fresh']:
            return
        try:
            previous = json.loads(MANIFEST.read_bytes())
        except (OSError, ValueError):
            previous = {}
        if not isinstance(previous, dict):
            previous = {}
        # A failed forced rebuild must not leave the old receipt certifying partial output.
        MANIFEST.unlink(missing_ok=True)
        before = inputs()
        started = time.monotonic()
        shared = None if force else sibling_graph(before)
        if shared:
            data, receipt = shared
            if inputs() != before:
                raise ValueError('Sources changed while copying the graph')
            GRAPH.parent.mkdir(parents=True, exist_ok=True)
            temporary = GRAPH.with_suffix('.tmp')
            temporary.write_bytes(data)
            temporary.replace(GRAPH)
            receipt['root'] = str(ROOT)
            receipt['build'] = dict(receipt['build'], reused=True,
                                    seconds=round(time.monotonic() - started, 3))
            publish(receipt)
            return
        args = ['extract', str(ROOT), '--code-only', '--no-dedup', '--no-cluster',
                '--max-workers', '4', '--out', str(CACHE)]
        # A copied graph has no corresponding extractor cache in this checkout.
        if force or (previous.get('build') or {}).get('reused'):
            args.append('--force')
        env = environment()
        if offline:
            env['UV_OFFLINE'] = '1'
        with (CACHE/'build.log').open('w', encoding='utf-8') as log:
            result = subprocess.run(command(*args), cwd=ROOT, env=env,
                                    stdout=log, stderr=subprocess.STDOUT, timeout=300)
        if result.returncode:
            raise ValueError('Graph build failed; inspect .codegraph/build.log')
        after = inputs()
        if before != after:
            raise ValueError('Sources changed during indexing; query again to rebuild a current graph')
        graph = json.loads(GRAPH.read_text(encoding='utf-8'))
        if graph.get('input_tokens', 0) or graph.get('output_tokens', 0):
            raise ValueError('Unexpected semantic extraction; refusing this graph')
        warnings = [line.strip() for line in (CACHE/'build.log').read_text(encoding='utf-8').splitlines()
                    if 'warning:' in line.lower()]
        coverage_warnings = sorted(set(([] if force else previous.get('coverage_warnings', [])) + warnings))
        record = {'coverage_warnings': coverage_warnings, 'schema': 1, 'root': str(ROOT), 'inputs': after, 'build': {
            'seconds': round(time.monotonic()-started, 3), 'nodes': len(graph['nodes']),
            'edges': len(graph['edges']), 'warnings': warnings}}
        record['digest'] = hashlib.sha256(GRAPH.read_bytes()).hexdigest()
        publish(record)


def bounded(text, limit=5000):
    footer = '\n[Output capped. Narrow the question or use a file/symbol-specific query.]'
    if len(text) > limit:
        return text[:limit-len(footer)].rsplit('\n', 1)[0] + footer
    return text


def query(question, budget=800):
    if not question.strip() or len(question) > 1000 or question.startswith('-'):
        raise ValueError('Provide a short code question, not CLI options')
    ensure_graph()
    result = subprocess.run(command('query', question, '--graph', str(GRAPH), '--budget',
                                    str(max(100, min(budget, 1500))), '--depth', '1'),
                            cwd=ROOT, env=environment(), text=True, encoding='utf-8',
                            capture_output=True, timeout=45)
    if result.returncode:
        raise ValueError(bounded(result.stderr or result.stdout))
    # Graphify's budget is soft when all nodes fit but their edges don't.
    # Apply an explicit character cap, and report truncation rather than hide it.
    return bounded(result.stdout)


def configure_codex():
    path = ROOT/'.codex/config.toml'
    existing = path.read_text(encoding='utf-8') if path.exists() else ''
    if '[mcp_servers.secret-tunnel-graph]' in existing:
        raise ValueError('Graph MCP already configured; inspect the local .codex/config.toml')
    uv = shutil.which('uv')
    if not uv:
        raise ValueError('Install uv first')
    ensure_graph()
    section = ('\n[mcp_servers.secret-tunnel-graph]\n'
               f'command = {json.dumps(uv)}\n'
               f'args = {json.dumps(["run", "--project", str(ROOT/"tools/graph"), "--frozen", "python", str(ROOT/"tools/graph/server.py")])}\n'
               f'cwd = {json.dumps(str(ROOT))}\nstartup_timeout_sec = 120\ntool_timeout_sec = 360\n'
               'enabled_tools = ["code_context", "graph_status"]\n')
    path.parent.mkdir(exist_ok=True)
    path.write_text(existing+section, encoding='utf-8')
    print('Configured two local graph tools for this checkout; reload the client to discover them.')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    build = sub.add_parser('build'); build.add_argument('--force', action='store_true')
    sub.add_parser('status')
    search = sub.add_parser('query'); search.add_argument('question'); search.add_argument('--budget', type=int, default=800)
    sub.add_parser('configure-codex')
    args = parser.parse_args(argv)
    if args.command == 'build':
        ensure_graph(args.force); print(json.dumps(status(), ensure_ascii=False, indent=2))
    elif args.command == 'status':
        print(json.dumps(status(), ensure_ascii=False, indent=2))
    elif args.command == 'query':
        print(query(args.question, args.budget))
    elif args.command == 'configure-codex':
        configure_codex()


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8')
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        sys.exit(f'Code graph: {error}')
