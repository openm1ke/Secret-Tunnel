#!/usr/bin/env python3
"""Run synthetic privacy UI/freshness checks on our disposable AVD only."""
import argparse
import os
from pathlib import Path
import re
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--flavor", choices=("mobile", "tv"), default="mobile")
parser.add_argument("--serial", default="emulator-5580")
args = parser.parse_args()
root = Path(__file__).resolve().parent.parent
adb = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk")) / "platform-tools/adb"
out = root / "artifacts/privacy-status"
out.mkdir(parents=True, exist_ok=True)
app = "dev.secrettunnel.android.testbuild"


def command(*values):
    return subprocess.run([str(adb), "-s", args.serial, *values], check=True,
                          capture_output=True, timeout=55).stdout


assert args.serial.startswith("emulator-"), "Physical devices are forbidden"
assert command("shell", "getprop", "ro.boot.qemu.avd_name").strip() == b"SecretTunnel_KeyUnlock_QA"
for path in (f"android/app/build/outputs/apk/{args.flavor}/debug/app-{args.flavor}-debug.apk",
             f"android/app/build/outputs/apk/androidTest/{args.flavor}/debug/app-{args.flavor}-debug-androidTest.apk"):
    command("install", "-r", str(root / path))
command("shell", "pm", "clear", app)
command("shell", "pm", "grant", app, "android.permission.POST_NOTIFICATIONS")
command("shell", "svc", "power", "stayon", "true")
command("shell", "input", "keyevent", "224")
command("shell", "wm", "dismiss-keyguard")
command("shell", "settings", "put", "system", "screen_off_timeout", "2147483647")
command("shell", "svc", "wifi", "disable")
command("shell", "svc", "data", "disable")
try:
    if args.flavor == "tv":
        command("shell", "wm", "size", "1920x1080")
        command("shell", "wm", "density", "320")
    result = command("shell", "am", "instrument", "-w", "-e", "class", "dev.secrettunnel.android.PrivacyStatusUiTest",
                     "-e", "runPrivacyUi", "true", app + ".test/androidx.test.runner.AndroidJUnitRunner")
    (out / f"android-{args.flavor}-results.txt").write_bytes(result)
    if not re.search(rb"OK \(2 tests\)", result) or b"FAILURES" in result:
        raise RuntimeError(f"Privacy QA failed; see {out}")
    for language in ("ru-light", "en-dark"):
        for suffix in ("", "-details"):
            name = f"privacy-{language}{suffix}.png"
            (out / f"{args.flavor}-{name}").write_bytes(command("exec-out", "run-as", app, "cat", "files/" + name))
    print(f"PASS: {args.flavor}, privacy UI, themes, English, IPC gap and reconnect; synthetic observations, no VPN")
finally:
    if args.flavor == "tv":
        command("shell", "wm", "size", "reset")
        command("shell", "wm", "density", "reset")
