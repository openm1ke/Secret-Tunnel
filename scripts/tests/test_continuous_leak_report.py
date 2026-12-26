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

    def test_ipv6_dns_needs_direct_observation_on_every_physical_network(self):
        events = [dict(stage=name, device_ms=t, host_ms=t+1500) for name, t in
                  (("start", 0), ("wifi_disable", 1000), ("wifi_enable", 2000), ("end", 3000))]
        selected, control, witness = [], [], []
        for n in range(7):
            probe = dict(lane=6, start_ms=n * 500, end_ms=n * 500 + 50, ok=True)
            selected.append(dict(probe, token=f"s{n}", vpn=True))
            control.append(dict(probe, token=f"c{n}", vpn=False, path="wifi"))
            witness.extend([dict(token=f"s{n}", source_id="exit"), dict(token=f"c{n}", source_id="direct", family=6)])
        selected.append(dict(event="finished"))
        control.append(dict(event="finished"))
        def lanes():
            return report(selected, control, witness, events)["lanes"]
        self.assertEqual(lanes()["6"]["verdict"], "UNKNOWN")
        control[2]["path"] = control[3]["path"] = "cellular"
        self.assertEqual(lanes()["6"]["verdict"], "NO_DIRECT_OBSERVED")
        self.assertEqual(lanes()["7"]["verdict"], "UNKNOWN")
        for row in witness:
            row["family"] = 4
        self.assertEqual(lanes()["6"]["verdict"], "UNKNOWN")
        control[2]["path"] = "wifi"
        witness.append(dict(token="s3", source_id="direct"))
        self.assertEqual(lanes()["6"]["verdict"], "FAIL")

    def test_unattributed_source_and_inconsistent_witness_cannot_clear_a_lane(self):
        events = [dict(stage=name, device_ms=t) for name, t in
                  (("start", 0), ("wifi_disable", 1200), ("end", 3000))]
        selected, control, witness = [], [], []
        for n in range(7):
            probe = dict(lane=0, start_ms=n * 500, end_ms=n * 500 + 50, ok=True)
            selected.append(dict(probe, token=f"s{n}", vpn=True))
            control.append(dict(probe, token=f"c{n}", vpn=False,
                                path="wifi" if n < 3 else "cellular"))
            for uid, source in (("s", "exit"), ("c", "direct")):
                witness.append(dict(token=f"{uid}{n}", family=4, protocol="echo",
                                    transport="tcp", source_id=source))

        def verdict(rows):
            done = dict(event="finished")
            return report(selected + [done], control + [done], rows, events)["lanes"]["0"]["verdict"]

        self.assertEqual(verdict(witness), "NO_DIRECT_OBSERVED")
        self.assertEqual(verdict([r for r in witness if r["token"] != "s5"]), "UNKNOWN")
        self.assertEqual(verdict([dict(r, transport="udp") for r in witness]), "UNKNOWN")
        witness.append(dict(witness[-2], source_id="unclassified"))
        self.assertEqual(verdict(witness), "UNKNOWN")
        selected[-1]["ok"] = False
        witness.append(dict(witness[-2], token="s6", source_id="direct"))
        self.assertEqual(verdict(witness), "FAIL")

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
