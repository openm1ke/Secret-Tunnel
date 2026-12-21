"""One Core test process per measurement. No production config or profile."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import queue
import socket
import subprocess as sp
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
HOST = "127.0.0.1"


def command(*args):
    return sp.check_output(args, cwd=ROOT, text=True).strip()


def build():
    output = command("cargo", "test", "--manifest-path", "tunnel-core/Cargo.toml",
                     "--locked", "--lib", "--no-run", "--message-format=json")
    return next(row["executable"] for row in map(json.loads, output.splitlines())
                if row.get("executable") and row["profile"]["test"])


def free_port():
    with socket.socket() as s:
        s.bind((HOST, 0))
        return s.getsockname()[1]


def exact(s, n):
    data = bytearray()
    while len(data) < n:
        part = s.recv(n - len(data))
        if not part:
            raise EOFError
        data.extend(part)
    return bytes(data)


def check(ok):
    if not ok:
        raise ValueError("unexpected lab reply")


def probe(proxy, dest, udp):
    # A fresh nonce prevents a SOCKS greeting or stale reply from passing.
    nonce = os.urandom(24)
    target = b"\x01" + socket.inet_aton(HOST) + dest.to_bytes(2, "big")
    with socket.create_connection((HOST, proxy), timeout=3) as s:
        s.sendall(b"\x05\x01\x00")
        check(exact(s, 2) == b"\x05\x00")
        s.sendall(b"\x05\x03\x00\x01" + bytes(6) if udp else b"\x05\x01\x00" + target)
        reply = exact(s, 10)
        check(reply[:4] == b"\x05\x00\x00\x01")
        if not udp:
            s.sendall(nonce)
            check(exact(s, len(nonce)) == nonce)
            return
        with socket.socket(type=socket.SOCK_DGRAM) as d:
            d.settimeout(3)
            d.connect((HOST, int.from_bytes(reply[-2:], "big")))
            packet = bytes(3) + target + nonce
            d.send(packet)
            check(d.recv(512) == packet)


def classify(phases):
    if "failed_ChannelOpenTimeout" in phases:
        return "open_timeout"
    if "failed_AgentResponseTimeout" in phases:
        return "exec_timeout"
    if "failed_Timeout" in phases:
        if "open_start" in phases and "open_confirmed" not in phases:
            return "open_timeout"
        if "exec_queued" in phases and "probe_complete" not in phases:
            return "exec_timeout"
    for event in phases:
        if event.startswith("failed_"):
            return event
    required = ["start", "auth_start", "auth_ok", "open_start", "open_confirmed",
                "exec_queued", "agent_data", "probe_complete", "mux_open_start",
                "mux_open_confirmed", "mux_exec_queued", "stmux_ready", "socks_ready",
                "tcp_echo", "udp_echo", "stopped", "port_released"]
    it = iter(phases)
    if not all(item in it for item in required):
        return "incomplete"
    if "disconnect_missed" in phases:
        return "missed"
    if "disconnect_detected" in phases:
        return "disconnected"
    return "data"


def attempt(binary, case, env, emit):
    mode, delay, _ = case
    port = free_port()
    phases = []
    start = time.monotonic_ns()

    def record(event, core_us=None):
        phases.append(event)
        emit({"event": event, "observer_us": (time.monotonic_ns()-start)//1000,
              "core_us": core_us})

    record("spawn")
    run_env = {**env, "ST_LAB_MODE": mode, "ST_LAB_DELAY": str(delay),
               "ST_LAB_SOCKS": str(port)}
    lines = queue.Queue()
    with sp.Popen([binary, "lab::measured_startup", "--ignored", "--nocapture",
                   "--test-threads=1"], stdin=sp.PIPE, stdout=sp.PIPE,
                  stderr=sp.STDOUT, text=True, errors="replace", env=run_env) as proc:
        def read():
            for line in proc.stdout:
                if "STLAB " in line:
                    lines.put(line.split("STLAB ", 1)[1].split())
            lines.put(None)

        threading.Thread(target=read, daemon=True).start()
        deadline = time.monotonic() + 40
        try:
            while (row := lines.get(timeout=max(0, deadline-time.monotonic()))) is not None:
                stamp, event = row
                record(event, int(stamp))
                if event == "socks_ready":
                    for udp, name in [(False, "tcp"), (True, "udp")]:
                        try:
                            probe(port, int(env.get("ST_LAB_ECHO", "32010")), udp)
                            record(name + "_echo")
                        except (OSError, EOFError, ValueError) as err:
                            record(name + "_" + type(err).__name__)
                    proc.stdin.write("stop\n")
                    proc.stdin.flush()
            if proc.wait(timeout=3):
                return "worker_error"
        except (queue.Empty, sp.TimeoutExpired):
            record("watchdog")
            return "watchdog"
        finally:
            if proc.poll() is None:
                proc.kill()
    with socket.socket() as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind((HOST, port))
            record("port_released")
        except OSError:
            return "port_busy"
    return classify(phases)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--vm", action="store_true", help="isolated Lima instance only")
    args = parser.parse_args()
    check(args.repeat > 0)
    args.out.mkdir(parents=True, exist_ok=False)
    os.environ.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    binary = build()
    cases = json.loads((HERE / "scenarios.json").read_text())
    if args.vm:
        cases = [["pinned_peer", 0, "data"]]
    manifest = dict(schema=1, base=command("git", "rev-parse", "HEAD"),
                    rust=command("rustc", "-V"), os=platform.system(), arch=platform.machine(),
                    cases=cases, repeat=args.repeat, interception="unverified",
                    binary_sha256=hashlib.sha256(Path(binary).read_bytes()).hexdigest())
    (args.out/"manifest.json").write_text(json.dumps(manifest, indent=2)+"\n")
    results = []
    with tempfile.TemporaryDirectory() as temp, (args.out/"raw.jsonl").open("x", buffering=1) as stream:
        env = dict(os.environ, HOME=temp, TMPDIR=temp, TEMP=temp, TMP=temp)
        if args.vm:
            from vm import context
            env.update(context())
        for i, case in enumerate(cases * args.repeat):
            def emit(row):
                print(json.dumps({"attempt": i, **row}), file=stream)
            emit({"case": case})
            try:
                actual = attempt(binary, case, env, emit)
            except Exception as exc:
                actual = "runner_" + type(exc).__name__
            row = dict(attempt=i, case=case, observed=actual, matches=actual == case[2])
            emit(row)
            results.append(row)
            print(i, case[:2], actual, flush=True)
            (args.out/"summary.json").write_text(json.dumps(results, indent=2)+"\n")
    return int(any(not row["matches"] for row in results))


if __name__ == "__main__":
    raise SystemExit(main())
