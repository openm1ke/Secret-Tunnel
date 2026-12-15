#!/usr/bin/env python3
"""Configure only this checkout: lean graph by default, optional exact LSP tools."""
import argparse
import importlib.util
import json
from pathlib import Path
import re
import shutil
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def load(name):
    spec=importlib.util.spec_from_file_location(name,ROOT/'scripts'/f'{name}.py')
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    return module


def ours(config, name):
    if config and not any(str(ROOT) in str(arg) for arg in config.get('args', [])):
        raise ValueError(f'{name} already points elsewhere; refusing to overwrite it')


def enabled(path, name, value):
    text=path.read_text(encoding='utf-8')
    # Stop at an actual TOML table header, not '[' inside an args array.
    start=text.index(f'[mcp_servers.{name}]')
    end=re.search(r'^\[',text[start+1:],re.M)
    stop=start+1+end.start() if end else len(text)
    section=text[start:stop]
    section=re.sub(r'^enabled\s*=.*\n?', '', section, flags=re.M)
    section=section.replace(f'[mcp_servers.{name}]\n',f'[mcp_servers.{name}]\nenabled = {str(value).lower()}\n',1)
    path.write_text(text[:start]+section+text[stop:],encoding='utf-8')


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--client',choices=['codex','claude','both'],default='both')
    parser.add_argument('--semantic',action='store_true',help='Also enable the three Serena symbol tools')
    args=parser.parse_args()
    if not shutil.which('uv'): raise ValueError('Install uv first')
    graph=load('codegraph');semantic=load('semantic')
    graph.ensure_graph()
    if args.client in ('codex','both'):
        path=ROOT/'.codex/config.toml'
        config=tomllib.loads(path.read_text(encoding='utf-8')) if path.exists() else {}
        servers=config.get('mcp_servers',{})
        for name,configure in [('secret-tunnel-graph',graph.configure_codex),('secret-tunnel-code',semantic.configure_codex)]:
            ours(servers.get(name),name)
            if name not in servers: configure()
        enabled(path,'secret-tunnel-graph',True)
        enabled(path,'secret-tunnel-code',args.semantic)
    if args.client in ('claude','both'):
        path=ROOT/'.mcp.json'
        config=json.loads(path.read_text(encoding='utf-8')) if path.exists() else {}
        servers=config.setdefault('mcpServers',{})
        for name in ['secret-tunnel-graph','secret-tunnel-code']: ours(servers.get(name),name)
        servers['secret-tunnel-graph']={'command':shutil.which('uv'),'args':['run','--project',str(ROOT/'tools/graph'),'--frozen','python',str(ROOT/'tools/graph/server.py')]}
        if args.semantic:
            servers['secret-tunnel-code']={'command':sys.executable,'args':[str(ROOT/'scripts/semantic.py'),'serve']}
        else:
            servers.pop('secret-tunnel-code',None)
        path.write_text(json.dumps(config,indent=2)+'\n',encoding='utf-8')
    print('Configured this checkout: '+('graph + Serena (5 tools)' if args.semantic else 'lean graph (2 tools); Serena stays optional'))
    print('Reload the coding client/thread to discover the project tools and skills.')


if __name__ == '__main__':
    try: main()
    except (ValueError,OSError) as error: sys.exit(str(error))
