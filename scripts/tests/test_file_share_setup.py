"""No root access, network, ACME or systemd needed for installer regression tests."""
import hashlib
import importlib.util
import io
import ssl
import tarfile
import unittest
from pathlib import Path
from unittest.mock import patch, call

spec = importlib.util.spec_from_file_location("share_setup", Path(__file__).resolve().parents[1] / "setup-share.py")
share = importlib.util.module_from_spec(spec)
spec.loader.exec_module(share)


def archive(omit=False, link=False, duplicate=False):
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w:gz") as tar:
        header = b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00"
        def add(name, body=b"sample", symlink=False):
            entry = tarfile.TarInfo(name)
            if symlink:
                entry.type = tarfile.SYMTYPE
                entry.linkname = "/outside"
            else:
                entry.size = len(body)
            tar.addfile(entry, io.BytesIO(body))
        add("./secret-tunnel-agent-linux-x86_64")
        add("./../outside")
        add("share/" + share.BIN, header, link)
        for file in share.ASSETS:
            if not (omit and file == "viewer.js"):
                add("share/dist/" + file)
        if duplicate:
            add("./share/dist/index.html")
    return data.getvalue()


def read(data):
    return share.read_package(io.BytesIO(data), hashlib.sha256(data).hexdigest())


class ShareSetup(unittest.TestCase):
    def test_only_exact_package_files_are_staged(self):
        files = read(archive())
        self.assertEqual(set(files), {"share/" + share.BIN, *("share/dist/" + f for f in share.ASSETS)})

    def test_no_partial_or_linked_deployment(self):
        for flag, code in [("omit", "missing"), ("link", "archive"), ("duplicate", "archive")]:
            with self.subTest(case=flag), self.assertRaisesRegex(share.Refusal, code):
                read(archive(**{flag: True}))
        with self.assertRaisesRegex(share.Refusal, "integrity"):
            share.read_package(io.BytesIO(archive()), "0" * 64)
        with self.assertRaisesRegex(share.Refusal, "archive"):
            read(b"truncated")

    def test_local_ip_only(self):
        with patch.object(share, "run") as run:
            for address in ("127.0.0.1", "10.0.0.1", "169.254.1.1", "224.0.0.1", "192.0.2.1"):
                with self.subTest(address=address), self.assertRaisesRegex(share.Refusal, "ip"):
                    share.local_ip(address)
            run.assert_not_called()
            run.return_value.stdout = b"[]"
            with self.assertRaisesRegex(share.Refusal, "ip"):
                share.local_ip("1.1.1.1")

    def test_tls_readiness_requires_exact_instance_and_certificate(self):
        state = dict(ip="192.0.2.1", version="0.3.51", instance="1" * 32)
        with patch.object(share.http.client, "HTTPSConnection") as https:
            response = https.return_value.getresponse.return_value
            response.status = 200
            marker = ("STSHARE1 0.3.51 " + state["instance"]).encode()
            response.read.return_value = marker
            self.assertTrue(share.https_ready(state))
            self.assertTrue(https.call_args.kwargs["context"].check_hostname)
            response.read.return_value = marker + b"."
            self.assertFalse(share.https_ready(state))
            response.read.side_effect = ssl.SSLCertVerificationError()
            self.assertFalse(share.https_ready(state))
            self.assertEqual(https.return_value.close.call_count, 3)

    def test_failed_upgrade_restores_previous_healthy_service(self):
        prior = dict(version="0.3.51", phase="active", release="old", ip="192.0.2.1")
        with (patch.object(share.shutil, "disk_usage") as disk,
              patch.object(share, "stage", return_value="new"),
              patch.object(share, "prepare"), patch.object(share, "port_free"),
              patch.object(share, "write_units"), patch.object(share, "ctl"),
              patch.object(share, "save") as save, patch.object(share, "stop") as stop,
              patch.object(share, "use") as switch,
              patch.object(share, "start", side_effect=[share.Refusal("startup"), None]) as start):
            disk.return_value.free = 2 ** 30
            with self.assertRaisesRegex(share.Refusal, "startup"):
                share.deploy(prior.copy(), {}, "0.3.52", "a" * 64)
            self.assertEqual(switch.call_args_list, [call("new"), call("old")])
            self.assertEqual(stop.call_count, 2)
            self.assertEqual(start.call_count, 2)
            save.assert_called_once_with(share.STATE, prior)

    def test_conflicting_webroot_is_never_reused(self):
        with (patch.object(share, "port_free"), patch.object(share, "listening", return_value=True),
              patch.object(share, "trusted"), patch.object(share, "exists", return_value=True)):
            with self.assertRaisesRegex(share.Refusal, "webroot"):
                share.choose_challenge("192.0.2.1")


if __name__ == "__main__":
    unittest.main()
