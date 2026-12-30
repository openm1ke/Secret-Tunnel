//! Sample from the existing desktop worker. Wall-clock corrections must not
//! look like a wake, and neither a wake nor a route hint proves SSH failed.
use std::time::{Duration, Instant};

// Darwin notify_keys.h, kNotifySCNetworkChange. Check the shared token from
// the existing worker rather than subscribing to an SSID or polling ifconfig.
extern "C" {
    fn notify_register_check(name: *const libc::c_char, token: *mut libc::c_int) -> u32;
    fn notify_check(token: libc::c_int, changed: *mut libc::c_int) -> u32;
    fn notify_cancel(token: libc::c_int) -> u32;
}

struct NetworkHint(Option<libc::c_int>);

impl Default for NetworkHint {
    fn default() -> Self {
        let mut token = 0;
        let result = unsafe {
            notify_register_check(
                c"com.apple.system.config.network_change".as_ptr(),
                &mut token,
            )
        };
        let hint = Self((result == 0).then_some(token));
        // The first read establishes the baseline.
        hint.changed();
        hint
    }
}

impl NetworkHint {
    fn changed(&self) -> bool {
        let Some(token) = self.0 else { return false };
        let mut changed = 0;
        let result = unsafe { notify_check(token, &mut changed) };
        result == 0 && changed != 0
    }
}

impl Drop for NetworkHint {
    fn drop(&mut self) {
        if let Some(token) = self.0 {
            unsafe {
                notify_cancel(token);
            }
        }
    }
}

fn clock_ms(clock: libc::clockid_t) -> Option<u64> {
    let mut stamp: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(clock, &mut stamp) } != 0 {
        return None;
    }
    Some(stamp.tv_sec as u64 * 1000 + stamp.tv_nsec as u64 / 1_000_000)
}

#[derive(Default)]
pub(crate) struct Monitor {
    network: NetworkHint,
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
            if self.network.changed() {
                self.schedule(now);
            }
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
            self.schedule(now);
        }
    }

    fn schedule(&mut self, now: Instant) {
        // Coalesce sleep, link loss and route discovery. A noisy interface
        // must not postpone an already pending verification indefinitely.
        self.check_at.get_or_insert(now + Duration::from_secs(1));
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

    #[test]
    fn wifi_burst_including_wake_checks_once_then_accepts_a_new_path() {
        let now = Instant::now();
        let mut monitor = Monitor::default();
        monitor.sample(now, 0);
        monitor.schedule(now);
        monitor.sample(now + Duration::from_millis(200), 60_000);
        monitor.schedule(now + Duration::from_millis(700));
        monitor.sampled = Some(now + Duration::from_millis(700));
        assert!(!monitor.due(now + Duration::from_millis(800)));
        assert!(monitor.due(now + Duration::from_secs(1)));
        monitor.acknowledged();
        assert!(!monitor.due(now + Duration::from_secs(1)));
        monitor.schedule(now + Duration::from_secs(3));
        assert_eq!(monitor.check_at, Some(now + Duration::from_secs(4)));
    }

    #[test]
    fn darwin_network_hint_can_be_registered() {
        let monitor = Monitor::default();
        assert!(monitor.network.0.is_some());
    }
}
