#!/usr/bin/env python3
"""Build/run the opt-in debug-only native desktop smoke in isolated app storage."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def logged(command, name):
    directory = ROOT/'output/desktop-qa'
    directory.mkdir(parents=True, exist_ok=True)
    path = directory/name
    print(f'Running {name}; full log: {path.relative_to(ROOT)}', flush=True)
    with path.open('w', encoding='utf-8') as log:
        result = subprocess.run(command, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
    if result.returncode:
        print(path.read_text(encoding='utf-8', errors='replace')[-6000:])
        raise ValueError(f'Command failed; full log: {path}')
    print(f'PASS: {name}; full log: {path.relative_to(ROOT)}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['build','run','all'])
    args = parser.parse_args()
    npm = shutil.which('npm.cmd' if os.name == 'nt' else 'npm')
    if not npm:
        raise ValueError('Node 22 and npm are required')
    target = Path(os.environ.get('CARGO_TARGET_DIR', ROOT/'src-tauri/target')).resolve()
    binary = target/'debug'/('secret-tunnel.exe' if os.name == 'nt' else 'secret-tunnel')
    if args.command in ('build','all'):
        if not (ROOT/'node_modules').is_dir():
            logged([npm,'ci'], 'dependencies.log')
        logged([npm,'run','tauri','--','build','--debug','--no-bundle',
                '--features','desktop-files,qa-webdriver','--config','qa/desktop/tauri.conf.json'], 'build.log')
        with binary.open('rb') as stream:
            digest = hashlib.file_digest(stream, 'sha256').hexdigest()
        receipt = {'schema':1, 'identifier':'dev.secrettunnel.desktop.qa',
                   'profile':'debug', 'feature':'qa-webdriver', 'binary':str(binary), 'sha256':digest}
        output = ROOT/'output/desktop-qa'
        output.mkdir(parents=True,exist_ok=True)
        (output/'build.json').write_text(json.dumps(receipt),encoding='utf-8')
    if args.command in ('run','all'):
        logged([npm,'ci','--prefix','qa/desktop','--ignore-scripts'], 'qa-dependencies.log')
        subprocess.run([npm,'test','--prefix','qa/desktop'],cwd=ROOT,check=True,
                       env={**os.environ,'ST_QA_BINARY':str(binary)})


if __name__ == '__main__':
    try:
        main()
    except (ValueError,OSError,subprocess.CalledProcessError) as error:
        sys.exit(str(error))
