"""First SSH after a disposable snapshot boot, without Lima's ControlMaster."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import threading
import time

from disk import limit

from run import attempt, build, free_port, command
from server_trace import collect, prepare_trace, reference
from vm import context, lima, shell


def prepare(home, trace):
    if trace:
        prepare_trace(home)
    context()
    for name in ("vmlinuz", "initrd.img"):
        with (home/name).open("wb") as out:
            sp.run(["limactl", "shell", "lab", "--", "sudo", "cat", "/boot/"+name],
                   cwd="/", stdout=out, check=True)
    (home/"mac").write_text(shell("cat", "/sys/class/net/eth0/address"))
    user = shell("id", "-un")
    path = shell("pwd")
    unit = f"""[Unit]
After=network-online.target ssh.socket
Wants=network-online.target
[Service]
User={user}
ExecStart=/usr/bin/python3 -u {path}/echo.py
StandardOutput=journal+console
[Install]
WantedBy=multi-user.target
"""
    sp.run(["limactl", "shell", "lab", "--", "sudo", "sh", "-ec",
            "set -C; cat > /etc/systemd/system/st-lab-ready.service; systemctl enable st-lab-ready"],
           input=unit, text=True, cwd="/", check=True)
    sp.run(["limactl", "stop", "lab"], check=True)


def cycle(home, binary, stream, i, args, folder):
    port = free_port()
    info = json.loads((home/"lab.json").read_text())
    env = dict(os.environ, HOME=folder, TMPDIR=folder, ST_LAB_KEY=str(home/"_config/user"), ST_LAB_PIN=info["pin"],
               ST_LAB_USER=info["user"], ST_LAB_PORT=str(port))
    mac = (home/"mac").read_text()
    cmd = ["qemu-system-aarch64", "-machine", "virt", "-accel", "hvf", "-cpu", "host",
           "-smp", "2", "-m", "1536", "-nographic", "-monitor", "none", "-no-reboot",
           "-kernel", home/"vmlinuz", "-initrd", home/"initrd.img",
           "-append", "root=LABEL=cloudimg-rootfs ro console=ttyAMA0 cloud-init=disabled",
           "-drive", f"file={home}/lab/disk,format=raw,if=virtio,id=labdisk,snapshot=on",
           "-netdev", f"user,id=n,restrict=on,hostfwd=tcp:127.0.0.1:{port}-:22",
           "-device", f"virtio-net-pci,netdev=n,mac={mac}"]
    qmp = Path(folder)/"qmp"
    if args.read_iops:
        cmd.extend(["-qmp", f"unix:{qmp},server=on,wait=off"])
    ready = threading.Event()
    start = time.monotonic()
    def emit(row):
        print(json.dumps({"boot": i, **row}), file=stream, flush=True)
    emit({"event": "boot_start"})
    with sp.Popen(cmd, stdin=sp.DEVNULL, stdout=sp.PIPE) as vm:
        def monitor():
            for line in vm.stdout:
                if b"STLAB_ECHO_READY" in line:
                    ready.set()
        watcher = threading.Thread(target=monitor, daemon=True)
        watcher.start()
        success = True
        try:
            if not ready.wait(75):
                emit({"event": "boot_timeout"})
                return False
            emit({"event": "ready", "boot_ms": int((time.monotonic()-start)*1000)})
            if args.read_iops:
                limit(qmp, args.read_iops)
                emit({"event": "throttle", "read_iops": args.read_iops})
            if args.reference:
                try:
                    emit({"event": "reference", "elapsed_us": reference(home, info["user"], port)})
                except (sp.SubprocessError, ValueError, RuntimeError) as error:
                    emit({"event": "reference_failed", "reason": type(error).__name__})
                    success = False
            for j in range(3):
                result = attempt(binary, ["openssh", 0, "data"], env,
                                 lambda row: emit({"attempt": j, **row}))
                expected = "open_timeout" if args.expect_open_timeout and j == 0 else "data"
                emit({"attempt": j, "observed": result, "expected": expected, "matches": result == expected})
                print(i, j, result, flush=True)
                success &= result == expected
                if j == 0 and args.read_iops:
                    limit(qmp, 0)
                    emit({"event": "restored"})
            if args.trace:
                try:
                    sessions = collect(home, info["user"], port)
                except (sp.SubprocessError, ValueError, RuntimeError) as error:
                    emit({"event": "collector_failed", "reason": type(error).__name__})
                    return False
                emit({"event": "sshd", "sessions_us": sessions})
                success &= len(sessions) == 3 + int(args.reference)
                if sessions and args.expect_open_timeout:
                    marks = [stage for stage, _ in sessions[0]]
                    success &= "pam_open" in marks and "command" not in marks
        finally:
            vm.kill()
            vm.wait()
            watcher.join()
        return success


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--prepare", action="store_true")
    parser.add_argument("--trace", action="store_true")
    parser.add_argument("--reference", action="store_true")
    parser.add_argument("--expect-open-timeout", action="store_true")
    parser.add_argument("--read-iops", type=int, default=0)
    parser.add_argument("--cycles", type=int, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.read_iops < 0 or (args.expect_open_timeout and (not args.read_iops or args.reference)):
        parser.error("expected OPEN timeout requires a positive --read-iops without --reference")
    home = Path(os.environ["LIMA_HOME"]).resolve()
    if home == Path.home()/".lima" or not (home/"lab.json").is_file() or args.cycles < 1:
        parser.error("requires a disposable lab and a positive cycle count")
    os.environ.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    binary = build()
    with args.out.open("x") as stream:
        if args.prepare:
            prepare(home, args.trace)
        if lima("list", "lab", "--format", "{{.Status}}") != "Stopped":
            raise RuntimeError("expected stopped VM")
        if (args.trace or args.reference) and not (home/"lab_known_hosts").is_file():
            raise RuntimeError("trace must be enabled at preparation")
        print(json.dumps(dict(schema=1, base=command("git", "rev-parse", "HEAD"),
                              qemu=command("qemu-system-aarch64", "--version").splitlines()[0],
                              cycles=args.cycles, trace=args.trace, reference=args.reference,
                              read_iops=args.read_iops, expect_open_timeout=args.expect_open_timeout,
                              agent_sha256=json.loads((home/"lab.json").read_text())["digest"],
                              binary_sha256=hashlib.sha256(Path(binary).read_bytes()).hexdigest(),
                              interception="unverified")), file=stream, flush=True)
        failed = False
        for i in range(args.cycles):
            with tempfile.TemporaryDirectory(dir="/tmp") as folder:
                failed |= not cycle(home, binary, stream, i, args, folder)
        return failed


if __name__ == "__main__":
    raise SystemExit(main())
