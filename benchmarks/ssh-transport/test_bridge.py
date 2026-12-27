"""Check that the impairment bridge preserves bytes and exposes upstream RST."""
import json
from pathlib import Path
import tempfile
import socket
import struct
import threading
import time
import unittest
from matrix import Link
import synchronized
from paired import summarize
from udp_report import summarize as summarize_bursts


class BridgeTest(unittest.TestCase):
    def test_round_trip_delay_and_half_close_preserve_bytes(self):
        with socket.socket() as server:
            server.bind(("127.0.0.1", 0)); server.listen()
            def echo():
                peer, _ = server.accept()
                with peer:
                    data = b""
                    while part := peer.recv(4096):
                        data += part
                    peer.sendall(data)
            worker = threading.Thread(target=echo); worker.start()
            link = Link("127.0.0.1", server.getsockname()[1], 50, 5)
            try:
                with socket.create_connection(("127.0.0.1", link.port), timeout=3) as client:
                    started = time.monotonic()
                    payload = bytes(range(256)) * 32
                    client.sendall(payload); client.shutdown(socket.SHUT_WR)
                    received = b""
                    while part := client.recv(4096):
                        received += part
                    self.assertEqual(received, payload)
                    self.assertGreaterEqual(time.monotonic()-started, .09)
                self.assertEqual(link.errors, [])
            finally:
                link.close(); worker.join(3)

    def test_connections_share_the_direction_budget(self):
        # Two sockets must not each receive a full independent rate limit.
        with socket.socket() as server:
            server.settimeout(3)
            server.bind(("127.0.0.1", 0))
            server.listen()
            link = Link("127.0.0.1", server.getsockname()[1], 0, 1)
            try:
                with socket.create_connection(("127.0.0.1", link.port), timeout=3) as a, \
                        socket.create_connection(("127.0.0.1", link.port), timeout=3) as b, \
                        server.accept()[0] as x, server.accept()[0] as y:
                    payload = bytes(32768)
                    start = time.monotonic()
                    for client in (a, b):
                        client.sendall(payload)
                        client.shutdown(socket.SHUT_WR)
                    for peer in (x, y):
                        peer.settimeout(3)
                        received = bytearray()
                        while chunk := peer.recv(8192):
                            received.extend(chunk)
                        self.assertEqual(received, payload)
                    # The last write (up to 8192 B) is billed after it is sent.
                    minimum = (2 * len(payload) - 8192) * 8 / 1e6
                    self.assertGreaterEqual(time.monotonic() - start, minimum - 0.01)
            finally:
                link.close()

    def test_upstream_reset_does_not_leave_a_silent_open_tunnel(self):
        with socket.socket() as server:
            server.bind(("127.0.0.1", 0)); server.listen()
            def reset():
                peer, _ = server.accept()
                peer.recv(1)
                peer.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("hh" if __import__('os').name=='nt' else "ii", 1, 0))
                peer.close()
            worker = threading.Thread(target=reset); worker.start()
            link = Link("127.0.0.1", server.getsockname()[1], 0, 0)
            try:
                with socket.create_connection(("127.0.0.1", link.port), timeout=2) as client:
                    client.sendall(b"x")
                    self.assertEqual(client.recv(1), b"")
                self.assertTrue(link.errors)
            finally:
                link.close(); worker.join(3)


class BurstTest(unittest.TestCase):
    def test_incomplete_or_duplicate_groups_cannot_pass(self):
        with tempfile.TemporaryDirectory() as output:
            path = Path(output) / "attempt.jsonl"
            sample = dict(repeat=0, size=160, group=0, build="base", ns=123, received=32)
            for rows in ([sample], [sample, sample], [dict(sample, received=31)]):
                path.write_text("".join(json.dumps(row) + "\n" for row in rows))
                with self.assertRaises(ValueError):
                    summarize_bursts(path)


