//! Session-local routing of captured port-53 traffic. Never resolves a name locally.
use crate::udp_protocol::{self, PacketAddress};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub use secret_tunnel_mux::dns::{DnsPolicy, DomainDns};

struct Pending {
    ticket: u64,
    question: Vec<u8>,
    source: Vec<u8>,
    request: Vec<u8>,
    expires: Instant,
}

/// A SOCKS association may ask several original resolvers concurrently. Saving
/// just the last resolver mislabels reordered replies. Keep bounded per-question
/// routing instead; the DNS ID and payload stay unchanged (including TSIG).
pub struct DnsDatagrams {
    policy: DnsPolicy,
    pending: VecDeque<Pending>,
    next_ticket: u64,
}
pub struct DnsRequest {
    pub packet: Vec<u8>,
    pub ticket: Option<u64>,
}

pub enum DnsReply {
    Pass,
    Restored(Vec<u8>),
    Drop,
}
const PENDING_LIMIT: usize = 64;
const PENDING_TTL: Duration = Duration::from_secs(15);
impl DnsDatagrams {
    pub fn new(policy: DnsPolicy) -> Self {
        Self {
            policy,
            pending: VecDeque::new(),
            next_ticket: 0,
        }
    }
    fn expire(&mut self, now: Instant) {
        self.pending.retain(|entry| entry.expires > now);
    }
    pub fn outgoing(
        &mut self,
        packet: &[u8],
        now: Instant,
    ) -> Result<Option<DnsRequest>, &'static str> {
        let parsed = udp_protocol::parse_packet(packet).map_err(|_| "Invalid DNS frame")?;
        if parsed.address.port() != 53 {
            return Ok(None);
        }
        self.expire(now);
        let source = packet[..packet.len() - parsed.payload.len()].to_vec();
        let question =
            question_key(parsed.payload).ok_or("DNS requires one uncompressed question")?;
        let ticket =
            if let Some(previous) = self.pending.iter().find(|entry| entry.question == question) {
                if previous.source != source || previous.request != parsed.payload {
                    return Err("Conflicting DNS transaction; retry after the pending query");
                }
                // An exact retransmission can use the existing response reservation.
                None
            } else {
                let bytes: usize = self.pending.iter().map(|entry| entry.request.len()).sum();
                if self.pending.len() >= PENDING_LIMIT
                    || bytes.saturating_add(parsed.payload.len()) > 64 * 1024
                {
                    return Err("DNS pending query capacity reached");
                }
                self.next_ticket = self.next_ticket.wrapping_add(1);
                self.pending.push_back(Pending {
                    ticket: self.next_ticket,
                    question,
                    source,
                    request: parsed.payload.to_vec(),
                    expires: now + PENDING_TTL,
                });
                Some(self.next_ticket)
            };
        Ok(Some(DnsRequest {
            packet: udp_protocol::encode_packet(self.policy.endpoint(), parsed.payload)
                .map_err(|_| "Invalid DNS frame")?,
            ticket,
        }))
    }
    /// Rejected mux admission did not create an upstream request or a future reply.
    pub fn discard_unsent(&mut self, ticket: Option<u64>) {
        if let Some(index) =
            ticket.and_then(|ticket| self.pending.iter().position(|entry| entry.ticket == ticket))
        {
            self.pending.remove(index);
        }
    }
    pub fn incoming(&mut self, packet: &[u8], now: Instant) -> DnsReply {
        let Ok(parsed) = udp_protocol::parse_packet(packet) else {
            return DnsReply::Drop;
        };
        if parsed.address.port() != 53 {
            return DnsReply::Pass;
        }
        if parsed.address != PacketAddress::Socket(self.policy.endpoint()) {
            return DnsReply::Drop;
        }
        self.expire(now);
        let Some(question) = question_key(parsed.payload) else {
            return DnsReply::Drop;
        };
        let Some(index) = self
            .pending
            .iter()
            .position(|entry| entry.question == question)
        else {
            return DnsReply::Drop;
        };
        let source = self.pending.remove(index).unwrap().source;
        let mut restored = source;
        restored.extend_from_slice(parsed.payload);
        DnsReply::Restored(restored)
    }
}

