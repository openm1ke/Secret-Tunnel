#!/usr/bin/env python3
"""Package the experimental source SDK from tracked files; optionally test an isolated consumer."""
import argparse
import hashlib
import io
import json
import platform
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def dependencies(value):
    for key, table in value.items():
        if key in ('dependencies', 'dev-dependencies', 'build-dependencies'):
            for dep in table.values():
                if isinstance(dep, dict) and 'path' in dep:
                    yield dep['path']
        elif isinstance(table, dict):
            yield from dependencies(table)


def checked_path(root, path):
    path = path.resolve()
    if not path.is_relative_to(root.resolve()) or path.is_symlink():
        raise ValueError('SDK input escapes repository')
    return path


def inputs(root, tracked):
    pending = [root / p for p in ('tunnel-core/Cargo.toml', 'android/native/Cargo.toml', 'ios/native/Cargo.toml')]; crates = set()
    while pending:
        manifest = checked_path(root, pending.pop())
        if manifest.parent in crates:
            continue
        crates.add(manifest.parent)
        pending.extend(manifest.parent / p / 'Cargo.toml' for p in dependencies(tomllib.loads(manifest.read_text(encoding='utf-8'))))
    selected = {p for p in tracked if any((root / p).is_relative_to(c) for c in crates)}
    # Literal embedded runtime assets are part of the source contract, including
    # files outside crate directories. Fail rather than ship a missing input.
    for name in sorted(selected):
        if not name.endswith('.rs'):
            continue
        path = root / name
        for asset in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]+)"', path.read_text(encoding='utf-8')):
            selected.add(checked_path(root, path.parent / asset).relative_to(root).as_posix())
    contract = json.loads((root / 'tools/bindings/contract.json').read_text(encoding='utf-8'))
    selected.update(contract[k] for k in ('kotlin_models', 'swift_models', 'kotlin_bridge', 'c_header', 'swift_bridge'))
    selected.add('android/app/src/main/java/dev/secrettunnel/android/ServerApi.kt')
    selected.update(('rust-toolchain.toml', 'LICENSE', 'tools/bindings/contract.json',
                     'scripts/generate-core-bindings.py', 'docs/development/CORE-SOURCE-SDK.md',
                     'ios/native/include/secret_tunnel_ios.h', 'ios/Shared/CoreError.swift',
                     'ios/Shared/ServerApi.swift', 'ios/Shared/TerminalApi.swift', 'ios/Shared/TunnelApi.swift', 'ios/Shared/CoreSessionEvents.swift', 'ios/Shared/CoreRecovery.swift', 'ios/Shared/ProviderRecoveryLoop.swift',
                     'ios/App/DriveApi.swift', 'ios/App/DriveEvents.swift'))
    missing = selected - tracked
    if missing:
        raise ValueError('SDK inputs must be tracked: ' + ', '.join(sorted(missing)))
    for name in selected:
        path = root / name
        if path.is_symlink() or not path.is_file():
            raise ValueError('SDK input must be a regular file: ' + name)
    return sorted(selected)


def package(output, check=False):
    tracked = set(subprocess.check_output(['git', 'ls-files', '-z'], cwd=ROOT).decode().split('\0')) - {''}
    names = inputs(ROOT, tracked)
    contents = {name: (ROOT / name).read_bytes() for name in names}
    manifest = {'format': 1, 'source_commit': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT).decode().strip(),
                'dirty': bool(subprocess.check_output(['git', 'status', '--porcelain', '--untracked-files=no'], cwd=ROOT)),
                'files': {name: hashlib.sha256(body).hexdigest() for name, body in contents.items()}}
    contents['SDK-MANIFEST.json'] = (json.dumps(manifest, indent=2) + '\n').encode()
    output.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(output, 'w:gz') as archive:
        for name, body in contents.items():
            item = tarfile.TarInfo(name); item.size = len(body); item.mode = 0o644
            archive.addfile(item, io.BytesIO(body))
    if check:
        with tempfile.TemporaryDirectory(prefix='st-core-sdk-') as tmp:
            # Extract only this freshly built allowlist; never accept arbitrary tar input.
            with tarfile.open(output) as archive:
                for item in archive:
                    if item.name not in contents or not item.isfile():
                        raise ValueError('Unexpected SDK archive entry')
                    dest = Path(tmp) / item.name
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    dest.write_bytes(archive.extractfile(item).read())
            for manifest_path in ('tunnel-core/Cargo.toml', 'android/native/Cargo.toml', 'ios/native/Cargo.toml'):
                # iOS-only exports need Apple's target; the portable core/JNI checks run everywhere.
                if manifest_path.startswith('ios/') and platform.system() != 'Darwin':
                    continue
                subprocess.run(['cargo', 'check', '--manifest-path', str(Path(tmp) / manifest_path), '--locked', '--offline'], check=True, cwd=tmp)
            if platform.system() == 'Darwin':
                subprocess.run(['swiftc', '-typecheck', '-swift-version', '5', '-import-objc-header', 'ios/native/include/secret_tunnel_ios.h',
                                'ios/Shared/CoreModels.generated.swift', 'ios/Shared/CoreNativeWire.generated.swift', 'ios/Shared/CoreError.swift',
                                'ios/Shared/ServerApi.swift', 'ios/Shared/TerminalApi.swift', 'ios/Shared/TunnelApi.swift', 'ios/Shared/CoreSessionEvents.swift', 'ios/Shared/CoreRecovery.swift', 'ios/Shared/ProviderRecoveryLoop.swift', 'ios/App/DriveApi.swift', 'ios/App/DriveEvents.swift'], check=True, cwd=tmp)
    print(json.dumps({'archive': str(output), 'files': len(names), 'sha256': hashlib.sha256(output.read_bytes()).hexdigest(), 'isolated_check': check}))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=ROOT / 'artifacts/core-sdk/secret-tunnel-core-source.tar.gz')
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    package(args.output.resolve(), args.check)
