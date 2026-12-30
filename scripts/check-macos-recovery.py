#!/usr/bin/env python3
"""Exercise only our Guardian and a private stand-in CLI. No extension changes."""
import json
import os
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import tempfile
import time


def expect(guardian, prefix):
    with selectors.DefaultSelector() as selector:
        selector.register(guardian.stdout, selectors.EVENT_READ)
        assert selector.select(timeout=5), f"missing {prefix!r}"
    assert guardian.stdout.readline().startswith(prefix)


def exercise(binary, mode):
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        cli = root / "ProxyBridge"
        cli.write_text(f"#!{sys.executable}\n" + """
import json, os, pathlib, signal, sys, time
root = pathlib.Path(__file__).parent
profile = json.load(sys.stdin)
def stop(*args):
    (root / "cleaned").touch()
    print("Rules cleared, tunnel stopped.", flush=True)
    sys.exit(0)
signal.signal(signal.SIGTERM, stop)
repeat = (root / "starts").exists()
with (root / "starts").open("a") as out:
    print(json.dumps([os.getpid(), profile]), file=out)
if not (repeat and profile["name"] == "no_ack"):
    print("Redirecting traffic. Press Ctrl+C to stop.", flush=True)
time.sleep(30)
""")
        cli.chmod(0o700)
        profile = {"proxyConfigs": [], "proxyRules": [], "name": mode}

        def starts():
            return [json.loads(row) for row in (root / "starts").read_text().splitlines()]

        with subprocess.Popen([binary, "--macos-redirect-guardian", str(cli), "--keep-rules"],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              bufsize=0) as guardian:
            try:
                guardian.stdin.write((json.dumps(profile) + "\n").encode())
                expect(guardian, b"Redirecting")
                pid = starts()[0][0]
                before = time.monotonic()
                if mode in ("frozen", "brief", "stop", "handoff"):
                    os.kill(pid, signal.SIGSTOP)
                else:
                    os.kill(pid, signal.SIGKILL)
                if mode == "brief":
                    time.sleep(0.2)
                    os.kill(pid, signal.SIGCONT)
                    time.sleep(2.2)
                    assert len(starts()) == 1
                elif mode in ("stop", "handoff"):
                    time.sleep(0.15)
                    guardian.stdin.write((mode + "\n").encode())
                    assert guardian.wait(timeout=3) == 0
                    assert (root / "cleaned").exists() == (mode == "stop")
                    assert len(starts()) == 1
                    return
                else:
                    expect(guardian, b"Guardian:")
                    if mode == "no_ack":
                        assert guardian.wait(timeout=15) != 0
                        assert len(starts()) == 2 and not (root / "cleaned").exists()
                        return
                    expect(guardian, b"Redirecting")
                    assert len(starts()) == 2 and starts()[1][1] == profile
                    if mode == "limit":
                        os.kill(starts()[-1][0], signal.SIGKILL)
                        expect(guardian, b"Guardian:")
                        expect(guardian, b"Redirecting")
                        os.kill(starts()[-1][0], signal.SIGKILL)
                        assert guardian.wait(timeout=3) != 0
                        assert len(starts()) == 3 and not (root / "cleaned").exists()
                        return
                assert not (root / "cleaned").exists()
                print(mode, round(time.monotonic() - before, 3), flush=True)
                guardian.stdin.write(b"stop\n")
                assert guardian.wait(timeout=4) == 0
                assert (root / "cleaned").exists()
            finally:
                if guardian.poll() is None:
                    guardian.stdin.close()
                    guardian.wait(timeout=5)


if __name__ == "__main__":
    for scenario in sys.argv[2:] or ("frozen", "crash", "brief", "stop", "handoff", "limit", "no_ack"):
        exercise(sys.argv[1], scenario)
        print("PASS", scenario, flush=True)
