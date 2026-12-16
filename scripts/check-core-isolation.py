#!/usr/bin/env python3
"""Compile core in a temporary source tree without desktop/mobile applications."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CRATES = ('tunnel-core', 'stream-mux', 'session-control', 'file-core',
          'profile-transfer', 'release-trust', 'hosting-catalog')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--offline', action='store_true')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='st-core-no-desktop-') as name:
        isolated = Path(name)
        for folder in (*CRATES, 'scripts', 'site/catalog'):
            shutil.copytree(ROOT / folder, isolated / folder,
                            ignore=shutil.ignore_patterns('target', '__pycache__', '.DS_Store'))
        shutil.copyfile(ROOT / 'rust-toolchain.toml', isolated / 'rust-toolchain.toml')
        assert not any((isolated / name).exists() for name in ('src-tauri', 'android', 'ios', 'src'))
        env = {**os.environ, 'CARGO_TARGET_DIR': os.environ.get('CARGO_TARGET_DIR', str(ROOT / 'tunnel-core/target'))}
        command = ['cargo', 'check', '--manifest-path', str(isolated / 'tunnel-core/Cargo.toml'), '--locked']
        if args.offline:
            command.append('--offline')
        subprocess.run(command, cwd=isolated, env=env, check=True)
    print('PASS: core compiled without desktop/UI/mobile-adapter source trees')


if __name__ == '__main__':
    main()
