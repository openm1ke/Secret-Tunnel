//! Demultiplex DNS on the native relay's shared SOCKS UDP association.
//! Never guess a client from the most recent flow to the same resolver.
use crate::dns_wire::question_key;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const MAX_PENDING: usize = 1024;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_TARGETS: usize = 4096;
const MAX_FANOUT: usize = 64;
const TTL: Duration = Duration::from_secs(15);
const MAX_PACKET: usize = 65507;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Endpoint {
    address: [u8; 16],
    scope: u32,
    port: u16,
    family: u16,
}
impl Endpoint {
    fn valid(self) -> bool {
        self.port != 0
            && match self.family {
                4 => self.scope == 0 && self.address[4..] == [0; 12],
                6 => true,
                _ => false,
            }
    }
}
#[derive(Eq, Hash, PartialEq)]
struct Key {
    proxy: u32,
    resolver: Endpoint,
    question: Vec<u8>,
}
struct Pending {
    request: Vec<u8>,
    clients: Vec<Endpoint>,
    expires: Instant,
}
#[derive(Default)]
struct Transactions {
    pending: HashMap<Key, Pending>,
    bytes: usize,
    targets: usize,
    swept: Option<Instant>,
}
impl Transactions {
    fn expire(&mut self, now: Instant) {
        if self
            .swept
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(1))
        {
            return;
        }
        self.pending.retain(|_, value| {
            if value.expires > now {
                return true;
            }
            self.bytes -= value.request.len();
            self.targets -= value.clients.len();
            false
        });
        self.swept = Some(now);
    }
    fn register(
        &mut self,
        proxy: u32,
        resolver: Endpoint,
        client: Endpoint,
        packet: &[u8],
        now: Instant,
    ) -> bool {
        if proxy == 0
            || !resolver.valid()
            || resolver.port != 53
            || resolver.scope != 0
            || !client.valid()
            || client.family != resolver.family
            || packet.len() > MAX_PACKET
            || packet.get(2).is_none_or(|flags| flags & 0x80 != 0)
        {
            return false;
        }
        let Some(question) = question_key(packet) else {
            return false;
        };
        self.expire(now);
        let key = Key {
            proxy,
            resolver,
            question,
        };
        if let Some(value) = self.pending.get_mut(&key) {
            // Same ID/question with different flags, EDNS or signatures is ambiguous.
            if value.expires <= now || value.request != packet {
                return false;
            }
            if value.clients.contains(&client) {
                return true;
            }
            if value.clients.len() >= MAX_FANOUT || self.targets >= MAX_TARGETS {
                return false;
            }
            value.clients.push(client);
            self.targets += 1;
            return true;
        }
        if self.pending.len() >= MAX_PENDING
            || self.targets >= MAX_TARGETS
            || self.bytes.saturating_add(packet.len()) > MAX_BYTES
        {
            return false;
        }
        self.bytes += packet.len();
        self.targets += 1;
        self.pending.insert(
            key,
            Pending {
                request: packet.to_vec(),
                clients: vec![client],
                expires: now + TTL,
            },
        );
        true
    }
    fn reply(
        &mut self,
        proxy: u32,
        resolver: Endpoint,
        packet: &[u8],
        capacity: usize,
        now: Instant,
    ) -> Vec<Endpoint> {
        if packet.len() > MAX_PACKET || packet.get(2).is_none_or(|flags| flags & 0x80 == 0) {
            return Vec::new();
        }
        let Some(question) = question_key(packet) else {
            return Vec::new();
        };
        self.expire(now);
        let key = Key {
            proxy,
            resolver,
            question,
        };
        let Some(value) = self.pending.get(&key) else {
            return Vec::new();
        };
        if value.expires <= now
            || value.clients.len() > capacity
            || packet[2] & 0x78 != value.request[2] & 0x78
        {
            return Vec::new();
        }
        let value = self.pending.remove(&key).unwrap();
        self.bytes -= value.request.len();
        self.targets -= value.clients.len();
        value.clients
    }
}
fn shared() -> &'static Mutex<Transactions> {
    static SHARED: OnceLock<Mutex<Transactions>> = OnceLock::new();
    SHARED.get_or_init(Default::default)
}

/// Native callers own valid endpoints and `length` readable bytes until return.
#[no_mangle]
pub unsafe extern "C" fn st_dns_register(
    proxy: u32,
    resolver: *const Endpoint,
    client: *const Endpoint,
    packet: *const u8,
    length: usize,
) -> i32 {
    if resolver.is_null() || client.is_null() || packet.is_null() || length > MAX_PACKET {
        return 0;
    }
    let Ok(mut state) = shared().lock() else {
        return 0;
    };
    state.register(
        proxy,
        *resolver,
        *client,
        std::slice::from_raw_parts(packet, length),
        Instant::now(),
    ) as i32
}

/// Native callers provide `capacity` writable endpoints, at most MAX_FANOUT.
#[no_mangle]
pub unsafe extern "C" fn st_dns_reply(
    proxy: u32,
    resolver: *const Endpoint,
    packet: *const u8,
    length: usize,
    targets: *mut Endpoint,
    capacity: usize,
) -> usize {
    if resolver.is_null()
        || packet.is_null()
        || targets.is_null()
        || length > MAX_PACKET
        || capacity == 0
        || capacity > MAX_FANOUT
    {
        return 0;
    }
    let Ok(mut state) = shared().lock() else {
        return 0;
    };
    let clients = state.reply(
        proxy,
        *resolver,
        std::slice::from_raw_parts(packet, length),
        capacity,
        Instant::now(),
    );
    for (index, client) in clients.iter().enumerate() {
        targets.add(index).write(*client);
    }
    clients.len()
}

