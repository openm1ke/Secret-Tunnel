import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from fault_lab.continuous_leak_report import report


class Continuous(unittest.TestCase):
    def test_missing_control_is_unknown_and_direct_source_is_failure(self):
        e = [
            {"stage": "start", "host_ms": 0},
            {"stage": "wifi_disable", "host_ms": 5000},
        ]

        def probe(token):
            return {
                "lane": 0,
                "token": token,
                "start_ms": 1000,
                "end_ms": 1100,
                "ok": True,
            }

        s = [probe("s"), {"event": "finished"}]
        c = [probe("c"), {"event": "finished"}]
        w = [{"token": "s", "source_id": "exit"}, {"token": "c", "source_id": "direct"}]
        self.assertEqual(
            report(s, c, w, e)["lanes"]["0"]["verdict"], "NO_DIRECT_OBSERVED"
        )
        self.assertEqual(report(s, c, [], e)["lanes"]["0"]["verdict"], "UNKNOWN")
        self.assertEqual(
            report(s, c, w + [{"token": "s", "source_id": "direct"}], e)["lanes"]["0"][
                "verdict"
            ],
            "FAIL",
        )
        self.assertEqual(report(s, c, w, e)["lanes"]["1"]["verdict"], "UNKNOWN")

    def test_uid_token_collision_is_not_a_leak_verdict(self):
        e = [{"stage": "start", "host_ms": 0}, {"stage": "wifi_disable", "host_ms": 5000}]
        p = {"lane": 0, "token": "same", "start_ms": 1, "end_ms": 2, "ok": True}
        self.assertEqual(report([p], [p], [], e)["error"], "probe identifiers overlap")
