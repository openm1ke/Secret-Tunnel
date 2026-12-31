#!/usr/bin/env python3
"""Offline repository navigation with optional local Graphify acceleration."""
import argparse
import ast
import fnmatch
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from dataclasses import dataclass

ROOT = Path(__file__).resolve().parents[1]
CATALOG = Path(__file__).with_name('dev-map.json')
EXTENSIONS = {'.rs', '.ts', '.tsx', '.js', '.mjs', '.kt', '.swift', '.py'}
EXCLUDED = {'target', 'build', 'dist', 'node_modules', 'gen', 'third_party', 'third-party', 'jniLibs'}


def git(*args):
    return subprocess.check_output(['git', *args], cwd=ROOT).decode('utf-8', 'replace')


def files():
    # Never walk caches, HOME, local configuration or a sibling worktree.
    paths = git('ls-files', '-z', '--cached', '--others', '--exclude-standard').split('\0')
    return sorted({p for p in paths if p and not EXCLUDED.intersection(Path(p).parts)
                   and (ROOT / p).is_file() and not (ROOT / p).is_symlink()
                   and (ROOT / p).resolve().is_relative_to(ROOT.resolve())})


def masked(source, language):
    """Hide strings/comments while preserving offsets. Not a compiler parser."""
    out = list(source)
    i, size = 0, len(source)
    while i < size:
        start, end = i, None
        if source.startswith('//', i):
            end = source.find('\n', i)
            if end < 0: end = size
        elif source.startswith('/*', i):
            depth, j = 1, i + 2
            while j < size and depth:
                if source.startswith('/*', j): depth += 1; j += 2
                elif source.startswith('*/', j): depth -= 1; j += 2
                else: j += 1
            end = j
        else:
            raw = re.match(r'(?:br|r)(#{0,32})"', source[i: i + 36]) if language == '.rs' and (i == 0 or not source[i-1].isalnum()) else None
            if raw:
                terminator = '"' + raw[1]
                pos = source.find(terminator, i + raw.end())
                end = size if pos < 0 else pos + len(terminator)
            elif source.startswith('"""', i):
                pos = source.find('"""', i + 3)
                end = size if pos < 0 else pos + 3
            elif source[i] in ('"', "'", '`'):
                quote = source[i]
                # Rust lifetimes are not character literals.
                char = re.match(r"'(?:\\(?:u\{[^}]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'", source[i:i+20]) if language == '.rs' and quote == "'" else None
                if language == '.rs' and quote == "'":
                    if char: end = i + char.end()
                else:
                    j = i + 1
                    while j < size:
                        if source[j] == '\\': j += 2
                        elif source[j] == quote: j += 1; break
                        else: j += 1
                    end = min(j, size)
        if end is None:
            i += 1
        else:
            out[start:end] = ['\n' if c == '\n' else ' ' for c in source[start:end]]
            i = end
    return ''.join(out)


@dataclass(frozen=True)
class Symbol:
    path: str
    line: int
    name: str
    kind: str
    owner: str = ''

    @property
    def qualified(self):
        return self.owner + '.' + self.name if self.owner else self.name

    def label(self):
        return f'{self.path}:{self.line}  {self.kind} {self.qualified}'


