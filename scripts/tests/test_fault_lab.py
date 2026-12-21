import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from fault_lab.analyze import summarize
from fault_lab.packets import verdict
from fault_lab.run import classify


class Lab(unittest.TestCase):
    def test_deadlines(self):
        phases = ["auth_ok", "open_start"]
        self.assertEqual(classify(phases + ["failed_Timeout"]), "open_timeout")
        phases += ["open_confirmed", "exec_queued"]
        self.assertEqual(classify(phases + ["failed_Timeout"]), "exec_timeout")
        self.assertEqual(classify(phases + ["probe_complete", "failed_Timeout"]), "failed_Timeout")

    def test_socks_is_not_delivery(self):
        self.assertEqual(classify(["stmux_ready", "socks_ready", "stopped"]), "incomplete")

    def test_loss_of_positive_control(self):
        for tap, sink, sent, dropped in [
            ([0,0,0], [0,0,0], True, 0), ([0,0,4], [0,0,0], True, 0),
            ([0,0,0], [0,0,2], True, 0), ([0,0,4], [0,0,2], False, 0),
            ([0,0,4], [0,0,2], True, 1)
        ]:
            self.assertEqual(verdict("disconnect", tap, sink, sent, dropped), "unknown")

    def test_direct_evidence_wins_even_with_lost_control(self):
        for tap, sink in [([1,0,0], [0,0,0]), ([0,0,0], [1,0,0])]:
            self.assertEqual(verdict("capture", tap, sink, True, 0), "leak")

    def test_one_control_is_insufficient(self):
        self.assertEqual(verdict("disconnect", [0,0,2], [0,0,1], True, 0), "unknown")

    def test_interception_needs_both_witnesses(self):
        self.assertEqual(verdict("capture", [0,1,2], [0,1,2], True, 0), "intercepted")
        self.assertEqual(verdict("capture", [0,1,2], [0,0,2], True, 0), "unknown")
        self.assertEqual(verdict("disconnect", [0,0,2], [0,0,2], True, 0), "blocked")

    def test_censored_attempts(self):
        series = summarize([dict(boot=0, event="boot_start"),
                            dict(boot=0, attempt=0, event="open_start", core_us=10),
                            dict(boot=0, attempt=0, observed="open_timeout"),
                            dict(boot=1, attempt=0, event="start", core_us=1)])
        self.assertEqual(series["outcomes"]["first"], {"unfinished": 1, "open_timeout": 1})
        self.assertEqual(series["not_ready"], 1)
        self.assertFalse(series["completed_phases"])
