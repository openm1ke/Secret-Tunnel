//! The same route decision on desktop and Android; time is supplied monotonically.
#[derive(Clone, Debug, Default)]
pub struct Failover {
    pub enabled: bool,
    pub backup: bool,
    pub switches: u32,
    pub failures: u32,
    switched_at: Option<u64>,
    healthy_since: Option<u64>,
}
impl Failover {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }
    pub fn healthy(&mut self, now: u64) {
        let since = *self.healthy_since.get_or_insert(now);
        if now.saturating_sub(since) >= 10_000 {
            self.failures = 0;
        }
    }
    pub fn failed(&mut self, retryable: bool, now: u64) -> bool {
        self.route_failure(retryable, now, false)
    }

    /// The established primary chain already spent a full liveness window
    /// without a response. Avoid another nested handshake on the same path.
    /// The next connection still has to verify every pin and authenticate.
    pub fn chain_heartbeat_timeout(&mut self, now: u64) -> bool {
        self.route_failure(true, now, !self.backup)
    }

    /// The caller verified a terminal heartbeat timeout on the current,
    /// established route. Both directions still respect the switch cooldown.
    pub fn established_heartbeat_timeout(&mut self, now: u64) -> bool {
        self.route_failure(true, now, true)
    }

    fn route_failure(&mut self, retryable: bool, now: u64, confirmed_timeout: bool) -> bool {
        self.healthy_since = None;
        if !self.enabled || !retryable {
            return false;
        }
        self.failures = self.failures.saturating_add(1);
        if (!confirmed_timeout && self.failures < 2)
            || self
                .switched_at
                .is_some_and(|at| now.saturating_sub(at) < 30_000)
        {
            return false;
        }
        self.backup = !self.backup;
        self.failures = 0;
        self.switches = self.switches.saturating_add(1);
        self.switched_at = Some(now);
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn established_chain_timeout_is_not_a_generic_retry_or_a_failback() {
        let mut off = Failover::new(false);
        assert!(!off.chain_heartbeat_timeout(1000));
        let mut f = Failover::new(true);
        assert!(f.chain_heartbeat_timeout(40000));
        assert!(f.backup);
        assert!(!f.chain_heartbeat_timeout(41000));
        assert!(!f.failed(true, 69000));
        assert!(f.failed(true, 70000));
        assert!(!f.backup);
        assert!(!f.chain_heartbeat_timeout(71000));
        assert!(!f.failed(false, 102000));
        assert!(!f.backup);
        assert_eq!(f.switches, 2);
    }
    #[test]
    fn confirmed_stall_can_retire_either_route_but_never_bypasses_cooldown() {
        let mut off = Failover::new(false);
        assert!(!off.established_heartbeat_timeout(0));
        let mut f = Failover::new(true);
        assert!(f.established_heartbeat_timeout(40_000));
        assert!(f.backup);
        f.healthy(41_000);
        f.healthy(52_000);
        assert!(f.backup);
        assert!(!f.established_heartbeat_timeout(69_999));
        assert!(f.backup);
        assert!(f.established_heartbeat_timeout(70_000));
        assert!(!f.backup);
        assert!(!f.failed(true, 101_000));
        assert!(!f.failed(false, 102_000));
        assert_eq!(f.switches, 2);
    }

    #[test]
    fn two_failures_switch_but_terminal_errors_never_bypass_trust() {
        let mut f = Failover::new(true);
        assert!(!f.failed(true, 0));
        assert!(!f.failed(false, 1000));
        assert!(!f.backup);
        assert!(f.failed(true, 2000));
        assert!(f.backup);
        for now in [3000, 4000, 31000] {
            assert!(!f.failed(true, now));
        }
        assert!(f.failed(true, 32000));
        assert!(!f.backup);
    }
    #[test]
    fn recovery_does_not_auto_return_and_short_lived_sessions_keep_the_streak() {
        let mut f = Failover::new(true);
        f.failed(true, 0);
        f.healthy(1000);
        f.healthy(2000);
        assert!(f.failed(true, 3000));
        f.healthy(4000);
        f.healthy(14000);
        assert!(f.backup);
        assert_eq!(f.failures, 0);
        assert!(!f.failed(true, 40000));
        assert!(f.failed(true, 41000));
        let mut off = Failover::default();
        for n in 0..10 {
            assert!(!off.failed(true, n * 30000));
        }
    }
}