def extract(path, source):
    extension = Path(path).suffix
    if extension == '.py':
        try: tree = ast.parse(source)
        except SyntaxError: return []
        found = []
        def visit(node, parents=()):
            for child in ast.iter_child_nodes(node):
                named = isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
                if named:
                    found.append(Symbol(path, child.lineno, child.name, 'class' if isinstance(child, ast.ClassDef) else 'def', '.'.join(parents)))
                visit(child, parents + (child.name,) if named else parents)
        visit(tree)
        return found
    text = masked(source, extension)
    pairs, stack = {}, []
    for i, c in enumerate(text):
        if c == '{': stack.append(i)
        elif c == '}' and stack: pairs[stack.pop()] = i
    pattern = r'\b(fn|function|fun|func|class|struct|enum|trait|interface|object|mod)\s+(?:<[^>\n]{1,120}>\s*)?([A-Za-z_$][\w$]*)'
    declarations = list(re.finditer(pattern, text))
    scopes = []
    for match in declarations:
        if match[1] not in {'class', 'struct', 'enum', 'trait', 'interface', 'object', 'mod'}: continue
        brace = text.find('{', match.end(), match.end() + 250)
        semicolon = text.find(';', match.end(), match.end() + 250)
        if brace in pairs and (semicolon < 0 or brace < semicolon): scopes.append((brace, pairs[brace], match[2]))
    if extension == '.rs':
        for match in re.finditer(r'\bimpl(?:<[^{}\n]+>)?\s+([^{};\n]+)\{', text):
            name = match[1].split(' for ')[-1].strip().split('<')[0].strip().split('::')[-1]
            brace = match.end() - 1
            if brace in pairs and re.fullmatch(r'\w+', name): scopes.append((brace, pairs[brace], name))
    found = []
    for match in declarations:
        if match[1] == 'mod': continue
        owner = '.'.join(s[2] for s in sorted(scopes) if s[0] < match.start() < s[1])
        found.append(Symbol(path, text.count('\n', 0, match.start()) + 1, match[2], match[1], owner))
    if extension in {'.ts', '.tsx', '.js', '.mjs'}:
        for m in re.finditer(r'\b(?:const|let)\s+(\w+)\s*=\s*(?:async\s+)?(?:\([^;{}]{0,350}\)|\w+)\s*=>', text):
            found.append(Symbol(path, text.count('\n', 0, m.start()) + 1, m[1], 'arrow'))
    return sorted(found, key=lambda s: (s.line, s.name))


class Repository:
    def __init__(self):
        self.paths = files()
        self.catalog = json.loads(CATALOG.read_text(encoding='utf-8'))
        detail = json.loads(CATALOG.with_name('dev-topics.json').read_text(encoding='utf-8'))
        self.topics = detail['topics']
        self.experiments = detail['experiments']
        self.cache = {}

    def source(self, path):
        if path not in self.paths: raise ValueError(f'Not a non-ignored repository file: {path}')
        if (ROOT / path).stat().st_size > 1_000_000: raise ValueError('File exceeds the 1 MB navigation limit')
        return (ROOT / path).read_text(encoding='utf-8')

    def symbols(self, path):
        if path not in self.cache:
            self.cache[path] = extract(path, self.source(path)) if Path(path).suffix in EXTENSIONS else []
        return self.cache[path]

    def guidance(self, area):
        guides = list(area.get('guidance', []))
        for entry in area['entry']:
            path = Path(entry.partition('#')[0])
            for parent in reversed(path.parents):
                guide = (parent / 'AGENTS.md').as_posix()
                if parent != Path('.') and guide in self.paths and guide not in guides:
                    guides.append(guide)
        return guides

    def anchor(self, entry):
        path, sep, name = entry.partition('#')
        self.source(path)
        if not sep: return path
        matches = [s for s in self.symbols(path) if name in {s.name, s.qualified}]
        if not matches: raise ValueError(f'Missing declaration: {entry}')
        if len(matches) > 1:
            raise ValueError(f'Ambiguous declaration: {entry}; use its qualified name')
        return matches[0].label()


def bounded(text, limit):
    if len(text) > limit:
        footer = '\n[Output capped; narrow the area/query or request another source window.]'
        if limit <= len(footer):
            return footer.strip()[:limit]
        text = text[:limit-len(footer)].rsplit('\n', 1)[0] + footer
    return text


def selected_checks(catalog, paths):
    chosen = {'navigation'}
    unknown = []
    for path in paths:
        areas = [a for a in catalog['areas'].values() if any(fnmatch.fnmatchcase(path, p) for p in a['watch'])]
        # Prose-only changes do not require Rust/Android builds locally.
        if path.endswith('.md') or path.startswith('docs/'):
            if path.startswith('docs/help/'): chosen.add('help')
            continue
        if not areas: unknown.append(path)
        for area in areas: chosen.update(area['checks'])
    return sorted(chosen), sorted(unknown)