#[no_mangle]
pub extern "C" fn st_dns_reset() {
    if let Ok(mut state) = shared().lock() {
        *state = Transactions::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn endpoint(port: u16) -> Endpoint {
        Endpoint {
            address: [192, 0, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            scope: 0,
            port,
            family: 4,
        }
    }
    fn query(label: &str) -> Vec<u8> {
        let mut p = vec![0x61, 0x59, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, label.len() as u8];
        p.extend_from_slice(label.as_bytes());
        p.extend_from_slice(&[0, 0, 1, 0, 1]);
        p
    }
    fn answer(mut p: Vec<u8>) -> Vec<u8> {
        p[2] |= 0x80;
        p
    }
    #[test]
    fn reordered_same_id_queries_reach_each_original_client() {
        let mut state = Transactions::default();
        let now = Instant::now();
        let dns = endpoint(53);
        for i in 0..16 {
            assert!(state.register(1, dns, endpoint(30000 + i), &query(&format!("q{i}")), now));
        }
        for i in (0..16).rev() {
            assert_eq!(
                state.reply(1, dns, &answer(query(&format!("q{i}"))), 64, now),
                vec![endpoint(30000 + i)]
            );
        }
        assert_eq!((state.pending.len(), state.bytes, state.targets), (0, 0, 0));
    }
    #[test]
    fn identical_requests_fan_out_without_mutating_dns_or_extending_ttl() {
        let mut state = Transactions::default();
        let now = Instant::now();
        let dns = endpoint(53);
        let mut p = query("same");
        p.extend_from_slice(b"opaque-signature");
        let original = p.clone();
        assert!(state.register(1, dns, endpoint(30000), &p, now));
        assert!(state.register(1, dns, endpoint(30000), &p, now + Duration::from_secs(5)));
        assert!(state.register(1, dns, endpoint(30001), &p, now));
        assert_eq!(
            (state.pending.len(), state.targets, state.bytes),
            (1, 2, p.len())
        );
        assert_eq!(p, original);
        assert!(state.reply(1, dns, &answer(p), 64, now + TTL).is_empty());
        assert_eq!((state.bytes, state.targets), (0, 0));
    }
    #[test]
    fn conflicting_requests_and_unrelated_replies_do_not_consume_a_reservation() {
        let mut state = Transactions::default();
        let now = Instant::now();
        let dns = endpoint(53);
        let p = query("same");
        assert!(state.register(1, dns, endpoint(30000), &p, now));
        let mut conflict = p.clone();
        conflict[3] = 0x20;
        assert!(!state.register(1, dns, endpoint(30001), &conflict, now));
        assert!(state.reply(2, dns, &answer(p.clone()), 64, now).is_empty());
        let mut other = dns;
        other.address[3] = 2;
        assert!(state
            .reply(1, other, &answer(p.clone()), 64, now)
            .is_empty());
        assert!(state.reply(1, dns, &p, 64, now).is_empty());
        assert!(state.reply(1, dns, &answer(p.clone()), 0, now).is_empty());
        assert_eq!(
            state.reply(1, dns, &answer(p.clone()), 64, now),
            vec![endpoint(30000)]
        );
        assert!(state.reply(1, dns, &answer(p), 64, now).is_empty());
    }
    #[test]
    fn bounds_reject_new_entries_and_expiration_recovers_capacity() {
        let mut state = Transactions::default();
        let now = Instant::now();
        let dns = endpoint(53);
        for i in 0..MAX_PENDING {
            assert!(state.register(1, dns, endpoint(30000), &query(&i.to_string()), now));
        }
        assert!(!state.register(1, dns, endpoint(30000), &query("overflow"), now));
        assert!(state.register(1, dns, endpoint(30000), &query("fresh"), now + TTL));
        assert_eq!(state.pending.len(), 1);
        let p = query("fanout");
        for i in 0..MAX_FANOUT {
            assert!(state.register(1, dns, endpoint(31000 + i as u16), &p, now + TTL));
        }
        assert!(!state.register(1, dns, endpoint(32000), &p, now + TTL));
        assert_eq!(
            state.reply(1, dns, &answer(p), 64, now + TTL).len(),
            MAX_FANOUT
        );
    }
    #[test]
    fn byte_budget_and_malformed_questions_are_bounded() {
        let mut state = Transactions::default();
        let now = Instant::now();
        let dns = endpoint(53);
        for i in 0..16 {
            let mut p = query(&i.to_string());
            p.resize(MAX_PACKET, 0);
            assert!(state.register(1, dns, endpoint(30000), &p, now));
        }
        let mut p = query("full");
        p.resize(MAX_PACKET, 0);
        assert!(!state.register(1, dns, endpoint(30000), &p, now));
        for length in 0..100 {
            assert!(!state.register(1, dns, endpoint(30000), &vec![0xff; length], now));
        }
        let mut compressed = query("bad");
        compressed[12] = 0xc0;
        assert!(!state.register(1, dns, endpoint(30000), &compressed, now));
        assert!(state.bytes <= MAX_BYTES);
    }
    #[test]
    fn ipv6_scope_and_ffi_layout_are_preserved() {
        assert_eq!(std::mem::size_of::<Endpoint>(), 24);
        let mut state = Transactions::default();
        let now = Instant::now();
        let dns = Endpoint {
            address: [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            scope: 0,
            port: 53,
            family: 6,
        };
        let client = Endpoint {
            scope: 17,
            port: 30000,
            ..dns
        };
        let p = query("scope");
        assert!(state.register(1, dns, client, &p, now));
        assert_eq!(state.reply(1, dns, &answer(p), 64, now), vec![client]);
    }
}
