import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from fault_lab import android_managed_restart as restart
from fault_lab import continuous_leak_run as continuous


class ManagedRestart(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.out = Path(folder.name) / "attempt"
        self.calls = []
        self.ready = True
        self.lockdown = True
        self.killed = False
        self.addCleanup(patch.stopall)
        patch.object(restart.sp, "check_output", side_effect=self.shell).start()
        patch.object(sys, "argv", ["test", "--emulator", "--kill-qa-process",
                                   "--out", str(self.out)]).start()

    def shell(self, command, **kwargs):
        args = command[3:]
        self.calls.append(args)
        if args[0] == "pm":
            return f"package:{args[-1]} uid:{123 if args[-1] == restart.VPN else 234}"
        if args[0] == "settings":
            return restart.VPN if args[-1].endswith("_app") else str(int(self.lockdown))
        if args[0] == "dumpsys":
            return "ni{VPN CONNECTED} Uids: <{234-234}> OwnerUid: 123"
        if args[0] == "pidof":
            return "43" if self.killed else "42"
        if args[:2] == ["am", "get-current-user"]:
            return "0"
        if "kill" in args:
            self.assertEqual(args, ["run-as", restart.VPN, "kill", "-9", "42"])
            self.killed = True
        if "cat" in args:
            return json.dumps(dict(vpn=True, passed=self.ready))
        return ""

    def test_requires_positive_control(self):
        self.ready = False
        with self.assertRaises(RuntimeError):
            restart.main()
        self.assertFalse(self.killed)

    def test_requires_lockdown(self):
        self.lockdown = False
        with self.assertRaises(RuntimeError):
            restart.main()
        self.assertFalse(self.killed)

    def test_requires_new_process_and_repeats_probe(self):
        restart.main()
        self.assertTrue(self.killed)
        self.assertEqual(sum("cat" in args for args in self.calls), 2)
        self.assertTrue(json.loads(self.out.read_text().splitlines()[-1])["recovered"])

    def test_stale_probe_activity_cannot_trigger_wifi_toggle(self):
        original = self.shell

        def without_samples(command, **kwargs):
            if command[3] == "cmd":
                return "Wifi is enabled"
            return original(command, **kwargs)

        with patch.object(sys, "argv", ["test", "--out", str(self.out),
                                        "--vpn-package", restart.VPN]), \
                patch.object(continuous.sp, "check_output", side_effect=without_samples), \
                patch.object(continuous.time, "monotonic", side_effect=[0, 6]):
            with self.assertRaisesRegex(RuntimeError, "Probe did not start"):
                continuous.main()
        self.assertIn(["am", "force-stop", restart.PROBE], self.calls)
        self.assertFalse(any("svc" in args for args in self.calls))
