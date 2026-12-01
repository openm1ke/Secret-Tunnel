//! Diagnostic names only. This cache must never decide where traffic is sent.
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    time::{Duration, Instant},
};

const LIMIT: usize = 1024;
const MAX_TTL: u64 = 300;

#[derive(Clone, Debug, Serialize)]
pub struct NameEvidence {
    pub source: String,
    pub names: Vec<String>,
    pub ambiguous: bool,
}
impl NameEvidence {
    pub fn bounded(mut self) -> Option<Self> {
        self.source = self.source.chars().take(32).collect();
        self.names = self
            .names
            .into_iter()
            .take(2)
            .filter_map(|name| normalize(&name))
            .collect();
        self.ambiguous |= self.names.len() > 1;
        (!self.names.is_empty()).then_some(self)
    }
    pub fn exact(source: &str, name: &str) -> Option<Self> {
        let name = normalize(name)?;
        Some(Self {
            source: source.into(),
            names: vec![name],
            ambiguous: false,
        })
    }
}
fn normalize(name: &str) -> Option<String> {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    (!name.is_empty()
        && name.len() <= 253
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c)))
    .then_some(name)
}
struct Hint {
    name: String,
    expires: Instant,
}
struct Names {
    serial: u64,
    hints: Vec<Hint>,
}
#[derive(Default)]
pub struct NameCache {
    entries: HashMap<IpAddr, Names>,
    order: VecDeque<(IpAddr, u64)>,
    serial: u64,
}
impl NameCache {
    fn remember(&mut self, ip: IpAddr, name: &str, ttl: u64, now: Instant) {
        let Some(name) = normalize(name) else { return };
        self.serial = self.serial.wrapping_add(1);
        let entry = self.entries.entry(ip).or_insert_with(|| Names {
            serial: 0,
            hints: Vec::new(),
        });
        entry
            .hints
            .retain(|hint| hint.expires > now && hint.name != name);
        if ttl > 0 {
            if entry.hints.len() == 2 {
                entry.hints.remove(0);
            }
            entry.hints.push(Hint {
                name,
                expires: now + Duration::from_secs(ttl.min(MAX_TTL)),
            });
        }
        entry.serial = self.serial;
        self.order.push_back((ip, self.serial));
        while self.entries.len() > LIMIT || self.order.len() > LIMIT * 2 {
            if let Some((ip, serial)) = self.order.pop_front() {
                if self
                    .entries
                    .get(&ip)
                    .is_some_and(|entry| entry.serial == serial)
                {
                    self.entries.remove(&ip);
                }
            }
        }
    }
    pub fn lookup(&mut self, host: &str, now: Instant) -> Option<NameEvidence> {
        let ip = host.parse::<IpAddr>().ok()?;
        let entry = self.entries.get_mut(&ip)?;
        entry.hints.retain(|hint| hint.expires > now);
        let names: Vec<_> = entry.hints.iter().map(|h| h.name.clone()).collect();
        if names.is_empty() {
            self.entries.remove(&ip);
            return None;
        }
        Some(NameEvidence {
            source: "dns_hint".into(),
            ambiguous: names.len() > 1,
            names,
        })
    }
    pub fn learn(&mut self, message: &[u8], now: Instant) {
        if let Some((question, answers)) = answers(message) {
            for (ip, ttl) in answers {
                self.remember(ip, &question, ttl, now);
            }
        }
    }
}

