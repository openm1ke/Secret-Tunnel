#!/usr/bin/env python3
"""Bounded, offline repository navigation. No dependencies, network, or stored index."""
import argparse
import ast
import fnmatch
import json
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
        guides = list(area['guidance'])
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
    return errors


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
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
    if args.command == 'areas':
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
        if args.json: print(json.dumps(result, ensure_ascii=False, indent=2))
        else:
            print('Suggested checks — not executed:')
            for name, command in result['checks'].items(): print(f'  {name}: {command}')
            if unknown: print('UNCLASSIFIED: review full CI coverage for ' + ', '.join(unknown))
            print(result['note'])
    elif args.command == 'check':
        errors = validate(repo)
        if errors: raise ValueError('\n'.join(errors))
        print(f'PASS: {len(catalog["areas"])} areas; all source anchors, guidance and check IDs resolve')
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
