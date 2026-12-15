#!/usr/bin/env python3
"""Launch/check the pinned read-only code MCP, or configure this checkout's Codex."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
NAME = 'secret-tunnel-code'


def server_command():
    uv = shutil.which('uv')
    if not uv:
        raise ValueError('Install uv first: https://docs.astral.sh/uv/getting-started/installation/')
    return [uv, 'run', '--project', str(ROOT/'tools/semantic'), '--frozen', 'serena',
            'start-mcp-server', '--project', str(ROOT), '--context', str(ROOT/'tools/semantic/context.yml'),
            '--language-backend', 'LSP', '--agent-interface', 'tools', '--headless']


def server_env():
    directory = ROOT/'.serena'
    directory.mkdir(exist_ok=True)
    (directory/'project.yml').write_text((ROOT/'tools/semantic/project.yml').read_text(encoding='utf-8'), encoding='utf-8')
    runtime = directory/'runtime'
    runtime.mkdir(parents=True, exist_ok=True, mode=0o700)
    config = runtime/'serena_config.yml'
    # Separate registry/logs/trust from the user's other Serena projects.
    config.write_text('trusted_project_path_patterns: ' + json.dumps([str(ROOT)]) + '\n'
                      'projects: []\nweb_dashboard: false\nopen_web_dashboard: false\n', encoding='utf-8')
    return {**os.environ, 'SERENA_HOME': str(runtime), 'OTEL_SDK_DISABLED': 'true', 'PYTHONUTF8': '1', 'PYTHONIOENCODING': 'utf-8'}


def configure_codex():
    # Absolute paths stay in an ignored per-checkout file, not in shared config.
    path = ROOT/'.codex/config.toml'
    existing = path.read_text(encoding='utf-8') if path.exists() else ''
    if f'[mcp_servers.{NAME}]' in existing:
        raise ValueError(f'{NAME} already configured; inspect {path} rather than overwriting it')
    server_env()
    command, args = sys.executable, [str(ROOT/'scripts/semantic.py'), 'serve']
    section = (f'\n[mcp_servers.{NAME}]\ncommand = {json.dumps(command)}\n'
               f'args = {json.dumps(args)}\ncwd = {json.dumps(str(ROOT))}\n'
               'startup_timeout_sec = 120\ntool_timeout_sec = 120\n'
               f'env = {{ SERENA_HOME = {json.dumps(str(ROOT/".serena/runtime"))} }}\n'
               'enabled_tools = ["get_symbols_overview", "find_symbol", "find_referencing_symbols"]\n')
    path.parent.mkdir(exist_ok=True)
    path.write_text(existing + section, encoding='utf-8')
    print('Configured read-only MCP for this checkout; reload the Codex thread/client to discover it.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['serve', 'smoke', 'configure-codex'])
    args = parser.parse_args()
    if args.command == 'configure-codex':
        configure_codex()
        return 0
    command = server_command()
    if args.command == 'smoke':
        command = command[:command.index('serena')] + ['python', str(ROOT/'tools/semantic/smoke.py')]
    return subprocess.call(command, cwd=ROOT, env=server_env())


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (ValueError, OSError) as error:
        sys.exit(str(error))