def changed(base):
    if base:
        if base.startswith('-'): raise ValueError('A Git ref cannot begin with -')
        commit = git('rev-parse', '--verify', '--end-of-options', base + '^{commit}').strip()
    else: commit = 'HEAD'
    paths = git('diff', '--name-only', '--no-renames', '-z', commit, '--').split('\0')
    paths += git('ls-files', '--others', '--exclude-standard', '-z').split('\0')
    return sorted({p for p in paths if p})


def graph_for_task():
    """Refresh on navigation boundaries. Offline navigation also works without uv."""
    if os.environ.get('ST_CODEGRAPH') == 'off' or os.environ.get('CI'):
        return None
    import codegraph
    try:
        codegraph.ensure_graph(offline=True)
        return codegraph.GRAPH
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'Graphify unavailable, using verified map only: {error}', file=sys.stderr)
        return None


def calls(graph_path, paths, lines=None, limit=8):
    """Select edges by source location. Bare method names collide across languages."""
    if not graph_path or not paths:
        return []
    graph = json.loads(graph_path.read_bytes())
    nodes = {n['id']: n for n in graph['nodes']}

    def here(node):
        path = node.get('source_file')
        return path in paths and (lines is None or (path, node.get('source_location')) in lines)

    def label(node):
        return f"{node['source_file']}:{node.get('source_location', '?')} {node.get('label', '?')}"

    hits = set()
    # Prefer production call sites over similarly named Rust test helpers.
    test_starts = {}
    def test_code(node):
        path = node['source_file']
        if 'test' in Path(path).stem or 'tests' in Path(path).parts:
            return True
        if (not path.endswith('.rs') or path not in paths or not (ROOT / path).is_file()
                or not (ROOT / path).resolve().is_relative_to(ROOT) or (ROOT / path).is_symlink()):
            return False
        if path not in test_starts:
            source = (ROOT / path).read_text(encoding='utf-8')
            match = re.search(r'(?m)^mod tests\s*\{', source)
            test_starts[path] = source.count('\n', 0, match.start()) + 1 if match else sys.maxsize
        line = str(node.get('source_location', '')).lstrip('L')
        return line.isdigit() and int(line) >= test_starts[path]

    for edge in graph['edges']:
        if edge.get('relation') != 'calls':
            continue
        src, dst = nodes.get(edge['source']), nodes.get(edge['target'])
        if not src or not dst or not src.get('source_file') or not dst.get('source_file'):
            continue
        if here(dst) or (lines is not None and here(src)):
            hits.add((test_code(src), not here(dst), src['source_file'] == dst['source_file'],
                      label(src), label(dst)))
    return [f'{src} → {dst}' for *_, src, dst in sorted(hits)[:limit]]


def impact(repo, paths, graph):
    areas = [k for k, area in repo.catalog['areas'].items()
             if any(fnmatch.fnmatchcase(p, pat) for p in paths for pat in area['watch'])]
    topics = {k: t for k, t in repo.topics.items()
              if any(entry.partition('#')[0] in paths for entry in t['entry'])}
    platforms = set()
    for p in paths:
        if p.startswith('src-tauri/') and not any(fnmatch.fnmatchcase(p, pat) for pat in repo.catalog['consumers']):
            platforms.update(['Windows', 'macOS'])
        for prefix, consumers in repo.catalog['consumers'].items():
            if fnmatch.fnmatchcase(p, prefix):
                platforms.update(consumers)
    return dict(areas=areas, topics=list(topics), platforms=sorted(platforms),
                dependents=calls(graph, set(paths)),
                manual=sorted({t['qa'] for t in topics.values()}),
                graph='AST candidates only' if graph else 'offline map only')


def words(text):
    return set(re.findall(r'\w+', text.casefold().replace('_', ' ')))


