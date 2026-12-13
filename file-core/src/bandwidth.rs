//! A byte budget charged before network I/O. A shared clock also covers
//! simultaneous transfers. No timer or credit accumulates while idle.
use std::time::{Duration, Instant};

#[derive(Default, Clone)]
pub struct RateClock {
    next: Option<Instant>,
    rate: u32,
}

impl RateClock {
    /// Call under a short lock. Sleep outside it, using a blocking worker
    /// or an async timer as appropriate. Zero means no rate limit.
    pub fn reserve(&mut self, now: Instant, bytes: usize, kib_s: u32) -> Duration {
        if self.rate != kib_s {
            self.rate = kib_s;
            self.next = None;
        }
        if kib_s == 0 || bytes == 0 {
            return Duration::ZERO;
        }
        let cost = Duration::from_secs_f64(bytes as f64 / (f64::from(kib_s) * 1024.0));
        // Account for time already spent on an SSH round trip. Only this
        // block can benefit from it, never a backlog of future transfers.
        let base = self
            .next
            .filter(|last| now.saturating_duration_since(*last) < Duration::from_secs(1))
            .unwrap_or(now);
        let next = (base + cost).max(now);
        self.next = Some(next);
        next.duration_since(now)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Upload,
    Download,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_spent_waiting_for_a_reply_counts_towards_the_limit() {
        let mut clock = RateClock::default();
        let start = Instant::now();
        assert_eq!(
            clock.reserve(start, 131072, 1024),
            Duration::from_millis(125)
        );
        assert_eq!(
            clock.reserve(start + Duration::from_millis(205), 131072, 1024),
            Duration::from_millis(45)
        );
    }

    #[test]
    fn concurrent_transfers_share_one_budget_without_idle_credit() {
        let start = Instant::now();
        let mut clock = RateClock::default();
        for n in 1..=16 {
            assert_eq!(
                clock.reserve(start, 65536, 1024),
                Duration::from_micros(n * 62500)
            );
        }
        let after = start + Duration::from_secs(30);
        assert_eq!(
            clock.reserve(after, 32768, 1024),
            Duration::from_micros(31250)
        );
        assert_eq!(clock.reserve(after, 32768, 256), Duration::from_millis(125));
        assert_eq!(clock.reserve(after, 32768, 0), Duration::ZERO);
    }
}