class SynchronizedTest(unittest.TestCase):
    def test_overlap_uses_actual_tcp_times_and_keeps_udp_loss(self):
        rows = [dict(event="load", region="left", i=0,
                     loads=[dict(bytes=524288, seconds=1, end_ms=1500),
                            dict(bytes=524288, seconds=.5, end_ms=1600)]),
                dict(event="voice", region="left", sent=4, received=3, packets=[
                    dict(sent_ms=t, rtt_ms=r) for t, r in [(0, 5), (500, None), (1550, 60), (1700, 10)]
                ]), dict(event="closed")]
        result = synchronized.summarize(rows, "left")
        self.assertAlmostEqual(result["tcp_mbps"], 8388.608 / 1100)
        self.assertEqual(result["p95_loaded_ms"], 60)
        self.assertEqual(result["p95_outside_ms"], 10)
        self.assertEqual(result["sent"] - result["received"], 1)
        for broken in (rows[:-1], [rows[0], *rows], [dict(event="failed"), *rows]):
            with self.assertRaises(ValueError):
                synchronized.summarize(broken, "left")
        rows[0]["loads"][0]["bytes"] -= 1
        with self.assertRaisesRegex(ValueError, "Incomplete TCP"):
            synchronized.summarize(rows, "left")

    def test_refuse_shared_listener_before_traffic(self):
        with self.assertRaises(ValueError):
            synchronized.run(dict(left=(1, 2, 3), right=(1, 4, 5)), 50, None)


class PairTest(unittest.TestCase):
    def test_requires_matching_workloads_and_separate_traffic(self):
        with tempfile.TemporaryDirectory() as output:
            folder = Path(output)
            ssh = dict(tuning=dict(tcp_interactive_bytes=65536, channel_buffer_messages=32,
                                   channel_receive_window_bytes=2097152))
            row = dict(voice=dict(sent=500), route="direct", scenario="mobile", queue=32, tcp_streams=2,
                       tcp_budget_kib=64, voice_lead_seconds=0, per_direction_mbps=5,
                       added_one_way_delay_ms=50, window_bytes=2097152, cipher="auto",
                       repetition=0, bridge_errors=[], dual=False, tcp_mbps=4,
                       samples=[dict(ssh=ssh, priority_bytes=None)],
                       voice_during_tcp=dict(sent=20, received=19, p95_all_received_ms=150))
            (folder / "single.json").write_text(json.dumps(row))
            with self.assertRaises(ValueError):
                summarize(folder)
            row.update(dual=True, tcp_mbps=5, samples=[dict(ssh=ssh, priority_bytes=[0, 0])])
            dual = folder / "dual.json"
            dual.write_text(json.dumps(row))
            with self.assertRaises(ValueError):
                summarize(folder)
            row.update(samples=[dict(ssh=ssh, priority_bytes=[3040, 3200])], queue=8)
            dual.write_text(json.dumps(row))
            with self.assertRaises(ValueError):
                summarize(folder)
            row.update(queue=32)
            dual.write_text(json.dumps(row))
            report = summarize(folder)
            self.assertEqual(report["pairs"][0]["dual"]["missing"], 1)
            self.assertEqual(report["tcp_mbps"]["paired_change_pct"], 25)
            row.update(dual=False, tcp_budget_kib=96, samples=[dict(ssh=ssh, priority_bytes=None)])
            dual.write_text(json.dumps(row))
            with self.assertRaisesRegex(ValueError, "runtime tuning"):
                summarize(folder, budgets=True)
            ssh["tuning"]["tcp_interactive_bytes"] = 98304
            dual.write_text(json.dumps(row))
            report = summarize(folder, budgets=True)
            self.assertAlmostEqual(report["tcp_mbps"]["paired_change_pct"], -20)
            dual.write_text(json.dumps(dict(row, samples=[])))
            with self.assertRaisesRegex(ValueError, "Missing runtime samples"):
                summarize(folder, budgets=True)


if __name__ == "__main__":
    unittest.main()