def find_topic(repo, query):
    tokens = words(query)
    if not tokens or len(query) > 500:
        raise ValueError('Provide a short issue, topic ID or symbol')
    query = query.casefold().strip()
    if query in repo.topics:
        return query
    if query in repo.catalog['areas']:
        return None
    scores = {}
    for key, topic in repo.topics.items():
        names = {e.partition('#')[2].casefold() for e in topic['entry']}
        names.update(e.partition('#')[2].split('.')[-1].casefold() for e in topic['entry'])
        tags = words(topic['keywords'] + ' ' + key)
        matches = len(tokens & tags)
        if query.casefold() in names:
            matches += 10
        if matches:
            scores[key] = matches
    if not scores:
        return None
    best = [k for k, v in scores.items() if v == max(scores.values())]
    if len(best) > 1:
        raise ValueError('Choose a narrower topic: ' + ', '.join(best))
    return best[0]


def fingerprint(repo, topic):
    # A review hint only. Use declaration windows independently of absolute line numbers.
    digest = hashlib.sha256()
    for entry in topic['entry']:
        path, _, name = entry.partition('#')
        symbols = repo.symbols(path)
        matches = [s for s in symbols if name in (s.name, s.qualified)]
        if len(matches) != 1:
            raise ValueError(f'Stale or ambiguous anchor: {entry}')
        start = matches[0].line
        stop = next((s.line for s in symbols if s.line > start), start + 120)
        window = repo.source(path).splitlines()[start-1:min(start + 119, stop-1)]
        digest.update((entry + '\n' + '\n'.join(line.rstrip() for line in window)).encode())
    return digest.hexdigest()[:16]


def review(repo, keys):
    return {k: current for k in keys
            if (current := fingerprint(repo, repo.topics[k])) != repo.topics[k].get('reviewed')}


def investigate(repo, query, graph, full=False, commands=False):
    key = find_topic(repo, query)
    if key is None:
        query = query.strip().casefold()
        areas = repo.catalog['areas']
        matches = [query] if query in areas else [
            k for k, area in areas.items() if words(query) <= words(area['summary'])]
        if len(matches) == 1:
            area = repo.catalog['areas'][matches[0]]
            checks = ([f'{c}: {repo.catalog["checks"][c]}' for c in area['checks']]
                      if full or commands else ['Checks: ' + ', '.join(area['checks'])])
            return '\n'.join([matches[0], area['flow'], *map(repo.anchor, area['entry'][:8]),
                              'Guidance ' + ' '.join(repo.guidance(area)), *checks])
        raise ValueError('No unique route. Use areas or symbols --path.')
    topic = repo.topics[key]
    area = repo.catalog['areas'][topic['area']]
    result = [key + ' | ' + ' '.join(topic['platforms']), topic['flow']]
    if review(repo, [key]):
        result.append('REVIEW: mapped code changed, verify flow and prior conclusions.')
    grouped = {}
    lines = set()
    for entry in topic['entry']:
        path, _, name = entry.partition('#')
        anchor = repo.anchor(entry)
        line = anchor[len(path)+1:].split()[0]
        grouped.setdefault(path, []).append(f'{line} {name}')
        lines.add((path, 'L' + line))
    result += [path + ':' + ', '.join(items) for path, items in grouped.items()]
    edges = calls(graph, grouped, lines, 6 if full else 1)
    if edges:
        result += ['AST? ' + e for e in edges]
    result += ['QA ' + topic['qa']]
    history = topic['history'] if full else topic['history'][:1]
    for name in history:
        item = repo.experiments[name]
        result.append(f"{item['decision']} {item['result']} ({item['report']})")
    result.append('Guidance ' + ' '.join(repo.guidance(topic)))
    checks = area['checks']
    if not (commands or full):
        result.append(f"checks --area {topic['area']} → " + ', '.join(checks))
    else:
        result.extend(f'{c}: {repo.catalog["checks"][c]}' for c in checks)
    return '\n'.join(result)


