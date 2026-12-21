#!/usr/bin/env python3
"""Destructive only to our named disposable AVD's .testbuild, never a physical device."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import time
import re

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--serial", default="emulator-5580")
args = parser.parse_args()
root = Path(__file__).resolve().parent.parent
sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
adb = sdk / "platform-tools/adb"
app = "dev.secrettunnel.android.testbuild"
out = root / "artifacts/device-unlock"
out.mkdir(parents=True, exist_ok=True)


def command(*command_args, timeout=30, **kwargs):
    return subprocess.run([str(adb), "-s", args.serial, *command_args], check=True,
                          capture_output=True, timeout=timeout, **kwargs).stdout


def wait_boot():
    deadline = time.monotonic() + 55
    while time.monotonic() < deadline:
        try:
            if command("shell", "getprop", "sys.boot_completed", timeout=3).strip() == b"1":
                return
        except subprocess.SubprocessError:
            pass
        time.sleep(0.5)
    raise RuntimeError("Disposable emulator did not boot")


def unlock_device():
    # Wake and swipe explicitly; a boot-completed broadcast alone doesn't mean the PIN UI is ready.
    command("shell", "input", "keyevent", "224")
    command("shell", "input", "keyevent", "82")
    command("shell", "input", "swipe", "500", "2000", "500", "500", "350")
    time.sleep(1)
    command("shell", "input", "text", pin)
    command("shell", "input", "keyevent", "66")
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        trust = command("shell", "dumpsys", "trust").decode()
        if re.search(r"deviceLocked=0", trust):
            return
        time.sleep(0.5)
    raise RuntimeError("Disposable emulator screen lock did not open")


def test(method, **extras):
    options = ["shell", "am", "instrument", "-w", "-e", "class", method,
               "-e", "disposable_emulator", "yes", "-e", "key_file", "encrypted-key-fixture"]
    for key, value in extras.items():
        options += ["-e", key, value]
    result = command(*options, app + ".test/androidx.test.runner.AndroidJUnitRunner", timeout=55)
    name = method.split(".")[-1].replace("#", "-")
    (out / (name + ("-final" if extras else "") + ".txt")).write_bytes(result)
    if b"OK (" not in result or b"FAILURES" in result:
        raise RuntimeError(f"Instrumentation failed: {name}; see {out}")
    print(f"PASS {name}", flush=True)


assert args.serial.startswith("emulator-"), "Physical devices are forbidden"
assert command("shell", "getprop", "ro.boot.qemu.avd_name").strip() == b"SecretTunnel_KeyUnlock_QA"
command("install", "-r", str(root / "android/app/build/outputs/apk/mobile/debug/app-mobile-debug.apk"))
command("install", "-r", str(root / "android/app/build/outputs/apk/androidTest/mobile/debug/app-mobile-debug-androidTest.apk"))
command("shell", "pm", "clear", app)
command("shell", "pm", "grant", app, "android.permission.POST_NOTIFICATIONS")
# This PIN belongs only to the named disposable AVD, not to the app or the user's phone.
pin = "246810"
try:
    command("shell", "locksettings", "set-pin", pin)
except subprocess.CalledProcessError:
    command("shell", "locksettings", "set-pin", "--old", pin, pin)
command("shell", "input", "keyevent", "82")
if b"deviceLocked=1" in command("shell", "dumpsys", "trust"):
    unlock_device()
command("shell", "run-as", app, "mkdir", "-p", "files")
backup = tempfile.TemporaryDirectory(prefix="st-device-vault-fixture-")
try:
    identity = Path(backup.name) / "identity"
    subprocess.run(["cargo", "run", "--locked", "--manifest-path", str(root/"tunnel-core/Cargo.toml"),
                    "--example", "core_ssh", "--", "fixture", str(identity)],
                   input="  fixture 🔑 phrase  ".encode(), check=True, stdout=subprocess.DEVNULL)
    command("shell", "run-as", app, "sh", "-c", "'cat > files/encrypted-key-fixture'",
            input=identity.read_bytes())
    test("dev.secrettunnel.android.KeyUnlockTest")
    test("dev.secrettunnel.android.DeviceKeyVaultTest#automaticProtectedAndRecoveryModes")
    test("dev.secrettunnel.android.DeviceKeyVaultTest#prepareForRestart")
    command("shell", "am", "force-stop", app)
    command("install", "-r", str(root / "android/app/build/outputs/apk/mobile/debug/app-mobile-debug.apk"))
    test("dev.secrettunnel.android.DeviceKeyVaultTest#reopenAfterRestart")
    previous_boot = command("shell", "cat", "/proc/sys/kernel/random/boot_id")
    command("reboot")
    time.sleep(2)
    wait_boot()
    assert previous_boot != command("shell", "cat", "/proc/sys/kernel/random/boot_id"), "No actual reboot"
    unlock_device()
    test("dev.secrettunnel.android.DeviceKeyVaultTest#reopenAfterRestart", disable_after="yes")
    command("uninstall", app)
    command("install", str(root / "android/app/build/outputs/apk/mobile/debug/app-mobile-debug.apk"))
    command("shell", "pm", "grant", app, "android.permission.POST_NOTIFICATIONS")
    command("shell", "run-as", app, "mkdir", "-p", "files")
    command("shell", "run-as", app, "sh", "-c", "'cat > files/encrypted-key-fixture'", input=identity.read_bytes())
    test("dev.secrettunnel.android.DeviceKeyVaultTest#importAfterFreshReinstall")
    command("shell", "locksettings", "clear", "--old", pin)
finally:
    backup.cleanup()
    subprocess.run([str(adb), "-s", args.serial, "shell", "run-as", app, "rm", "-f", "files/encrypted-key-fixture"], capture_output=True, timeout=10)
