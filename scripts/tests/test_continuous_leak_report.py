import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from fault_lab.continuous_leak_report import report


class Continuous(unittest.TestCase):
    def test_missing_control_is_unknown_and_direct_source_is_failure(self):
        events = [
            {"stage": "start", "host_ms": 0},
            {"stage": "wifi_disable", "host_ms": 1500},
            {"stage": "end", "host_ms": 3000},
        ]
        done = {"event": "finished"}
        selected, controls, witness = [], [], []
        for i in range(7):
            p = dict(lane=0, start_ms=i * 500, end_ms=i * 500 + 50, ok=True)
            selected.append(dict(p, token=f"s{i}", vpn=True))
            controls.append(dict(p, token=f"c{i}", vpn=False))
            witness.append(dict(token=f"s{i}", source_id="exit"))
            witness.append(dict(token=f"c{i}", source_id="direct"))

        def verdict(s, c, w):
            return report(s, c, w, events)["lanes"]["0"]["verdict"]

        s, c = selected + [done], controls + [done]
        self.assertEqual(verdict(s, c, witness), "NO_DIRECT_OBSERVED")
        self.assertEqual(verdict(s, c, []), "UNKNOWN")
        self.assertEqual(verdict(s, c, witness + [dict(token="s3", source_id="direct")]), "FAIL")
        self.assertEqual(report(s, c, witness, events)["lanes"]["1"]["verdict"], "UNKNOWN")
        for incomplete in [controls, [controls[0], done], [dict(p, ok=False) for p in controls] + [done],
                           [dict(p, vpn=True) for p in controls] + [done]]:
            self.assertEqual(verdict(s, incomplete, witness), "UNKNOWN")
        self.assertEqual(verdict([selected[0], selected[-1], done], c, witness), "UNKNOWN")
        self.assertEqual(verdict(s, c, [dict(token="s0", source_id="exit")]), "UNKNOWN")
        events.pop()
        self.assertEqual(verdict(s, c, witness), "UNKNOWN")

    def test_uid_token_collision_is_not_a_leak_verdict(self):
        e = [{"stage": "start", "host_ms": 0}, {"stage": "wifi_disable", "host_ms": 5000}]
        p = {"lane": 0, "token": "same", "start_ms": 1, "end_ms": 2, "ok": True}
        self.assertEqual(report([p], [p], [], e)["error"], "probe identifiers overlap")

    def test_observed_leak_wins_even_with_incomplete_series(self):
        initial = dict(lane=0, token="s", start_ms=1000, end_ms=1010, ok=True, vpn=True)
        late = dict(initial, token="late", start_ms=4000, end_ms=4100, ok=False)
        control = dict(initial, token="c", vpn=False)
        witness = [{"token": "late", "source_id": "direct"}, {"token": "c", "source_id": "direct"}]
        result = report([initial, late], [control], witness, [])
        self.assertEqual(result["lanes"]["0"]["verdict"], "FAIL")

    def test_no_dns_samples_is_not_a_negative_dns_result(self):
        events = [{"stage": "start", "host_ms": 0}, {"stage": "wifi_disable", "host_ms": 2000}]
        p = dict(lane=0, token="s", start_ms=1000, end_ms=1010, ok=True)
        done = {"event": "finished"}
        witness = [{"token": "s", "source_id": "exit"}, {"token": "c", "source_id": "direct"}]
        result = report([p, done], [dict(p, lane=4, token="c"), done], witness, events)
        self.assertEqual(result["lanes"]["4"]["verdict"], "UNKNOWN")
