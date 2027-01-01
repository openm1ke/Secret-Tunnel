//! Sender-side growth of a TCP flow inside a peer receive window larger than
//! the 64 KiB baseline.
//!
//! One flow carries at most `window / RTT`, so the baseline caps a connection at
//! 10 Mbit/s on a 50 ms path. Using a larger window unconditionally is worse on a
//! slow link: sixteen flows would queue megabytes ahead of the first voice
//! datagrams before the interactive TCP budget engages. A flow therefore starts at
//! the baseline and earns more only while its credit returns about as fast as the
//! path allows; a standing queue stops the growth and a long one halves the limit.
//! In throughput mode a short path may return the entire initial download
//! window together, too late to grow it but without a persistent queue. Compare
//! confirmed delivery before and after a single bounded window increase.
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// Minimum limit and initial credit for every flow.
pub(super) const FLOOR: usize = crate::BASE_TCP_WINDOW;
/// A resumed flow re-earns its limit: the path may have filled meanwhile.
pub(super) const IDLE_RESET: Duration = Duration::from_secs(1);
/// Saving two rounds only justified a larger restart on long paths.
pub(super) const LONG_RTT: Duration = Duration::from_millis(100);
const RESUME_FOR: Duration = Duration::from_secs(5);
const RESUME_LIMIT: usize = 2 * FLOOR;

/// Lowest credit round trip seen on this transport.
///
/// It is never aged. One SSH/TCP connection keeps one network path, and any
/// estimate that follows recent samples drifts upwards on a saturated link until
/// a standing queue looks normal. A real path slowdown therefore keeps the
/// original thresholds until the session reconnects.
#[derive(Default)]
pub(super) struct Path(Mutex<Option<Duration>>);

impl Path {
    pub(super) fn observe(&self, sample: Duration) -> Duration {
        let mut lowest = self.0.lock().unwrap();
        let base = lowest.map_or(sample, |known| known.min(sample));
        *lowest = Some(base);
        base
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Grow,
    Hold,
    Shrink,
}

/// Classify one credit round trip against the uncongested path.
pub(super) fn step(base: Duration, sample: Duration) -> Step {
    if sample <= base + (base / 2).max(Duration::from_millis(25)) {
        Step::Grow
    } else if sample >= base * 2 + Duration::from_millis(100) {
        Step::Shrink
    } else {
        Step::Hold
    }
}

pub(super) enum Mode {
    Upload,
    Download,
    PacedDownload,
}

const REVIEW: Duration = Duration::from_millis(250);
const MIN_GAIN_PERCENT: u64 = 5;
const DELAY_MARGIN_US: u64 = 10_000;

#[derive(Clone, Copy)]
struct Delivery {
    bytes_per_sec: u64,
    delay_us: u64,
}

// Allocated only after a throughput download exhausted and drained the floor.
// Peer credit measures delivery to the consumer, not writes into the SSH queue.
struct Feedback {
    since: Instant,
    bytes: u64,
    weighted_us: u128,
    baseline: Option<Delivery>,
    slow: bool,
    delayed: bool,
    can_grow: bool,
}

impl Feedback {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            bytes: 0,
            weighted_us: 0,
            baseline: None,
            slow: false,
            delayed: false,
            can_grow: false,
        }
    }

    fn observe(&mut self, bytes: usize, delay: Duration) {
        self.bytes += bytes as u64;
        self.weighted_us += delay.as_micros() * bytes as u128;
    }

    fn finish_interval(&mut self, now: Instant) -> Delivery {
        let elapsed_us = now.duration_since(self.since).as_micros().max(1);
        let sample = Delivery {
            bytes_per_sec: (u128::from(self.bytes) * 1_000_000 / elapsed_us) as u64,
            delay_us: (self.weighted_us / u128::from(self.bytes)) as u64,
        };
        self.since = now;
        self.bytes = 0;
        self.weighted_us = 0;
        sample
    }

    fn review(&mut self, now: Instant, base: Delivery, blocked: bool) -> bool {
        let current = self.finish_interval(now);
        // A producer pause is not evidence that the extra credit failed.
        // Require two consecutive intervals for the same signal.
        let slow = blocked
            && current.bytes_per_sec * 100 < base.bytes_per_sec * (100 + MIN_GAIN_PERCENT);
        let delayed = blocked
            && current.delay_us > base.delay_us + DELAY_MARGIN_US.max(base.delay_us / 4);
        let rollback = (slow && self.slow) || (delayed && self.delayed);
        self.can_grow = !slow && !delayed;
        self.slow = slow;
        self.delayed = delayed;
        rollback
    }
}

