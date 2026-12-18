//! Pure monotonic recovery decisions. Native owners keep sockets, VPN routes and clocks.
use crate::drive::error::{DriveError, ErrorCode};
use serde::{Deserialize, Serialize};

pub const VERSION: u16 = 1;
const STABLE_MS: u64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryAction {
    Healthy,
    Wait,
    ReconnectSsh,
    RestartEngine,
    NeedsUser,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryState {
    pub failures: usize,
    pub next_attempt_at: u64,
    pub needs_user: bool,
    pub healthy_since: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryDecision {
    pub state: RetryState,
    pub action: RetryAction,
    pub delay_ms: u64,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RetryEvent {
    Reset,
    Healthy { now: u64 },
    Poll { now: u64, ssh: bool, engine: bool },
    Failed { now: u64, terminal: bool },
    Delay { now: u64 },
}
/// Platform timing profile. Mobile keeps its existing bounded schedule; desktop
/// keeps the user's base delay, 30-second ceiling and deterministic small jitter.
#[derive(Clone, Copy)]
pub struct RetryTiming {
    pub base_ms: u64,
    pub maximum_ms: u64,
    pub maximum_shift: u32,
    pub jitter_seed: Option<u64>,
}
impl Default for RetryTiming {
    fn default() -> Self {
        Self {
            base_ms: 1000,
            maximum_ms: 15_000,
            maximum_shift: 4,
            jitter_seed: None,
        }
    }
}
impl RetryState {
    fn healthy(&mut self, now: u64) {
        let since = *self.healthy_since.get_or_insert(now);
        // A terminal trust/auth failure can only be cleared by explicit reset.
        if !self.needs_user && now.saturating_sub(since) >= STABLE_MS {
            *self = Self::default();
        }
    }
    pub fn delay(&self, now: u64) -> u64 {
        let remaining = self.next_attempt_at.saturating_sub(now);
        if !self.needs_user && (1..1000).contains(&remaining) {
            remaining
        } else {
            1000
        }
    }
    pub fn apply(self, event: RetryEvent, max_failures: Option<usize>) -> RetryDecision {
        self.apply_with_timing(event, max_failures, RetryTiming::default())
    }
    pub fn apply_with_timing(
        mut self,
        event: RetryEvent,
        max_failures: Option<usize>,
        timing: RetryTiming,
    ) -> RetryDecision {
        let (now, action) = match event {
            RetryEvent::Reset => {
                self = Self::default();
                (0, RetryAction::Wait)
            }
            RetryEvent::Healthy { now } => {
                self.healthy(now);
                (
                    now,
                    if self.needs_user {
                        RetryAction::NeedsUser
                    } else {
                        RetryAction::Healthy
                    },
                )
            }
            RetryEvent::Poll { now, ssh, engine } => {
                let action = if self.needs_user {
                    RetryAction::NeedsUser
                } else if ssh && engine {
                    self.healthy(now);
                    RetryAction::Healthy
                } else {
                    self.healthy_since = None;
                    if now < self.next_attempt_at {
                        RetryAction::Wait
                    } else if !ssh {
                        RetryAction::ReconnectSsh
                    } else {
                        RetryAction::RestartEngine
                    }
                };
                (now, action)
            }
            RetryEvent::Failed { now, terminal } => {
                self.failures = self.failures.saturating_add(1);
                self.healthy_since = None;
                self.needs_user |= terminal || max_failures.is_some_and(|max| self.failures >= max);
                let shift =
                    (self.failures.saturating_sub(1).min(63) as u32).min(timing.maximum_shift);
                let delay = timing
                    .base_ms
                    .saturating_mul(1_u64 << shift)
                    .min(timing.maximum_ms);
                let jitter = timing
                    .jitter_seed
                    .map(|seed| seed.wrapping_add((self.failures as u64).wrapping_mul(17)) % 251)
                    .unwrap_or(0);
                self.next_attempt_at = now.saturating_add(delay).saturating_add(jitter);
                (
                    now,
                    if self.needs_user {
                        RetryAction::NeedsUser
                    } else {
                        RetryAction::Wait
                    },
                )
            }
            RetryEvent::Delay { now } => (
                now,
                if self.needs_user {
                    RetryAction::NeedsUser
                } else {
                    RetryAction::Wait
                },
            ),
        };
        let delay_ms = self.delay(now);
        RetryDecision {
            state: self,
            action,
            delay_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeCause {
    MonitorPause,
    AndroidIdle,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WakeResume {
    pub cause: WakeCause,
    pub duration_ms: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WakeState {
    pub last_completed: Option<u64>,
    pub idle_since: Option<u64>,
    pub pending: Option<WakeResume>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WakeDecision {
    pub state: WakeState,
    pub resume: Option<WakeResume>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum WakeEvent {
    Observe {
        now: u64,
        idle: bool,
        can_resume: bool,
    },
    Completed {
        now: u64,
    },
    Connected {
        now: u64,
        idle: bool,
    },
}
impl WakeState {
    pub fn apply(mut self, event: WakeEvent, minimum_pause_ms: u64) -> WakeDecision {
        let mut resume = None;
        match event {
            WakeEvent::Observe {
                now,
                idle,
                can_resume,
            } => {
                if let Some(previous) = self.last_completed {
                    let gap = now.saturating_sub(previous);
                    if gap >= minimum_pause_ms && self.pending.is_none() {
                        self.pending = Some(WakeResume {
                            cause: WakeCause::MonitorPause,
                            duration_ms: gap,
                        });
                    }
                }
                if idle {
                    self.idle_since.get_or_insert(now);
                } else if let Some(since) = self.idle_since.take() {
                    let duration_ms = now.saturating_sub(since);
                    if duration_ms >= minimum_pause_ms {
                        self.pending = Some(WakeResume {
                            cause: WakeCause::AndroidIdle,
                            duration_ms,
                        });
                    }
                }
                // Doze maintenance windows must not consume retries or wake the CPU.
                if !idle && can_resume {
                    resume = self.pending.take();
                }
            }
            WakeEvent::Completed { now } => self.last_completed = Some(now),
            WakeEvent::Connected { now, idle } => {
                self.pending = None;
                self.last_completed = Some(now);
                self.idle_since = idle.then_some(now);
            }
        }
        WakeDecision {
            state: self,
            resume,
        }
    }
}

/// Compatibility boundary only. New callers should supply a typed failure class.
/// Keep desktop/Android legacy startup classifications together until all startup
/// paths preserve causes; never use this to turn a host-key failure into a retry.
pub fn legacy_terminal(error: &str) -> bool {
    let error = error.to_lowercase();
    !secret_tunnel_session_control::retryable(&error)
        || [
            "server host key rejected",
            "ключ сервера не подтверждён",
            "not permitted",
            "не разрешил vpn",
        ]
        .iter()
        .any(|marker| error.contains(marker))
}
fn default_pause() -> u64 {
    90_000
}
#[derive(Deserialize)]
#[serde(tag = "policy", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    Retry {
        state: RetryState,
        event: RetryEvent,
        max_failures: Option<usize>,
    },
    Wake {
        state: WakeState,
        event: WakeEvent,
        #[serde(default = "default_pause")]
        minimum_pause_ms: u64,
    },
    Classify { code: ErrorCode },
    ClassifyLegacy {
        error: String,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    version: u16,
    action: Input,
}
#[derive(Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
enum Output {
    Retry(RetryDecision),
    Wake(WakeDecision),
    Terminal(bool),
}
#[derive(Serialize)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
enum Body {
    Ok(Output),
    Error(DriveError),
}
#[derive(Serialize)]
struct Reply {
    version: u16,
    #[serde(flatten)]
    body: Body,
}
pub fn dispatch(raw: &str) -> String {
    let run = || -> Result<Output, DriveError> {
        if raw.len() > 16_384 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let call: Call = serde_json::from_str(raw).map_err(|_| ErrorCode::InvalidRequest)?;
        if call.version != VERSION {
            return Err(ErrorCode::UnsupportedVersion.into());
        }
        Ok(match call.action {
            Input::Retry {
                state,
                event,
                max_failures,
            } => Output::Retry(state.apply(event, max_failures)),
            Input::Wake {
                state,
                event,
                minimum_pause_ms,
            } => {
                if minimum_pause_ms == 0 {
                    return Err(ErrorCode::InvalidRequest.into());
                }
                Output::Wake(state.apply(event, minimum_pause_ms))
            }
            Input::Classify { code } => Output::Terminal(!code.retryable()),
            Input::ClassifyLegacy { error } => Output::Terminal(legacy_terminal(&error)),
        })
    };
    let body = match run() {
        Ok(value) => Body::Ok(value),
        Err(error) => Body::Error(error),
    };
    serde_json::to_string(&Reply {
        version: VERSION,
        body,
    })
    .unwrap_or_else(|_| "{\"version\":1,\"status\":\"error\",\"value\":{\"code\":\"internal\",\"message\":\"Core recovery error\"}}".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn poll(state: RetryState, now: u64, ssh: bool, engine: bool) -> RetryDecision {
        state.apply(RetryEvent::Poll { now, ssh, engine }, None)
    }
    #[test]
    fn shared_native_decision_fixtures_match_rust() {
        let contract: serde_json::Value = serde_json::from_str(include_str!(
            "../fixtures/recovery-policy/recovery-contract.json"
        ))
        .unwrap();
        for case in contract["cases"].as_array().unwrap() {
            let actual: serde_json::Value =
                serde_json::from_str(&dispatch(&case["request"].to_string())).unwrap();
            assert_eq!(actual, case["expected"], "{}", case["name"]);
        }
    }
    #[test]
    fn engine_restart_keeps_healthy_ssh_and_retries_have_the_existing_deadlines() {
        let mut state = RetryState::default();
        assert_eq!(
            poll(state.clone(), 0, true, false).action,
            RetryAction::RestartEngine
        );
        for (index, delay) in [1000, 2000, 4000, 8000, 15000, 15000]
            .into_iter()
            .enumerate()
        {
            let now = index as u64 * 30_000;
            state = state
                .apply(
                    RetryEvent::Failed {
                        now,
                        terminal: false,
                    },
                    None,
                )
                .state;
            assert_eq!(state.next_attempt_at, now + delay);
            assert_eq!(
                poll(state.clone(), now + delay - 1, false, false).action,
                RetryAction::Wait
            );
            assert_eq!(
                poll(state.clone(), now + delay, false, false).action,
                RetryAction::ReconnectSsh
            );
        }
    }
    #[test]
    fn brief_success_cannot_reset_crash_loop_budget() {
        let mut state = RetryState::default();
        for index in 0..4 {
            let now = index * 30_000;
            state = state
                .apply(
                    RetryEvent::Failed {
                        now,
                        terminal: false,
                    },
                    Some(4),
                )
                .state;
            state = poll(state, now + 100, true, true).state;
            state = poll(state, now + 200, true, false).state;
        }
        assert!(state.needs_user);
        assert_eq!(
            poll(state, 200_000, false, false).action,
            RetryAction::NeedsUser
        );
    }
    #[test]
    fn stable_success_clears_transient_history_but_never_terminal_failure() {
        let state = RetryState::default()
            .apply(
                RetryEvent::Failed {
                    now: 0,
                    terminal: false,
                },
                None,
            )
            .state;
        let state = poll(state, 1200, true, true).state;
        assert_eq!(poll(state, 11200, true, true).state.failures, 0);
        let state = RetryState::default()
            .apply(
                RetryEvent::Failed {
                    now: 0,
                    terminal: true,
                },
                None,
            )
            .state;
        let state = poll(state, 1200, true, true).state;
        let state = poll(state, 11200, true, true).state;
        assert!(state.needs_user);
        assert_eq!(
            state
                .clone()
                .apply(RetryEvent::Healthy { now: 50_000 }, None)
                .action,
            RetryAction::NeedsUser
        );
        assert_eq!(
            state
                .clone()
                .apply(RetryEvent::Delay { now: 50_000 }, None)
                .action,
            RetryAction::NeedsUser
        );
        assert!(!state.apply(RetryEvent::Reset, None).state.needs_user);
    }
    #[test]
    fn long_outage_retries_without_overflow_or_busy_waiting() {
        let mut state = RetryState::default();
        for index in 0..100 {
            state = state
                .apply(
                    RetryEvent::Failed {
                        now: index * 20_000,
                        terminal: false,
                    },
                    None,
                )
                .state;
        }
        assert_eq!(
            poll(state.clone(), 2_000_000, false, false).action,
            RetryAction::ReconnectSsh
        );
        assert_eq!(state.delay(state.next_attempt_at - 100), 100);
        assert_eq!(state.delay(state.next_attempt_at), 1000);
        state.failures = usize::MAX;
        state = state
            .apply(
                RetryEvent::Failed {
                    now: u64::MAX - 10,
                    terminal: false,
                },
                None,
            )
            .state;
        assert_eq!(state.failures, usize::MAX);
        assert_eq!(state.next_attempt_at, u64::MAX);
    }
    #[test]
    fn startup_legacy_errors_keep_their_terminal_classification() {
        for error in [
            "SSH_KEY_LOCKED:",
            "SSH_KEY_UNAVAILABLE:",
            "permission denied",
            "AGENT_MISSING:",
            "AGENT_NOT_EXECUTABLE:",
            "AGENT_INCOMPATIBLE:",
            "AGENT_INVALID_RESPONSE:",
            "AGENT_RESOURCE_LIMIT:",
            "AGENT_CHECK_FAILED:",
            "not permitted",
            "не разрешил VPN",
            "server host key rejected",
        ] {
            assert!(legacy_terminal(error), "{error}");
        }
        assert!(!legacy_terminal("AGENT_CHECK_TIMEOUT:"));
        assert!(!legacy_terminal("socket closed"));
    }
    #[test]
    fn eight_hour_gap_is_delivered_once_and_connection_discards_old_wake() {
        let state = WakeState::default()
            .apply(
                WakeEvent::Connected {
                    now: 0,
                    idle: false,
                },
                90_000,
            )
            .state;
        let result = state.apply(
            WakeEvent::Observe {
                now: 28_800_000,
                idle: false,
                can_resume: true,
            },
            90_000,
        );
        assert_eq!(
            result.resume.unwrap(),
            WakeResume {
                cause: WakeCause::MonitorPause,
                duration_ms: 28_800_000
            }
        );
        let state = result
            .state
            .apply(WakeEvent::Completed { now: 28_800_000 }, 90_000)
            .state;
        assert!(state
            .apply(
                WakeEvent::Observe {
                    now: 28_801_000,
                    idle: false,
                    can_resume: true
                },
                90_000
            )
            .resume
            .is_none());
        let state = WakeState {
            pending: Some(WakeResume {
                cause: WakeCause::MonitorPause,
                duration_ms: 100_000,
            }),
            ..WakeState::default()
        };
        assert!(state
            .apply(
                WakeEvent::Connected {
                    now: 150_000,
                    idle: false
                },
                90_000
            )
            .state
            .pending
            .is_none());
    }
    #[test]
    fn doze_maintenance_never_delivers_wake_until_resumable() {
        let mut state = WakeState::default()
            .apply(
                WakeEvent::Connected {
                    now: 0,
                    idle: false,
                },
                90_000,
            )
            .state;
        for now in (1000..=120_000).step_by(1000) {
            let result = state.apply(
                WakeEvent::Observe {
                    now,
                    idle: true,
                    can_resume: false,
                },
                90_000,
            );
            assert!(result.resume.is_none());
            state = result
                .state
                .apply(WakeEvent::Completed { now }, 90_000)
                .state;
        }
        let result = state.apply(
            WakeEvent::Observe {
                now: 121_000,
                idle: false,
                can_resume: false,
            },
            90_000,
        );
        assert!(result.resume.is_none());
        let result = result.state.apply(
            WakeEvent::Observe {
                now: 122_000,
                idle: false,
                can_resume: true,
            },
            90_000,
        );
        assert_eq!(result.resume.unwrap().cause, WakeCause::AndroidIdle);
    }
    #[test]
    fn short_idle_slow_start_and_backwards_clock_do_not_trigger_wake() {
        let mut state = WakeState::default();
        assert!(state
            .clone()
            .apply(
                WakeEvent::Observe {
                    now: 0,
                    idle: false,
                    can_resume: true
                },
                90_000
            )
            .resume
            .is_none());
        state = state
            .apply(WakeEvent::Completed { now: 120_000 }, 90_000)
            .state;
        assert!(state
            .clone()
            .apply(
                WakeEvent::Observe {
                    now: 121_000,
                    idle: false,
                    can_resume: true
                },
                90_000
            )
            .resume
            .is_none());
        assert!(state
            .clone()
            .apply(
                WakeEvent::Observe {
                    now: 0,
                    idle: false,
                    can_resume: true
                },
                90_000
            )
            .resume
            .is_none());
        state = state
            .apply(WakeEvent::Connected { now: 0, idle: true }, 90_000)
            .state;
        assert!(state
            .apply(
                WakeEvent::Observe {
                    now: 60_000,
                    idle: false,
                    can_resume: true
                },
                90_000
            )
            .resume
            .is_none());
    }
    #[test]
    fn wire_rejects_bad_versions_unknown_fields_and_sensitive_oversized_input() {
        for raw in ["{}".into(), "x".repeat(16_385), r#"{"version":1,"action":{"policy":"classify_legacy","error":"secret","password":"secret"}}"#.into()] {
            let value: serde_json::Value = serde_json::from_str(&dispatch(&raw)).unwrap();
            assert_eq!(value["status"], "error"); assert!(!value.to_string().contains("secret"));
        }
        let value: serde_json::Value = serde_json::from_str(&dispatch(
            r#"{"version":2,"action":{"policy":"classify_legacy","error":""}}"#,
        ))
        .unwrap();
        assert_eq!(value["value"]["code"], "unsupported_version");
    }
    #[test]
    fn typed_classification_needs_no_message_and_cannot_override_trust() {
        for (code,terminal) in [(ErrorCode::Timeout,false),(ErrorCode::SshUnavailable,false),(ErrorCode::NetworkUnavailable,false),(ErrorCode::HostKeyRejected,true),(ErrorCode::KeyUnavailable,true),(ErrorCode::SshAuthentication,true),(ErrorCode::AgentIncompatible,true),(ErrorCode::Cancelled,true)] {
            let raw=serde_json::json!({"version":1,"action":{"policy":"classify","code":code}}).to_string();
            let reply:serde_json::Value=serde_json::from_str(&dispatch(&raw)).unwrap();
            assert_eq!(reply["value"]["data"],terminal,"{code:?}");
        }
        let reply:serde_json::Value=serde_json::from_str(&dispatch(r#"{"version":1,"action":{"policy":"classify","code":"unknown"}}"#)).unwrap();
        assert_eq!(reply["status"],"error");
    }

}
