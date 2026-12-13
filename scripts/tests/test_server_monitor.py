import importlib.util
import pathlib
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("monitor", pathlib.Path(__file__).parents[1]/"server-monitor.py")
monitor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(monitor)


class MonitorTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.temp.name)
        self.calls = []
        self.answers = {}

    def tearDown(self):
        self.temp.cleanup()

    def put(self, name, value):
        path = self.root/name.lstrip("/")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(value)

    def command(self, args):
        self.calls.append(args)
        return self.answers.get(tuple(args), (-1, ""))

    def test_missing_counters_and_permissions_remain_unknown(self):
        value = monitor.Collector(self.root, self.command).collect(sample=0)
        self.assertIsNone(value["cpu_percent"])
        self.assertIsNone(value["memory_available"])
        self.assertIsNone(value["banned"])
        self.assertEqual(value["ssh"], "unavailable")
        self.assertEqual(value["updates"]["status"], "not_requested")
        self.assertFalse(any("sudo" in args for args in self.calls))

    def test_service_alias_and_missing_service(self):
        self.answers[("systemctl", "show", "--no-pager", "--property=LoadState,ActiveState", "ssh.service")] = (0, "LoadState=not-found\nActiveState=inactive\n")
        self.answers[("systemctl", "show", "--no-pager", "--property=LoadState,ActiveState", "sshd.service")] = (0, "LoadState=loaded\nActiveState=active\n")
        self.assertEqual(monitor.Collector(self.root, self.command).service(["ssh.service", "sshd.service"]), "active")
        self.assertEqual(monitor.Collector(self.root, self.command).service(["ssh.service"]), "not_installed")

    def test_masked_or_inaccessible_service_not_inferred_active(self):
        for state in ("masked", "error"):
            self.answers[("systemctl", "show", "--no-pager", "--property=LoadState,ActiveState", "ssh.service")] = (0, f"LoadState={state}\nActiveState=active\n")
            self.assertEqual(monitor.Collector(self.root, self.command).service(["ssh.service"]), "unavailable")

    def test_cpu_ignores_guest_duplicate_time(self):
        self.put("/proc/stat", "cpu 10 2 3 80 5 1 1 0 7 0\ncpu0 1\n")
        self.assertEqual(monitor.Collector(self.root, self.command).cpu(), (102, 85))

    def test_counter_reset_and_zero_interval_are_unknown(self):
        self.assertIsNone(monitor.Collector.delta(12, 3, 1))
        self.assertIsNone(monitor.Collector.delta(12, 15, 0))
        self.assertEqual(monitor.Collector.delta(12, 18, .5), 12)

    def test_network_excludes_loopback(self):
        self.put("/proc/net/dev", "header\nheader\n lo: 10 0 0 0 0 0 0 0 15 0 0\n eth0: 20 0 0 0 0 0 0 0 30 0 0\n")
        self.assertEqual(monitor.Collector(self.root, self.command).network(), {"eth0": (20, 30)})

    def test_no_apt_index_is_not_zero_updates(self):
        (self.root/"var/lib/apt/lists").mkdir(parents=True)
        result = monitor.Collector(self.root, self.command).updates()
        self.assertIsNone(result["available"])
        self.assertFalse(self.calls)

    def test_updates_are_cached_not_a_network_refresh(self):
        self.put("/var/lib/apt/lists/example_InRelease", "fixture")
        apt=("apt", "-o", "Dir::Cache::pkgcache=", "-o", "Dir::Cache::srcpkgcache=", "list", "--upgradable")
        self.answers[apt] = (0, "Listing...\nopenssl/jammy-updates,jammy-security 1 amd64 [upgradable from: 0]\nbash/jammy-updates 2 amd64 [upgradable from: 1]\n")
        result = monitor.Collector(self.root, self.command).updates()
        self.assertEqual(result["available"], 2)
        self.assertEqual(result["security"], 1)
        self.assertEqual(result["status"], "cached")
        self.assertIsNotNone(result["cache_at"])
        self.assertEqual(self.calls, [list(apt)])

    def test_read_only_probe_does_not_expose_banned_ips(self):
        self.answers[("fail2ban-client", "status", "sshd")] = (0, "Currently banned: 3\nBanned IP list: 203.0.113.1\n")
        value = monitor.Collector(self.root, self.command).collect(sample=0)
        self.assertEqual(value["banned"], 3)
        self.assertNotIn("203.0.113", str(value))
        allowed = {"systemctl", "fail2ban-client", "apt", "secret-tunnel-agent"}
        self.assertTrue(all(pathlib.Path(args[0]).name in allowed for args in self.calls))

    def test_cpu_and_network_interval(self):
        c = monitor.Collector(self.root, self.command)
        with patch.object(c, "cpu", side_effect=[(100, 50), (120, 55)]), \
             patch.object(c, "network", side_effect=[{"eth0": (10, 20)}, {"eth0": (20, 40)}]):
            value = c.collect(sample=.001)
        self.assertEqual(value["cpu_percent"], 75)
        self.assertGreater(value["rx_bytes_per_second"], 0)

    def test_expensive_update_query_is_explicit(self):
        self.put("/var/lib/apt/lists/example_InRelease", "fixture")
        apt=("apt", "-o", "Dir::Cache::pkgcache=", "-o", "Dir::Cache::srcpkgcache=", "list", "--upgradable")
        self.answers[apt]=(0, "Listing...\nopenssl/jammy-security 1 amd64\n")
        c=monitor.Collector(self.root, self.command)
        first=c.collect(sample=0)
        self.assertEqual(first["updates"]["status"],"not_requested")
        self.assertFalse(any(args[0]=="apt" for args in self.calls))
        second=c.collect(sample=0,check_updates=True)
        self.assertEqual(second["updates"]["status"],"cached")
        self.assertEqual(second["updates"]["security"],1)
        self.assertIsNotNone(second["updates"]["checked_at"])

    def test_interface_hotplug_is_not_fabricated_throughput(self):
        c = monitor.Collector(self.root, self.command)
        with patch.object(c, "network", side_effect=[{"eth0": (10, 20)}, {"eth1": (20, 40)}]):
            value = c.collect(sample=0)
        self.assertIsNone(value["rx_bytes_per_second"])


if __name__ == "__main__":
    unittest.main()

