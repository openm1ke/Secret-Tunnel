//! A single projection for snapshots and events. Evidence is valid only for
//! the measured generation and revision, never inferred from SSH readiness.
use crate::dns_policy::DnsPolicy;
use crate::session_api::{ErrorCode, Phase, Snapshot, VERSION};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    #[default]
    Unknown,
    Confirmed,
    Failed,
}

#[derive(Clone, Copy, Default)]
pub struct Observation {
    pub generation: u64,
    pub revision: u64,
    pub interception: Evidence,
    pub fail_closed: Evidence,
    pub dns_capture: Evidence,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Probes {
    pub checked_at: u64,
    pub tcp: Evidence,
    pub udp: Evidence,
    pub dns: Evidence,
    pub ipv6: Evidence,
    pub dns_resolver: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostics {
    pub version: u16,
    pub generation: u64,
    pub revision: u64,
    pub phase: Phase,
    pub rx: u64,
    pub tx: u64,
    pub error: Option<ErrorCode>,
    pub probes: Option<Probes>,
    pub negotiated_dns: Option<DnsPolicy>,
    pub interception: Evidence,
    pub fail_closed: Evidence,
    pub dns_capture: Evidence,
}
pub fn project(s: &Snapshot, observed: Option<Observation>) -> Diagnostics {
    let o = observed
        .filter(|o| o.generation != 0 && o.generation == s.generation && o.revision == s.revision)
        .unwrap_or_default();
    Diagnostics {
        version: VERSION,
        generation: s.generation,
        revision: s.revision,
        phase: s.phase,
        rx: s.rx,
        tx: s.tx,
        error: s.error,
        probes: if s.phase == Phase::Connected {
            s.probes.clone()
        } else {
            None
        },
        negotiated_dns: if s.phase == Phase::Connected {
            s.active_dns.clone()
        } else {
            None
        },
        interception: o.interception,
        fail_closed: o.fail_closed,
        dns_capture: o.dns_capture,
    }
}
pub fn current() -> Diagnostics {
    project(&crate::session_api::source().snapshot(), None)
}
/// Preserve existing event fields and attach evidence from exactly this revision.
pub fn event(snapshot: &Snapshot) -> serde_json::Value {
    let mut value = serde_json::json!(snapshot);
    value["diagnostics"] = serde_json::json!(project(snapshot, None));
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_success_is_not_capture_evidence() {
        let src = crate::session_api::Source::default();
        src.begin(5, true, Default::default());
        src.connected(5, Default::default());
        let report = Probes {
            checked_at: 42,
            tcp: Evidence::Confirmed,
            udp: Evidence::Unknown,
            dns: Evidence::Confirmed,
            ipv6: Evidence::Failed,
            dns_resolver: "192.0.2.1".into(),
        };
        src.measured(5, 8, 7, Some(report));
        let sample = event(&src.snapshot());
        assert_eq!(sample["diagnostics"]["probes"]["dns"], "confirmed");
        assert_eq!(sample["diagnostics"]["dns_capture"], "unknown");
        src.begin(6, false, Default::default());
        src.measured(5, 99, 99, None);
        assert!(src.snapshot().probes.is_none());
        assert_eq!(src.snapshot().rx, 8);
    }
    #[test]
    fn no_stale_protection_or_dns() {
        let mut s = Snapshot {
            generation: 3,
            revision: 1,
            phase: Phase::Connected,
            active_dns: Some(Default::default()),
            ..Default::default()
        };
        let o = Observation {
            generation: 3,
            revision: 1,
            interception: Evidence::Confirmed,
            ..Default::default()
        };
        assert_eq!(project(&s, None).interception, Evidence::Unknown);
        assert_eq!(project(&s, Some(o)).interception, Evidence::Confirmed);
        assert_eq!(project(&s, Some(o)).fail_closed, Evidence::Unknown);
        s.revision += 1;
        s.phase = Phase::Failed;
        assert!(project(&s, Some(o)).negotiated_dns.is_none());
        assert_eq!(project(&s, Some(o)).interception, Evidence::Unknown);
    }
}
