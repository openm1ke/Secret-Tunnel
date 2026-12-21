"""Reboot only a VM previously created by vm.py in an isolated LIMA_HOME."""
import argparse
import os
from pathlib import Path
import subprocess as sp
import sys
import time
from vm import HERE, context, shell, start_echo


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cycles", type=int, required=True)
    args = parser.parse_args()
    home = Path(os.environ["LIMA_HOME"]).resolve()
    if home == Path.home()/".lima" or not (home/"lab.json").is_file() or args.cycles < 1:
        parser.error("requires a disposable lab and a positive cycle count")
    context()
    args.out.mkdir(parents=True, exist_ok=False)
    failed = False
    for i in range(args.cycles):
        previous = shell("cat", "/proc/sys/kernel/random/boot_id")
        sp.run(["limactl", "stop", "lab"], check=True, timeout=100)
        sp.run(["limactl", "start", "-y", "lab"], check=True, timeout=150)
        if previous == shell("cat", "/proc/sys/kernel/random/boot_id"):
            raise RuntimeError("unchanged boot")
        start_echo()
        time.sleep(0.3)
        result = sp.run([sys.executable, HERE/"run.py", "--vm", "--repeat", "3",
                         "--out", args.out/f"boot-{i:02}"])
        failed |= result.returncode != 0
    return failed


if __name__ == "__main__":
    sys.exit(main())