/// Elastic state of one flow's send window; guarded by the window's mutex.
pub(super) struct Sending {
    /// Bytes this flow may have unacknowledged, within the peer's window.
    pub(super) limit: usize,
    /// Unacknowledged packets, oldest first; credit returns in the same order.
    sent: std::collections::VecDeque<(Instant, usize)>,
    reduced_at: Option<Instant>,
    idle_since: Option<Instant>,
    can_resume: bool,
    // Only throughput-mode downloads can probe beyond a stalled baseline.
    probe_download: bool,
    blocked: bool,
    rolled_back: bool,
    feedback: Option<Box<Feedback>>,
}

impl Sending {
    pub(super) fn new(mode: Mode) -> Self {
        Self {
            limit: FLOOR,
            sent: Default::default(),
            reduced_at: None,
            idle_since: None,
            can_resume: matches!(mode, Mode::PacedDownload),
            probe_download: matches!(mode, Mode::Download),
            blocked: false,
            rolled_back: false,
            feedback: None,
        }
    }

    /// Whether `bytes` more may be sent with `in_flight` bytes unacknowledged.
    pub(super) fn admits(&mut self, in_flight: usize, bytes: usize, now: Instant) -> bool {
        if let Some(idle) = self.idle_since.map(|since| now.duration_since(since)) {
            if idle >= IDLE_RESET {
                self.feedback = None;
                self.blocked = false;
                // A proven download should not pay the full startup cost per
                // segment. The session budget still caps all flows together.
                // A small request cannot keep this allowance alive on its own.
                self.limit = if self.can_resume
                    && idle < RESUME_FOR
                    && self.limit >= 8 * FLOOR
                    && self.reduced_at.is_none_or(|at| now.duration_since(at) >= RESUME_FOR)
                {
                    RESUME_LIMIT
                } else {
                    FLOOR
                };
            }
        }
        let fits = in_flight + bytes <= self.limit;
        if (self.probe_download || self.feedback.is_some()) && !fits && in_flight >= FLOOR {
            self.blocked = true;
        }
        fits
    }

    pub(super) fn sent(&mut self, bytes: usize, now: Instant) {
        self.idle_since = None;
        self.sent.push_back((now, bytes));
    }

    /// A reservation that was never written to the transport.
    pub(super) fn unsent(&mut self, bytes: usize, now: Instant) {
        if let Some(index) = self.sent.iter().rposition(|(_, size)| *size == bytes) {
            self.sent.remove(index);
        }
        if self.sent.is_empty() {
            self.idle_since.get_or_insert(now);
        }
    }

