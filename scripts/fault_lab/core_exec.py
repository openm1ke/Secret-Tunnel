"""Integration checks for the Rust Core helper against the disposable VM."""

import argparse
import json
import os
import subprocess
from pathlib import Path

from vm import context, remote


def check(stream):
    env = context()
    payload = os.urandom(3 * 1024 * 1024)
    bad_pin = dict(env, ST_LAB_PIN="SHA256:" + "A" * 43)
    passed = True
    for name, peer, command, data, code, expected in (
        ("exec", env, "printf ready", b"", 0, b"ready"),
        ("duplex", env, "cat", payload, 0, payload),
        ("reject_pin", bad_pin, "printf ready", b"", 1, b""),
        ("exit_status", env, "exit 7", b"", 7, b""),
    ):
        result = {"event": name, "passed": False}
        try:
            proc = subprocess.run(
                remote("sh", "-ec", command, pipe=bool(data), env=peer),
                input=data,
                capture_output=True,
                timeout=30,
                check=False,
            )
            result.update(
                code=proc.returncode,
                received=len(proc.stdout),
                passed=proc.returncode == code and proc.stdout == expected,
            )
        except subprocess.TimeoutExpired:
            result["timeout"] = True
        print(json.dumps(result), file=stream, flush=True)
        passed &= result["passed"]
    return passed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    with parser.parse_args().out.open("x") as stream:
        raise SystemExit(0 if check(stream) else 1)
