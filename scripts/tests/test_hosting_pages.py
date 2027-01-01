"""Simulate Pages build races and CDN propagation without publishing."""
import hashlib
import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("pages", Path(__file__).resolve().parents[1]/"verify_hosting_pages.py")
pages = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pages)


class PagesTests(unittest.TestCase):
    def setUp(self):
        self.clock = self.enterContext(patch.object(pages, "time"))
        self.clock.monotonic.return_value = 0
        self.clock.sleep.side_effect = self.advance
        self.gh = self.enterContext(patch.object(pages, "subprocess"))
        self.fetch = self.enterContext(patch.object(pages, "urlopen"))
        self.read = self.fetch.return_value.__enter__.return_value.read
        self.read.return_value = b"new"
        self.enterContext(patch("builtins.print"))

    def advance(self, seconds):
        self.clock.monotonic.return_value += seconds

    def builds(self, *statuses):
        return json.dumps([{"commit": "abc", "status": status} for status in statuses])

    def verify(self):
        pages.wait_for_catalog("owner/repo", "abc", "https://example.org/catalog", hashlib.sha256(b"new").hexdigest())

    def test_failed_duplicate_does_not_hide_success_or_stale_cdn(self):
        self.gh.check_output.side_effect = [self.builds("errored"), self.builds("building", "errored"),
                                            self.builds("errored", "built"), self.builds("built")]
        self.read.side_effect = [b"old", b"new"]
        self.verify()
        self.gh.run.assert_not_called()
        self.assertEqual(self.fetch.call_count, 2)
        self.assertNotEqual(*[call.args[0].full_url for call in self.fetch.call_args_list])

    def test_no_automatic_build_requests_one_fallback(self):
        self.gh.check_output.side_effect = ["[]"] * 9 + [self.builds("built")]
        self.verify()
        self.gh.run.assert_called_once_with(["gh", "api", "--method", "POST", "repos/owner/repo/pages/builds"], check=True)

    def test_wrong_commit_cannot_pass(self):
        self.gh.check_output.return_value = '[{"commit":"old","status":"built"}]'
        with self.assertRaisesRegex(SystemExit, "timed out"):
            self.verify()
        self.fetch.assert_not_called()
        self.gh.run.assert_called_once()

    def test_wrong_digest_cannot_pass(self):
        self.gh.check_output.return_value = self.builds("built")
        self.read.return_value = b"stale"
        with self.assertRaisesRegex(SystemExit, "public SHA-256"):
            self.verify()
        self.gh.run.assert_not_called()
