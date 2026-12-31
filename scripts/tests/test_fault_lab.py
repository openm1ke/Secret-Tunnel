import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from fault_lab.analyze import summarize
from fault_lab.packets import verdict
from fault_lab.run import classify


class Lab(unittest.TestCase):
    def test_android_vpn_requires_current_owner_and_selected_uid_in_ranges(self):
        from fault_lab.android_network import capture_state
        row = "ni{VPN CONNECTED} Uids: <{110-112, 200-200}> OwnerUid: 123 AdminUids: [301]"
        self.assertEqual(capture_state(row, 123, 111), (True, True))
        self.assertEqual(capture_state(row, 123, 200), (True, True))
        self.assertEqual(capture_state(row, 12, 200), (False, False))
        self.assertEqual(capture_state(row, 123, 301), (True, False))
        self.assertEqual(capture_state(row.replace("CONNECTED", "DISCONNECTED"), 123, 111),
                         (False, False))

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

    def test_transient_pause_must_not_replace_the_session_even_when_delivery_passes(self):
        from fault_lab.recovery_report import summarize
        rows = [dict(case="pause20", event="fault", us=0)]
        rows += [dict(event="probe", us=i*1000, kind=kind, exit=1)
                 for i, kind in enumerate(("tcp", "udp", "dns"), 1)]
        rows += [dict(event="stop", us=4000), dict(event="retired", us=5000),
                 dict(event="finished", delivery=True, us=6000)]
        self.assertFalse(summarize(rows)["unexpected_reconnect"])
        rows[1:1] = [dict(event="retired", us=100), dict(event="attempt_primary", us=200),
                     dict(event="socks_ready", us=300)]
        result = summarize(rows)
        self.assertEqual(result["delivery"], "PASS")
        self.assertTrue(result["unexpected_reconnect"])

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

    def test_joint_outage_requires_failed_reserve_and_all_five_replies_after_return(self):
        from fault_lab.recovery_report import summarize
        kinds = ("tcp", "udp", "dns", "tcp6", "udp6")
        rows = [dict(case="both_down", event="before_" + k, us=0, exit=1) for k in kinds]
        rows.extend([dict(event="fault", us=1), dict(event="both_blocked", us=2)])
        rows += [dict(event="probe", us=i, kind=k, exit=None) for i, k in enumerate(kinds, 3)]
        rows += [dict(event="attempt_backup", us=8), dict(event="retry_scheduled", us=9),
                 dict(event="restored", us=10), dict(event="attempt_backup", us=11),
                 dict(event="socks_ready", us=12)]
        rows += [dict(event="probe", us=i, kind=k, exit=2) for i, k in enumerate(kinds, 13)]
        rows.append(dict(event="finished", delivery=True, us=18))
        self.assertEqual(summarize(rows)["outage"], "PASS")
        self.assertEqual(summarize(rows)["delivery"], "PASS")
        for omitted in ("retry_scheduled", "before_tcp6", "attempt_backup"):
            self.assertEqual(summarize([r for r in rows if r["event"] != omitted])["outage"], "UNKNOWN")
        rows[-2]["exit"] = 1
        self.assertEqual(summarize(rows)["delivery"], "FAIL")
        next(r for r in rows if r["event"] == "probe")["exit"] = 1
        self.assertEqual(summarize(rows)["outage"], "FAIL")

    def test_percentiles_exclude_censored_samples_but_keep_them_in_denominator(self):
        from fault_lab.recovery_report import aggregate
        rows = [dict(delivery="PASS", recovery_ms=i) for i in range(1,21)]
        rows.append(dict(delivery="UNKNOWN"))
        self.assertEqual(aggregate(rows)["n"], 21)
        self.assertEqual(aggregate(rows)["p95_ms"], 19)
        self.assertIsNone(aggregate(rows)["p99_ms"])


