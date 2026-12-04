#!/usr/bin/env python3
"""Exercise a desktop-generated QR/file on our disposable AVD, without network."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import xml.etree.ElementTree as ET

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--fixture-dir", type=Path, required=True)
parser.add_argument("--flavor", choices=("mobile", "tv"), default="mobile")
parser.add_argument("--serial", default="emulator-5580")
args = parser.parse_args()
root = Path(__file__).resolve().parent.parent
sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
adb = sdk / "platform-tools/adb"
app = "dev.secrettunnel.android.testbuild"
fixture = args.fixture_dir.resolve()


def command(*values, **kwargs):
    return subprocess.run([str(adb), "-s", args.serial, *values], check=True,
                          capture_output=True, timeout=55, **kwargs).stdout


assert args.serial.startswith("emulator-"), "Physical devices are forbidden"
assert command("shell", "getprop", "ro.boot.qemu.avd_name").strip() == b"SecretTunnel_KeyUnlock_QA"
assert (fixture / "fixture.json").is_file()
if (fixture / "fixture.svg").is_file() and shutil.which("qlmanage"):
    # Quick Look's default thumbnail size can resample QR modules unevenly.
    # Keep integer pixels per module; this tests the encoder, not thumbnail blur.
    width = int(ET.parse(fixture / "fixture.svg").getroot().attrib["width"])
    assert 64 <= width <= 1024
    subprocess.run(["qlmanage", "-t", "-s", str(width * 3), "-o", str(fixture), str(fixture / "fixture.svg")],
                   check=True, capture_output=True, timeout=30)
assert (fixture / "fixture.svg.png").is_file()
apk = root / f"android/app/build/outputs/apk/{args.flavor}/debug/app-{args.flavor}-debug.apk"
tests = root / f"android/app/build/outputs/apk/androidTest/{args.flavor}/debug/app-{args.flavor}-debug-androidTest.apk"
command("install", "-r", str(apk))
command("install", "-r", str(tests))
command("shell", "pm", "clear", app)
command("shell", "svc", "power", "stayon", "true")
command("shell", "input", "keyevent", "224")
command("shell", "wm", "dismiss-keyguard")
command("shell", "settings", "put", "system", "screen_off_timeout", "2147483647")
command("shell", "svc", "wifi", "disable")
command("shell", "svc", "data", "disable")
command("shell", "run-as", app, "mkdir", "-p", "files")
names = {"fixture.json": "profile-transfer-fixture.json", "fixture.svg.png": "profile-transfer-qr.png"}
try:
    for source, target in names.items():
        command("shell", "run-as", app, "sh", "-c", f"'cat > files/{target}'", input=(fixture / source).read_bytes())
    result = command("shell", "am", "instrument", "-w", "-e", "class", "dev.secrettunnel.android.ProfileTransferTest",
                     "-e", "runProfileTransfer", "true", app + ".test/androidx.test.runner.AndroidJUnitRunner")
    (fixture / f"android-{args.flavor}-results.txt").write_bytes(result)
    if not re.search(rb"OK \(2 tests\)", result) or b"FAILURES" in result:
        raise RuntimeError(f"Transfer QA failed; see {fixture / ('android-' + args.flavor + '-results.txt')}")
    screenshot = command("exec-out", "run-as", app, "cat", "files/qa-profile-transfer-preview.png")
    (fixture / f"android-{args.flavor}-preview.png").write_bytes(screenshot)
    print(f"PASS: {args.flavor}, desktop QR decoding and confirmed file import, offline")
finally:
    command("shell", "run-as", app, "rm", "-f", *("files/" + name for name in names.values()), "files/qa-profile-transfer-preview.png")
