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


class Performance(unittest.TestCase):
    def test_statistics_and_tail_threshold(self):
        from fault_lab.performance_report import stats
        self.assertEqual(stats([None]), {"n": 0})
        self.assertNotIn("p99", stats(range(99)))
        self.assertEqual(stats(range(1,101))["p99"],99)
        self.assertEqual(stats([1,4])["p50"],2.5)
        self.assertEqual(stats([0,2,4])["sd"],2)

    def test_ipv6_control_must_be_continuous(self):
        from fault_lab.recovery_report import control
        sample = dict(event="control",direct=True,observed=2,hits=0,drops=0,hits6=0,observed6=2)
        calibration = dict(sample,event="calibration",hits=4,hits6=4)
        rows=[calibration,sample,dict(event="soak_start"),dict(event="round"),sample.copy(),
              dict(event="released"),sample,calibration]
        self.assertEqual(control(rows),"PASS")
        rows[4]["observed6"]=0
        self.assertEqual(control(rows),"UNKNOWN")
        rows[4]["hits6"]=1
        self.assertEqual(control(rows),"FAIL")

    def test_timeout_is_not_zero_cost_success(self):
        from fault_lab.performance_report import benchmark
        rows=[dict(case="core1",event="manifest"),
              dict(event="repeat",count=1,accepted=1,verified=0,mbps=0),
              dict(event="capture",packets=1,before=True,after=True,drops=0),
              dict(event="finished",completed=True)]
        out=benchmark(rows)
        self.assertFalse(out["tcp_ok"])
        self.assertEqual(out["repeated"]["success"]["rate"],0)
        self.assertEqual(out["repeated"]["mbps"]["n"],0)
        self.assertEqual(out["capture"],"UNKNOWN")
        rows[2]["packets"]=3
        self.assertEqual(benchmark(rows)["capture"],"FAIL")

    def test_admission_not_delivery(self):
        from fault_lab.performance_report import tcp_ok
        row=dict(count=100,accepted=64,verified=64)
        self.assertTrue(tcp_ok("limit",row))
        self.assertFalse(tcp_ok("core1",row))
        row["verified"]=63
        self.assertFalse(tcp_ok("limit",row))

    def test_partial_soak_is_incomplete(self):
        from fault_lab.performance_report import soak_summary
        rows=[dict(event="soak_start",seconds=1800)]
        self.assertEqual(soak_summary(rows)["status"],"INCOMPLETE")

    def test_phase_intervals_exclude_cleanup_from_detection(self):
        from fault_lab.recovery_report import summarize
        rows=[dict(case="long",event="fault",us=0)]
        for t,event in enumerate(("watchdog","retired","detected_timeout","retry_scheduled","attempt_primary",
                                  "restored","stmux_ready","socks_ready"),1):
            rows.append(dict(event=event,us=t*1000))
        rows += [dict(event="probe",kind=k,us=t*1000,exit=1) for t,k in enumerate(("tcp","udp","dns"),9)]
        rows.append(dict(event="finished",delivery=True,us=12000))
        result=summarize(rows)
        for key,value in dict(alarm_ms=1,schedule_ms=3,wait_ms=1,transport_ms=2,data_ms=3,
                              after_return_ms=5,recovery_ms=11).items():
            self.assertEqual(result[key],value)

    def test_interrupted_series_keeps_unknown_retry_count(self):
        import json
        from fault_lab.performance_report import recover, recovery_summary
        sample = recover([dict(case="healthy", event="manifest")])
        result = recovery_summary([sample, dict(sample, retries=0)])
        self.assertEqual(result["retries"], {"unknown": 1, "0": 1})
        self.assertIsNone(result["false_positive_rate"])
        json.dumps(result, sort_keys=True)