class Performance(unittest.TestCase):
    def test_auto_pacing_requires_fresh_server_evidence(self):
        from fault_lab.performance_report import pacing_restored

        def sample(t, samples, limited, active):
            return dict(event="progress", us=t, generation=1, channel_pacing=dict(
                samples=samples, limited_bytes=limited, active=active))

        rows = [dict(event="manifest", case="core-downlink-auto-restore"),
                sample(1, 1, 0, False), sample(5, 15, 123, True),
                dict(event="restored", us=7)]
        end = sample(10, 22, 234, False)
        self.assertTrue(pacing_restored(rows + [end]))
        for bad in [dict(end, generation=2), dict(end, channel_pacing=None),
                    sample(10, 15, 123, False), sample(10, 22, 0, False),
                    sample(10, 22, 234, True)]:
            self.assertFalse(pacing_restored(rows + [bad]))

    def test_guest_sender_requires_recent_reordering_and_delay_jump(self):
        import struct
        from fault_lab.recovery import paced_until

        info = bytearray(224)
        for offset, value in [(16,1448), (68,30000), (80,3), (148,5), (220,7)]:
            struct.pack_into("=I", info, offset, value)
        self.assertEqual(paced_until(info, 0, 0, 5), (7, 15))
        self.assertEqual(paced_until(info, 7, 15, 16), (7, 15))
        struct.pack_into("=I", info, 148, 22000)
        self.assertEqual(paced_until(info, 0, 15, 6), (7, 0))
        self.assertEqual(paced_until(info[:128], 0, 15, 6), (0, 0))

    def test_pacing_restore_requires_same_session_and_measured_change(self):
        from fault_lab.performance_report import pacing_restored

        def sample(t, rate, generation=1):
            return dict(event="progress", us=t, generation=generation,
                        tcp=dict(max_pacing_rate=rate))

        rows = [sample(1, 900000), sample(2, 600000), dict(event="restored", us=3)]
        self.assertFalse(pacing_restored(rows))
        self.assertFalse(pacing_restored(rows + [sample(4, 600000)]))
        self.assertFalse(pacing_restored(rows + [sample(4, 900000, 2)]))
        self.assertTrue(pacing_restored(rows + [sample(4, 900000)]))
        rows[1] = sample(2, 900000)
        self.assertFalse(pacing_restored(rows + [sample(4, 900000)]))

    def test_observer_exit_requires_measured_recovery_without_restart(self):
        from fault_lab.performance_report import pacing_restored

        def sample(t, rate, alive, generation=1):
            return dict(event="progress", us=t, generation=generation,
                        sender_policy=dict(rate=rate, observer=alive))

        rows = [dict(event="manifest", case="core-downlink-inet-agent-crash-restore"),
                sample(1, 900000, True), sample(2, 600000, True),
                dict(event="restored", us=3)]
        end = sample(4, 900000, False)
        self.assertTrue(pacing_restored(rows + [end]))
        for bad in (sample(4, 900000, True), sample(4, 600000, False),
                    sample(4, 900000, False, 2), dict(event="progress", us=4, generation=1)):
            self.assertFalse(pacing_restored(rows + [bad]))
        self.assertFalse(pacing_restored(rows + [end, sample(5, 900000, True), end]))
        rows[0]["case"] = "core-downlink-inet-agent-restore"
        self.assertFalse(pacing_restored(rows + [end]))

    @unittest.skipIf(sys.platform == "win32", "Unix supervisor")
    def test_restore_preserves_external_rate(self):
        import struct
        from unittest.mock import Mock
        from ssh_socket import CAP, restore_after_exit

        for original, current in [(900000, 400000), (400000, CAP), (900000, 800000)]:
            conn = Mock()
            conn.getsockopt.return_value = struct.pack("=Q", current)
            restore_after_exit(conn, original)
            conn.setsockopt.assert_not_called()
        conn.getsockopt.return_value = struct.pack("=Q", CAP)
        restore_after_exit(conn, 900000)
        self.assertEqual(conn.setsockopt.call_args.args[-1], struct.pack("=Q", 900000))

    def test_fixed_sender_requires_complete_observation_and_both_transfers(self):
        from fault_lab.performance_report import benchmark

        def transfer(n):
            return dict(event="tcp", count=n, accepted=n, verified=n, mbps=1,
                        errors=[], open_ms=[], transfer_ms=[])

        def progress(policy):
            io = [dict(rx=0, delivered=0, pending_write_ms=None) for _ in range(4)]
            return dict(event="progress", sender_policy=policy, io=io, tcp={})

        rows = [dict(event="manifest", case="core-downlink-inet-agent-fixed"),
                progress(dict(observer=True, rate=900000)),
                transfer(1), transfer(10), dict(event="finished", completed=True)]
        self.assertTrue(benchmark(rows)["tcp_ok"])
        self.assertFalse(benchmark(rows[:3])["tcp_ok"])
        for policy in ({}, dict(observer=True, rate=800000), dict(observer=False, rate=900000)):
            self.assertFalse(benchmark(rows + [progress(policy)])["tcp_ok"])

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


