"""Opt-in real-device recovery sampling. Restore Wi-Fi and wake the screen on exit."""

import argparse
import json
import subprocess as sp
import time
from pathlib import Path


def shell(*args):
    return sp.check_output(["adb", "-d", "shell", *args], timeout=15, text=True)


def sample(stage):
    text = shell("dumpsys", "connectivity")
    owned = [line for line in text.splitlines() if "OwnerUid: 10372" in line]
    return {
        "event": "sample",
        "stage": stage,
        "host_ms": time.time_ns() // 1_000_000,
        "selected_captured": any("10336-10336" in line for line in owned),
        "vpn": bool(owned),
        "wifi": "Wifi is enabled" in shell("cmd", "wifi", "status"),
        "interactive": "mWakefulness=Awake" in shell("dumpsys", "power"),
        "cellular": "Transports: CELLULAR" in text,
    }


def run(out):
    initial = sample("initial")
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
                    emit(sample(stage))
                    time.sleep(1)
        finally:
            shell("svc", "wifi", "enable")
            shell("input", "keyevent", "KEYCODE_WAKEUP")
            emit(sample("restored"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    run(parser.parse_args().out)
