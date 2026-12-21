"""One continuous session owner, with rotating faults and simultaneous data probes."""

import contextlib
import os
import signal
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

PROFILES = {"smoke": 150, "30m": 1800, "2h": 7200, "24h": 86400, "72h": 259200}
KINDS = ("tcp", "udp", "dns", "tcp6", "udp6")
CHECKPOINTS = (8, 30, 55, 85, 125, 145)


def reap_orphans():
    # In unshare the Python driver is PID 1. Only collect exited descendants
    # adopted from sshd, never the worker or a child with a pending wait().
    if os.getpid() != 1:
        raise RuntimeError("private PID namespace required")
    reaped = 0
    for stat in Path("/proc").glob("[0-9]*/stat"):
        with contextlib.suppress(OSError):
            pid, name, state, ppid, *_ = stat.read_text().split()
            if name in ("(sshd)", "(secret-tunnel-a)") and state == "Z" and ppid == "1":
                reaped += int(os.waitpid(int(pid), os.WNOHANG)[0] != 0)
    return reaped


def run(seconds, client, monitor, emit, lab):
    def attempt(kind):
        try:
            return lab.probe(kind)
        except (OSError, EOFError):
            return None

    epoch = time.monotonic()
    emit("soak_start", seconds=seconds)
    last = -1
    expected = 1
    healthy = False
    failures = 0
    checks = 0
    seen = set()
    wrong = 0
    with ThreadPoolExecutor(len(KINDS)) as pool:
        while time.monotonic() - epoch < seconds:
            elapsed = int(time.monotonic() - epoch)
            for tick in range(last + 1, elapsed + 1):
                phase = tick % 150
                # The active exit alternates at each planned failover.
                dev = f"path{expected}"
                if phase == 10:
                    lab.call(
                        "tc",
                        "qdisc",
                        "replace",
                        "dev",
                        dev,
                        "root",
                        "netem",
                        "delay",
                        "60ms",
                        "25ms",
                        "loss",
                        "2%",
                        "rate",
                        "4mbit",
                    )
                    emit("limited", dev=dev)
                if phase == 24:
                    lab.call("tc", "qdisc", "del", "dev", dev, "root")
                    emit("unlimited")
                if phase == 34:
                    os.kill(lab.agent_pid(), signal.SIGKILL)
                    emit("agent_kill")
                if phase == 60:
                    lab.call(
                        "iptables",
                        "-A",
                        "OUTPUT",
                        "-o",
                        dev,
                        "-p",
                        "tcp",
                        "--dport",
                        "32103",
                        "-j",
                        "REJECT",
                        "--reject-with",
                        "tcp-reset",
                    )
                    expected = 3 - expected
                    emit("switch", expected=expected)
                if phase == 70:
                    lab.call("iptables", "-F", "OUTPUT")
                    emit("unblocked")
                if phase in (90, 94, 98):
                    lab.call(
                        "iptables",
                        "-A",
                        "OUTPUT",
                        "-o",
                        dev,
                        "-p",
                        "tcp",
                        "--dport",
                        "32103",
                        "-j",
                        "DROP",
                    )
                    emit("drop")
                if phase in (92, 96, 100):
                    lab.call("iptables", "-F", "OUTPUT")
                    emit("returned")
                if phase % 10 == 0:
                    reaped = reap_orphans()
                    agent = None
                    with contextlib.suppress(OSError, RuntimeError):
                        agent = lab.resources(lab.agent_pid())
                    emit(
                        "resources",
                        reaped=reaped,
                        agent=agent,
                        **lab.resources(client.pid),
                    )
                last = tick
            results = dict(zip(KINDS, pool.map(attempt, KINDS)))
            emit("round", elapsed=elapsed, expected=expected, **results)
            healthy = all(v == expected for v in results.values())
            wrong += any(v not in (expected, None) for v in results.values())
            if elapsed % 150 in CHECKPOINTS:
                seen.add(elapsed)
                failures += not healthy
                checks += 1
            monitor.sample(emit)
            time.sleep(0.25)
    missing = sorted({s for s in range(seconds) if s % 150 in CHECKPOINTS} - seen)
    emit(
        "soak_end",
        wrong=wrong,
        missing=missing,
        duration=time.monotonic() - epoch,
        checks=checks,
        failures=failures,
    )
    return healthy and not wrong and not missing and not failures and checks > 0