fn name(message: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut end = None;
    for _ in 0..128 {
        let length = *message.get(at)? as usize;
        if length & 0xc0 == 0xc0 {
            end.get_or_insert(at + 2);
            at = ((length & 0x3f) << 8) | *message.get(at + 1)? as usize;
        } else if length == 0 {
            return Some((normalize(&labels.join("."))?, end.unwrap_or(at + 1)));
        } else {
            if length > 63 {
                return None;
            }
            labels.push(
                std::str::from_utf8(message.get(at + 1..at + 1 + length)?)
                    .ok()?
                    .to_owned(),
            );
            at += 1 + length;
        }
    }
    None
}
fn answers(message: &[u8]) -> Option<(String, Vec<(IpAddr, u64)>)> {
    let word = |at: usize| {
        Some(u16::from_be_bytes(
            message.get(at..at + 2)?.try_into().ok()?,
        ))
    };
    let flags = word(2)?;
    if flags & 0x8000 == 0 || flags & 0x020f != 0 || word(4)? != 1 {
        return None;
    }
    let (question, mut at) = name(message, 12)?;
    if word(at + 2)? != 1 {
        return None;
    }
    at += 4;
    let mut aliases = Vec::new();
    let mut addresses = Vec::new();
    for _ in 0..word(6)?.min(64) {
        let (owner, end) = name(message, at)?;
        at = end;
        let (kind, class, length) = (word(at)?, word(at + 2)?, word(at + 8)? as usize);
        let ttl = u32::from_be_bytes(message.get(at + 4..at + 8)?.try_into().ok()?) as u64;
        at += 10;
        let data = message.get(at..at + length)?;
        if class == 1 {
            match (kind, length) {
                (1, 4) => {
                    addresses.push((owner, IpAddr::from(<[u8; 4]>::try_from(data).ok()?), ttl))
                }
                (28, 16) => {
                    addresses.push((owner, IpAddr::from(<[u8; 16]>::try_from(data).ok()?), ttl))
                }
                (5, _) => {
                    let (target, end) = name(message, at)?;
                    if end > at + length {
                        return None;
                    }
                    aliases.push((owner, target, ttl));
                }
                _ => {}
            }
        }
        at += length;
    }
    let mut chain = HashMap::from([(question.clone(), u64::MAX)]);
    for _ in 0..16 {
        let mut changed = false;
        for (owner, target, ttl) in &aliases {
            if let Some(inherited) = chain.get(owner).copied() {
                if !chain.contains_key(target) {
                    chain.insert(target.clone(), inherited.min(*ttl));
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    Some((
        question,
        addresses
            .into_iter()
            .filter_map(|(owner, ip, ttl)| {
                chain.get(&owner).map(|inherited| (ip, ttl.min(*inherited)))
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn response(question: &str, owner: &str, ttl: u32) -> Vec<u8> {
        fn put(data: &mut Vec<u8>, name: &str) {
            for label in name.split('.') {
                data.push(label.len() as u8);
                data.extend(label.as_bytes());
            }
            data.push(0);
        }
        let mut data = vec![0, 1, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
        put(&mut data, question);
        data.extend([0, 1, 0, 1]);
        put(&mut data, owner);
        data.extend([0, 1, 0, 1]);
        data.extend(ttl.to_be_bytes());
        data.extend([0, 4, 203, 0, 113, 7]);
        data
    }
    #[test]
    fn ttl_zero_expiry_and_ambiguity_do_not_become_confirmed_names() {
        let now = Instant::now();
        let mut cache = NameCache::default();
        cache.learn(&response("one.example", "one.example", 2), now);
        cache.learn(&response("two.example", "two.example", 60), now);
        assert!(cache.lookup("203.0.113.7", now).unwrap().ambiguous);
        assert_eq!(
            cache
                .lookup("203.0.113.7", now + Duration::from_secs(3))
                .unwrap()
                .names,
            vec!["two.example"]
        );
        cache.learn(
            &response("two.example", "two.example", 0),
            now + Duration::from_secs(3),
        );
        assert!(cache
            .lookup("203.0.113.7", now + Duration::from_secs(3))
            .is_none());
    }
    #[test]
    fn unrelated_answers_truncation_and_compression_loops_are_ignored() {
        let now = Instant::now();
        let mut cache = NameCache::default();
        cache.learn(&response("one.example", "unrelated.example", 60), now);
        let mut bad = response("one.example", "one.example", 60);
        bad[2] |= 2;
        cache.learn(&bad, now);
        bad[12] = 0xc0;
        bad[13] = 12;
        cache.learn(&bad, now);
        assert!(cache.lookup("203.0.113.7", now).is_none());
    }
    #[test]
    fn cname_ttl_is_a_limit_and_cache_size_is_bounded() {
        let now = Instant::now();
        let mut cache = NameCache::default();
        let mut data = vec![0, 1, 0x81, 0x80, 0, 1, 0, 2, 0, 0, 0, 0];
        data.extend(b"\x03api\x07example\x03org\0\0\x01\0\x01");
        data.extend([
            0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 1, 0, 7, 4, b'e', b'd', b'g', b'e', 0xc0, 16,
        ]);
        data.extend([0xc0, 45, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 203, 0, 113, 7]);
        cache.learn(&data, now);
        assert_eq!(
            cache.lookup("203.0.113.7", now).unwrap().names,
            vec!["api.example.org"]
        );
        assert!(cache
            .lookup("203.0.113.7", now + Duration::from_secs(2))
            .is_none());
        for n in 0..4096u32 {
            cache.remember(IpAddr::V4(n.into()), "example.org", u64::MAX, now);
        }
        assert!(cache.entries.len() <= LIMIT);
        assert!(cache.order.len() <= LIMIT * 2);
        assert!(cache
            .lookup(
                &IpAddr::V4(4095u32.into()).to_string(),
                now + Duration::from_secs(301)
            )
            .is_none());
    }
}