// With one question, the first name has no earlier name to point to. Reject
// compression there instead of following attacker-controlled pointer chains.
fn question_key(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < 12 || payload[4..6] != [0, 1] {
        return None;
    }
    let mut at = 12;
    let mut key = payload[..2].to_vec();
    loop {
        let length = *payload.get(at)? as usize;
        at += 1;
        if length > 63 || at - 12 + length > 255 {
            return None;
        }
        key.push(length as u8);
        if length == 0 {
            break;
        }
        key.extend(
            payload
                .get(at..at + length)?
                .iter()
                .map(u8::to_ascii_lowercase),
        );
        at += length;
    }
    key.extend_from_slice(payload.get(at..at + 4)?);
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_explicit_numeric_configuration_and_preserves_old_default() {
        let default: DnsPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!(default, DnsPolicy::default());
        for invalid in ["dns.example.test", "1.1.1.1:53", "::1"] {
            assert!(
                serde_json::from_value::<DnsPolicy>(serde_json::json!({"resolver":invalid}))
                    .is_err()
            );
        }
        for invalid in [
            "0.0.0.0",
            "0.1.2.3",
            "224.0.0.1",
            "255.255.255.255",
            "240.0.0.1",
        ] {
            assert!(DnsPolicy {
                resolver: invalid.parse().unwrap(),
                ..Default::default()
            }
            .validate()
            .is_err());
        }
        // These are reached by the agent on the exit, never by a client-side fallback.
        for valid in ["9.9.9.9", "8.8.8.8", "127.0.0.1", "10.20.30.53"] {
            assert!(DnsPolicy {
                resolver: valid.parse().unwrap(),
                ..Default::default()
            }
            .validate()
            .is_ok());
        }
    }
    #[test]
    fn rewrites_v4_v6_dns_and_restores_the_original_source_without_touching_other_traffic() {
        let policy = DnsPolicy {
            resolver: "9.9.9.9".parse().unwrap(),
            ..Default::default()
        };
        let mut routing = DnsDatagrams::new(policy);
        let now = Instant::now();
        for original in ["192.168.1.1:53", "[fd00::53]:53"] {
            let packet = udp_protocol::encode_packet(original.parse().unwrap(), &query(1)).unwrap();
            let out = routing.outgoing(&packet, now).unwrap().unwrap().packet;
            assert_eq!(
                udp_protocol::parse_packet(&out).unwrap().address,
                PacketAddress::Socket(policy.endpoint())
            );
            match routing.incoming(&out, now) {
                DnsReply::Restored(restored) => assert_eq!(restored, packet),
                _ => panic!("lost DNS reply"),
            }
            let forged =
                udp_protocol::encode_packet("8.8.8.8:53".parse().unwrap(), &query(1)).unwrap();
            assert!(matches!(routing.incoming(&forged, now), DnsReply::Drop));
        }
        let packet = udp_protocol::encode_packet("1.1.1.1:443".parse().unwrap(), b"voice").unwrap();
        assert!(routing.outgoing(&packet, now).unwrap().is_none());
        assert!(matches!(routing.incoming(&packet, now), DnsReply::Pass));
    }
    fn query(id: u16) -> Vec<u8> {
        let mut query = id.to_be_bytes().to_vec();
        query.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7]);
        query.extend_from_slice(b"example");
        query.extend_from_slice(&[3, b'c', b'o', b'm', 0, 0, 1, 0, 1]);
        query
    }
    #[test]
    fn reordered_replies_keep_their_own_original_resolver_and_payload() {
        let policy = DnsPolicy {
            resolver: "9.9.9.9".parse().unwrap(),
            ..Default::default()
        };
        let mut routing = DnsDatagrams::new(policy);
        let now = Instant::now();
        let first =
            udp_protocol::encode_packet("192.168.1.1:53".parse().unwrap(), &query(1)).unwrap();
        let second =
            udp_protocol::encode_packet("[fd00::53]:53".parse().unwrap(), &query(2)).unwrap();
        let a = routing.outgoing(&first, now).unwrap().unwrap().packet;
        let b = routing.outgoing(&second, now).unwrap().unwrap().packet;
        assert_eq!(
            udp_protocol::parse_packet(&a).unwrap().address,
            PacketAddress::Socket(policy.endpoint())
        );
        for (incoming, original) in [(b, second), (a, first)] {
            match routing.incoming(&incoming, now) {
                DnsReply::Restored(restored) => assert_eq!(restored, original),
                _ => panic!("lost DNS reply"),
            }
        }
        assert!(routing.pending.is_empty());
    }
    #[test]
    fn a_rejected_mux_packet_does_not_reserve_dns_capacity() {
        let mut routing = DnsDatagrams::new(DnsPolicy::default());
        let now = Instant::now();
        let packet =
            udp_protocol::encode_packet("192.168.1.1:53".parse().unwrap(), &query(7)).unwrap();
        for _ in 0..PENDING_LIMIT * 2 {
            let request = routing.outgoing(&packet, now).unwrap().unwrap();
            routing.discard_unsent(request.ticket);
            assert!(routing.pending.is_empty());
        }
    }
    #[test]
    fn name_collision_expiry_and_admission_are_bounded_without_an_id_rewrite() {
        let policy = DnsPolicy::default();
        let mut routing = DnsDatagrams::new(policy);
        let now = Instant::now();
        let packet =
            udp_protocol::encode_packet("192.168.1.1:53".parse().unwrap(), &query(7)).unwrap();
        let upstream = routing.outgoing(&packet, now).unwrap().unwrap().packet;
        assert_eq!(
            udp_protocol::parse_packet(&upstream).unwrap().payload,
            query(7)
        );
        let mut other_question = query(7);
        other_question[14] = b'Z';
        let other = udp_protocol::encode_packet(policy.endpoint(), &other_question).unwrap();
        assert!(matches!(routing.incoming(&other, now), DnsReply::Drop));
        assert!(matches!(
            routing.incoming(&upstream, now + PENDING_TTL),
            DnsReply::Drop
        ));
        for id in 0..PENDING_LIMIT {
            let packet =
                udp_protocol::encode_packet("192.168.1.1:53".parse().unwrap(), &query(id as u16))
                    .unwrap();
            routing.outgoing(&packet, now).unwrap();
        }
        let extra =
            udp_protocol::encode_packet("192.168.1.1:53".parse().unwrap(), &query(900)).unwrap();
        assert!(routing.outgoing(&extra, now).is_err());
        assert_eq!(routing.pending.len(), PENDING_LIMIT);
        assert!(routing.outgoing(&packet, now + PENDING_TTL).is_ok());
        assert_eq!(routing.pending.len(), 1);
        assert!(question_key(&[0xff; 64]).is_none());
    }
}

