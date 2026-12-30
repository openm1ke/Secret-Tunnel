//! Bounded end-to-end probes. RTT includes waiting in mux/SSH/TCP queues.
use crate::{diagnostics::unix_millis, wire::Frame, Inner, Kind};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

const ACTIVE_INTERVAL: Duration = Duration::from_secs(5);
const IDLE_INTERVAL: Duration = Duration::from_secs(15);
const RECENT: usize = 64;
const MIN_TIMEOUT_MS: u64 = 60_000;
// The lab has real recoveries without reconnects after 20 s pauses and
// 24 s return-path outages. Leave room for TCP retransmission after return.
const MIN_SILENCE_MS: u64 = 32_000;
const MAX_TICK_GAP: Duration = Duration::from_secs(3);
const MAX_TIMEOUT_MS: u64 = 180_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HeartbeatSnapshot {
    pub active: bool,
    pub probes: u64,
    pub acknowledged: u64,
    pub unexpected_pongs: u64,
    pub timeouts: u64,
    pub last_ack_at_ms: Option<u64>,
    /// Local monotonic ages; remote wall-clock timestamps are not freshness clocks.
    pub last_ack_age_ms: Option<u64>,
    pub last_payload_age_ms: Option<u64>,
    pub last_rtt_ms: Option<u64>,
    pub smoothed_rtt_ms: Option<u64>,
    pub jitter_ms: Option<u64>,
    pub min_rtt_ms: Option<u64>,
    pub p95_rtt_ms: Option<u64>,
    pub recent_samples: usize,
    pub pending_ms: Option<u64>,
    /// Local evidence only. A peer report must never trigger local teardown.
    #[serde(skip)]
    pub flushed_age_ms: Option<u64>,
    pub timeout_ms: u64,
    pub interval_ms: u64,
}

#[derive(Default)]
pub(super) struct Heartbeat {
    active: bool,
    sequence: u64,
    pending: Option<(u64, Instant)>,
    flushed: Option<Instant>,
    silence: Option<Silence>,
    last_probe: Option<Instant>,
    acknowledged: u64,
    unexpected_pongs: u64,
    timeouts: u64,
    last_ack_at_ms: Option<u64>,
    last_ack: Option<Instant>,
    last_us: Option<u64>,
    smoothed_us: Option<u64>,
    jitter_us: u64,
    recent_us: VecDeque<u64>,
    payload_bytes: (u64, u64),
    payload_at: Option<Instant>,
}

struct Silence {
    since: Instant,
    sampled: Instant,
    inbound: u64,
    demand: (u64, u64),
    first_demand: Option<Instant>,
    last_demand: Option<Instant>,
}

pub(super) enum Action {
    Wait,
    Probe(u64),
    Expired,
}

