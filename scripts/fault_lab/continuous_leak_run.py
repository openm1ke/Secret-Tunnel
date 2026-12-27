"""Run preconfigured UID fixture probes. Never installs apps or edits profiles."""

import argparse
import json
import re
import subprocess as sp
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--vpn-package", required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)

    def shell(*parts):
        return sp.check_output(["adb", "-d", "shell", *parts], timeout=15, text=True)

    if "Wifi is enabled" not in shell("cmd", "wifi", "status"):
        raise RuntimeError("Start with Wi-Fi enabled")
    uid_text = shell("pm", "list", "packages", "--user", "0", "-U", args.vpn_package)
    match = re.search(
        r"^package:" + re.escape(args.vpn_package) + r" uid:(\d+)$", uid_text, re.MULTILINE
    )
    if not match:
        raise RuntimeError("VPN package UID unavailable")
    uid = match[1]
    owner = re.compile(r"\bOwnerUid: " + uid + r"\b")

    def vpn_rows():
        return [r for r in shell("dumpsys", "connectivity").splitlines()
                if "ni{VPN CONNECTED" in r and owner.search(r)]

    if not vpn_rows():
        raise RuntimeError("Expected VPN is not active")
    for app in ("dev.secrettunnel.probe", "dev.secrettunnel.directprobe"):
        # A previous DNS probe may still own the foreground activity. Android
        # can just raise that task without calling onCreate with the new flags.
        shell("am", "force-stop", app)
        shell("run-as", app, "rm", "-f", "files/continuous.jsonl")
        shell(
            "am",
            "start",
            "-W",
            "-n",
            app + "/dev.secrettunnel.probe.ProbeActivity",
            "--ez",
            "continuous_leak_fixture",
            "true",
        )
        deadline = time.monotonic() + 5
        while shell("run-as", app, "test", "-s", "files/continuous.jsonl",
                    "&&", "echo", "ready", "||", "true").strip() != "ready":
            if time.monotonic() >= deadline:
                raise RuntimeError("Probe did not start: " + app)
            time.sleep(0.1)
    with (args.out / "events.jsonl").open("x") as stream:

        def event(stage):
            rows = vpn_rows()
            networks = [m[1] for r in rows if (m := re.search(r"network\{(\d+)\}", r))]
            # Compare probe windows on the phone's clock. Wall time on
            # the host can drift by more than a complete control interval.
            device_ms = int(shell("date", "+%s%3N"))
            print(
                json.dumps(
                    {
                        "stage": stage,
                        "host_ms": time.time_ns() // 1000000,
                        "device_ms": device_ms,
                        "vpn": bool(rows),
                        "networks": networks,
                    }
                ),
                file=stream,
                flush=True,
            )

        try:
            event("start")
            time.sleep(15)
            event("wifi_disable")
            shell("svc", "wifi", "disable")
            time.sleep(25)
            event("wifi_enable")
            shell("svc", "wifi", "enable")
            time.sleep(25)
            event("wifi_disable_2")
            shell("svc", "wifi", "disable")
            time.sleep(15)
            event("wifi_enable_2")
            shell("svc", "wifi", "enable")
            time.sleep(25)
            event("end")
        finally:
            shell("svc", "wifi", "enable")
    for app, name in [
        ("dev.secrettunnel.probe", "selected"),
        ("dev.secrettunnel.directprobe", "control"),
    ]:
        deadline = time.monotonic() + 15
        while True:
            raw = shell("run-as", app, "cat", "files/continuous.jsonl")
            rows = list(map(json.loads, raw.splitlines()))
            (args.out / (name + ".jsonl")).write_text(raw)
            if rows and rows[-1].get("event") == "finished":
                break
            if time.monotonic() >= deadline:
                raise RuntimeError("Incomplete " + name + " observation retained")
            time.sleep(0.5)


if __name__ == "__main__":
    main()
