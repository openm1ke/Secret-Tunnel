//! Read-only evidence, never a recovery trigger. Idle payload is not a failure.
use secret_tunnel_mux::Snapshot;
use serde::Serialize;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum HeartbeatState {
    Unavailable,
    Checking,
    Confirmed,
    Stale,
}

#[derive(Clone, Debug, Serialize)]
pub struct Queues {
    pub send_bytes: u64,
    pub send_budget: u64,
    pub receive_bytes: u64,
    pub receive_budget: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct PeerHealth {
    pub sample_age_ms: Option<u64>,
    pub fresh: bool,
    pub queues: Queues,
}

#[derive(Clone, Debug, Serialize)]
pub struct TransportHealth {
    pub heartbeat: HeartbeatState,
    pub ack_age_ms: Option<u64>,
    pub rtt_ms: Option<u64>,
    pub pending_ms: Option<u64>,
    pub timeout_ms: u64,
    pub payload_age_ms: Option<u64>,
    pub active_flows: usize,
    pub flow_limit: usize,
    pub rejected_total: u64,
    pub queues: Queues,
    pub peer: Option<PeerHealth>,
}

impl From<&Snapshot> for TransportHealth {
    fn from(stats: &Snapshot) -> Self {
        let h = &stats.diagnostics.heartbeat;
        let fresh = h
            .last_ack_age_ms
            .is_some_and(|age| age <= h.interval_ms.saturating_mul(3).max(15_000));
        let expired = h.pending_ms.is_some_and(|age| age >= h.timeout_ms);
        let heartbeat = if !h.active {
            HeartbeatState::Unavailable
        } else if expired {
            HeartbeatState::Stale
        } else if fresh {
            HeartbeatState::Confirmed
        } else if h.last_ack_age_ms.is_some() {
            HeartbeatState::Stale
        } else {
            HeartbeatState::Checking
        };
        Self {
            rtt_ms: if heartbeat == HeartbeatState::Confirmed {
                h.last_rtt_ms
            } else {
                None
            },
            heartbeat,
            ack_age_ms: h.last_ack_age_ms,
            pending_ms: h.pending_ms,
            timeout_ms: h.timeout_ms,
            payload_age_ms: h.last_payload_age_ms,
            active_flows: stats.active,
            flow_limit: stats.limit,
            rejected_total: stats.rejected,
            queues: Queues {
                send_bytes: stats.send_queue_bytes as u64,
                send_budget: stats.send_budget as u64,
                receive_bytes: stats.receive_queue_bytes as u64,
                receive_budget: stats.receive_budget as u64,
            },
            peer: stats.peer.as_ref().map(|p| PeerHealth {
                sample_age_ms: p.sample_age_ms,
                fresh: p.sample_age_ms.is_some_and(|age| age <= 15_000),
                queues: Queues {
                    send_bytes: p.send_queue_bytes,
                    send_budget: p.send_budget,
                    receive_bytes: p.receive_queue_bytes,
                    receive_budget: p.receive_budget,
                },
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_payload_is_not_a_failed_heartbeat_and_peak_is_not_current_pressure() {
        let mut stats = Snapshot::default();
        let h = &mut stats.diagnostics.heartbeat;
        h.active = true;
        h.last_ack_age_ms = Some(100);
        h.last_payload_age_ms = Some(8 * 3600 * 1000);
        h.last_rtt_ms = Some(17);
        h.interval_ms = 15_000;
        stats.send_queue_peak = usize::MAX;
        let view = TransportHealth::from(&stats);
        assert_eq!(view.heartbeat, HeartbeatState::Confirmed);
        assert_eq!(view.rtt_ms, Some(17));
        assert_eq!(view.queues.send_bytes, 0);
    }

    #[test]
    fn initial_wait_expiry_and_stale_ack_are_distinct_from_confirmed() {
        let mut stats = Snapshot::default();
        assert_eq!(
            TransportHealth::from(&stats).heartbeat,
            HeartbeatState::Unavailable
        );
        let h = &mut stats.diagnostics.heartbeat;
        h.active = true;
        h.interval_ms = 5000;
        h.timeout_ms = 60_000;
        assert_eq!(
            TransportHealth::from(&stats).heartbeat,
            HeartbeatState::Checking
        );
        stats.diagnostics.heartbeat.last_ack_age_ms = Some(16_000);
        assert_eq!(
            TransportHealth::from(&stats).heartbeat,
            HeartbeatState::Stale
        );
        stats.diagnostics.heartbeat.last_ack_age_ms = Some(0);
        stats.diagnostics.heartbeat.pending_ms = Some(60_000);
        assert_eq!(
            TransportHealth::from(&stats).heartbeat,
            HeartbeatState::Stale
        );
    }

    #[test]
    fn peer_telemetry_freshness_uses_local_receipt_age() {
        let mut stats = Snapshot::default();
        stats.peer = Some(Default::default());
        let peer = stats.peer.as_mut().unwrap();
        peer.sample_age_ms = Some(16_000);
        peer.diagnostics = Some(Default::default());
        peer.diagnostics.as_mut().unwrap().at_ms = u64::MAX;
        assert!(!TransportHealth::from(&stats).peer.unwrap().fresh);
        stats.peer.as_mut().unwrap().sample_age_ms = Some(100);
        assert!(TransportHealth::from(&stats).peer.unwrap().fresh);
    }
}
