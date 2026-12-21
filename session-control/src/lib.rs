//! Desired session state, independent of a UI poll or network operation.
pub mod failover;
pub mod storage;
use std::sync::Mutex;
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Stopped,
    Starting,
    Running,
    Reconnecting,
    Stopping,
    Failed,
}
impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Reconnecting => "reconnecting",
            Self::Stopping => "stopping",
            Self::Failed => "failed",
        }
    }
}
#[derive(Clone)]
pub struct Snapshot<P, E = ()> {
    pub generation: u64,
    pub plan: Option<P>,
    pub phase: Phase,
    pub error: String,
    pub error_code: Option<E>,
    pub retry_in_ms: u64,
}
/// Native owners may inject the shared engine's policy without a dependency cycle.
pub trait RetryPolicy: Default + Send {
    fn reset(&mut self);
    fn published(&mut self, now: Instant);
    fn healthy(&mut self, now: Instant);
    fn failed(
        &mut self,
        generation: u64,
        retry: Option<Duration>,
        now: Instant,
    ) -> Option<Duration>;
}
/// Compatibility default for consumers that have not adopted the engine reducer.
#[derive(Default)]
pub struct LegacyRetry {
    failures: u32,
    running_since: Option<Instant>,
}
impl RetryPolicy for LegacyRetry {
    fn reset(&mut self) {
        *self = Self::default();
    }
    fn published(&mut self, now: Instant) {
        self.running_since = Some(now);
    }
    fn healthy(&mut self, now: Instant) {
        if self
            .running_since
            .is_some_and(|since| now.saturating_duration_since(since) >= Duration::from_secs(10))
        {
            self.failures = 0;
        }
    }
    fn failed(&mut self, generation: u64, retry: Option<Duration>, _: Instant) -> Option<Duration> {
        self.running_since = None;
        self.failures = self.failures.saturating_add(1);
        retry.map(|base| {
            let base = base.as_millis().min(30000) as u64;
            let delay = base
                .saturating_mul(1u64 << self.failures.min(6).saturating_sub(1))
                .min(30000);
            let jitter = generation
                .wrapping_mul(37)
                .wrapping_add(self.failures as u64 * 17)
                % 251;
            Duration::from_millis(delay + jitter)
        })
    }
}
struct State<P, R, E> {
    snapshot: Snapshot<P, E>,
    in_flight: bool,
    retry_at: Instant,
    policy: R,
}
pub struct PolicyController<P, R: RetryPolicy, E = ()> {
    state: Mutex<State<P, R, E>>,
}
pub type Controller<P> = PolicyController<P, LegacyRetry>;
impl<P: Clone, R: RetryPolicy, E: Clone> Default for PolicyController<P, R, E> {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                snapshot: Snapshot {
                    generation: 0,
                    plan: None,
                    phase: Phase::Stopped,
                    error: String::new(),
                    error_code: None,
                    retry_in_ms: 0,
                },
                in_flight: false,
                retry_at: Instant::now(),
                policy: R::default(),
            }),
        }
    }
}
impl<P: Clone, R: RetryPolicy, E: Clone> PolicyController<P, R, E> {
    pub fn snapshot(&self) -> Snapshot<P, E> {
        let state = self.state.lock().unwrap();
        let mut snapshot = state.snapshot.clone();
        snapshot.retry_in_ms = if snapshot.phase == Phase::Reconnecting {
            state
                .retry_at
                .saturating_duration_since(Instant::now())
                .as_millis() as u64
        } else {
            0
        };
        snapshot
    }
    pub fn request(&self, plan: P) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.snapshot.plan.is_some() {
            return false;
        }
        state.snapshot.generation += 1;
        state.snapshot.plan = Some(plan);
        state.snapshot.phase = Phase::Starting;
        state.snapshot.error.clear();
        state.snapshot.error_code = None;
        state.in_flight = false;
        state.policy.reset();
        state.retry_at = Instant::now();
        true
    }
    pub fn cancel(&self) {
        let mut state = self.state.lock().unwrap();
        state.snapshot.generation += 1;
        state.snapshot.plan = None;
        state.snapshot.phase = Phase::Stopping;
        state.snapshot.error.clear();
        state.snapshot.error_code = None;
        state.in_flight = false;
        state.policy.reset();
    }
    pub fn stopped(&self) {
        let mut state = self.state.lock().unwrap();
        if state.snapshot.plan.is_none() && state.snapshot.phase == Phase::Stopping {
            state.snapshot.phase = Phase::Stopped;
        }
    }
    pub fn current(&self, generation: u64) -> bool {
        let state = self.state.lock().unwrap();
        state.snapshot.generation == generation && state.snapshot.plan.is_some()
    }
    pub fn attempt(&self, now: Instant) -> Option<Snapshot<P, E>> {
        let mut state = self.state.lock().unwrap();
        if state.in_flight
            || state.snapshot.plan.is_none()
            || !matches!(state.snapshot.phase, Phase::Starting | Phase::Reconnecting)
            || now < state.retry_at
        {
            return None;
        }
        state.in_flight = true;
        Some(state.snapshot.clone())
    }
    /// Install the ready runtime atomically against Stop. The closure must not block.
    pub fn publish(&self, generation: u64, install: impl FnOnce()) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.in_flight
            || state.snapshot.generation != generation
            || state.snapshot.plan.is_none()
        {
            return false;
        }
        install();
        state.in_flight = false;
        state.snapshot.phase = Phase::Running;
        state.snapshot.error.clear();
        state.snapshot.error_code = None;
        state.policy.published(Instant::now());
        true
    }

    /// Publishing a process which immediately exits must not reset its backoff.
    pub fn healthy(&self, generation: u64, now: Instant) {
        let mut state = self.state.lock().unwrap();
        if state.snapshot.generation == generation && state.snapshot.phase == Phase::Running {
            state.policy.healthy(now);
        }
    }
    pub fn failed(&self, generation: u64, error: String, retry: Option<Duration>, now: Instant) {
        self.failed_with_code(generation, error, None, retry, now)
    }
    pub fn failed_with_code(
        &self,
        generation: u64,
        error: String,
        code: Option<E>,
        retry: Option<Duration>,
        now: Instant,
    ) {
        let mut state = self.state.lock().unwrap();
        if state.snapshot.generation != generation || state.snapshot.plan.is_none() {
            return;
        }
        // A transport and its listener may report the same loss concurrently.
        // Keep the scheduled deadline, but never suppress a terminal failure.
        if retry.is_some() && !state.in_flight && state.snapshot.phase == Phase::Reconnecting {
            return;
        }
        state.in_flight = false;
        state.snapshot.error = error;
        state.snapshot.error_code = code;
        if let Some(delay) = state.policy.failed(generation, retry, now) {
            state.retry_at = now + delay;
            state.snapshot.phase = Phase::Reconnecting;
        } else {
            state.snapshot.plan = None;
            state.snapshot.phase = Phase::Failed;
        }
    }
}
pub fn retryable(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    ![
        "authentication failed",
        "public key authentication",
        "permission denied",
        "unknown server key",
        "rejected the server host key",
        "host key verification failed",
        "stmux003 server agent required",
        "cannot load ssh key",
        "ssh key file not found",
        "encrypted private key",
        "ssh_key_",
        "invalid",
        "already occupied",
        "cannot bind",
        "agent_missing:",
        "agent_not_executable:",
        "agent_incompatible:",
        "agent_invalid_response:",
        "agent_resource_limit:",
        "agent_check_failed:",
    ]
    .iter()
    .any(|word| error.contains(word))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn briefly_running_sessions_do_not_reset_the_failure_backoff() {
        let control = Controller::default();
        control.request(());
        let start = Instant::now();
        let generation = control.attempt(start).unwrap().generation;
        control.failed(
            generation,
            "first failure".into(),
            Some(Duration::from_secs(1)),
            start,
        );
        control.attempt(start + Duration::from_secs(2)).unwrap();
        control.publish(generation, || {});
        let published = control.state.lock().unwrap().policy.running_since.unwrap();
        control.healthy(generation, published + Duration::from_secs(1));
        let failed = published + Duration::from_secs(2);
        control.failed(
            generation,
            "second failure".into(),
            Some(Duration::from_secs(1)),
            failed,
        );
        assert!(control.attempt(failed + Duration::from_secs(2)).is_none());
        assert!(control.attempt(failed + Duration::from_secs(3)).is_some());
    }

    #[test]
    fn a_stable_session_resets_backoff_but_stale_observers_cannot() {
        let control = Controller::default();
        control.request(());
        let start = Instant::now();
        let generation = control.attempt(start).unwrap().generation;
        control.failed(
            generation,
            "first failure".into(),
            Some(Duration::from_secs(1)),
            start,
        );
        control.attempt(start + Duration::from_secs(2)).unwrap();
        control.publish(generation, || {});
        let published = control.state.lock().unwrap().policy.running_since.unwrap();
        control.healthy(generation + 1, published + Duration::from_secs(60));
        assert_eq!(control.state.lock().unwrap().policy.failures, 1);
        control.healthy(generation, published + Duration::from_secs(10));
        assert_eq!(control.state.lock().unwrap().policy.failures, 0);
        let failed = published + Duration::from_secs(11);
        control.failed(
            generation,
            "later failure".into(),
            Some(Duration::from_secs(1)),
            failed,
        );
        assert!(control.attempt(failed + Duration::from_secs(2)).is_some());
    }
    #[test]
    fn stop_cancels_backoff_and_stale_completion() {
        let control = Controller::default();
        assert!(control.request("original"));
        let attempt = control.attempt(Instant::now()).unwrap();
        control.failed(
            attempt.generation,
            "network".into(),
            Some(Duration::from_secs(1)),
            Instant::now(),
        );
        control.cancel();
        assert!(control
            .attempt(Instant::now() + Duration::from_secs(90))
            .is_none());
        assert!(!control.publish(attempt.generation, || panic!("Stale runtime installed")));
        control.failed(
            attempt.generation,
            "late error".into(),
            None,
            Instant::now(),
        );
        control.stopped();
        assert_eq!(control.snapshot().phase, Phase::Stopped);
        assert!(control.request("new"));
        assert!(!control.publish(attempt.generation, || panic!(
            "Old generation replaced a new session"
        )));
    }
    #[test]
    fn retries_continue_and_keep_the_original_profile_without_polling() {
        let control = Controller::default();
        assert!(control.request(String::from("profile-a")));
        assert!(!control.request(String::from("profile-b")));
        let start = Instant::now();
        for n in 0..8 {
            let attempt = control
                .attempt(start + Duration::from_secs(n * 60))
                .unwrap();
            assert_eq!(attempt.plan.as_deref(), Some("profile-a"));
            control.failed(
                attempt.generation,
                "network".into(),
                Some(Duration::from_secs(1)),
                start + Duration::from_secs(n * 60),
            );
        }
        let attempt = control.attempt(start + Duration::from_secs(600)).unwrap();
        let mut installed = false;
        assert!(control.publish(attempt.generation, || installed = true));
        assert!(installed);
        assert_eq!(control.snapshot().phase, Phase::Running);
    }
    #[test]
    fn terminal_errors_do_not_retry_until_an_explicit_start() {
        let control = Controller::default();
        control.request(());
        let attempt = control.attempt(Instant::now()).unwrap();
        control.failed(
            attempt.generation,
            "key changed".into(),
            None,
            Instant::now(),
        );
        assert_eq!(control.snapshot().phase, Phase::Failed);
        assert!(control
            .attempt(Instant::now() + Duration::from_secs(90))
            .is_none());
        assert!(control.request(()));
        assert!(!retryable("Embedded SSH public key authentication failed"));
        assert!(!retryable("SSH_KEY_LOCKED: unlock the key"));
        assert!(!retryable("SSH_KEY_UNAVAILABLE: file not found"));
        assert!(!retryable("STMUX003 server agent required: old agent"));
        assert!(!retryable("Host key verification failed."));
        assert!(retryable("Connection reset by peer"));
        assert!(!retryable("AGENT_MISSING: install agent"));
        assert!(!retryable("AGENT_INCOMPATIBLE: STMUX003 required"));
        assert!(retryable("AGENT_CHECK_TIMEOUT: check timed out"));
    }
}

