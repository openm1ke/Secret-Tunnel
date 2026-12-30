//! Sample from the existing desktop worker. Wall-clock corrections must not
//! look like a wake, and neither a wake nor a route hint proves SSH failed.
use std::time::{Duration, Instant};

fn clock_ms(clock: libc::clockid_t) -> Option<u64> {
    let mut stamp: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(clock, &mut stamp) } != 0 {
        return None;
    }
    Some(stamp.tv_sec as u64 * 1000 + stamp.tv_nsec as u64 / 1_000_000)
}

#[derive(Default)]
pub(crate) struct Monitor {
    sampled: Option<Instant>,
    asleep_ms: Option<u64>,
    check_at: Option<Instant>,
}

impl Monitor {
    pub fn due(&mut self, now: Instant) -> bool {
        if self
            .sampled
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            self.sampled = Some(now);
            if let (Some(continuous), Some(awake)) = (
                clock_ms(libc::CLOCK_MONOTONIC_RAW),
                clock_ms(libc::CLOCK_UPTIME_RAW),
            ) {
                self.sample(now, continuous.saturating_sub(awake));
            }
        }
        self.check_at.is_some_and(|at| now >= at)
    }

    fn sample(&mut self, now: Instant, asleep: u64) {
        if self
            .asleep_ms
            .replace(asleep)
            .is_some_and(|prev| asleep.saturating_sub(prev) >= 2000)
        {
            self.check_at = Some(now + Duration::from_secs(1));
        }
    }

    pub fn acknowledged(&mut self) {
        self.check_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sleep_schedules_one_check_after_settling_without_wall_clock() {
        let start = Instant::now();
        let mut monitor = Monitor::default();
        monitor.sample(start, 900_000);
        monitor.sample(start + Duration::from_secs(90), 900_001);
        assert!(monitor.check_at.is_none());
        let wake = start + Duration::from_secs(91);
        monitor.sample(wake, 990_001);
        monitor.sampled = Some(wake);
        assert!(!monitor.due(wake));
        monitor.sampled = Some(wake + Duration::from_secs(1));
        assert!(monitor.due(wake + Duration::from_secs(1)));
        monitor.acknowledged();
        monitor.sample(wake + Duration::from_secs(2), 990_002);
        assert!(monitor.check_at.is_none());
    }
}