def validate_topics(repo):
    errors = []
    for key, t in repo.topics.items():
        if t['area'] not in repo.catalog['areas'] or not all(t.get(k) for k in
                ('entry', 'keywords', 'flow', 'platforms', 'qa')):
            errors.append(f'{key}: incomplete topic or unknown area')
        for entry in t['entry']:
            try:
                repo.anchor(entry)
            except (ValueError, UnicodeError) as error:
                errors.append(f'{key}: {error}')
        for name in t['history']:
            if name not in repo.experiments:
                errors.append(f'{key}: missing experiment {name}')
    for key, item in repo.experiments.items():
        if item['report'] not in repo.paths or not item['decision'] or not item['result']:
            errors.append(f'{key}: stale experiment record')
    return errors


def validate(repo):
    catalog = repo.catalog
    errors = []
    if catalog.get('schema') != 1:
        return ['Unsupported map schema']
    for name, area in catalog['areas'].items():
        for entry in area['entry']:
            try: repo.anchor(entry)
            except (ValueError, UnicodeError) as e: errors.append(f'{name}: {e}')
        for guide in repo.guidance(area):
            try: repo.source(guide)
            except (ValueError, UnicodeError) as e: errors.append(f'{name}: {e}')
        for check in area['checks']:
            if not catalog['checks'].get(check): errors.append(f'{name}: unknown/empty check {check}')
        for related in area['related']:
            if related not in catalog['areas']: errors.append(f'{name}: unknown related area {related}')
        if not area['watch'] or not area['entry'] or not area['checks']:
            errors.append(f'{name}: incomplete area')
    return errors + validate_topics(repo)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    search = sub.add_parser('investigate', help='Compact routes, symbols, tests and past experiments')
    search.add_argument('query')
    search.add_argument('--full', action='store_true', help='More AST edges, experiments and commands')
    search.add_argument('--commands', action='store_true', help='Expand all area check IDs')
    search.add_argument('--max-chars', type=int, default=5000)
    sub.add_parser('review', help='Show changed declaration windows and candidate review hashes')
    sub.add_parser('experiments')
    sub.add_parser('areas', help='Small feature index; start here')
    context = sub.add_parser('context', help='Entry points, related areas and checks for one feature')
    context.add_argument('area'); context.add_argument('--max-chars', type=int, default=6500)
    symbols = sub.add_parser('symbols', help='Lexical declaration locations, not a call graph')
    symbols.add_argument('query'); symbols.add_argument('--path', default=''); symbols.add_argument('--limit', type=int, default=20)
    read = sub.add_parser('read', help='Numbered, bounded source window')
    read.add_argument('path'); read.add_argument('--symbol'); read.add_argument('--line', type=int, default=1); read.add_argument('--lines', type=int, default=70)
    checks = sub.add_parser('checks', help='Print relevant local checks; never runs commands')
    group = checks.add_mutually_exclusive_group(required=True)
    group.add_argument('--area'); group.add_argument('--changed', action='store_true')
    checks.add_argument('--base', help='Include committed changes relative to this Git ref')
    checks.add_argument('--json', action='store_true')
    sub.add_parser('check', help='Validate map anchors, paths and check definitions')
    sub.add_parser('stats', help='Source volume and declaration counts (no token-cost claims)')
    args = parser.parse_args(argv)
    repo = Repository(); catalog = repo.catalog
    refresh = args.command in ('areas', 'investigate', 'context', 'check') or (
        args.command == 'checks' and args.changed)
    graph = graph_for_task() if refresh and __name__ == '__main__' else None
    if args.command == 'investigate':
        print(bounded(investigate(repo, args.query, graph, args.full, args.commands), max(500, min(args.max_chars, 8000))))
    elif args.command == 'review':
        print(json.dumps(review(repo, repo.topics), indent=2))
    elif args.command == 'experiments':
        for name, item in repo.experiments.items():
            print(name, item['decision'], item['result'], item['report'])
    elif args.command == 'areas':
        print('Investigate: ' + ', '.join(repo.topics))
        print('\n'.join(f'{name:16} {a["summary"]}' for name, a in catalog['areas'].items()))
    elif args.command == 'context':
        area = catalog['areas'][args.area]
        text = [args.area + ' — ' + area['summary'], '', 'Read first:']
        text += ['  ' + repo.anchor(entry) for entry in area['entry']]
        text += ['', 'Flow: ' + area['flow'], 'Related: ' + ', '.join(area['related']), 'Guidance: ' + ', '.join(repo.guidance(area)), '', 'Checks (plan only; not evidence of runtime QA):']
        text += [f'  {name}: {catalog["checks"][name]}' for name in area['checks']]
        print(bounded('\n'.join(text), max(500, min(args.max_chars, 16000))))
    elif args.command == 'symbols':
        query = args.query.casefold()
        matches = [s for p in repo.paths if p.startswith(args.path) for s in repo.symbols(p) if query in s.qualified.casefold()]
        limit = max(1, min(args.limit, 100))
        print('\n'.join(s.label() for s in matches[:limit]))
        if len(matches) > limit: print(f'[{len(matches)-limit} more; narrow --path or query]')
        if not matches: print('No declarations found; use rg for dynamic/generated/native symbols.'); return 1
    elif args.command == 'read':
        source = repo.source(args.path).splitlines()
        line = args.line
        if args.symbol:
            matches = [s for s in repo.symbols(args.path) if args.symbol in {s.name, s.qualified}]
            if len(matches) != 1: raise ValueError(f'Expected one declaration, found {len(matches)}; use symbols then --line')
            line = max(1, matches[0].line - 2)
        if not 1 <= line <= len(source): raise ValueError('Line is outside the file')
        stop = min(len(source), line + max(1, min(args.lines, 160)) - 1)
        text = f'{args.path}:{line} — source window, not necessarily a complete method\n'
        text += '\n'.join(f'{i+1:5} {source[i]}' for i in range(line-1, stop))
        if stop < len(source): text += f'\n[Continue: python3 scripts/dev.py read {args.path} --line {stop+1}]'
        print(bounded(text, 18000))
    elif args.command == 'checks':
        if args.base and not args.changed: raise ValueError('--base requires --changed')
        paths = changed(args.base) if args.changed else []
        selected, unknown = selected_checks(catalog, paths) if args.changed else (catalog['areas'][args.area]['checks'], [])
        result = {'paths': paths, 'checks': {c: catalog['checks'][c] for c in selected}, 'unclassified': unknown,
                  'note': 'Suggested checks, not a pass/fail result. Unclassified changes need review; native/live QA remains separate.'}
        if args.changed:
            result['impact'] = impact(repo, paths, graph)
        if args.json: print(json.dumps(result, ensure_ascii=False, indent=2))
        else:
            if args.changed:
                for key, values in result['impact'].items():
                    if values:
                        print(key, values if isinstance(values, str) else ', '.join(values))
            print('Suggested checks — not executed:')
            for name, command in result['checks'].items(): print(f'  {name}: {command}')
            if unknown: print('UNCLASSIFIED: review full CI coverage for ' + ', '.join(unknown))
            print(result['note'])
    elif args.command == 'check':
        errors = validate(repo)
        if errors: raise ValueError('\n'.join(errors))
        pending = review(repo, repo.topics)
        if pending:
            print('REVIEW changed flows: ' + ', '.join(pending) + ' (dev.py review)', file=sys.stderr)
        print(f'PASS: {len(catalog["areas"])} areas, {len(repo.topics)} topics, {len(repo.experiments)} experiments; all source anchors, guidance and check IDs resolve')
    elif args.command == 'stats':
        sources = [p for p in repo.paths if Path(p).suffix in EXTENSIONS]
        print(json.dumps({'source_files':len(sources), 'source_bytes':sum((ROOT/p).stat().st_size for p in sources),
                          'declarations':sum(len(repo.symbols(p)) for p in sources), 'areas':len(catalog['areas'])}, indent=2))
    return 0


if __name__ == '__main__':
    # Redirected PowerShell output must remain valid UTF-8 JSON/text.
    sys.stdout.reconfigure(encoding='utf-8')
    sys.stderr.reconfigure(encoding='utf-8')
    try: sys.exit(main())
    except (ValueError, KeyError, UnicodeError, OSError, subprocess.CalledProcessError) as e:
        print(f'Navigation error: {e}', file=sys.stderr); sys.exit(2)