#[cfg(test)]
mod collision_tests {
    use super::*;
    fn query() -> Vec<u8> {
        crate::connection_checks::dns_probe_query([7, 9])
    }
    #[test]
    fn duplicate_ids_with_different_sources_or_edns_are_rejected_without_rewriting_ids() {
        let mut router = DnsDatagrams::new(Default::default());
        let now = Instant::now();
        let body = query();
        let first = udp_protocol::encode_packet("1.1.1.1:53".parse().unwrap(), &body).unwrap();
        let a = router.outgoing(&first, now).unwrap().unwrap();
        assert!(router
            .outgoing(&first, now)
            .unwrap()
            .unwrap()
            .ticket
            .is_none());
        let second = udp_protocol::encode_packet("8.8.8.8:53".parse().unwrap(), &body).unwrap();
        assert!(router.outgoing(&second, now).is_err());
        let mut different = body.clone();
        different.extend_from_slice(b"different EDNS or TSIG");
        let different =
            udp_protocol::encode_packet("1.1.1.1:53".parse().unwrap(), &different).unwrap();
        assert!(router.outgoing(&different, now).is_err());
        assert_eq!(router.pending.len(), 1);
        assert!(
            matches!(router.incoming(&a.packet,now),DnsReply::Restored(ref packet) if *packet==first)
        );
        assert!(router.outgoing(&second, now).is_ok());
    }
    #[test]
    fn bytes_as_well_as_request_count_are_bounded_and_unknown_replies_are_dropped() {
        let mut router = DnsDatagrams::new(Default::default());
        let now = Instant::now();
        let mut large = query();
        large.resize(65000, 0);
        let frame = udp_protocol::encode_packet("1.1.1.1:53".parse().unwrap(), &large).unwrap();
        router.outgoing(&frame, now).unwrap();
        large[0] = 42;
        large.resize(1000, 0);
        let second = udp_protocol::encode_packet("1.1.1.1:53".parse().unwrap(), &large).unwrap();
        assert!(router.outgoing(&second, now).is_err());
        let opaque = udp_protocol::encode_packet("1.1.1.1:53".parse().unwrap(), b"opaque").unwrap();
        assert!(router.outgoing(&opaque, now).is_err());
        assert!(matches!(router.incoming(&opaque, now), DnsReply::Drop));
        assert!(router.outgoing(&second, now + PENDING_TTL).is_ok());
    }
}
