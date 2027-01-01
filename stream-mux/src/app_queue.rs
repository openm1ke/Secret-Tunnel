//! Passive feedback from a marked application's UDP path. The agent returns
//! credit after consuming the datagram. This covers the tunnel, not the
//! arbitrary protocol between the agent and a game server.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ACTIVE: Duration = Duration::from_millis(600);

#[derive(Default)]
pub struct AppQueue {
    pressure: Mutex<Option<Instant>>,
    downloads: Mutex<Downloads>,
}

pub(crate) struct Monitor {
    queue: Arc<AppQueue>,
    margin: Duration,
    path: Mutex<Path>,
}

#[derive(Default)]
struct Path {
    floor: Option<Duration>,
    last: Option<Instant>,
    high: u8,
    congested: Option<Instant>,
}

impl Monitor {
    pub(crate) fn new(queue: Arc<AppQueue>, game: bool) -> Self {
        Self {
            queue,
            margin: Duration::from_millis(if game { 12 } else { 18 }),
            path: Mutex::default(),
        }
    }

    pub(crate) fn sample(&self, sent: Instant, now: Instant) {
        let delay = now.saturating_duration_since(sent);
        if delay >= ACTIVE {
            #[cfg(all(debug_assertions, feature = "dbd-qa"))]
            crate::dbd_qa::record("stale", [
                self.margin.as_millis() as u64, delay.as_micros() as u64, 0, 0, 0, 0,
            ]);
            return;
        }
        let mut path = self.path.lock().unwrap();
        if path
            .last
            .is_some_and(|last| now.saturating_duration_since(last) >= ACTIVE)
        {
            *path = Path::default();
        }
        path.last = Some(now);
        let floor = path.floor.map_or(delay, |old| old.min(delay));
        path.floor = Some(floor);
        if delay <= floor + self.margin.max(floor / 5) {
            path.high = 0;
        } else {
            path.high = path.high.saturating_add(1);
            if path.high >= 3 {
                path.congested = Some(now);
            }
        }
        // An early return to line rate refills a deep queue immediately.
        // Renew only on this app's traffic, never on a sibling SSH session.
        if path
            .congested
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(3))
        {
            let mut last = self.queue.pressure.lock().unwrap();
            *last = Some(last.map_or(sent, |old| old.max(sent)));
        }
        #[cfg(all(debug_assertions, feature = "dbd-qa"))]
        crate::dbd_qa::record("credit", [
            self.margin.as_millis() as u64, delay.as_micros() as u64,
            floor.as_micros() as u64, path.high.into(),
            path.congested.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(3)) as u64, 0,
        ]);
    }
}

// Credits are ordered within a UDP flow. Count outstanding slots so an
// earlier packet's receipt cannot be mistaken for this packet's RTT.
#[derive(Default)]
pub(crate) struct Sample {
    pending: Option<(Instant, usize)>,
}

impl Sample {
    pub(crate) fn start(&mut self, now: Instant, outstanding: usize) {
        self.pending.get_or_insert((now, outstanding));
    }

    pub(crate) fn credit(&mut self, slots: usize) -> Option<Instant> {
        let (_, remaining) = self.pending.as_mut()?;
        if *remaining > slots {
            *remaining -= slots;
            return None;
        }
        self.pending.take().map(|(sent, _)| sent)
    }
}

const INTERVAL: Duration = Duration::from_millis(300);
const MAX_WAIT: Duration = Duration::from_millis(40);

#[derive(Default)]
struct Downloads {
    since: Option<Instant>,
    bytes: u64,
    rate: u64,
    next: Option<Instant>,
}

