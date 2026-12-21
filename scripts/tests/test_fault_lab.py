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

    def test_control_calibration_and_drops(self):
        from fault_lab.recovery_report import control
        sample = dict(event="control", direct=True, observed=2, hits=0, drops=0)
        calibration = dict(sample, event="calibration", hits=4)
        rows = [calibration, sample, dict(event="fault"), dict(event="probe"),
                sample.copy(), dict(event="released"), sample, calibration]
        self.assertEqual(control(rows), "PASS")
        self.assertEqual(control(rows[:-1]), "UNKNOWN")
        rows[4]["drops"] = 1
        self.assertEqual(control(rows), "UNKNOWN")
        rows[4]["hits"] = 1
        self.assertEqual(control(rows), "FAIL")

    def test_backup_requires_all_three_responses_from_second_exit(self):
        from fault_lab.recovery_report import summarize
        rows = [dict(case="backup", event="fault", us=0),
                dict(event="detected_NetworkUnavailable", us=10),
                dict(event="socks_ready", us=30)]
        rows += [dict(event="probe", us=i*1000, kind=kind, exit=2)
                 for i, kind in enumerate(("tcp", "udp", "dns"), 1)]
        rows.append(dict(event="finished", delivery=True, us=4000))
        self.assertEqual(summarize(rows)["recovery_ms"], 3)
        rows[5]["exit"] = 1
        self.assertEqual(summarize(rows)["delivery"], "FAIL")

    def test_percentiles_exclude_censored_samples_but_keep_them_in_denominator(self):
        from fault_lab.recovery_report import aggregate
        rows = [dict(delivery="PASS", recovery_ms=i) for i in range(1,21)]
        rows.append(dict(delivery="UNKNOWN"))
        self.assertEqual(aggregate(rows)["n"], 21)
        self.assertEqual(aggregate(rows)["p95_ms"], 19)
        self.assertIsNone(aggregate(rows)["p99_ms"])