impl Heartbeat {
    pub(super) fn new(initiator: bool) -> Self {
        Self {
            active: initiator,
            ..Default::default()
        }
    }
    pub(super) fn activate(&mut self) {
        self.active = true;
    }
    pub(super) fn payload_progress(&mut self, tx: u64, rx: u64, now: Instant) {
        if self.payload_bytes != (tx, rx) {
            self.payload_bytes = (tx, rx);
            self.payload_at = Some(now);
        }
    }
    fn interval(&self, now: Instant) -> Duration {
        if self
            .payload_at
            .is_some_and(|at| now.duration_since(at) <= IDLE_INTERVAL)
        {
            ACTIVE_INTERVAL
        } else {
            IDLE_INTERVAL
        }
    }
    // Pending probes need the normal stall sampling cadence, even with no flows.
    fn idle_deadline(&self, now: Instant) -> Option<Instant> {
        if self.pending.is_some() || self.interval(now) != IDLE_INTERVAL {
            return None;
        }
        let deadline = self.last_probe? + IDLE_INTERVAL;
        (deadline > now).then_some(deadline)
    }
    #[cfg(test)]
    pub(super) fn expire_for_test(&mut self) {
        if let Some((_, sent)) = &mut self.pending {
            *sent = Instant::now() - Duration::from_secs(181);
        }
    }
    fn rtt_budget_ms(&self) -> u64 {
        // Be conservative on mobile handovers and long chains. Only observed
        // matching acknowledgements may lengthen the deadline.
        self.smoothed_us
            .unwrap_or(0)
            .saturating_add(self.jitter_us.saturating_mul(4))
            .saturating_mul(8)
            .div_ceil(1000)
    }
    fn timeout_ms(&self) -> u64 {
        self.rtt_budget_ms().clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)
    }
    pub(super) fn flushed(&mut self, nonce: u64, now: Instant) {
        if self.pending.is_some_and(|(id, _)| id == nonce) {
            self.flushed = Some(now);
            // The pre-Ping interval is useful only if we actually observed
            // outbound demand. Never count an idle wait or a blocked writer.
            if let Some(window) = self.silence.as_mut() {
                let lead = window
                    .first_demand
                    .filter(|_| now.saturating_duration_since(window.sampled) <= MAX_TICK_GAP)
                    .map(|first| now.saturating_duration_since(first).min(ACTIVE_INTERVAL))
                    .unwrap_or_default();
                if lead.is_zero() {
                    self.silence = None;
                } else {
                    window.since = now - lead;
                    // Require independent application activity after the flush too.
                    window.first_demand = None;
                    window.last_demand = None;
                }
            }
        }
    }

    // Only the initiating client takes this earlier path. A queued probe, an
    // idle connection, local backpressure or a sleeping runtime is not evidence
    // of an unresponsive exit. The ordinary matching-PONG deadline still applies.
    fn stalled(
        &mut self,
        now: Instant,
        inbound: u64,
        demand: (u64, u64),
        busy: bool,
        observe_before_ping: bool,
    ) -> bool {
        let observing =
            observe_before_ping && self.pending.is_none() && self.interval(now) == ACTIVE_INTERVAL;
        if (!observing && self.flushed.is_none()) || self.acknowledged == 0 || busy {
            self.silence = None;
            return false;
        }
        let Some(window) = self.silence.as_mut().filter(|w| {
            w.inbound == inbound && now.saturating_duration_since(w.sampled) <= MAX_TICK_GAP
        }) else {
            self.silence = Some(Silence {
                since: now,
                sampled: now,
                inbound,
                demand,
                first_demand: None,
                last_demand: None,
            });
            return false;
        };
        window.sampled = now;
        if window.demand != demand {
            window.demand = demand;
            window.first_demand.get_or_insert(now);
            window.last_demand = Some(now);
        }
        if self.flushed.is_none() {
            return false;
        }
        let (Some(first), Some(last)) = (window.first_demand, window.last_demand) else {
            return false;
        };
        // Require independent application activity over time, not just a
        // burst of new opens at the end of an otherwise idle interval.
        if last.saturating_duration_since(first) < ACTIVE_INTERVAL
            || now.saturating_duration_since(last) > ACTIVE_INTERVAL
        {
            return false;
        }
        let silent = now.saturating_duration_since(window.since);
        let worst_ms = self
            .recent_us
            .iter()
            .max()
            .copied()
            .unwrap_or(0)
            .div_ceil(1000);
        let budget = self
            .rtt_budget_ms()
            .max(worst_ms.saturating_mul(4))
            .max(MIN_SILENCE_MS);
        silent >= Duration::from_millis(budget)
    }
    pub(super) fn step(&mut self, now: Instant) -> Action {
        if !self.active {
            return Action::Wait;
        }
        if let Some((_, sent)) = self.pending {
            if now.duration_since(sent) >= Duration::from_millis(self.timeout_ms()) {
                self.timeouts += 1;
                return Action::Expired;
            }
            return Action::Wait;
        }
        if self
            .last_probe
            .is_some_and(|last| now.duration_since(last) < self.interval(now))
        {
            return Action::Wait;
        }
        self.sequence += 1;
        self.pending = Some((self.sequence, now));
        self.last_probe = Some(now);
        Action::Probe(self.sequence)
    }
    pub(super) fn acknowledge(&mut self, nonce: u64, now: Instant) {
        let Some((expected, sent)) = self.pending else {
            self.unexpected_pongs += 1;
            return;
        };
        if expected != nonce {
            self.unexpected_pongs += 1;
            return;
        }
        self.pending = None;
        self.flushed = None;
        self.silence = None;
        let us = now.duration_since(sent).as_micros().min(u64::MAX as u128) as u64;
        self.acknowledged += 1;
        self.last_ack_at_ms = Some(unix_millis());
        self.last_ack = Some(now);
        self.last_us = Some(us);
        if let Some(previous) = self.smoothed_us {
            self.jitter_us = (self.jitter_us.saturating_mul(3) + previous.abs_diff(us)) / 4;
            self.smoothed_us = Some((previous.saturating_mul(7) + us) / 8);
        } else {
            self.smoothed_us = Some(us);
            self.jitter_us = us / 2;
        }
        if self.recent_us.len() == RECENT {
            self.recent_us.pop_front();
        }
        self.recent_us.push_back(us);
    }
    pub(super) fn snapshot(&self, now: Instant) -> HeartbeatSnapshot {
        let mut recent: Vec<_> = self.recent_us.iter().copied().collect();
        recent.sort_unstable();
        HeartbeatSnapshot {
            active: self.active,
            probes: self.sequence,
            acknowledged: self.acknowledged,
            unexpected_pongs: self.unexpected_pongs,
            timeouts: self.timeouts,
            last_ack_at_ms: self.last_ack_at_ms,
            last_ack_age_ms: self.last_ack.map(|at| now.saturating_duration_since(at).as_millis().min(u64::MAX as u128) as u64),
            last_payload_age_ms: self.payload_at.map(|at| now.saturating_duration_since(at).as_millis().min(u64::MAX as u128) as u64),
            last_rtt_ms: self.last_us.map(|v| v / 1000),
            smoothed_rtt_ms: self.smoothed_us.map(|v| v / 1000),
            jitter_ms: self.smoothed_us.map(|_| self.jitter_us / 1000),
            min_rtt_ms: recent.first().map(|v| v / 1000),
            p95_rtt_ms: (!recent.is_empty())
                .then(|| recent[(recent.len() * 95).div_ceil(100) - 1] / 1000),
            recent_samples: recent.len(),
            pending_ms: self
                .pending
                .map(|(_, sent)| now.duration_since(sent).as_millis().min(u64::MAX as u128) as u64),
            flushed_age_ms: self.flushed.map(|sent| now.saturating_duration_since(sent).as_millis() as u64),
            timeout_ms: self.timeout_ms(),
            interval_ms: self.interval(now).as_millis() as u64,
        }
    }
}

