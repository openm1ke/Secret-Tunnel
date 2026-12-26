"""One physical Android Rust Core run against the disposable vm.py guest over USB."""

import argparse
import contextlib
import json
import os
from pathlib import Path
import secrets
import socket
import socketserver
import subprocess as sp
import threading
import time

if __package__:
    from . import vm
else:
    import vm

APP = "dev.secrettunnel.android.protectionlab"


def adb(*args, data=None, timeout=12):
    return sp.check_output(["adb", "-d", *args], input=data, timeout=timeout).decode().strip()


def private(*args, data=None):
    return adb("shell", "run-as", APP, *args, data=data)


class Gate(socketserver.BaseRequestHandler):
    """Stop forwarding bytes on the entry socket only. Do not close it to signal failure."""

    def handle(self):
        # One USB reverse mapping for both routes. Only established
        # connections participate in the fault, never the reserve handshake.
        primary = not self.server.injected.is_set()
        with socket.create_connection(("127.0.0.1", self.server.port), timeout=5) as guest:
            guest.settimeout(None)

            def copy(src, dst):
                try:
                    while data := src.recv(65536):
                        if primary and not self.server.forward.wait(110):
                            break
                        dst.sendall(data)
                except OSError:
                    pass
                finally:
                    with contextlib.suppress(OSError):
                        dst.shutdown(socket.SHUT_WR)

            peer = threading.Thread(target=copy, args=(guest, self.request), daemon=True)
            peer.start()
            copy(self.request, guest)
            peer.join(2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--case", required=True, choices=["pause", "stall", "badPin"])
    args = parser.parse_args()
    home = Path(os.environ["LIMA_HOME"]).resolve()
    if home == Path.home() / ".lima" or not (home / "lab.json").is_file():
        parser.error("Use a fresh isolated LIMA_HOME from vm.py")
    env = vm.context()
    key = Path(env["ST_LAB_KEY"])
    if key.resolve() != home / "_config/user" or "digest" not in json.loads((home / "lab.json").read_text()):
        parser.error("Not a disposable fixture")
    if "TunnelVpnService" in adb("shell", "dumpsys", "activity", "services", APP):
        parser.error("QA VPN already active")
    port = int(env["ST_LAB_PORT"])
    with args.out.open("x") as log, socketserver.ThreadingTCPServer(("127.0.0.1", 0), Gate) as gate:
        gate.port = port
        gate.daemon_threads = True
        gate.forward = threading.Event()
        gate.injected = threading.Event()
        gate.forward.set()
        threading.Thread(target=gate.serve_forever, daemon=True).start()
        # Give adb an explicit endpoint. Repeated tcp:0 allocations can
        # lose their reverse mapping after a disconnect on platform-tools 37.
        target = f"tcp:{gate.server_address[1]}"
        endpoint = None

        def emit(**fields):
            print(json.dumps(fields), file=log, flush=True)

        def events():
            rows = private("cat", "files/chain-events").splitlines()
            # A poll may coincide with the last append on the phone.
            if rows and not rows[-1].endswith("}"):
                rows.pop()
            return [json.loads(line) for line in rows]

        try:
            for _ in range(8):
                entry = 20000 + secrets.randbelow(10000)
                try:
                    adb("reverse", "--no-rebind", f"tcp:{entry}", target)
                except sp.CalledProcessError:
                    continue
                endpoint = f"tcp:{entry}"
                break
            else:
                emit(event="mapping_failed")
                raise SystemExit("Cannot reserve an isolated USB endpoint")
            config = dict(entry=entry, backup=entry,
                          pin=env["ST_LAB_PIN"], user=env["ST_LAB_USER"])
            private("mkdir", "-p", "files")
            private("sh", "-c", "'umask 077; : >files/chain-events; cat >files/chain.json'",
                    data=json.dumps(config).encode())
            private("sh", "-c", "'umask 077; cat >files/chain.key'", data=key.read_bytes())
            cmd = ["adb", "-d", "shell", "am", "instrument", "-w", "-e", "chainCase", args.case,
                   "-e", "class", "dev.secrettunnel.android.ChainStallTest",
                   APP + ".test/androidx.test.runner.AndroidJUnitRunner"]
            with sp.Popen(cmd, stdout=sp.PIPE, stderr=sp.STDOUT) as proc:
                try:
                    deadline = time.monotonic() + 40
                    while proc.poll() is None and time.monotonic() < deadline:
                        if events():
                            break
                        time.sleep(0.1)
                    if proc.poll() is None and any(r["event"] == "primary_data" for r in events()):
                        gate.forward.clear()
                        gate.injected.set()
                        emit(event="fault", mode=args.case)
                        if args.case == "pause":
                            time.sleep(24)
                            gate.forward.set()
                            emit(event="released", seconds=24)
                    output = proc.communicate(timeout=105)[0]
                except (sp.SubprocessError, KeyboardInterrupt):
                    emit(event="interrupted")
                    proc.kill()
                    with contextlib.suppress(sp.SubprocessError):
                        adb("shell", "am", "force-stop", APP)
                    raise
                finally:
                    for row in events():
                        emit(**row)
                expected = {"pause": "same_generation", "stall": "backup_data", "badPin": "pin_rejected"}
                passed = (proc.returncode == 0 and b"OK (1 test)" in output
                          and gate.injected.is_set()
                          and any(r["event"] == expected[args.case] for r in events()))
                emit(event="instrumentation", success=passed)
                if not passed:
                    # Do not log addresses or JNI error text.
                    for line in output.decode(errors="replace").splitlines():
                        if "ChainStallTest.kt:" in line:
                            print(line.strip())
                    raise SystemExit(1)
        finally:
            gate.forward.set()
            gate.shutdown()
            with contextlib.ExitStack() as cleanup:
                if endpoint:
                    cleanup.callback(adb, "reverse", "--remove", endpoint)
                    cleanup.callback(private, "rm", "-f", "files/chain.key", "files/chain.json", "files/chain-events")


if __name__ == "__main__":
    main()
