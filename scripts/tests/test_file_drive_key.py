"""Verify that the Drive helper cannot silently replace an existing binding."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "drive-key.py"


@unittest.skipUnless(os.name == "posix", "Linux SSH helper")
class DriveKey(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.folder = self.root / ".config" / "secret-tunnel"
        self.key = self.folder / "drive-key-v1.json"

    def prepare_storage(self):
        # Match the installer even on runners with a group-writable umask.
        self.folder.parent.mkdir(mode=0o700)
        self.folder.mkdir(mode=0o700)

    def run_helper(self, data=b"", success=True):
        result = subprocess.run([sys.executable, "-I", str(SCRIPT)], input=data,
                                capture_output=True, env=dict(os.environ, HOME=str(self.root)))
        self.assertEqual(result.returncode, 0 if success else 1)
        if not success:
            self.assertEqual(result.stdout, b"")
        self.assertEqual(result.stderr, b"")
        return result.stdout

    def test_read_only_probe_and_first_writer_wins(self):
        self.assertEqual(self.run_helper(), b"none")
        self.assertFalse(self.folder.exists())
        self.prepare_storage()
        self.assertEqual(self.run_helper(b"one"), b"one")
        self.assertEqual(self.run_helper(b"two"), b"one")
        self.assertEqual(self.run_helper(), b"one")
        self.assertEqual(self.key.stat().st_mode & 0o777, 0o600)
        self.assertEqual(list(self.folder.iterdir()), [self.key])

    def test_concurrent_first_setup(self):
        self.prepare_storage()
        values = [b"a" * 2048, b"b" * 2048]
        with ThreadPoolExecutor(2) as pool:
            result = list(pool.map(self.run_helper, values))
        self.assertEqual(result[0], result[1])
        self.assertIn(result[0], values)
        self.assertEqual(self.run_helper(), result[0])

    def test_invalid_key_does_not_trigger_reset(self):
        self.prepare_storage()
        self.run_helper(b"x" * 2049, success=False)
        self.assertFalse(self.key.exists())
        for data in (b"", b"none", b"x" * 2049):
            self.key.write_bytes(data)
            self.key.chmod(0o600)
            self.run_helper(success=False)
            self.run_helper(b"replacement", success=False)
            self.assertEqual(self.key.read_bytes(), data)

    def test_rejects_unsafe_permissions_and_symlinks(self):
        self.prepare_storage()
        self.folder.chmod(0o775)
        self.run_helper(b"one", success=False)
        self.folder.chmod(0o700)
        other = self.root / "other"
        other.write_bytes(b"untouched")
        other.chmod(0o600)
        self.key.symlink_to(other)
        self.run_helper(success=False)
        self.run_helper(b"one", success=False)
        self.assertEqual(other.read_bytes(), b"untouched")
        self.key.unlink()
        self.key.write_bytes(b"one")
        self.key.chmod(0o640)
        self.run_helper(success=False)
        self.key.chmod(0o600)
        self.folder.rename(self.root / "linked")
        self.folder.symlink_to(self.root / "linked")
        self.run_helper(success=False)
        self.run_helper(b"replacement", success=False)
