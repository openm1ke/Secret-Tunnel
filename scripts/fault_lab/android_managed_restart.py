"""Opt-in process death test. Requires managed protectionlab with lockdown."""

import argparse
import json
import re
import subprocess as sp
import time
from pathlib import Path

if __package__:
    from .android_network import capture_state
else:
    from android_network import capture_state

VPN = "dev.secrettunnel.android.protectionlab"
PROBE = "dev.secrettunnel.probe"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--kill-qa-process", action="store_true", required=True)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--usb", action="store_true")
    target.add_argument("--emulator", action="store_true")
    args = parser.parse_args()
    adb = ["adb", "-d" if args.usb else "-e", "shell"]

    def shell(*parts):
        return sp.check_output([*adb, *parts], timeout=15, text=True).strip()

    def uid(package):
        rows = shell("pm", "list", "packages", "--user", "0", "-U", package)
        match = re.search(r"^package:" + re.escape(package) + r" uid:(\d+)$", rows, re.M)
        if not match:
            raise RuntimeError("Missing test package")
        return int(match[1])

    owner, selected = uid(VPN), uid(PROBE)
    if owner == selected or shell("am", "get-current-user") != "0":
        raise RuntimeError("Requires independent test UIDs on the primary user")
    start = time.monotonic()
    with args.out.open("x") as stream:
        def emit(**fields):
            row = dict(t=round(time.monotonic() - start, 3), **fields)
            print(json.dumps(row), file=stream, flush=True)

        def state(phase):
            managed = shell("settings", "get", "secure", "always_on_vpn_app") == VPN
            locked = shell("settings", "get", "secure", "always_on_vpn_lockdown") == "1"
            active, captured = capture_state(shell("dumpsys", "connectivity"), owner, selected)
            pid = shell("pidof", VPN, "||", "true")
            emit(phase=phase, managed=managed, lockdown=locked, active=active,
                 selected=captured, process=pid.isdigit())
            if not managed or not locked:
                raise RuntimeError("QA Always-on and lockdown are required")
            return pid if pid.isdigit() and captured else None

        def probe(phase):
            shell("am", "force-stop", PROBE)
            shell("run-as", PROBE, "rm", "-f", "files/dns-policy.json")
            shell("am", "start", "-n", PROBE + "/.ProbeActivity",
                  "--ez", "dns_policy_fixture", "true",
                  "--ez", "system_resolver_fixture", "true")
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                raw = shell("run-as", PROBE, "cat", "files/dns-policy.json",
                            "2>/dev/null", "||", "true")
                try:
                    row = json.loads(raw)
                except json.JSONDecodeError:
                    time.sleep(0.25)
                    continue
                emit(probe=phase, vpn=row.get("vpn"), passed=row.get("passed"),
                     system=row.get("system_resolved"), tcp=row.get("tcp", {}).get("received"),
                     udp=row.get("udp", {}).get("received"))
                return row.get("vpn") is True and row.get("passed") is True
            emit(probe=phase, timeout=True)
            return False

        original = state("before")
        if not original or not probe("before") or state("verified") != original:
            raise RuntimeError("QA capture or positive control missing")
        # run-as confines the signal to the disposable UID, even on PID reuse.
        shell("run-as", VPN, "kill", "-9", original)
        emit(event="kill")
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            pid = state("restart")
            if pid and pid != original:
                # The TUN may be active before SSH starts forwarding.
                if probe("after") and state("verified") == pid:
                    emit(recovered=True)
                    return
            time.sleep(0.5)
        emit(recovered=False)
        raise SystemExit(1)


if __name__ == "__main__":
    main()
