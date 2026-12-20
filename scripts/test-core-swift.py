#!/usr/bin/env python3
"""Run Foundation recovery/C-ABI XCTest without building the iOS or desktop app.

This is host-only evidence: it does not exercise NetworkExtension, utun or Doze.
"""
import argparse
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SOURCES = [
    'ios/Shared/CoreModels.generated.swift', 'ios/Shared/CoreNativeWire.generated.swift',
    'ios/Shared/CoreError.swift', 'ios/Shared/ServerApi.swift', 'ios/Shared/TerminalApi.swift', 'ios/Shared/TunnelApi.swift',
    'ios/Shared/CoreSessionEvents.swift', 'ios/Shared/CoreRecovery.swift',
    'ios/Shared/ProviderRecoveryLoop.swift', 'ios/App/DriveApi.swift', 'ios/App/DriveEvents.swift',
]
TESTS = ['ios/Tests/ServerApiTests.swift', 'ios/Tests/CoreRecoveryTests.swift', 'ios/Tests/ProviderRecoveryLoopTests.swift', 'ios/Tests/TerminalApiTests.swift']


def run(command):
    subprocess.run([str(x) for x in command], cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target-dir', type=Path, default=Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'ios/native/target')))
    args = parser.parse_args()
    target = args.target_dir.resolve()
    run(['cargo', 'build', '--manifest-path', 'ios/native/Cargo.toml', '--locked', '--lib', '--target-dir', target])
    developer = Path(subprocess.check_output(['xcode-select', '-p'], text=True).strip())
    platform = developer / 'Platforms/MacOSX.platform/Developer'
    frameworks = platform / 'Library/Frameworks'
    support = platform / 'usr/lib'
    with tempfile.TemporaryDirectory(prefix='st-core-swift-') as name:
        output = Path(name)
        library = output / 'libSecretTunnel.dylib'
        run(['swiftc', '-emit-library', '-emit-module', '-enable-testing', '-module-name', 'SecretTunnel',
             '-swift-version', '5', '-import-objc-header', 'ios/native/include/secret_tunnel_ios.h',
             *SOURCES, '-L', target / 'debug', '-lsecret_tunnel_ios', '-framework', 'Security',
             '-framework', 'SystemConfiguration', '-liconv', '-lresolv', '-o', library,
             '-emit-module-path', output / 'SecretTunnel.swiftmodule'])
        bundle = output / 'RecoveryTests.xctest/Contents'
        (bundle / 'MacOS').mkdir(parents=True)
        (bundle / 'Resources').mkdir()
        (bundle / 'Info.plist').write_bytes(plistlib.dumps({
            'CFBundleExecutable': 'RecoveryTests', 'CFBundleIdentifier': 'dev.secrettunnel.qa.core-tests',
            'CFBundlePackageType': 'BNDL', 'CFBundleName': 'RecoveryTests', 'CFBundleVersion': '1',
        }))
        shutil.copyfile(ROOT / 'tunnel-core/fixtures/recovery-policy/recovery-contract.json',
                        bundle / 'Resources/recovery-contract.json')
        run(['swiftc', '-emit-library', '-module-name', 'RecoveryTests', '-F', frameworks, '-I', support,
             '-I', output, '-L', output, '-L', support, '-lSecretTunnel', '-lXCTestSwiftSupport',
             *[argument for path in (output, frameworks, support) for argument in ('-Xlinker', '-rpath', '-Xlinker', path)],
             *TESTS, '-o', bundle / 'MacOS/RecoveryTests'])
        run(['xcrun', 'xctest', bundle.parent])


if __name__ == '__main__':
    main()