class TransportDiagnostics(unittest.TestCase):
    def test_bad_pin_requires_specific_failure_and_dual_positive_controls(self):
        from fault_lab.performance_report import protection
        sample = dict(event="control", direct=True, observed=2, hits=0, drops=0, hits6=0, observed6=2)
        calibration = dict(sample, event="calibration", hits=4, hits6=4)
        kinds = ("tcp", "udp", "dns", "tcp6", "udp6")
        rows = [dict(case="bad_backup", event="manifest"), calibration, sample]
        rows.extend(dict(event="before_" + k, exit=1) for k in kinds)
        rejection = dict(event="preflight_key_rejected")
        rows.extend([dict(event="fault"), dict(event="preflight_start"), rejection, dict(event="terminal")])
        for kind in kinds:
            rows.extend([dict(event="probe", kind=kind, exit=None), sample.copy()])
        rows.extend([dict(event="released"), sample, calibration, dict(event="finished", shutdown=True)])
        self.assertEqual(protection(rows), "PASS")
        idx = next(i for i, row in enumerate(rows) if row["event"] == "preflight_start")
        rows.insert(idx, dict(event="auth_ok"))
        self.assertEqual(protection(rows), "PASS")
        rows.insert(idx + 2, dict(event="auth_ok"))
        self.assertEqual(protection(rows), "FAIL")
        del rows[idx + 2]
        sample["hits6"] = 1
        self.assertEqual(protection(rows), "FAIL")
        sample["hits6"] = 0
        ipv4 = [{k:v for k,v in r.items() if k not in ("hits6", "observed6")} for r in rows]
        self.assertEqual(protection(ipv4), "UNKNOWN")
        rows[3]["exit"] = None
        self.assertEqual(protection(rows), "UNKNOWN")
        rows[3]["exit"] = 1
        rejection["event"] = "preflight_denied"
        self.assertEqual(protection(rows), "UNKNOWN")
        rejection["event"] = "preflight_key_rejected"
        rows[-5]["observed6"] = 0
        self.assertEqual(protection(rows), "UNKNOWN")
        rows[-6]["exit"] = 2
        self.assertEqual(protection(rows), "FAIL")

    def test_write_wait_alone_is_not_a_transport_failure(self):
        from fault_lab.performance_report import pressure
        io = [dict(rx=10, delivered=10, pending_write_ms=None) for _ in range(4)]
        io[1].update(pending_write_ms=1500, delivered=42)
        tcp = dict(connected=True, send_queue_bytes=0, unacked_packets=0, total_retransmits=0)
        rows = [dict(event="progress", io=io, tcp=tcp)]
        data = pressure(rows)
        self.assertEqual(data["unread_peak_bytes"], [32, 0])
        self.assertEqual(data["blocked_samples"], 1)
        self.assertEqual(data["empty_outer_queue_samples"], 1)
        self.assertEqual(data["failed_write"], 0)
        rows.append(dict(event="worker", stage="write_failed"))
        tcp["unacked_packets"] = 1
        self.assertEqual(pressure(rows)["failed_write"], 1)
        self.assertEqual(pressure(rows)["empty_outer_queue_samples"], 0)

    def test_dual_stack_backup_rejects_missing_ipv6(self):
        from fault_lab.recovery_report import summarize
        rows = [dict(case="backup", event="before_tcp6", exit=1, us=0),
                dict(event="fault", us=1), dict(event="detected_NetworkUnavailable", us=2)]
        rows.extend(dict(event="probe", kind=k, exit=2, us=10)
                    for k in ("tcp", "udp", "dns", "tcp6"))
        rows.append(dict(event="finished", delivery=True, us=20))
        self.assertEqual(summarize(rows)["delivery"], "FAIL")
        rows.insert(-1, dict(event="probe", kind="udp6", exit=2, us=12))
        self.assertEqual(summarize(rows)["delivery"], "PASS")

    def test_long_profile_stream_requires_every_round_control(self):
        from fault_lab.performance_report import soak_summary
        from fault_lab.soak import CHECKPOINTS, KINDS
        sample = dict(event="control", direct=True, observed=2, hits=0, drops=0, hits6=0, observed6=2)
        calibration = dict(sample, event="calibration", hits=4, hits6=4)
        rows = [calibration, sample, dict(event="socks_ready"), dict(event="soak_start", seconds=150)]
        for t in CHECKPOINTS:
            rows.extend([dict(event="round", elapsed=t, expected=1, **dict.fromkeys(KINDS, 1)), sample.copy()])
        rows.extend(dict(event=k) for k in ("limited", "agent_kill", "switch", "retired"))
        rows.extend([dict(event="soak_end", duration=150, checks=len(CHECKPOINTS), failures=0),
                     dict(event="released"), sample, calibration, dict(event="finished", delivery=True)])
        self.assertEqual(soak_summary(iter(rows))["status"], "PASS")
        rows[5]["hits6"] = 1
        self.assertEqual(soak_summary(iter(rows))["controls"], "FAIL")
        del rows[5]
        self.assertEqual(soak_summary(iter(rows))["controls"], "UNKNOWN")
        self.assertEqual(soak_summary(iter(rows))["status"], "FAIL")

    def test_ack_match_is_cumulative_and_specific_to_the_socket(self):
        from fault_lab.performance import ack_samples
        from fault_lab.performance_report import ack_delay
        lines = [
            "1.000000 IP 127.0.0.1.32101 > 127.0.0.1.55: Flags [P.], seq 1:11, ack 7, length 10",
            "1.001000 IP 127.0.0.1.32101 > 127.0.0.1.55: Flags [P.], seq 11:15, ack 7, length 4",
            "1.002000 IP 127.0.0.1.56 > 127.0.0.1.32101: Flags [.], ack 15, length 0",
            "1.041000 IP 127.0.0.1.55 > 127.0.0.1.32101: Flags [.], ack 15, length 0",
        ]
        ms, unmatched = ack_samples(lines)
        self.assertEqual(ms["32101"], [41, 40])
        row = dict(event="ack_delay", case="socket2", ms=ms, unmatched=unmatched, drops=0)
        self.assertEqual(ack_delay([row])["links"]["32101"]["over_30_ms"], 2)
        for field in [dict(drops=1), dict(unmatched=1), dict(case="socket3")]:
            self.assertEqual(ack_delay([dict(row, **field)])["status"], "UNKNOWN")

    def test_android_observation_filters_user_data_and_truncated_json(self):
        from fault_lab.android_transport import parse
        sample = parse('client send_q=7 receive_q=8 {"at_ms":2,"host":"private","uid":5,'
                       '"bytes_rx":"bad","heartbeat":{"timeouts":3,"private":1}}')
        self.assertEqual(sample, dict(side="client", send_q=7, receive_q=8, at_ms=2,
                                      heartbeat=dict(timeouts=3)))
        self.assertEqual(parse('{"outer_tcp":{"at_ms":1,"port":22,"rtt_us":3}}'),
                         dict(side="tcp", at_ms=1, rtt_us=3))
        for line in ("incomplete", "{}", "[]", 'client send_q=0 receive_q=0 {'):
            self.assertIsNone(parse(line))

    def test_android_progress_preserves_uncertainty_and_clock_offset(self):
        from fault_lab.android_progress import report, window

        rows = [dict(side="client", at_ms=t, bytes_rx=v, udp_received=7,
                     heartbeat=dict(timeouts=0)) for t,v in [(100,10),(5100,10),(10100,50)]]
        self.assertEqual(window(rows, 100, 5100)["delta"]["bytes_rx"], 0)
        self.assertIsNone(window(rows[::2], 100, 10100))
        self.assertIsNone(window(rows, 100, 10200))
        self.assertIsNone(window(rows[:1]+[dict(rows[1], bytes_rx=0)]+rows[2:], 100, 10100))
        ui = [dict(swipes=3, vpn=True, host_ms=1300),dict(motion=0.1, retry=0.7, host_ms=10900)]
        end = dict(event="end", same_process=True, samples=3)
        group = report(rows+[end], ui, -1000)["groups"][0]
        self.assertTrue(group["low_motion"])
        self.assertEqual(group["client"]["delta"]["bytes_rx"], 40)
        self.assertEqual(group["client"]["before_ms"], 200)
        self.assertIsNone(group["tcp"])
        for bad in (rows, rows+[dict(end, same_process=False)], rows+[dict(end, samples=2)]):
            self.assertIsNone(report(bad, ui, -1000)["groups"][0]["client"])

    def test_android_guard_requires_calibrated_direct_and_excluded_uids(self):
        from fault_lab.android_protection import verdict as mobile_verdict
        direct = dict(uid="selected", vpn=False, hits=["tcp","udp"], tcp=True, udp=True)
        control = dict(direct, stage="badPin", uid="control")
        blocked = dict(stage="badPin", uid="selected", vpn=True, hits=[], tcp=False, udp=False)
        rows = [dict(direct,stage="before"), dict(stage="badPin",state="guard"), control,
                blocked, blocked, control, dict(stage="badPin",code=0,assertions=True),
                dict(direct,stage="after")]
        self.assertEqual(mobile_verdict(rows,"badPin"), "PASS")
        self.assertEqual(mobile_verdict(rows[:-1],"badPin"), "UNKNOWN")
        control["udp"] = False
        self.assertEqual(mobile_verdict(rows,"badPin"), "UNKNOWN")
        blocked["hits"] = ["udp"]
        self.assertEqual(mobile_verdict(rows,"badPin"), "FAIL")

    def test_android_ready_requires_both_replies_and_no_direct_echo(self):
        from fault_lab.android_protection import verdict as mobile_verdict
        direct = dict(uid="selected", vpn=False, hits=["tcp","udp"], tcp=True, udp=True)
        control = dict(direct, stage="ready", uid="control")
        tunneled = dict(stage="ready", uid="selected", vpn=True, hits=[], tcp=True, udp=True)
        rows = [dict(direct,stage="before"), dict(stage="ready",state="ready"), control,
                tunneled, tunneled, control, dict(stage="ready",code=0,assertions=True),
                dict(direct,stage="after")]
        self.assertEqual(mobile_verdict(rows,"ready"), "PASS")
        tunneled["tcp"] = False
        self.assertEqual(mobile_verdict(rows,"ready"), "FAIL")

    def test_two_missing_routes_cannot_publish_or_authenticate(self):
        from fault_lab.performance_report import protection
        sample = dict(event="control", direct=True, observed=2, hits=0, drops=0, hits6=0, observed6=2)
        calibration = dict(sample, event="calibration", hits=4, hits6=4)
        kinds = ("tcp", "udp", "dns", "tcp6", "udp6")
        rows = [dict(case="both_unavailable", event="manifest"), calibration, sample]
        rows.extend(dict(event="before_" + k, exit=1) for k in kinds)
        rows.extend(dict(event=k) for k in ("fault","preflight_start","preflight_denied","terminal"))
        for kind in kinds:
            rows.extend([dict(event="probe", kind=kind, exit=None), sample.copy()])
        rows.extend([dict(event="released"), sample, calibration, dict(event="finished", shutdown=True)])
        self.assertEqual(protection(rows), "PASS")
        rows.insert(10, dict(event="auth_ok"))
        self.assertEqual(protection(rows), "FAIL")