impl AppQueue {
    // All bulk flows spend one budget. Account for bytes accepted locally,
    // before returning credit. Never park the shared SSH reader or writer.
    pub(crate) fn pace(&self, now: Instant, bytes: usize) -> Duration {
        let pressure = *self.pressure.lock().unwrap();
        let mut d = self.downloads.lock().unwrap();
        let elapsed = now.saturating_duration_since(*d.since.get_or_insert(now));
        let high = pressure.is_some_and(|sent| now.saturating_duration_since(sent) < ACTIVE);
        if elapsed >= ACTIVE {
            *d = Downloads {
                since: Some(now),
                ..Default::default()
            };
        } else if elapsed >= INTERVAL {
            let measured = (d.bytes * 1_000_000) / elapsed.as_micros() as u64;
            // Do not feed our own reduced rate back into the next cut.
            if !high || d.rate == 0 || measured > d.rate {
                d.rate = measured;
            }
            #[cfg(all(debug_assertions, feature = "dbd-qa"))]
            crate::dbd_qa::record("budget", [measured, d.rate, high as u64, d.bytes, elapsed.as_micros() as u64, 0]);
            d.since = Some(now);
            d.bytes = 0;
        }
        d.bytes += bytes as u64;
        if !high || d.rate < 256 * 1024 {
            d.next = None;
            return Duration::ZERO;
        }
        // Reserve 10% while latency stays elevated. A gap clears debt,
        // and a bounded deadline keeps cancellations and recovery cheap.
        let cost = Duration::from_nanos(bytes as u64 * 10_000_000_000 / (9 * d.rate));
        let due = d.next.unwrap_or(now).max(now);
        d.next = Some((due + cost).min(now + MAX_WAIT));
        // Accumulate short intervals in the deadline instead of paying a
        // full scheduler tick per small read on a high-bandwidth link.
        let delay = due.saturating_duration_since(now);
        if delay < Duration::from_millis(2) {
            Duration::ZERO
        } else {
            delay.min(MAX_WAIT)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn earlier_and_grouped_credits_are_matched() {
        let t = Instant::now();
        let mut sample = Sample::default();
        sample.start(t, 3);
        sample.start(t + ms(1), 4);
        assert_eq!(sample.credit(2), None);
        assert_eq!(sample.credit(2), Some(t));
        assert_eq!(sample.credit(1), None);
    }

    #[test]
    fn isolated_spikes_and_idle_do_not_trigger() {
        let monitor = Monitor::new(Arc::default(), true);
        let t = Instant::now();
        for (i, d) in [10, 40, 40, 11, 40, 40, 10].into_iter().enumerate() {
            let sent = t + ms(i as u64 * 60);
            monitor.sample(sent, sent + ms(d));
        }
        for i in 0..4 {
            let sent = t + ms(1200 + i * 60);
            monitor.sample(sent, sent + ms(50));
        }
        assert!(monitor.queue.pressure.lock().unwrap().is_none());
    }

    #[test]
    fn independent_paths_and_game_margin() {
        let queue = Arc::new(AppQueue::default());
        let game = Monitor::new(queue.clone(), true);
        let voice = Monitor::new(queue.clone(), false);
        let t = Instant::now();
        for i in 0..4 {
            let sent = t + ms(i * 100);
            let extra = if i == 0 { 0 } else { 15 };
            voice.sample(sent, sent + ms(60 + extra));
            assert!(queue.pressure.lock().unwrap().is_none());
            game.sample(sent, sent + ms(5 + extra));
        }
        assert_eq!(*queue.pressure.lock().unwrap(), Some(t + ms(300)));
    }

    #[test]
    fn only_sustained_pressure_limits_bulk_and_silence_releases_it() {
        let t = Instant::now();
        let q = AppQueue::default();
        for n in 0..=30 {
            assert_eq!(q.pace(t + ms(n * 10), 16_384), Duration::ZERO);
        }
        *q.pressure.lock().unwrap() = Some(t + ms(310));
        assert_eq!(q.pace(t + ms(310), 16384), Duration::ZERO);
        let wait = q.pace(t + ms(310), 16384);
        assert!(wait > ms(10) && wait < ms(12));
        for n in 32..91 {
            assert!(q.pace(t + ms(n * 10), 16384) <= MAX_WAIT);
        }
        assert_eq!(q.pace(t + ms(910), 16384), Duration::ZERO);
        assert_eq!(q.pace(t + ms(910), 16384), Duration::ZERO);
    }

    #[test]
    fn one_budget_for_downloads_and_no_compounding_cuts() {
        let t = Instant::now();
        let q = AppQueue::default();
        for n in 0..30 {
            q.pace(t + ms(n * 10), 16384);
        }
        for n in 0..100 {
            let at = t + ms(300 + n * 12);
            *q.pressure.lock().unwrap() = Some(at);
            q.pace(at, 8192);
            let delay = q.pace(at, 8192);
            assert!(delay >= ms(5) && delay < ms(6));
        }
        assert_eq!(q.pace(t + ms(3000), 16384), Duration::ZERO);
        assert_eq!(q.downloads.lock().unwrap().rate, 0);
    }

    #[test]
    fn sparse_traffic_never_inherits_a_bulk_delay() {
        let t = Instant::now();
        let q = AppQueue::default();
        *q.pressure.lock().unwrap() = Some(t);
        for n in 0..50 {
            assert_eq!(q.pace(t + ms(n * 10), 128), Duration::ZERO);
        }
    }

    #[test]
    fn healthy_traffic_holds_headroom_briefly_but_other_apps_cannot_renew_it() {
        let q = Arc::new(AppQueue::default());
        let game = Monitor::new(q.clone(), true);
        let voice = Monitor::new(q.clone(), false);
        let t = Instant::now();
        for (i, d) in [5, 35, 35, 35].into_iter().enumerate() {
            let at = t + ms(i as u64 * 50);
            game.sample(at, at + ms(d));
        }
        for i in 1..=8 {
            let at = t + ms(150 + i * 400);
            game.sample(at, at + ms(5));
        }
        let last = Some(t + ms(2950));
        assert_eq!(*q.pressure.lock().unwrap(), last);
        for i in 1..=8 {
            let at = t + ms(3350 + i * 100);
            voice.sample(at, at + ms(15));
        }
        game.sample(t + ms(4200), t + ms(4210));
        assert_eq!(*q.pressure.lock().unwrap(), last);
    }

    #[test]
    fn small_chunks_share_a_timer_without_losing_their_cost() {
        let q = AppQueue::default();
        let now = Instant::now();
        q.downloads.lock().unwrap().rate = 10_000_000;
        *q.pressure.lock().unwrap() = Some(now);
        for _ in 0..20 {
            assert_eq!(q.pace(now, 900), Duration::ZERO);
        }
        assert_eq!(q.pace(now, 900), ms(2));
    }
}
