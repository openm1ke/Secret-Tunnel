"""Opt-in real-device recovery sampling. Restore Wi-Fi and wake the screen on exit."""

import argparse
import json
import re
import subprocess as sp
import time
from pathlib import Path


def shell(*args):
    return sp.check_output(["adb", "-d", "shell", *args], timeout=15, text=True)


def uid(package):
    packages = shell("pm", "list", "packages", "--user", "0", "-U", package)
    match = re.search(r"^package:" + re.escape(package) + r" uid:(\d+)$", packages, re.MULTILINE)
    if not match:
        raise RuntimeError("Missing package for user 0")
    return int(match[1])


def capture_state(text, owner, selected):
    # UID assignments change on reinstall. Ignore historical networks and
    # administrator UIDs outside the VPN's explicit allow-list.
    owned = [line for line in text.splitlines() if "ni{VPN CONNECTED" in line
             and re.search(rf"\bOwnerUid: {owner}\b", line)]
    for line in owned:
        ranges = re.search(r"\bUids: <\{([^}]*)\}>", line)
        if ranges and any(int(lo) <= selected <= int(hi)
                          for lo, hi in re.findall(r"(\d+)-(\d+)", ranges[1])):
            return True, True
    return bool(owned), False


def sample(stage, owner, selected):
    text = shell("dumpsys", "connectivity")
    active, captured = capture_state(text, owner, selected)
    return {
        "event": "sample",
        "stage": stage,
        "host_ms": time.time_ns() // 1_000_000,
        "selected_captured": captured,
        "vpn": active,
        "wifi": "Wifi is enabled" in shell("cmd", "wifi", "status"),
        "interactive": "mWakefulness=Awake" in shell("dumpsys", "power"),
        "cellular": "Transports: CELLULAR" in text,
    }


def run(out):
    identities = uid("dev.secrettunnel.android"), uid("com.instagram.android")
    initial = sample("initial", *identities)
    if not initial["wifi"] or not initial["vpn"] or not initial["selected_captured"]:
        raise RuntimeError("Requires active Wi-Fi and primary VPN capturing Instagram")
    with out.open("x") as stream:

        def emit(row):
            print(json.dumps(row), file=stream, flush=True)

        emit(initial)
        try:
            for stage, action, seconds in [
                ("mobile", lambda: shell("svc", "wifi", "disable"), 25),
                ("wifi", lambda: shell("svc", "wifi", "enable"), 30),
                ("screen_off", lambda: shell("input", "keyevent", "KEYCODE_SLEEP"), 20),
                ("wake", lambda: shell("input", "keyevent", "KEYCODE_WAKEUP"), 25),
            ]:
                action()
                emit(
                    {
                        "event": "action", "stage": stage, "host_ms": time.time_ns() // 1_000_000
                    }
                )
                deadline = time.monotonic() + seconds
                while time.monotonic() < deadline:
                    emit(sample(stage, *identities))
                    time.sleep(1)
        finally:
            shell("svc", "wifi", "enable")
            shell("input", "keyevent", "KEYCODE_WAKEUP")
            emit(sample("restored", *identities))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    run(parser.parse_args().out)
