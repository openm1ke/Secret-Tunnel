"""Test Android DNS during a failed start. Fresh .protectionlab emulator only."""

import argparse
import json
from pathlib import Path
import subprocess as sp
import time

if __package__:
    from .android_protection import APP, CONTROL, SELECTED
else:
    from android_protection import APP, CONTROL, SELECTED


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    base = ["adb", "-s", args.serial, "shell"]

    def shell(*cmd, check=True):
        return sp.run(base + list(cmd), capture_output=True, check=check,
                      text=True, timeout=10).stdout.strip()

    if not args.serial.startswith("emulator-") or shell("getprop", "ro.kernel.qemu") != "1":
        parser.error("Use a disposable emulator")
    if (shell("settings", "get", "secure", "always_on_vpn_app") != "null"
            or "ni{VPN CONNECTED" in shell("dumpsys", "connectivity")):
        parser.error("Active or managed VPN on emulator")
    for package in (APP, SELECTED, CONTROL):
        shell("run-as", package, "id")
    if "allow" not in shell("appops", "get", APP, "ACTIVATE_VPN"):
        parser.error("Pre-authorize the QA VPN on the disposable emulator")

    def read(package, filename):
        return shell("run-as", package, "cat", "files/" + filename, check=False)

    with args.out.open("x") as stream:
        def emit(**row):
            print(json.dumps(row), file=stream, flush=True)

        def probe(package, phase, blocked=False):
            shell("am", "force-stop", package)
            shell("run-as", package, "rm", "-f", "files/dns-policy.json")
            shell("am", "start", "-n", package + "/dev.secrettunnel.probe.ProbeActivity",
                  "--ez", "system_resolver_fixture", "true", "--ez", "dns_policy_fixture", "true",
                  "--ez", "dns_expect_block", str(blocked).lower())
            deadline = time.monotonic() + 35
            while time.monotonic() < deadline:
                raw = read(package, "dns-policy.json")
                if raw.endswith("}"):
                    data = json.loads(raw)
                    vpn_dns = data.get("network_dns") == ["198.18.0.2"]
                    success = (
                        data.get("passed") is True
                        and data.get("vpn") is blocked
                        and data.get("system_resolved") is (not blocked)
                        and all(data.get(k, {}).get("received") == int(not blocked)
                                for k in ("udp", "tcp"))
                        and (not blocked or vpn_dns)
                    )
                    emit(phase=phase, selected=package == SELECTED, blocked=blocked,
                         vpn=data.get("vpn"), vpn_dns=vpn_dns, ok=success,
                         system_resolved=data.get("system_resolved"),
                         udp=data.get("udp"), tcp=data.get("tcp"))
                    return success
                time.sleep(0.2)
            emit(phase=phase, selected=package == SELECTED, timeout=True)
            return False

        before = probe(SELECTED, "before")
        shell("run-as", APP, "rm", "-f", "files/lab-state", "files/lab-stop")
        cmd = base + ["am", "instrument", "-w", "-e", "class",
                      "dev.secrettunnel.android.ProtectionLabTest#guardedSession",
                      "-e", "protectionCase", "missing",
                      APP + ".test/androidx.test.runner.AndroidJUnitRunner"]
        with sp.Popen(cmd, stdout=sp.PIPE, stderr=sp.STDOUT) as child:
            try:
                deadline = time.monotonic() + 15
                while child.poll() is None and time.monotonic() < deadline:
                    if read(APP, "lab-state") == "guard":
                        break
                    time.sleep(0.2)
                else:
                    emit(verdict="UNKNOWN", reason="guard unavailable")
                    raise SystemExit(1)
                control = probe(CONTROL, "guard")
                held = probe(SELECTED, "guard", blocked=True)
                control_after = probe(CONTROL, "guard")
            finally:
                shell("run-as", APP, "touch", "files/lab-stop")
                output = child.communicate(timeout=70)[0]
                assertions = child.returncode == 0 and b"OK (1 test)" in output
                emit(assertions=assertions)
        after = probe(SELECTED, "after")
        ok = before and control and held and control_after and assertions and after
        emit(verdict="EXPECTED_SOCKET_RESULTS" if ok else "REVIEW")
        if not ok:
            raise SystemExit(1)


if __name__ == "__main__":
    main()
