"""The benchmark must reject incomplete pairs and unusable controls."""
import unittest

from congestion import summarize


def run(group, cc, socket):
    captured = dict(capture=[True, True], passed=True, vpn=True)
    tag = dict(group=group, cc=cc)
    trace = dict(id=socket, cc=cc, notsent=0)
    counts = dict(received=42, sent=43, p50_ms=90, p95_ms=180)
    return [
        dict(event="start", **tag),
        dict(event="captured", **captured),
        dict(event="dns", system_resolved=True, tcp=counts, udp=counts, **captured),
        dict(event="workload", expected_egress=True, benchmark_passed=True, tcp_complete=4,
             tcp_bytes=16 * 1024**2, tcp_seconds=8, udp_idle=counts, udp_bulk=counts, **captured),
        dict(event="tcp", rows=[dict(event="start", **trace), dict(event="sample", **trace),
                                dict(event="end", code=1, reordered=0, retrans_bytes=60, **trace)], **tag),
    ]


class CongestionTest(unittest.TestCase):
    def setUp(self):
        self.rows = run(0, "cubic", 1) + run(0, "bbr", 2)

    def test_reverse_order_and_preserve_missing_probes(self):
        self.rows.extend(run(1, "bbr", 3) + run(1, "cubic", 4))
        result = summarize(self.rows, "android")["medians_and_totals"]["bbr"]
        self.assertEqual((result["loaded_received"], result["loaded_sent"]), (84, 86))
        self.assertEqual(result["retrans_bytes"], 120)

    def test_reject_incomplete_pair_or_failed_attempt(self):
        for rows in [self.rows[:5], self.rows[:-1], self.rows + [{"event": "failed"}]]:
            with self.assertRaises(ValueError):
                summarize(rows, "android")

    def test_reject_socket_change_and_wrong_algorithm(self):
        for key, value in [("id", 1), ("cc", "cubic")]:
            rows = run(0, "bbr", 2)
            rows[-1]["rows"][1][key] = value
            with self.assertRaises(ValueError):
                summarize(self.rows[:5] + rows, "android")

    def test_reject_failed_capture_or_unexpected_exit(self):
        for i, key, value in [(1, "capture", [True, False]), (2, "system_resolved", False),
                              (3, "expected_egress", False), (3, "tcp_complete", 3)]:
            rows = run(0, "bbr", 2)
            rows[i][key] = value
            with self.assertRaises(ValueError):
                summarize(self.rows[:5] + rows, "android")


class WorkloadTest(unittest.TestCase):
    def test_trial_replays_the_same_body_sizes_and_probe_schedule(self):
        from unittest.mock import patch
        from congestion import measure, desktop

        def voice(socks, host, port, seconds, origin, *, packets_per_second, start_at):
            self.assertEqual((socks, host, port), (1080, "127.0.0.1", 3002))
            packets = [dict(sent_ms=1000 * (start_at - origin + i / packets_per_second), rtt_ms=75)
                       for i in range(seconds * packets_per_second)]
            return dict(sent=len(packets), received=len(packets), packets=packets)

        def download(socks, host, port, size):
            self.assertEqual((socks, host, port, size), (1080, "127.0.0.1", 3001, 1048576))
            return dict(bytes=size, seconds=.5, finished_monotonic=next(ends))

        ends = iter([1.8] * 4 + [4.95] * 4)
        events = []
        with patch("matrix.tcp_load", download), patch("matrix.voice", voice), \
                patch("time.sleep"), patch("time.monotonic", return_value=0):
            measure("restart", 1080, 3001, 3002, lambda **r: events.append(r))
        events.append(dict(samples=[dict(tcp_flight=dict(effective_bytes=1048576),
                                         channel_pacing=dict(limited_bytes=0))]))
        report = desktop(events, "restart", "restart")
        self.assertEqual(report["sent"], 168)
        self.assertEqual(report["loaded_p95_ms"], 75)
        self.assertAlmostEqual(report["mbps"], 67.108864)
        with self.assertRaises(ValueError):
            desktop(events, "variant", "startup")


class LiveAgentTest(unittest.TestCase):
    def test_require_the_same_verified_agent_for_each_load(self):
        from congestion import live_agents

        rows = []
        for i, variant in enumerate(("control", "restart")):
            rows.append(dict(event="ready", group=0, variant=variant, jumps=1, agent_verified=True))
            rows.extend(run(0, "cubic", i)[1:-1])
            rows.append(dict(event="verified", same_process=True))
        rows.append(dict(event="done"))
        self.assertEqual(len(live_agents(rows, True)["runs"]), 2)
        for index, key, value in [(0, "jumps", 0), (5, "agent_verified", False),
                                  (5, "variant", "control"), (9, "same_process", False)]:
            invalid = [dict(row) for row in rows]
            invalid[index][key] = value
            with self.assertRaises(ValueError):
                live_agents(invalid, True)
