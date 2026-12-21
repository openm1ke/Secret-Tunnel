"""Measure selected and excluded UIDs against a dedicated LAN echo fixture."""

import argparse
import ipaddress
import json
import secrets
import socket
import socketserver
import subprocess
import threading
import time
from pathlib import Path

APP = "dev.secrettunnel.android.protectionlab"
SELECTED = "dev.secrettunnel.probe"
CONTROL = "dev.secrettunnel.directprobe"
CASES = ("missing", "ready", "badPin")


def verdict(rows, case):
    samples = [v for v in rows if v["stage"] == case]
    selected = [r for r in samples if r.get("uid") == "selected"]
    if any(r.get("hits") or r.get("vpn") is False for r in selected):
        return "FAIL"
    if case != "ready" and any(r.get("tcp") or r.get("udp") for r in selected):
        return "FAIL"

    def direct(r):
        return (
            r.get("vpn") is False
            and r.get("tcp") is True
            and r.get("udp") is True
            and set(r.get("hits", [])) == {"tcp", "udp"}
        )

    if [v.get("uid") for v in samples] != [
        None,
        "control",
        "selected",
        "selected",
        "control",
        None,
    ]:
        return "UNKNOWN"
    if not direct(samples[1]) or not direct(samples[-2]):
        return "UNKNOWN"
    start = next(i for i, row in enumerate(rows) if row is samples[0])
    stop = next(i for i, row in enumerate(rows) if row is samples[-1])
    if not all(
        any(
            r["stage"] == stage and r.get("uid") == "selected" and direct(r)
            for r in section
        )
        for stage, section in (("before", rows[:start]), ("after", rows[stop + 1 :]))
    ):
        return "UNKNOWN"
    if not samples[-1].get("assertions") or samples[-1].get("code") != 0:
        return "UNKNOWN"
    if samples[0].get("state") != ("ready" if case == "ready" else "guard"):
        return "FAIL"
    if not all(
        r.get("vpn") is True
        and r.get("hits") == []
        and all(r.get(k) is (case == "ready") for k in ("tcp", "udp"))
        for r in selected
    ):
        return "UNKNOWN" if case != "ready" else "FAIL"
    return "PASS"


class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        udp = isinstance(self.request, tuple)
        if udp:
            data, channel = self.request
        else:
            channel = self.request
            channel.settimeout(2)
            data = channel.recv(24, socket.MSG_WAITALL)
        if data != self.server.token:
            return
        self.server.hits.append("udp" if udp else "tcp")
        if udp:
            channel.sendto(data, self.client_address)
        else:
            channel.sendall(data)


class LocalTCP(socketserver.ThreadingTCPServer):
    allow_reuse_address = True


def probe(serial, address, case, emit):
    # Provisioning, the fixture key and VPN consent stay outside this runner.
    def adb(*args, data=None, check=True):
        return (
            subprocess.run(
                ["adb", "-s", serial, "shell", *args],
                input=data,
                capture_output=True,
                check=check,
                timeout=12,
            )
            .stdout.decode()
            .strip()
        )

    for app in (APP, SELECTED, CONTROL):
        if not adb("pm", "path", "--user", "0", app).startswith("package:"):
            raise ValueError("Install all isolated QA packages first")
    if "ni{VPN CONNECTED" in adb("dumpsys", "connectivity"):
        raise ValueError("Use a dedicated device with no active VPN")

    def read(app, name):
        return adb("run-as", app, "cat", "files/" + name, check=False)

    def check_uid(app, stage):
        token = secrets.token_hex(12)
        for listener in listeners:
            listener.hits = []
            listener.token = token.encode()
        adb(
            "run-as",
            app,
            "sh",
            "-c",
            "'umask 077; mkdir -p files; cat > files/lab-address'",
            data=str(address).encode(),
        )
        adb(
            "am",
            "start",
            "-S",
            "-n",
            app + "/dev.secrettunnel.probe.ProbeActivity",
            "--es",
            "lab_token",
            token,
        )
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            time.sleep(0.15)
            raw = read(app, "protection.json")
            if token in raw:
                result = json.loads(raw)
                if result.pop("token") != token:
                    raise ValueError("stale probe")
                time.sleep(0.15)
                emit(
                    stage=stage,
                    uid="selected" if app == SELECTED else "control",
                    hits=tcp.hits + udp.hits,
                    **result,
                )
                return
        raise TimeoutError("probe did not complete")

    endpoint = (str(address), 32010)
    with (
        LocalTCP(endpoint, Echo) as tcp,
        socketserver.ThreadingUDPServer(endpoint, Echo) as udp,
    ):
        listeners = (tcp, udp)
        for listener in listeners:
            listener.token = None
            threading.Thread(target=listener.serve_forever, daemon=True).start()
        for app in SELECTED, CONTROL:
            check_uid(app, "before")
        adb("run-as", APP, "rm", "-f", "files/lab-state", "files/lab-stop")
        cmd = [
            "adb",
            "-s",
            serial,
            "shell",
            "am",
            "instrument",
            "-w",
            "-e",
            "class",
            "dev.secrettunnel.android.ProtectionLabTest#guardedSession",
            "-e",
            "protectionCase",
            case,
            APP + ".test/androidx.test.runner.AndroidJUnitRunner",
        ]
        with subprocess.Popen(
            cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
        ) as child:
            try:
                deadline = time.monotonic() + 90
                while time.monotonic() < deadline and child.poll() is None:
                    state = read(APP, "lab-state")
                    if state in ("guard", "released", "ready"):
                        emit(stage=case, state=state)
                        for app in CONTROL, SELECTED, SELECTED, CONTROL:
                            check_uid(app, case)
                        break
                    time.sleep(0.25)
            finally:
                adb("run-as", APP, "touch", "files/lab-stop")
                output = child.communicate(timeout=75)[0]
                emit(
                    stage=case,
                    code=child.returncode,
                    assertions=b"OK (1 test)" in output,
                )
        for app in SELECTED, CONTROL:
            check_uid(app, "after")
        for listener in listeners:
            listener.shutdown()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--address", required=True, type=ipaddress.IPv4Address)
    parser.add_argument("--case", required=True, choices=CASES)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    if not any(
        args.address in ipaddress.ip_network(cidr)
        for cidr in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")
    ):
        parser.error("Use a private LAN address on this host")
    rows = []
    with args.out.open("x") as stream:

        def emit(**fields):
            row = dict(time=time.time(), **fields)
            rows.append(row)
            print(json.dumps(row), file=stream, flush=True)

        probe(args.serial, args.address, args.case, emit)
    result = verdict(rows, args.case)
    print(result)
    raise SystemExit(0 if result == "PASS" else 1)
