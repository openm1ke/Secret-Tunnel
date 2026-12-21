"""Blocked AB/BA measurements. Each lane owns its own temporary namespaces."""

import argparse
import concurrent.futures
import subprocess
import sys
import time
from pathlib import Path


def run(lane, args):
    time.sleep(lane * 0.6)
    policies = ["current", "candidate"]
    if lane % 2:
        policies.reverse()
    failed = False
    for policy in policies:
        out = args.out / f"{lane:02}-{policy}"
        command = [
            sys.executable,
            str(Path(__file__).with_name("recovery.py")),
            "--binary",
            args.binary,
            "--policy",
            policy,
            "--out",
            out,
            "--repeat",
            str(args.repeat),
            "--cases",
            *args.cases,
        ]
        failed |= subprocess.run(command, check=False).returncode != 0
    return failed


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--jobs", type=int, choices=range(1, 7), default=1)
    parser.add_argument("--repeat", type=int, default=30)
    parser.add_argument("--cases", nargs="+", default=["hang", "ssh_reset", "backup"])
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda lane: run(lane, args), range(args.jobs)))
    sys.exit(any(results))
