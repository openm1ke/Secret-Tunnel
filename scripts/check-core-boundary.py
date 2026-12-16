#!/usr/bin/env python3
"""Keep the shared Rust engine independent of desktop sources and UI crates."""
from pathlib import Path
import re
import os
import sys
import tomllib

ROOT=Path(__file__).resolve().parents[1]

def errors(root):
    root=Path(root).resolve()
    core=root/'tunnel-core'
    failures=[]
    pending=[core/'Cargo.toml'];seen=set()
    def dependencies(value):
        for key,table in value.items():
            if key in ('dependencies','dev-dependencies','build-dependencies'):
                yield from table.items()
            elif isinstance(table,dict):
                yield from dependencies(table)
    while pending:
        manifest=pending.pop().resolve()
        if manifest in seen:continue
        seen.add(manifest)
        if (root/'src-tauri') in manifest.parents:
            failures.append('core depends on desktop package');continue
        for name,dep in dependencies(tomllib.loads(manifest.read_text(encoding="utf-8"))):
            package=dep.get('package',name) if isinstance(dep,dict) else name
            if package=='tauri' or package.startswith(('tauri-','wry','gtk','objc2-app-kit')):
                failures.append(f'UI dependency in core graph: {package}')
            if isinstance(dep,dict) and 'path' in dep:
                pending.append(manifest.parent/dep['path']/'Cargo.toml')
    def sources(directory):
        for parent,dirs,files in os.walk(directory):
            dirs[:]=[d for d in dirs if d not in ('target','gen','.git')]
            yield from (Path(parent)/name for name in files if name.endswith('.rs'))
    def imports(source):
        for pair in re.findall(r'#\[path\s*=\s*"([^"]+)"\]|include!\(\s*"([^"]+)"',source):
            yield pair[0] or pair[1]
    for path in sources(core):
        for name in imports(path.read_text(encoding="utf-8")):
            if not (path.parent/name).resolve().is_relative_to(core):
                failures.append(f'external Rust source in {path.relative_to(root)}: {name}')
    for path in sources(root/'src-tauri'):
        for name in imports(path.read_text(encoding="utf-8")):
            if (path.parent/name).resolve().is_relative_to(core):
                failures.append(f'desktop recompiles core source: {path.relative_to(root)}')
    manifest=tomllib.loads((root/'src-tauri/Cargo.toml').read_text(encoding='utf-8'))
    if 'secret-tunnel-core' not in manifest.get('dependencies',{}):
        failures.append('desktop must consume secret-tunnel-core as a library')
    return failures

if __name__=='__main__':
    try: result=errors(ROOT)
    except (OSError,ValueError) as error: sys.exit(str(error))
    if result: sys.exit('\n'.join(result))
    print('PASS: core has no desktop/UI dependency or external Rust source; desktop consumes the library')
