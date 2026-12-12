import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("dependency_policy", ROOT / "scripts/check-dependencies.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class DependencyPolicyTests(unittest.TestCase):
    def setUp(self):
        self.item = {"advisory": {"id": "FIXTURE-1"}, "package": {"name": "fixture", "version": "1.0.0"}}
        self.policy = {"allowed_warnings": {"FIXTURE-1": {
            "package": "fixture", "version": "1.0.0", "kind": "unmaintained", "reason": "Fixture only",
        }}}

    def test_warning_exception_never_suppresses_a_vulnerability(self):
        errors = module.audit_errors({"vulnerabilities": {"list": [self.item]}}, self.policy, "fixture")
        self.assertEqual(len(errors), 1)

    def test_exception_requires_the_reviewed_version_and_kind(self):
        report = {"warnings": {"unmaintained": [self.item]}}
        self.assertEqual(module.audit_errors(report, self.policy, "fixture"), [])
        self.item["package"]["version"] = "1.0.1"
        self.assertEqual(len(module.audit_errors(report, self.policy, "fixture")), 1)
        self.item["package"]["version"] = "1.0.0"
        self.assertEqual(len(module.audit_errors({"warnings": {"unsound": [self.item]}}, self.policy, "fixture")), 1)

    def test_yanked_packages_without_advisories_are_rejected(self):
        self.item["advisory"] = None
        self.assertEqual(len(module.audit_errors({"warnings": {"yanked": [self.item]}}, self.policy, "fixture")), 1)

    def test_lock_only_warning_requires_verified_absence_from_every_desktop_target(self):
        self.policy["allowed_warnings"]["FIXTURE-1"]["desktop_lock_only"] = True
        report = {"warnings": {"unmaintained": [self.item]}}
        label = "src-tauri/Cargo.lock"
        self.assertEqual(module.audit_errors(report, self.policy, label, {"other"}), [])
        self.assertTrue(module.audit_errors(report, self.policy, label))
        self.assertTrue(module.audit_errors(report, self.policy, label, {"fixture"}))
        self.assertTrue(module.audit_errors(report, self.policy, "udp-agent/Cargo.lock", set()))

    def test_a_second_crypto_version_cannot_hide_behind_the_approved_version(self):
        packages = [{"name": "rsa", "version": "0.10.0"}, {"name": "rsa", "version": "0.10.0-rc.18"}]
        self.assertEqual(len(module.version_errors(packages, {"rsa": "0.10.0"}, "fixture")), 1)


if __name__ == "__main__":
    unittest.main()