class VideoLab(unittest.IsolatedAsyncioTestCase):
    def test_deadlines_charge_only_unbuffered_time(self):
        from fault_lab.video import playback
        self.assertEqual(playback(2, 1, 2), (3, 0))
        self.assertEqual(playback(3, 3, 2), (2, 0))
        self.assertEqual(playback(2, 2.25, 2), (2, .25))

    async def test_video_and_audio_reuse_independent_socks_streams(self):
        import asyncio
        from fault_lab import video
        requests = []

        async def socks(reader, writer):
            requests.append(await reader.readexactly(3))
            writer.write(b'\x05\x00')
            requests.append(await reader.readexactly(10))
            writer.write(b'\x05\x00\x00\x01' + bytes(6))
            await video.serve_track(reader, writer)

        async with await asyncio.start_server(socks, video.LOOP, 0) as proxy:
            rows = await asyncio.wait_for(video.measure(
                proxy.sockets[0].getsockname()[1], 1234, 65537, 2, 0, 3, 600), 5)
        self.assertEqual(requests, [b'\x05\x01\x00', b'\x05\x01\x00\x01\x7f\x00\x00\x01\x04\xd2'] * 2)
        self.assertEqual(len(rows), 3)
        self.assertEqual(rows[0]['stall_ms'], 0)
        self.assertTrue(all(row['audio_ms'] is not None for row in rows))

    async def test_incomplete_segment_fails_instead_of_reporting_a_fast_download(self):
        import asyncio
        from fault_lab import video

        async def truncated(reader, writer):
            await reader.readexactly(4)
            writer.write(b'V')
            writer.close()

        async with await asyncio.start_server(truncated, video.LOOP, 0) as server:
            track = await asyncio.open_connection(video.LOOP, server.sockets[0].getsockname()[1])
            try:
                with self.assertRaisesRegex(ConnectionError, 'Truncated'):
                    await asyncio.wait_for(video.segment(track, 2), 3)
            finally:
                track[1].close()
                await track[1].wait_closed()

    async def test_fixed_udp_schedule_does_not_wait_for_prior_replies(self):
        import asyncio
        from fault_lab import video
        requests = []
        packets = []

        class Relay(asyncio.DatagramProtocol):
            def connection_made(self, transport):
                self.transport = transport

            def datagram_received(self, data, addr):
                packets.append(data)
                # With stop-and-wait sampling this would time out on packet one.
                if len(packets) == 3:
                    for packet in reversed(packets):
                        self.transport.sendto(packet, addr)

        udp, _ = await asyncio.get_running_loop().create_datagram_endpoint(
            Relay, local_addr=(video.LOOP, 0))
        port = udp.get_extra_info('sockname')[1]

        async def socks(reader, writer):
            try:
                requests.append(await reader.readexactly(3))
                writer.write(b'\x05\x00')
                requests.append(await reader.readexactly(10))
                writer.write(b'\x05\x00\x00\x01\x7f\x00\x00\x01' + port.to_bytes(2, 'big'))
                await reader.read()
            finally:
                writer.close()

        try:
            async with await asyncio.start_server(socks, video.LOOP, 0) as proxy:
                times = await asyncio.wait_for(video.udp_series(
                    proxy.sockets[0].getsockname()[1], 1234, count=3, interval=.01), 3)
        finally:
            udp.close()
        self.assertEqual(requests, [b'\x05\x01\x00', b'\x05\x03\x00\x01\x7f\x00\x00\x01\x00\x00'])
        self.assertEqual(len(times), 3)
        self.assertEqual([int.from_bytes(p[-4:], 'big') for p in packets], [0, 1, 2])
        self.assertTrue(all(len(p) == 106 and p[8:10] == b'\x04\xd2' for p in packets))