#[cfg(test)]
mod publication_tests {
    use super::*;

    #[test]
    fn concurrent_disconnects_schedule_only_one_retry() {
        let control = Controller::default();
        control.request(());
        let now = Instant::now();
        let generation = control.attempt(now).unwrap().generation;
        assert!(control.publish(generation, || {}));
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    barrier.wait();
                    control.failed(generation, "lost".into(), Some(Duration::from_secs(1)), now);
                });
            }
        });
        // The first delay includes up to 250ms jitter. A duplicate would double it.
        assert!(control.attempt(now + Duration::from_millis(1250)).is_some());
    }

    #[test]
    fn terminal_error_wins_even_during_backoff() {
        let control = Controller::default();
        control.request(());
        let now = Instant::now();
        let generation = control.attempt(now).unwrap().generation;
        control.failed(generation, "lost".into(), Some(Duration::from_secs(1)), now);
        control.failed(generation, "trust".into(), None, now);
        control.failed(generation, "late".into(), Some(Duration::from_secs(1)), now);
        assert_eq!(control.snapshot().phase, Phase::Failed);
        assert_eq!(control.snapshot().error, "trust");
        assert!(control.attempt(now + Duration::from_secs(60)).is_none());
    }

    #[test]
    fn rejects_duplicate_completion() {
        let control = Controller::default();
        control.request(());
        let attempt = control.attempt(Instant::now()).unwrap();
        assert!(control.publish(attempt.generation, || {}));
        assert!(!control.publish(attempt.generation, || panic!("duplicate install")));
    }

    #[test]
    fn rejects_late_success_during_backoff() {
        let control = Controller::default();
        control.request(());
        let now = Instant::now();
        let attempt = control.attempt(now).unwrap();
        control.failed(
            attempt.generation,
            "lost".into(),
            Some(Duration::from_secs(1)),
            now,
        );
        assert!(!control.publish(attempt.generation, || panic!("lost attempt installed")));
        assert_eq!(control.snapshot().phase, Phase::Reconnecting);
    }

    #[test]
    fn concurrent_owners_and_replaced_plan() {
        let control = PolicyController::<_, LegacyRetry, u8>::default();
        assert!(control.request("old"));
        let winners = std::thread::scope(|scope| {
            let jobs = (0..8)
                .map(|_| scope.spawn(|| control.attempt(Instant::now())))
                .collect::<Vec<_>>();
            jobs.into_iter()
                .filter_map(|job| job.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(winners.len(), 1);
        let old = winners[0].generation;
        control.failed_with_code(
            old,
            "lost".into(),
            Some(7),
            Some(Duration::from_secs(1)),
            Instant::now(),
        );
        assert_eq!(control.snapshot().error_code, Some(7));
        control.cancel();
        assert!(control.request("new"));
        let next = control.attempt(Instant::now()).unwrap();
        assert_eq!(next.error_code, None);
        assert!(!control.publish(old, || panic!("old plan installed")));
        control.failed_with_code(old, "stale".into(), Some(8), None, Instant::now());
        assert!(control.publish(next.generation, || {}));
        assert_eq!(control.snapshot().plan, Some("new"));
        assert_eq!(control.snapshot().error_code, None);
    }

    #[test]
    fn external_ssh_text_is_only_a_backoff_hint() {
        assert!(!retryable("Host key verification failed."));
        assert!(!retryable("Permission denied (publickey)."));
        assert!(retryable("ssh exited with exit status: 255"));
        assert!(retryable("Проверка ключа хоста не пройдена"));
    }
}