pub(super) async fn run(inner: Arc<Inner>) {
    let mut closed = inner.closed.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if *closed.borrow() {
            return;
        }
        tokio::select! { _ = closed.changed() => return, _ = tick.tick() => {} }
        // Register before sampling so even a short-lived first flow interrupts
        // the idle wait. No per-packet notifications on the forwarding path.
        let first_flow = inner.first_flow.notified();
        let empty = inner.config.heartbeat_initiator && inner.flows.lock().unwrap().is_empty();
        let now = Instant::now();
        inner.tcp_flight.tick(now);
        let (action, idle_deadline) = {
            let mut heartbeat = inner.heartbeat.lock().unwrap();
            heartbeat.payload_progress(
                inner
                    .counters
                    .bytes_tx
                    .load(std::sync::atomic::Ordering::Relaxed),
                inner
                    .counters
                    .bytes_rx
                    .load(std::sync::atomic::Ordering::Relaxed),
                now,
            );
            use std::sync::atomic::Ordering::Relaxed;
            let c = &inner.counters;
            let action = if inner.config.heartbeat_initiator
                && !inner.remote_odd
                && heartbeat.stalled(
                    now,
                    c.frames_rx.load(Relaxed),
                    (inner.next.load(Relaxed), c.bytes_tx.load(Relaxed)),
                    c.tx_queue.load(Relaxed) != 0 || c.rx_queue.load(Relaxed) != 0,
                    cfg!(target_os = "android"),
                )
            {
                heartbeat.timeouts += 1;
                Action::Expired
            } else {
                heartbeat.step(now)
            };
            (action, heartbeat.idle_deadline(now))
        };
        match action {
            Action::Wait => {
                if let Some(deadline) = idle_deadline.filter(|_| empty) {
                    tokio::select! {
                        _ = closed.changed() => return,
                        _ = first_flow => {},
                        _ = tokio::time::sleep_until(deadline.into()) => {},
                    }
                    tick.reset_immediately();
                }
            }
            Action::Expired => {
                inner.fail("End-to-end heartbeat timed out");
                return;
            }
            Action::Probe(nonce) => {
                if inner
                    .control(Frame {
                        kind: Kind::Ping,
                        id: 0,
                        data: nonce.to_be_bytes().to_vec(),
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_quiet_acknowledged_connection_can_skip_ticks() {
        let start = Instant::now();
        let mut h = Heartbeat::new(true);
        assert!(h.idle_deadline(start).is_none());
        let Action::Probe(id) = h.step(start) else { panic!("no probe") };
        let now = start + Duration::from_secs(1);
        assert!(h.idle_deadline(now).is_none());
        h.acknowledge(id, now);
        assert_eq!(h.idle_deadline(now), Some(start + IDLE_INTERVAL));
        assert!(h.idle_deadline(start + IDLE_INTERVAL).is_none());
        h.payload_progress(1, 0, now);
        assert!(h.idle_deadline(now).is_none());
        assert!(matches!(h.step(start + ACTIVE_INTERVAL), Action::Probe(_)));
    }

    fn warm_probe() -> (Heartbeat, Instant, u64) {
        let start = Instant::now();
        let mut h = Heartbeat::new(true);
        let Action::Probe(first) = h.step(start) else {
            panic!("no first probe")
        };
        h.acknowledge(first, start + Duration::from_millis(100));
        let sent = start + ACTIVE_INTERVAL;
        h.payload_progress(1, 0, sent);
        let Action::Probe(nonce) = h.step(sent) else {
            panic!("no active probe")
        };
        (h, sent, nonce)
    }

    #[test]
    fn active_lead_requires_a_flush_and_demand_on_both_sides_of_ping() {
        for case in [
            "active",
            "disabled",
            "quiet",
            "busy",
            "gap",
            "queued",
            "no_more",
            "recovered",
            "progress",
        ] {
            let start = Instant::now();
            let at = |s| start + Duration::from_secs(s);
            let mut h = Heartbeat::new(true);
            let Action::Probe(id) = h.step(start) else {
                panic!()
            };
            h.acknowledge(id, start + Duration::from_millis(50));
            let mut second = 0;
            let mut expired = None;
            for s in 1u64..=40 {
                let sent = match case {
                    "quiet" => s.saturating_sub(5),
                    "no_more" => s.min(5),
                    _ => s,
                };
                if case == "gap" && (2..5).contains(&s) {
                    continue;
                }
                h.payload_progress(sent + 1, 0, at(s));
                let inbound = 1 + u64::from(case == "progress" && s >= 25);
                if h.stalled(
                    at(s),
                    inbound,
                    (sent, 0),
                    case == "busy" && s == 5,
                    case != "disabled",
                ) {
                    expired = Some(s);
                    break;
                }
                if s == 5 {
                    let Action::Probe(id) = h.step(at(s)) else {
                        panic!()
                    };
                    second = id;
                    if case != "queued" {
                        h.flushed(id, at(s));
                    }
                }
                if case == "recovered" && s == 29 {
                    h.acknowledge(second, at(s));
                }
            }
            let expected = match case {
                "active" => Some(34),
                "quiet" | "busy" | "gap" | "disabled" => Some(38),
                _ => None,
            };
            assert_eq!(expired, expected, "{case}");
        }
    }

    #[test]
    fn pre_ping_activity_is_capped_and_cannot_include_a_queued_probe() {
        for queued in [false, true] {
            let start = Instant::now();
            let at = |s| start + Duration::from_secs(s);
            let mut h = Heartbeat::new(true);
            let Action::Probe(id) = h.step(start) else {
                panic!()
            };
            h.acknowledge(id, start + Duration::from_millis(10));
            for s in 1..=15 {
                h.payload_progress(s, 0, at(s));
                assert!(!h.stalled(at(s), 1, (s, 0), false, true));
            }
            let Action::Probe(id) = h.step(at(15)) else {
                panic!()
            };
            if queued {
                assert!(!h.stalled(at(16), 1, (16, 0), false, true));
            }
            h.flushed(id, at(17));
            let expires = if queued { 50 } else { 44 };
            for s in 18..=expires {
                assert_eq!(h.stalled(at(s), 1, (s, 0), false, true), s == expires);
            }
        }
    }

    #[test]
    fn temporary_active_stalls_recover_at_every_ping_phase() {
        for phase in 1..=5 {
            for pause in [3, 20, 24, 30, 31] {
                let start = Instant::now();
                let mut h = Heartbeat::new(true);
                let mut inbound = 0;
                let mut outstanding = None;
                for s in 0..=phase + pause + 5 {
                    let now = start + Duration::from_secs(s);
                    let online = s < phase || s >= phase + pause;
                    h.payload_progress(s + 1, 0, now);
                    if online {
                        inbound += 1;
                        if let Some(id) = outstanding.take() {
                            h.acknowledge(id, now);
                        }
                    }
                    assert!(!h.stalled(now, inbound, (s, 0), false, true));
                    match h.step(now) {
                        Action::Probe(id) => {
                            h.flushed(id, now);
                            if online {
                                h.acknowledge(id, now + Duration::from_millis(10));
                            } else {
                                outstanding = Some(id);
                            }
                        }
                        Action::Wait => {}
                        Action::Expired => panic!("phase {phase}, pause {pause}"),
                    }
                }
                assert!(h.pending.is_none());
            }
        }
    }

    #[test]
    fn stall_requires_a_matching_flush_and_repeated_recent_demand() {
        for kind in [
            "opens",
            "data",
            "idle",
            "burst",
            "stale",
            "wrong_flush",
            "cold",
        ] {
            let (mut h, sent, nonce) = warm_probe();
            if kind == "cold" {
                h = Heartbeat::new(true);
                assert!(matches!(h.step(sent), Action::Probe(1)));
                h.flushed(1, sent);
            } else {
                h.flushed(nonce + u64::from(kind == "wrong_flush"), sent);
            }
            for s in 0u64..=32 {
                let demand = match kind {
                    "data" => (0, s),
                    "idle" => (0, 0),
                    "burst" => (s.saturating_sub(30), 0),
                    "stale" => (s.min(12), 0),
                    _ => (s, 0),
                };
                let expired = h.stalled(sent + Duration::from_secs(s), 1, demand, false, true);
                assert_eq!(
                    expired,
                    s == 32 && matches!(kind, "opens" | "data"),
                    "{kind} {s}"
                );
            }
            // Even a never-flushed probe retains the bounded ordinary timeout.
            assert!(matches!(
                h.step(sent + Duration::from_secs(60)),
                Action::Expired
            ));
        }
    }

    #[test]
    fn progress_pressure_and_scheduler_gaps_restart_the_silence_window() {
        for kind in ["frame", "ack", "pressure", "sleep", "worst_rtt", "jitter"] {
            let (mut h, sent, nonce) = warm_probe();
            h.flushed(nonce, sent);
            match kind {
                "worst_rtt" => h.recent_us.push_back(12_000_000),
                "jitter" => h.jitter_us = 1_500_000,
                _ => {}
            }
            for s in 0..=40 {
                if kind == "sleep" && (20..24).contains(&s) {
                    continue;
                }
                let now = sent + Duration::from_secs(s);
                if kind == "ack" && s == 24 {
                    h.acknowledge(nonce, now);
                }
                let frames = 1 + u64::from(kind == "frame" && s >= 20);
                assert!(
                    !h.stalled(now, frames, (s, 0), kind == "pressure" && s == 24, true),
                    "{kind} {s}"
                );
            }
        }
    }

    #[test]
    fn heartbeat_ack_is_not_payload_progress_and_age_ignores_wall_clock() {
        let start = Instant::now();
        let mut h = Heartbeat::new(true);
        assert_eq!(h.snapshot(start).last_payload_age_ms, None);
        h.payload_progress(100, 0, start);
        let Action::Probe(nonce) = h.step(start) else { panic!("missing probe") };
        h.acknowledge(nonce, start + Duration::from_secs(2));
        h.last_ack_at_ms = Some(u64::MAX);
        h.payload_progress(100, 0, start + Duration::from_secs(5));
        let snapshot = h.snapshot(start + Duration::from_secs(6));
        assert_eq!(snapshot.last_ack_age_ms, Some(4000));
        assert_eq!(snapshot.last_payload_age_ms, Some(6000));
    }
    #[test]
    fn only_matching_pongs_complete_a_probe_and_history_is_bounded() {
        let mut heartbeat = Heartbeat::new(true);
        let start = Instant::now();
        for n in 0..80u64 {
            let sent = start + Duration::from_secs(n * 5);
            heartbeat.payload_progress(n + 1, 0, sent);
            let Action::Probe(nonce) = heartbeat.step(sent) else {
                panic!("missing probe");
            };
            heartbeat.acknowledge(nonce + 1, sent + Duration::from_millis(10));
            assert!(heartbeat.pending.is_some());
            heartbeat.acknowledge(nonce, sent + Duration::from_millis(100));
        }
        let snapshot = heartbeat.snapshot(start + Duration::from_secs(400));
        assert_eq!(snapshot.acknowledged, 80);
        assert_eq!(snapshot.unexpected_pongs, 80);
        assert_eq!(snapshot.recent_samples, RECENT);
        assert_eq!(snapshot.p95_rtt_ms, Some(100));
        assert_eq!(snapshot.smoothed_rtt_ms, Some(100));
        assert_eq!(snapshot.timeout_ms, MIN_TIMEOUT_MS);
    }
    #[test]
    fn only_a_local_matching_flush_can_start_the_server_stall_clock() {
        let now = Instant::now();
        let mut hb = Heartbeat::new(true);
        let Action::Probe(nonce) = hb.step(now) else { panic!("no probe") };
        hb.flushed(nonce + 1, now);
        let late = now + Duration::from_secs(40);
        assert_eq!(hb.snapshot(late).flushed_age_ms, None);
        hb.flushed(nonce, now + Duration::from_secs(7));
        let snapshot = hb.snapshot(late);
        assert_eq!(snapshot.flushed_age_ms, Some(33_000));
        let mut peer = serde_json::to_value(snapshot).unwrap();
        assert!(peer.get("flushed_age_ms").is_none());
        peer["flushed_age_ms"] = 60_000.into();
        let decoded: HeartbeatSnapshot = serde_json::from_value(peer).unwrap();
        assert_eq!(decoded.flushed_age_ms, None);
        hb.acknowledge(nonce, late);
        assert_eq!(hb.snapshot(late).flushed_age_ms, None);
    }

    #[test]
    fn peer_activity_does_not_hide_a_missing_ack_and_timeout_is_bounded() {
        let mut heartbeat = Heartbeat::new(false);
        let now = Instant::now();
        assert!(matches!(heartbeat.step(now), Action::Wait));
        heartbeat.activate();
        assert!(matches!(heartbeat.step(now), Action::Probe(_)));
        heartbeat.activate();
        heartbeat.acknowledge(999, now + Duration::from_secs(59));
        assert!(matches!(
            heartbeat.step(now + Duration::from_secs(60)),
            Action::Expired
        ));
        heartbeat.smoothed_us = Some(120_000_000);
        assert_eq!(heartbeat.timeout_ms(), MAX_TIMEOUT_MS);
    }
    #[test]
    fn idle_probes_slow_down_and_control_traffic_does_not_keep_them_busy() {
        let mut heartbeat = Heartbeat::new(true);
        let now = Instant::now();
        let Action::Probe(nonce) = heartbeat.step(now) else {
            panic!("no initial probe");
        };
        heartbeat.acknowledge(nonce, now + Duration::from_millis(100));
        assert!(matches!(
            heartbeat.step(now + Duration::from_secs(5)),
            Action::Wait
        ));
        heartbeat.payload_progress(100, 0, now + Duration::from_secs(6));
        assert!(matches!(
            heartbeat.step(now + Duration::from_secs(6)),
            Action::Probe(_)
        ));
        assert_eq!(
            heartbeat.snapshot(now + Duration::from_secs(7)).interval_ms,
            5000
        );
        heartbeat.activate();
        heartbeat.payload_progress(100, 0, now + Duration::from_secs(30));
        assert_eq!(
            heartbeat
                .snapshot(now + Duration::from_secs(30))
                .interval_ms,
            15000
        );
    }
}
