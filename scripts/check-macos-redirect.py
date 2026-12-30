#!/usr/bin/env python3
"""Exercise the real macOS guardian with a fake CLI, without modifying networking."""
import json
import os
from pathlib import Path
import selectors
import subprocess
import sys
import tempfile
import textwrap


def main():
    binary = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix="secret-tunnel-guardian-") as directory:
        root = Path(directory)
        cli = root / "ProxyBridge"
        cli.write_text(f"#!{sys.executable}\n" + textwrap.dedent('''
            import json, pathlib, signal, sys, time
            root = pathlib.Path(__file__).parent
            assert sys.argv[1:] == ['--cli', '--profile', '-', '--verbose', '3']
            profile = json.load(sys.stdin)  # must receive EOF after the profile
            (root / 'received.json').write_text(json.dumps(profile))
            def stop(sig, frame):
                (root / 'cleaned').write_text('SIGTERM')
                if not profile.get('omit_ack'):
                    print('Rules cleared, tunnel stopped.', flush=True)
                sys.exit(0)
            signal.signal(signal.SIGTERM, stop)
            print('Redirecting traffic. Press Ctrl+C to stop.', flush=True)
            if 'exit_code' in profile:
                sys.exit(profile['exit_code'])
            while True: time.sleep(0.05)
        '''))
        cli.chmod(0o700)
        profile = {"name": "Secret Tunnel", "proxyConfigs": [], "proxyRules": []}
        process = subprocess.Popen([str(binary), "--macos-redirect-guardian", str(cli)],
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            process.stdin.write((json.dumps(profile) + "\n").encode())
            process.stdin.flush()
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                if not selector.select(timeout=8):
                    raise AssertionError("guardian did not launch CLI")
            assert process.stdout.readline().decode().startswith("Redirecting traffic.")
            assert process.poll() is None, "guardian exited while its parent pipe was open"
            assert json.loads((root / "received.json").read_text()) == profile
            # EOF is also what happens when the GUI crashes or is SIGKILLed.
            process.stdin.close()
            assert process.wait(timeout=10) == 0, process.stderr.read().decode()
            assert (root / "cleaned").read_text() == "SIGTERM"
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
        failed = subprocess.run([str(binary), "--macos-redirect-guardian", str(cli)],
                                input=b"invalid\n", capture_output=True, timeout=8)
        assert failed.returncode != 0 and b"ERROR:" in failed.stderr
        unconfirmed = subprocess.Popen([str(binary), "--macos-redirect-guardian", str(cli)],
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        unconfirmed.stdin.write(b'{"omit_ack":true}\n')
        unconfirmed.stdin.flush()
        assert unconfirmed.stdout.readline().startswith(b'Redirecting traffic.')
        unconfirmed.stdin.close()
        assert unconfirmed.wait(timeout=10) != 0, 'exit 0 without cleanup ACK must fail'
        assert b'ERROR:' in unconfirmed.stderr.read()
        # Keep the parent pipe open. The guardian must notice the CLI exit
        # independently, including a zero exit without acknowledgement.
        for code in (17, 0):
            with subprocess.Popen([str(binary), '--macos-redirect-guardian', str(cli), '--keep-rules'],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as lost:
                try:
                    lost.stdin.write((json.dumps(dict(profile, exit_code=code)) + '\n').encode())
                    lost.stdin.flush()
                    assert lost.wait(timeout=4) == (code or 1)
                    if code == 0:
                        assert b'ERROR:' in lost.stderr.read()
                finally:
                    if lost.poll() is None:
                        lost.kill()
        # The protected controller distinguishes a lost GUI from an explicit
        # release. Never clear retained extension rules just because stdin dies.
        for control, cleaned in [(b'', False), (b'handoff\n', False), (b'stop\n', True)]:
            marker = root / 'cleaned'
            if marker.exists(): marker.unlink()
            protected = subprocess.Popen([str(binary), '--macos-redirect-guardian', str(cli), '--keep-rules'],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            protected.stdin.write(b'{"proxyConfigs":[],"proxyRules":[]}\n')
            protected.stdin.flush()
            assert protected.stdout.readline().startswith(b'Redirecting traffic.')
            if control: protected.stdin.write(control); protected.stdin.flush()
            protected.stdin.close()
            assert protected.wait(timeout=10) == 0, protected.stderr.read().decode()
            assert marker.exists() == cleaned, (control, 'unexpected rule cleanup')
    print("PASS: CLI profile, legacy cleanup ACK, protected EOF/handoff retention, explicit Stop, independent CLI exit, missing ACK and invalid input")


if __name__ == "__main__":
    if sys.platform != "darwin":
        sys.exit("This check requires macOS")
    main()