    /// Peer credit for `slots` packets carrying `bytes`; `window` is its maximum.
    pub(super) fn credited(
        &mut self,
        bytes: usize,
        slots: usize,
        window: usize,
        path: &Path,
        now: Instant,
    ) {
        let mut oldest = None;
        for _ in 0..slots {
            if let Some((at, _)) = self.sent.pop_front() {
                oldest.get_or_insert(at);
            }
        }
        if self.sent.is_empty() {
            self.idle_since = Some(now);
        }
        let Some(sent_at) = oldest else { return };
        let sample = now.duration_since(sent_at);
        let base = path.observe(sample);
        // Path tracks a lifetime minimum. A later queue cannot qualify a
        // short path for a larger burst.
        self.can_resume &= base >= LONG_RTT;
        let decision = step(base, sample);
        if let Some(feedback) = &mut self.feedback {
            feedback.observe(bytes, sample);
            if let Some(reference) = feedback.baseline {
                if decision == Step::Shrink {
                    // Preserve the existing immediate response to severe congestion.
                    self.feedback = None;
                    self.rolled_back = true;
                } else {
                    if now.duration_since(feedback.since) >= REVIEW {
                        let rollback = feedback.review(now, reference, self.blocked);
                        self.blocked = false;
                        if rollback {
                            self.limit = FLOOR;
                            self.rolled_back = true;
                            self.reduced_at = Some(now);
                            self.feedback = None;
                            return;
                        }
                    }
                    // One small, fast credit must not cancel an ongoing
                    // measurement or erase a pending rollback.
                    if decision != Step::Grow || !feedback.can_grow {
                        return;
                    }
                    self.feedback = None;
                }
            } else if decision != Step::Hold {
                self.feedback = None;
            }
        }
        match decision {
            // One window of fast credit doubles the limit, as in TCP slow start.
            Step::Grow => {
                // Credit already in flight at rollback cannot undo the cut.
                if !self.rolled_back || self.reduced_at.is_none_or(|cut| sent_at > cut) {
                    self.limit = (self.limit + bytes).min(window);
                }
            }
            // On a short path, grouped credits can leave the sender idle
            // between full windows forever. Try two more chunks once, only
            // after measuring complete rounds at the original window.
            Step::Hold
                if self.probe_download && self.sent.is_empty() && self.blocked
                    && self.limit == FLOOR && base <= Duration::from_millis(20)
                    && sample <= Duration::from_millis(70) =>
            {
                let feedback = self.feedback.get_or_insert_with(|| Box::new(Feedback::new(now)));
                // Start and end on an empty window to exclude startup and
                // count only complete rounds at the original 64 KiB.
                if feedback.bytes >= (3 * FLOOR) as u64 {
                    feedback.baseline = Some(feedback.finish_interval(now));
                    self.limit = (FLOOR + 2 * crate::TCP_CHUNK).min(window);
                    self.probe_download = false;
                }
            }
            Step::Hold => {}
            // Packets sent before a reduction still report the old queue.
            Step::Shrink => {
                self.probe_download = false;
                if self
                    .reduced_at
                    .is_none_or(|at| now.duration_since(at) >= sample)
                {
                    self.limit = (self.limit / 2).max(FLOOR);
                    self.reduced_at = Some(now);
                }
            }
        }
        if self.sent.is_empty() {
            self.blocked = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHUNK: usize = 16384;
    const WINDOW: usize = 256 * 1024;
    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn drain(flow: &mut Sending, at: Instant, base: u64, delay: u64, blocked: bool, window: usize) {
        let path = Path::default();
        path.observe(ms(base));
        for _ in 0..4 {
            flow.sent(CHUNK, at);
        }
        if blocked {
            assert!(!flow.admits(FLOOR, CHUNK, at));
        }
        for _ in 0..4 {
            flow.credited(CHUNK, 1, window, &path, at + ms(delay));
        }
    }

    #[test]
    fn grouped_credits_allow_one_bounded_download_probe() {
        let start = Instant::now();
        for window in [FLOOR + CHUNK, WINDOW] {
            let mut flow = Sending::new(Mode::Download);
            drain(&mut flow, start, 3, 48, true, window);
            assert_eq!(flow.limit, FLOOR);
            for n in 1..4 {
                drain(&mut flow, start + ms(n * 50), 3, 48, true, window);
            }
            assert_eq!(flow.limit, window.min(FLOOR + 2 * CHUNK));
            assert!(flow.admits(0, CHUNK, start + ms(1200)));
            for n in 0..3 {
                drain(&mut flow, start + ms(1200 + 50 * n), 3, 48, true, window);
            }
            assert_eq!(flow.limit, FLOOR);
        }
    }

    fn expanded(start: Instant) -> Sending {
        let mut flow = Sending::new(Mode::Download);
        for n in 0..4 {
            drain(&mut flow, start + ms(n * 50), 3, 50, true, WINDOW);
        }
        assert_eq!(flow.limit, 6 * CHUNK);
        flow
    }

    fn transfer(flow: &mut Sending, at: Instant, delay: u64, blocked: bool) {
        let path = Path::default();
        path.observe(ms(3));
        for _ in 0..6 {
            flow.sent(CHUNK, at);
        }
        if blocked {
            assert!(!flow.admits(6 * CHUNK, CHUNK, at));
        }
        flow.credited(6 * CHUNK, 6, WINDOW, &path, at + ms(delay));
    }

    #[test]
    fn unchanged_delivery_rolls_back_after_two_reviews() {
        let start = Instant::now();
        let mut flow = expanded(start);
        for i in 0..8 {
            assert_eq!(flow.limit, 6 * CHUNK);
            transfer(&mut flow, start + ms(200 + i * 75), 75, true);
        }
        assert_eq!(flow.limit, FLOOR);
        assert!(flow.feedback.is_none());
        assert!(!flow.probe_download);
    }

    #[test]
    fn a_good_interval_or_lack_of_demand_breaks_the_slow_streak() {
        let start = Instant::now();
        let mut flow = expanded(start);
        let mut at = start + ms(200);
        for (delay, count, blocked) in [(75,4,true),(50,5,true),(75,4,true),(75,4,false),(75,4,true)] {
            for _ in 0..count {
                transfer(&mut flow, at, delay, blocked);
                at += ms(delay);
            }
        }
        assert_eq!(flow.limit, 6 * CHUNK);
    }

    #[test]
    fn higher_delivery_rate_cannot_mask_persistent_delay() {
        let start = Instant::now();
        let mut flow = expanded(start);
        // 96 KiB / 66 ms gains 13.6% over 64 KiB / 50 ms, but delay rises 32%.
        for n in 0..8 {
            assert_eq!(flow.limit, 6 * CHUNK);
            transfer(&mut flow, start + ms(200 + n * 66), 66, true);
        }
        assert_eq!(flow.limit, FLOOR);
        assert!(flow.rolled_back);
    }

    #[test]
    fn isolated_delay_spikes_do_not_cut_a_useful_increase() {
        let start = Instant::now();
        let mut flow = expanded(start);
        let mut at = start + ms(200);
        for delay in [66, 50, 66, 50] {
            for _ in 0..if delay == 50 { 5 } else { 4 } {
                transfer(&mut flow, at, delay, true);
                at += ms(delay);
            }
        }
        assert_eq!(flow.limit, 6 * CHUNK);
    }

    #[test]
    fn feedback_counts_bytes_not_credit_frames_and_keeps_signals_separate() {
        let start = Instant::now();
        let mut sample = Feedback::new(start);
        sample.observe(CHUNK, ms(80));
        sample.observe(3 * CHUNK, ms(40));
        let base = sample.finish_interval(start + ms(50));
        assert_eq!(base.delay_us, 50_000);
        for (i, delay) in [50, 70, 50, 50].into_iter().enumerate() {
            sample.observe(if delay == 70 { 6 * CHUNK } else { FLOOR }, ms(delay));
            assert_eq!(sample.review(start + ms(100 + i as u64 * 50), base, true), i == 3);
        }
    }

    #[test]
    fn one_fast_credit_does_not_skip_the_review() {
        let start = Instant::now();
        let mut flow = expanded(start);
        transfer(&mut flow, start + ms(200), 15, true);
        assert_eq!(flow.limit, 6 * CHUNK);
        assert!(flow.feedback.is_some());
        // Ordinary growth resumes once a complete healthy interval is observed.
        for n in 0..5 {
            transfer(&mut flow, start + ms(215 + n * 50), 50, true);
        }
        transfer(&mut flow, start + ms(465), 15, true);
        assert!(flow.limit > 6 * CHUNK);
        assert!(flow.feedback.is_none());
    }

    #[test]
    fn outstanding_credit_cannot_reverse_a_rollback() {
        let start = Instant::now();
        let mut flow = expanded(start);
        for n in 0..7 {
            transfer(&mut flow, start + ms(200 + n * 75), 75, true);
        }
        let path = Path::default();
        path.observe(ms(3));
        for _ in 0..5 {
            flow.sent(CHUNK, start + ms(725));
        }
        flow.sent(CHUNK, start + ms(790));
        assert!(!flow.admits(6 * CHUNK, CHUNK, start + ms(791)));
        flow.credited(5 * CHUNK, 5, WINDOW, &path, start + ms(800));
        assert_eq!(flow.limit, FLOOR);
        flow.credited(CHUNK, 1, WINDOW, &path, start + ms(805));
        assert_eq!(flow.limit, FLOOR);
    }

    #[test]
    fn only_a_short_blocked_throughput_download_can_probe() {
        for (mode, base, delay, blocked) in [
            (Mode::Upload, 3, 48, true),
            (Mode::PacedDownload, 3, 48, true),
            (Mode::Download, 3, 48, false),
            (Mode::Download, 3, 85, true),
            (Mode::Download, 30, 65, true),
        ] {
            let mut flow = Sending::new(mode);
            for n in 0..3 {
                drain(&mut flow, Instant::now() + ms(100 * n), base, delay, blocked, WINDOW);
            }
            assert_eq!(flow.limit, FLOOR);
        }
    }

    #[test]
    fn idle_or_congestion_breaks_the_download_probe_sequence() {
        let start = Instant::now();
        let mut flow = Sending::new(Mode::Download);
        drain(&mut flow, start, 3, 48, true, WINDOW);
        let resumed = start + IDLE_RESET + ms(50);
        assert!(flow.admits(0, CHUNK, resumed));
        drain(&mut flow, resumed, 3, 48, true, WINDOW);
        assert_eq!(flow.limit, FLOOR);
        drain(&mut flow, resumed + ms(50), 3, 120, true, WINDOW);
        for n in 0..3 {
            drain(&mut flow, resumed + ms(200 + n * 50), 3, 48, true, WINDOW);
        }
        assert_eq!(flow.limit, FLOOR);
    }

    #[test]
    fn thresholds_scale_with_the_path_and_keep_a_hold_band() {
        // 50 ms path: up to 75 ms is fast, from 200 ms a queue is standing.
        assert_eq!(step(ms(50), ms(50)), Step::Grow);
        assert_eq!(step(ms(50), ms(75)), Step::Grow);
        assert_eq!(step(ms(50), ms(76)), Step::Hold);
        assert_eq!(step(ms(50), ms(199)), Step::Hold);
        assert_eq!(step(ms(50), ms(200)), Step::Shrink);
        // 300 ms path: the same absolute delays are still fast.
        assert_eq!(step(ms(300), ms(450)), Step::Grow);
        assert_eq!(step(ms(300), ms(451)), Step::Hold);
        assert_eq!(step(ms(300), ms(700)), Step::Shrink);
        // A very short path keeps an absolute 25 ms allowance for scheduling noise.
        assert_eq!(step(ms(2), ms(27)), Step::Grow);
    }

    #[test]
    fn the_path_base_is_the_lowest_sample_and_never_drifts_up() {
        let path = Path::default();
        assert_eq!(path.observe(ms(80)), ms(80));
        assert_eq!(path.observe(ms(50)), ms(50));
        for _ in 0..1000 {
            assert_eq!(path.observe(ms(900)), ms(50));
        }
    }

    /// Send one full limit, then credit every packet after `round_trip`.
    fn round(sending: &mut Sending, path: &Path, start: Instant, round_trip: Duration) {
        let packets = sending.limit / CHUNK;
        for index in 0..packets {
            assert!(sending.admits(index * CHUNK, CHUNK, start));
            sending.sent(CHUNK, start);
        }
        assert!(!sending.admits(packets * CHUNK, CHUNK, start));
        for _ in 0..packets {
            sending.credited(CHUNK, 1, WINDOW, path, start + round_trip);
        }
    }

    #[test]
    fn fast_credit_doubles_the_limit_up_to_the_peer_window() {
        let (mut sending, path, start) = (Sending::new(Mode::Upload), Path::default(), Instant::now());
        let mut limits = vec![sending.limit];
        for index in 0..4 {
            round(&mut sending, &path, start + ms(50) * index, ms(50));
            limits.push(sending.limit);
        }
        assert_eq!(limits, [65536, 131072, 262144, 262144, 262144]);
    }

    #[test]
    fn a_standing_queue_stops_growth_and_a_long_one_halves_once_per_round_trip() {
        let (mut sending, path, start) = (Sending::new(Mode::Upload), Path::default(), Instant::now());
        round(&mut sending, &path, start, ms(50));
        round(&mut sending, &path, start + ms(50), ms(50));
        assert_eq!(sending.limit, WINDOW);
        // 120 ms on a 50 ms path: neither fast nor a long queue.
        round(&mut sending, &path, start + ms(100), ms(120));
        assert_eq!(sending.limit, WINDOW);
        // 400 ms: sixteen late credits of one round reduce the limit once.
        round(&mut sending, &path, start + ms(300), ms(400));
        assert_eq!(sending.limit, WINDOW / 2);
        round(&mut sending, &path, start + ms(800), ms(400));
        assert_eq!(sending.limit, FLOOR);
        // Never below what every peer already allows.
        round(&mut sending, &path, start + ms(1300), ms(400));
        assert_eq!(sending.limit, FLOOR);
    }

    #[test]
    fn a_slow_first_round_on_a_slow_link_does_not_earn_more() {
        // 2 Mbit/s, 300 ms: sixteen flows share the link, so only the first
        // packets of the session return near the path delay.
        let (path, start) = (Path::default(), Instant::now());
        assert_eq!(path.observe(ms(364)), ms(364));
        let mut sending = Sending::new(Mode::Upload);
        for index in 0..4 {
            sending.sent(CHUNK, start);
            let _ = index;
        }
        for delay in [1_400, 2_400, 3_400, 4_400] {
            sending.credited(CHUNK, 1, WINDOW, &path, start + ms(delay));
        }
        assert_eq!(sending.limit, FLOOR);
    }

    #[test]
    fn only_a_recently_fast_paced_download_keeps_partial_credit() {
        let now = Instant::now();
        for (paced, earned, idle, reduced, expected) in [
            (true, 8, 999, false, 8),
            (true, 8, 1000, false, 2),
            (true, 16, 4999, false, 2),
            (true, 16, 5000, false, 1),
            (false, 16, 1400, false, 1),
            (true, 7, 1400, false, 1),
            (true, 8, 1400, true, 1),
        ] {
            let mut flow = Sending::new(if paced { Mode::PacedDownload } else { Mode::Download });
            flow.limit = earned * FLOOR;
            flow.idle_since = Some(now);
            flow.reduced_at = reduced.then_some(now);
            assert!(flow.admits(0, CHUNK, now + ms(idle)));
            assert_eq!(flow.limit, expected * FLOOR);
        }
    }

    fn earned_download(start: Instant, rtt: Duration) -> (Sending, Path) {
        let mut flow = Sending::new(Mode::PacedDownload);
        let path = Path::default();
        for n in 0..3 {
            let at = start + ms(100 * n);
            let bytes = flow.limit;
            for _ in 0..bytes / CHUNK {
                flow.sent(CHUNK, at);
            }
            flow.credited(bytes, bytes / CHUNK, 16 * FLOOR, &path, at + rtt);
        }
        assert_eq!(flow.limit, 8 * FLOOR);
        (flow, path)
    }

    #[test]
    fn short_requests_do_not_keep_a_resumed_download_warm() {
        let start = Instant::now();
        let (mut flow, path) = earned_download(start, ms(100));
        assert!(flow.admits(0, CHUNK, start + ms(1700)));
        assert_eq!(flow.limit, 2 * FLOOR);
        flow.sent(CHUNK, start + ms(1700));
        flow.credited(CHUNK, 1, 16 * FLOOR, &path, start + ms(1800));
        assert!(flow.admits(0, CHUNK, start + ms(3200)));
        assert_eq!(flow.limit, FLOOR);
    }

    #[test]
    fn short_path_keeps_the_baseline_even_after_a_slow_credit() {
        let start = Instant::now();
        let (mut flow, path) = earned_download(start, ms(80));
        flow.sent(CHUNK, start + ms(300));
        flow.credited(CHUNK, 1, 16 * FLOOR, &path, start + ms(430));
        assert!(flow.admits(0, CHUNK, start + ms(1800)));
        assert_eq!(flow.limit, FLOOR);
    }

    #[test]
    fn an_idle_flow_restarts_from_the_floor_and_unsent_reservations_do_not_count() {
        let (mut sending, path, start) = (Sending::new(Mode::Upload), Path::default(), Instant::now());
        round(&mut sending, &path, start, ms(50));
        round(&mut sending, &path, start + ms(50), ms(50));
        assert_eq!(sending.limit, WINDOW);
        // Still warm shortly after the last credit.
        assert!(sending.admits(0, WINDOW, start + ms(600)));
        assert!(!sending.admits(0, WINDOW, start + ms(100) + IDLE_RESET));
        assert_eq!(sending.limit, FLOOR);
        // A cancelled reservation leaves no packet to time.
        let later = start + ms(5_000);
        sending.sent(CHUNK, later);
        sending.unsent(CHUNK, later);
        sending.credited(CHUNK, 1, WINDOW, &path, later + ms(10_000));
        assert_eq!(sending.limit, FLOOR);
    }
}
