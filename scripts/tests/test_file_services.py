"""Exercise file provisioning without opening the real user's bus or home."""
import importlib.util
import json
import os
from pathlib import Path
import stat
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[1] / "setup-file-services.py"


class FileServices(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        spec = importlib.util.spec_from_file_location("file_services", SCRIPT)
        self.setup = mod = importlib.util.module_from_spec(spec)
        with patch.dict(os.environ, HOME=temp.name):
            spec.loader.exec_module(mod)
        mod.AGENT.parent.parent.mkdir(mode=0o700)
        mod.AGENT.parent.mkdir(mode=0o700)
        mod.AGENT.write_bytes(b"fixture")
        mod.AGENT.chmod(0o700)
        self.capabilities = b"--file-stdio-v1 --download-worker-v1"
        self.ready = True
        self.response = {"result": "info", "data": {
            "version": 1, "max_chunk": 1048576, "drive": True, "catalog": True,
            "folders": True, "recycle": True}}
        stub = patch.object(mod, "run", side_effect=self.run_agent)
        self.addCleanup(stub.stop)
        self.runner = stub.start()

    def run_agent(self, binary, action, data=b"", **kwargs):
        self.assertEqual(binary, str(self.setup.AGENT))
        if action == "--help":
            return self.capabilities
        if action == "--download-stdio-v1":
            self.assertEqual(json.loads(data), {"op": "snapshot"})
            return json.dumps({"ok": {"worker_running": self.ready}}).encode()
        self.assertEqual(action, "--file-stdio-v1")
        self.assertEqual(struct.unpack(">I", data[:4])[0], len(data) - 4)
        self.assertEqual(json.loads(data[4:]), {"op": "info"})
        if "capacity" in self.response["data"]:
            self.response["data"]["capacity"]["adaptive"] = (self.setup.CONFIG / "file-store-auto.json").exists()
        reply = json.dumps(self.response).encode()
        return struct.pack(">I", len(reply)) + reply

    def test_default_setup_and_repair_preserve_limits(self):
        mod = self.setup
        self.assertEqual(mod.setup("setup")["detail"], "ready")
        store, download = mod.CONFIG / "file-store.json", mod.CONFIG / "download.json"
        self.assertFalse((mod.CONFIG / "file-store-auto.json").exists())
        self.assertEqual(json.loads(store.read_bytes()), {"bytes": 1073741824, "objects": 128})
        self.assertEqual(json.loads(download.read_bytes()), {"staging_bytes": 268435456, "jobs": 16})
        for policy in [store, download]:
            self.assertEqual(stat.S_IMODE(policy.stat().st_mode), 0o600)
        custom = b'{"bytes":4194304,"objects":4}'
        store.write_bytes(custom)
        download.unlink()
        self.assertTrue(mod.setup("setup")["drive"])
        self.assertEqual(store.read_bytes(), custom)
        self.assertEqual(download.read_bytes(), mod.DOWNLOAD)
        self.assertFalse(mod.UNIT_FILE.exists())

    def test_capacity_requires_support_and_preserves_a_fixed_policy(self):
        mod = self.setup
        limits = json.loads(mod.DRIVE)
        marker = mod.CONFIG / "file-store-auto.json"
        self.assertTrue(mod.setup("setup")["drive"])
        self.assertFalse(mod.set_capacity(True, limits))
        self.response["data"]["capacity"] = {"adaptive": False}
        self.assertTrue(mod.setup("setup")["drive"])
        self.assertFalse(marker.exists())
        self.assertFalse(mod.set_capacity(True, dict(limits, bytes=44)))
        self.assertTrue(mod.set_capacity(True, limits))
        self.assertEqual(json.loads(marker.read_bytes()), limits)
        self.assertTrue(mod.set_capacity(False, limits))
        self.assertTrue(mod.setup("setup")["drive"])
        self.assertFalse(marker.exists())
        (mod.CONFIG / "files.disabled").touch()
        self.assertFalse(mod.set_capacity(True, limits))
        self.assertFalse(marker.exists())

    def test_new_storage_defaults_to_automatic_only_with_capable_agent(self):
        mod = self.setup
        self.response["data"]["capacity"] = {"adaptive": False}
        self.assertTrue(mod.setup("setup")["drive"])
        marker = mod.CONFIG / "file-store-auto.json"
        self.assertEqual(json.loads(marker.read_bytes()), json.loads(mod.DRIVE))
        marker.unlink()
        marker.symlink_to(mod.CONFIG / "file-store.json")
        with self.assertRaises(ValueError):
            mod.set_capacity(False, json.loads(mod.DRIVE))
        self.assertTrue(marker.is_symlink())

    def test_probe_and_rollback_do_not_enable_a_stopped_worker(self):
        self.ready = False
        for action in ["inspect", "rollback"]:
            with patch.object(self.setup, "manage") as manager:
                self.assertEqual(self.setup.setup(action)["detail"], "worker")
                manager.assert_not_called()
        self.assertFalse(self.setup.CONFIG.exists())

    def test_home_override_is_not_the_systemd_account(self):
        self.ready = False
        report = self.setup.setup("setup")
        self.assertEqual(report, {"drive": True, "download": True, "worker": False, "detail": "external"})
        self.assertFalse(self.setup.UNIT_FILE.exists())

    def test_admin_opt_out(self):
        self.setup.CONFIG.parent.mkdir(mode=0o700)
        self.setup.CONFIG.mkdir(mode=0o700)
        (self.setup.CONFIG / "files.disabled").touch()
        self.assertEqual(self.setup.setup("setup")["detail"], "disabled")
        self.runner.assert_not_called()
        self.assertFalse((self.setup.CONFIG / "file-store.json").exists())

    def test_worker_must_use_the_installed_executable(self):
        mod = self.setup
        busy = subprocess.CalledProcessError(1, ["systemctl"])
        with (patch.object(mod, "manage", side_effect=[busy, "managed"]) as manager,
              patch.object(mod, "unit_property", return_value=b"success"),
              patch.object(mod, "current_worker", side_effect=[False, True]) as current,
              patch.object(mod.time, "sleep")):
            self.assertEqual(mod.setup("setup")["detail"], "ready")
            self.assertEqual(manager.call_count, 2)
            self.assertEqual(current.call_count, 2)

    def test_systemd_rate_limit_gets_one_delayed_start(self):
        mod = self.setup
        limited = subprocess.CalledProcessError(1, ["systemctl"])
        with (patch.object(mod, "run", side_effect=[limited, b"start-limit-hit", b""]) as systemd,
              patch.object(mod.time, "sleep") as cooldown):
            mod.start_worker("restart")
            cooldown.assert_called_once_with(10.25)
            systemd.assert_called_with("systemctl", "--user", "start", mod.UNIT, timeout=8)
            self.assertEqual(systemd.call_count, 3)

    def test_failing_service_does_not_disable_drive_or_report_ready(self):
        with (patch.object(self.setup, "manage", return_value="managed"),
              patch.object(self.setup.time, "sleep"),
              patch.object(self.setup.time, "monotonic", side_effect=[0, 5, 6, 11])):
            report = self.setup.setup("setup")
            self.assertTrue(report["drive"])
            self.assertFalse(report["worker"])
            self.assertEqual(report["detail"], "worker")

    def test_group_writable_directories_are_reported_without_repair_or_disclosure(self):
        config = self.root / ".config"
        config.mkdir(mode=0o700)
        for path, detail in [(self.root, "writable_home"), (config, "writable_config"),
                             (self.root / ".local", "writable_local")]:
            with self.subTest(path=path):
                path.chmod(0o775)
                try:
                    report = self.setup.setup("setup")
                    self.assertEqual(report["detail"], detail)
                    self.assertFalse(report["drive"])
                    self.assertFalse(self.setup.CONFIG.exists())
                    self.assertEqual(path.stat().st_mode & 0o777, 0o775)
                finally:
                    path.chmod(0o700)

    def test_refuses_symlinked_config_and_storage_ancestors(self):
        for parent in [self.root / ".config", self.root / ".local/share"]:
            with self.subTest(path=parent):
                other = self.root / "other"
                other.mkdir(exist_ok=True)
                parent.symlink_to(other, target_is_directory=True)
                self.assertFalse(self.setup.setup("setup")["drive"])
                self.assertEqual(list(other.iterdir()), [])
                parent.unlink()

    def test_never_replaces_invalid_or_writable_policy(self):
        self.setup.CONFIG.parent.mkdir(mode=0o700)
        self.setup.CONFIG.mkdir(mode=0o700)
        policy = self.setup.CONFIG / "file-store.json"
        policy.write_bytes(b"preserve")
        policy.chmod(0o666)
        self.assertEqual(self.setup.setup("setup")["detail"], "drive")
        self.assertEqual(policy.read_bytes(), b"preserve")
        policy.unlink()
        policy.symlink_to("missing")
        self.assertFalse(self.setup.setup("setup")["drive"])
        self.assertTrue(policy.is_symlink())

    def test_only_a_known_incompatibility_requests_a_reinstall(self):
        self.response["data"]["drive"] = False
        self.assertEqual(self.setup.setup("setup")["detail"], "incompatible")
        self.response = {"result": "error", "data": "storage"}
        self.assertEqual(self.setup.setup("setup")["detail"], "drive")
        self.capabilities = b"tunnel only"
        self.assertEqual(self.setup.setup("setup")["detail"], "incompatible")
        with patch.object(self.setup, "manage", return_value="stopped") as manager:
            self.assertEqual(self.setup.setup("rollback")["detail"], "stopped")
            manager.assert_called_once_with(False, stop=True)


if __name__ == "__main__":
    unittest.main()
