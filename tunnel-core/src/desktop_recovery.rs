//! Desktop's existing session controller delegates timing to the mobile-shared reducer.
use crate::recovery_policy::{RetryEvent, RetryState, RetryTiming};
use secret_tunnel_session_control::RetryPolicy;
use std::time::{Duration, Instant};

pub struct DesktopRetry {
    origin: Instant,
    state: RetryState,
}
impl Default for DesktopRetry {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            state: RetryState::default(),
        }
    }
}
impl DesktopRetry {
    fn millis(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.origin)
            .as_millis()
            .min(u64::MAX as u128) as u64
    }
}
impl RetryPolicy for DesktopRetry {
    fn reset(&mut self) {
        self.state = RetryState::default();
    }
    fn published(&mut self, now: Instant) {
        self.state = self
            .state
            .clone()
            .apply(
                RetryEvent::Healthy {
                    now: self.millis(now),
                },
                None,
            )
            .state;
    }
    fn healthy(&mut self, now: Instant) {
        self.published(now);
    }
    fn failed(
        &mut self,
        generation: u64,
        retry: Option<Duration>,
        now: Instant,
    ) -> Option<Duration> {
        let now_ms = self.millis(now);
        let timing = RetryTiming {
            base_ms: retry.unwrap_or_default().as_millis().min(30_000) as u64,
            maximum_ms: 30_000,
            maximum_shift: 5,
            jitter_seed: Some(generation.wrapping_mul(37)),
        };
        self.state = self
            .state
            .clone()
            .apply_with_timing(
                RetryEvent::Failed {
                    now: now_ms,
                    terminal: retry.is_none(),
                },
                None,
                timing,
            )
            .state;
        retry.map(|_| Duration::from_millis(self.state.next_attempt_at.saturating_sub(now_ms)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secret_tunnel_session_control::{Phase, PolicyController};
    #[test]
    fn shared_profile_matches_legacy_desktop_timing_through_long_outages_and_health() {
        for base in [0, 1, 1000, 2000, 30000, 60000] {
            let mut shared = DesktopRetry::default();
            let mut legacy = secret_tunnel_session_control::LegacyRetry::default();
            let now = Instant::now();
            for index in 0..100 {
                let at = now + Duration::from_secs(index * 60);
                assert_eq!(
                    shared.failed(23, Some(Duration::from_millis(base)), at),
                    legacy.failed(23, Some(Duration::from_millis(base)), at)
                );
                if index % 7 == 0 {
                    shared.published(at);
                    legacy.published(at);
                    shared.healthy(at + Duration::from_secs(10));
                    legacy.healthy(at + Duration::from_secs(10));
                }
            }
        }
    }
    #[test]
    fn desktop_schedule_preserves_user_delay_ceiling_and_jitter() {
        let mut policy = DesktopRetry::default();
        let start = Instant::now();
        for (index, delay) in [2000, 4000, 8000, 16000, 30000, 30000]
            .into_iter()
            .enumerate()
        {
            let actual = policy
                .failed(
                    7,
                    Some(Duration::from_secs(2)),
                    start + Duration::from_secs(index as u64 * 60),
                )
                .unwrap();
            assert_eq!(
                actual.as_millis(),
                delay + ((7 * 37 + (index as u128 + 1) * 17) % 251)
            );
        }
    }
    #[test]
    fn desktop_stable_health_resets_policy_but_a_brief_publish_does_not() {
        let mut policy = DesktopRetry::default();
        let now = Instant::now();
        policy.failed(1, Some(Duration::from_secs(1)), now);
        policy.published(now + Duration::from_secs(2));
        policy.healthy(now + Duration::from_secs(3));
        assert_eq!(policy.state.failures, 1);
        policy.healthy(now + Duration::from_secs(12));
        assert_eq!(policy.state.failures, 0);
    }
    #[test]
    fn controller_stop_rejects_late_failure_and_success_using_shared_policy() {
        let control: PolicyController<_, DesktopRetry> = PolicyController::default();
        assert!(control.request("old"));
        let generation = control.attempt(Instant::now()).unwrap().generation;
        control.failed(
            generation,
            "temporary".into(),
            Some(Duration::from_secs(2)),
            Instant::now(),
        );
        control.cancel();
        control.stopped();
        assert!(control.request("new"));
        control.failed(generation, "late".into(), None, Instant::now());
        assert!(!control.publish(generation, || panic!("stale install")));
        assert_eq!(control.snapshot().phase, Phase::Starting);
        assert_eq!(control.snapshot().plan, Some("new"));
    }
    #[test]
    fn terminal_desktop_failure_does_not_restart_without_explicit_request() {
        let control: PolicyController<_, DesktopRetry> = PolicyController::default();
        control.request(());
        let generation = control.attempt(Instant::now()).unwrap().generation;
        control.failed(generation, "trust failed".into(), None, Instant::now());
        assert_eq!(control.snapshot().phase, Phase::Failed);
        assert!(control
            .attempt(Instant::now() + Duration::from_secs(100))
            .is_none());
        assert!(control.request(()));
    }
}
