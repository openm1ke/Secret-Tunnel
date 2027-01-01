//! Bounded local evidence. Events from different observers are never joined by IP.
#[path = "name_hints.rs"]
mod name_hints;
use name_hints::NameCache;
pub use name_hints::NameEvidence;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 256;
const PER_SECOND: usize = 64;
fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
fn text(value: &str, limit: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    Socks,
    Interceptor,
    Vpn,
    Rule,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    #[default]
    Unknown,
    Tunnel,
    Direct,
    Block,
    Captured,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Unknown,
    Main,
    // Keep the existing serialized channel ID for older clients. On desktop
    // this identifies the application's dedicated SSH for either protocol.
    PriorityUdp,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuleEvidence {
    pub id: String,
    pub label: String,
}
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub source: Source,
    pub protocol: String,
    pub process: Option<String>,
    pub pid: Option<u32>,
    pub application: Option<String>,
    pub uid: Option<i32>,
    pub identity: String,
    pub destination: Option<String>,
    pub requested_destination: Option<String>,
    pub port: Option<u16>,
    pub name: Option<NameEvidence>,
    pub action: Action,
    pub proxy_port: Option<u16>,
    pub rule: Option<RuleEvidence>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub destination_hidden: bool,
    pub opened_at_ms: Option<u64>,
    pub failure_stage: Option<String>,
    pub id: u64,
    pub session: u64,
    pub at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub source: Source,
    pub protocol: String,
    pub process: Option<String>,
    pub pid: Option<u32>,
    pub application: Option<String>,
    pub uid: Option<i32>,
    pub identity: String,
    pub destination: Option<String>,
    pub requested_destination: Option<String>,
    pub port: Option<u16>,
    pub name: Option<NameEvidence>,
    pub action: Action,
    pub channel: Channel,
    pub proxy_port: Option<u16>,
    pub rule: Option<RuleEvidence>,
    pub route: Vec<String>,
    pub outcome: String,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub capturing: bool,
    pub session: u64,
    pub redacted: bool,
    pub evicted: u64,
    pub dropped: u64,
    pub limit: usize,
    pub events: Vec<Event>,
}
struct State {
    session: u64,
    active: bool,
    capture: u64,
    next_id: u64,
    route: Vec<String>,
    events: VecDeque<Event>,
    names: NameCache,
    evicted: u64,
    dropped: u64,
    rate_since: Instant,
    rate: usize,
    dns_since: Instant,
    dns_rate: usize,
}
impl Default for State {
    fn default() -> Self {
        Self {
            session: 0,
            active: false,
            capture: 0,
            next_id: 0,
            route: Vec::new(),
            events: VecDeque::new(),
            names: NameCache::default(),
            evicted: 0,
            dropped: 0,
            rate_since: Instant::now(),
            rate: 0,
            dns_since: Instant::now(),
            dns_rate: 0,
        }
    }
}
#[derive(Default)]
pub struct Journal {
    enabled: AtomicBool,
    token: AtomicU64,
    state: Mutex<State>,
}
#[derive(Clone)]
pub struct Scope {
    journal: Arc<Journal>,
    session: u64,
    channel: Channel,
}

impl Journal {
    pub fn token(&self) -> u64 {
        if self.enabled.load(Ordering::Relaxed) {
            self.token.load(Ordering::Relaxed)
        } else {
            0
        }
    }
    pub fn session_id(&self) -> u64 {
        self.state.lock().unwrap().session
    }
    pub fn configure(&self, action: &str) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        match action {
            "start" | "clear" => {
                state.capture = state.capture.wrapping_add(1).max(1);
                state.events.clear();
                state.names = NameCache::default();
                state.evicted = 0;
                state.dropped = 0;
                state.rate = 0;
                state.rate_since = Instant::now();
                self.token.store(state.capture, Ordering::Relaxed);
                if action == "start" {
                    self.enabled.store(true, Ordering::Relaxed);
                }
            }
            "stop" => {
                self.enabled.store(false, Ordering::Relaxed);
                state.capture = state.capture.wrapping_add(1).max(1);
                self.token.store(state.capture, Ordering::Relaxed);
            }
            "snapshot" => {}
            _ => return Err("Unknown observation action".into()),
        }
        Ok(())
    }
    pub fn begin_session(self: &Arc<Self>, route: Vec<String>, clear: bool) -> Scope {
        let mut state = self.state.lock().unwrap();
        for event in &mut state.events {
            if event.finished_at_ms.is_none() {
                event.outcome = "session_ended".into();
                event.finished_at_ms = Some(epoch_ms());
            }
        }
        state.session = state.session.wrapping_add(1).max(1);
        state.active = true;
        state.route = route.iter().take(4).map(|name| text(name, 128)).collect();
        state.names = NameCache::default();
        if clear {
            state.events.clear();
            state.evicted = 0;
            state.dropped = 0;
        }
        Scope {
            journal: self.clone(),
            session: state.session,
            channel: Channel::Unknown,
        }
    }
    pub fn current_scope(self: &Arc<Self>) -> Scope {
        Scope {
            journal: self.clone(),
            session: self.session_id(),
            channel: Channel::Unknown,
        }
    }
    pub fn end_session(&self) {
        let mut state = self.state.lock().unwrap();
        state.active = false;
        state.names = NameCache::default();
        for event in &mut state.events {
            if event.finished_at_ms.is_none() {
                event.outcome = "session_ended".into();
                event.finished_at_ms = Some(epoch_ms());
            }
        }
    }
    pub fn snapshot(&self, reveal: bool) -> Snapshot {
        let state = self.state.lock().unwrap();
        let mut events: Vec<_> = state.events.iter().rev().cloned().collect();
        if !reveal {
            for event in &mut events {
                event.destination_hidden = event.destination.is_some() || event.name.is_some();
                event.destination = None;
                event.requested_destination = None;
                event.name = None;
                event.error = None;
                event.route.clear();
                if event.rule.is_some() {
                    event.rule = Some(RuleEvidence {
                        id: "hidden".into(),
                        label: String::new(),
                    });
                }
            }
        }
        Snapshot {
            capturing: self.enabled.load(Ordering::Relaxed),
            session: state.session,
            redacted: !reveal,
            evicted: state.evicted,
            dropped: state.dropped,
            limit: LIMIT,
            events,
        }
    }
}
impl Scope {
    pub fn with_channel(&self, channel: Channel) -> Self {
        Self {
            channel,
            ..self.clone()
        }
    }
    pub fn token(&self) -> u64 {
        self.journal.token()
    }
    pub fn learn_dns(&self, message: &[u8]) {
        let token = self.token();
        if token == 0 {
            return;
        }
        let mut state = self.journal.state.lock().unwrap();
        if !state.active
            || state.session != self.session
            || state.capture != token
            || !self.journal.enabled.load(Ordering::Relaxed)
        {
            return;
        }
        let now = Instant::now();
        if now.saturating_duration_since(state.dns_since) >= Duration::from_secs(1) {
            state.dns_rate = 0;
            state.dns_since = now;
        }
        if state.dns_rate >= 32 {
            return;
        }
        state.dns_rate += 1;
        state.names.learn(message, now);
    }
    pub fn begin(&self, draft: Draft) -> Option<Observation> {
        self.begin_with_token(draft, None)
    }
    fn begin_with_token(&self, mut draft: Draft, token: Option<u64>) -> Option<Observation> {
        if self.token() == 0 {
            return None;
        }
        let mut state = self.journal.state.lock().unwrap();
        if !state.active
            || state.session != self.session
            || token.is_some_and(|t| t != state.capture)
            || !self.journal.enabled.load(Ordering::Relaxed)
        {
            return None;
        }
        let now = Instant::now();
        if now.saturating_duration_since(state.rate_since) >= Duration::from_secs(1) {
            state.rate = 0;
            state.rate_since = now;
        }
        if state.rate >= PER_SECOND {
            state.dropped = state.dropped.saturating_add(1);
            return None;
        }
        state.rate += 1;
        draft.destination = draft.destination.map(|host| text(&host, 253));
        draft.name = draft.name.and_then(NameEvidence::bounded);
        if draft.name.is_none() && draft.port != Some(53) {
            draft.name = draft
                .destination
                .as_ref()
                .and_then(|host| state.names.lookup(host, now));
        }
        state.next_id = state.next_id.wrapping_add(1).max(1);
        let id = state.next_id;
        let capture = state.capture;
        let route = state.route.clone();
        let event = Event {
            destination_hidden: false,
            opened_at_ms: None,
            failure_stage: None,
            id,
            session: self.session,
            at_ms: epoch_ms(),
            finished_at_ms: None,
            source: draft.source,
            protocol: text(&draft.protocol, 8),
            process: draft.process.map(|v| text(&v, 128)),
            pid: draft.pid,
            application: draft.application.map(|v| text(&v, 128)),
            uid: draft.uid,
            identity: text(&draft.identity, 32),
            destination: draft.destination,
            requested_destination: draft.requested_destination.map(|v| text(&v, 253)),
            port: draft.port,
            name: draft.name,
            action: draft.action,
            channel: self.channel,
            proxy_port: draft.proxy_port,
            rule: draft.rule.map(|r| RuleEvidence {
                id: text(&r.id, 128),
                label: text(&r.label, 128),
            }),
            route,
            outcome: "observed".into(),
            error: None,
        };
        if state.events.len() == LIMIT {
            state.events.pop_front();
            state.evicted = state.evicted.saturating_add(1);
        }
        state.events.push_back(event);
        Some(Observation {
            journal: self.journal.clone(),
            session: self.session,
            capture,
            id,
            finished: false,
        })
    }
    pub fn record(&self, draft: Draft) {
        if let Some(mut item) = self.begin(draft) {
            item.finish("observed", None);
        }
    }
    pub fn interceptor(&self, line: &str) {
        if self.token() != 0 {
            if let Some(draft) = parse_interceptor(line) {
                self.record(draft);
            }
        }
    }
    pub fn rule_line(&self, line: &str, rules: &[serde_json::Value]) {
        if self.token() == 0 || line.len() > 2048 {
            return;
        }
        let Some((_, body)) = line.split_once("[ST_ROUTE] ") else {
            return;
        };
        let parts: Vec<_> = body.split_whitespace().collect();
        if parts.len() != 3 {
            return;
        }
        let Ok(index) = parts[0].parse::<usize>() else {
            return;
        };
        let action = match parts[1] {
            "direct" => Action::Direct,
            "tunnel" => Action::Tunnel,
            _ => return,
        };
        let name = if parts[2] != "-"
            && parts[2].len() <= 506
            && parts[2].len() % 2 == 0
            && parts[2].is_ascii()
        {
            let bytes: Option<Vec<_>> = parts[2]
                .as_bytes()
                .chunks_exact(2)
                .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
                .collect();
            bytes
                .and_then(|b| String::from_utf8(b).ok())
                .and_then(|name| NameEvidence::exact("component_domain", &name))
        } else {
            None
        };
        let rule = index
            .checked_sub(1)
            .and_then(|i| rules.get(i))
            .map(|r| RuleEvidence {
                id: index.to_string(),
                label: r["Name"].as_str().unwrap_or("").into(),
            });
        self.record(Draft {
            source: Source::Rule,
            name,
            destination: None,
            action,
            rule,
            ..Default::default()
        });
    }
}
pub struct Observation {
    journal: Arc<Journal>,
    session: u64,
    capture: u64,
    id: u64,
    finished: bool,
}
impl Observation {
    pub(crate) fn set_channel(&self, channel: Channel) {
        let mut state = self.journal.state.lock().unwrap();
        if state.session == self.session && state.capture == self.capture && state.active
            && self.journal.enabled.load(Ordering::Relaxed)
        {
            if let Some(event) = state.events.iter_mut().find(|e| e.id == self.id) {
                event.channel = channel;
            }
        }
    }

    pub fn target(&self, destination: &str, requested: Option<&str>, name: Option<NameEvidence>) {
        let mut state = self.journal.state.lock().unwrap();
        if state.session != self.session
            || state.capture != self.capture
            || !state.active
            || !self.journal.enabled.load(Ordering::Relaxed)
        {
            return;
        }
        let dns = state
            .events
            .iter()
            .find(|e| e.id == self.id)
            .is_some_and(|e| e.port == Some(53));
        let hint = name.and_then(NameEvidence::bounded).or_else(|| {
            if dns {
                None
            } else {
                state.names.lookup(destination, Instant::now())
            }
        });
        if let Some(event) = state.events.iter_mut().find(|e| e.id == self.id) {
            event.destination = Some(text(destination, 253));
            event.requested_destination = requested.map(|v| text(v, 253));
            event.name = hint;
        }
    }
    fn update(&self, outcome: &str, error: Option<&str>, finished: bool) {
        let mut state = self.journal.state.lock().unwrap();
        if state.session != self.session
            || state.capture != self.capture
            || !state.active
            || !self.journal.enabled.load(Ordering::Relaxed)
        {
            return;
        }
        if let Some(event) = state.events.iter_mut().find(|e| e.id == self.id) {
            if matches!(outcome, "opened" | "queued") && event.opened_at_ms.is_none() {
                event.opened_at_ms = Some(epoch_ms());
            }
            event.failure_stage = (outcome == "failed").then(|| {
                if event.opened_at_ms.is_some() {
                    "relay".into()
                } else {
                    "open".into()
                }
            });
            event.outcome = outcome.into();
            event.error = error.map(|v| text(v, 256));
            if finished {
                event.finished_at_ms = Some(epoch_ms());
            }
        }
    }
    pub fn opened(&self) {
        self.update("opened", None, false)
    }
    pub fn blocked(&mut self) {
        {
            let mut state = self.journal.state.lock().unwrap();
            if state.session == self.session
                && state.capture == self.capture
                && state.active
                && self.journal.enabled.load(Ordering::Relaxed)
            {
                if let Some(event) = state.events.iter_mut().find(|e| e.id == self.id) {
                    event.action = Action::Block;
                    event.channel = Channel::Unknown;
                }
            }
        }
        self.finish("blocked", None);
    }
    pub fn queued(&self) {
        self.update("queued", None, false)
    }
    pub fn finish(&mut self, outcome: &str, error: Option<&str>) {
        if !self.finished {
            self.update(outcome, error, true);
            self.finished = true;
        }
    }
}
impl Drop for Observation {
    fn drop(&mut self) {
        if !self.finished {
            self.update("cancelled", None, true);
        }
    }
}

/// A component's actual routing report; no rule is inferred from configuration.
pub fn parse_interceptor(line: &str) -> Option<Draft> {
    if line.len() > 2048 {
        return None;
    }
    let line = line.trim();
    let line = if line.starts_with('[') {
        line.split_once("] ")?.1
    } else {
        line
    };
    let (left, right) = line.split_once(" -> ")?;
    let (protocol, process) = left.split_once(' ')?;
    if !matches!(protocol, "TCP" | "UDP") || process.len() > 512 {
        return None;
    }
    let (target, via) = right.split_once(" via ")?;
    let action = if via.eq_ignore_ascii_case("direct") {
        Action::Direct
    } else if via.eq_ignore_ascii_case("block") {
        Action::Block
    } else if via.starts_with("SOCKS") {
        Action::Tunnel
    } else {
        return None;
    };
    let (host, port) = target.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    let (process, pid) = process
        .trim()
        .rsplit_once(" (")
        .and_then(|(name, pid)| Some((name, Some(pid.strip_suffix(')')?.parse::<u32>().ok()?))))
        .unwrap_or((process.trim(), None));
    if process.is_empty() {
        return None;
    }
    let proxy_port = via
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.rsplit_once(':')?.1.parse().ok());
    Some(Draft {
        source: Source::Interceptor,
        protocol: protocol.into(),
        process: Some(process.into()),
        pid,
        identity: "process_log".into(),
        destination: (host != "unknown").then(|| host.into()),
        port: port.parse::<u16>().ok().filter(|p| *p > 0),
        action,
        proxy_port,
        ..Default::default()
    })
}

#[derive(Deserialize)]
pub struct VpnRow {
    pub protocol: u8,
    pub host: String,
    pub port: u16,
    pub uid: Option<i32>,
    pub application: Option<String>,
    pub cached: bool,
}
#[derive(Deserialize)]
pub struct VpnBatch {
    pub rows: Vec<VpnRow>,
    pub omitted: u32,
}
impl Scope {
    pub fn vpn_batch(&self, token: u64, batch: VpnBatch) {
        if token == 0 || token != self.token() {
            return;
        }
        {
            let mut s = self.journal.state.lock().unwrap();
            if s.active && s.session == self.session && s.capture == token {
                s.dropped = s
                    .dropped
                    .saturating_add(u64::from(batch.omitted.min(4096)))
                    .saturating_add(batch.rows.len().saturating_sub(16) as u64);
            }
        }
        for row in batch.rows.into_iter().take(16) {
            if !matches!(row.protocol, 6 | 17)
                || row.host.parse::<std::net::IpAddr>().is_err()
                || row.port == 0
            {
                continue;
            }
            let uid = row.uid.filter(|uid| *uid >= 0);
            let item = self.begin_with_token(
                Draft {
                    source: Source::Vpn,
                    protocol: if row.protocol == 6 { "TCP" } else { "UDP" }.into(),
                    destination: Some(row.host),
                    port: Some(row.port),
                    application: uid.and(row.application),
                    uid,
                    identity: if uid.is_none() {
                        "unknown"
                    } else if row.cached {
                        "uid_cache"
                    } else {
                        "uid_lookup"
                    }
                    .into(),
                    action: Action::Captured,
                    rule: Some(RuleEvidence {
                        id: "vpn_allowed_apps".into(),
                        label: String::new(),
                    }),
                    ..Default::default()
                },
                Some(token),
            );
            if let Some(mut item) = item {
                item.finish("observed", None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn draft() -> Draft {
        Draft {
            destination: Some("203.0.113.7".into()),
            protocol: "TCP".into(),
            ..Default::default()
        }
    }
    #[test]
    fn opening_and_relay_failures_stay_distinct() {
        let j = Arc::new(Journal::default());
        j.configure("start").unwrap();
        let scope = j.begin_session(vec![], true);
        let mut first = scope.begin(draft()).unwrap();
        first.finish("failed", Some("DNS lookup failed"));
        let mut second = scope.begin(draft()).unwrap();
        second.opened();
        second.finish("failed", Some("Transport closed"));
        let events = j.snapshot(true).events;
        assert_eq!(events[0].failure_stage.as_deref(), Some("relay"));
        assert_eq!(events[1].failure_stage.as_deref(), Some("open"));
    }
    #[test]
    fn rule_indices_use_the_applied_profile_and_late_vpn_batches_are_discarded() {
        let j = Arc::new(Journal::default());
        j.configure("start").unwrap();
        let scope = j.begin_session(vec![], true);
        let rules = vec![
            serde_json::json!({"Name":"Own"}),
            serde_json::json!({"Name":"private.example"}),
        ];
        scope.rule_line("[ST_ROUTE] 2 tunnel 707269766174652e6578616d706c65", &rules);
        let event = &j.snapshot(true).events[0];
        assert_eq!(event.rule.as_ref().unwrap().label, "private.example");
        assert_eq!(event.source, Source::Rule);
        assert_eq!(event.channel, Channel::Unknown);
        assert!(event.process.is_none());
        assert!(!serde_json::to_string(&j.snapshot(false))
            .unwrap()
            .contains("private.example"));
        let token = scope.token();
        j.configure("clear").unwrap();
        scope.vpn_batch(
            token,
            VpnBatch {
                rows: vec![VpnRow {
                    protocol: 17,
                    host: "203.0.113.7".into(),
                    port: 443,
                    uid: Some(42),
                    application: Some("Probe".into()),
                    cached: false,
                }],
                omitted: 0,
            },
        );
        assert!(j.snapshot(true).events.is_empty());
    }
    #[test]
    fn fields_and_dns_parse_work_are_bounded() {
        let j = Arc::new(Journal::default());
        j.configure("start").unwrap();
        let scope = j.begin_session(vec!["x".repeat(500); 8], true);
        let mut d = draft();
        d.name = Some(NameEvidence {
            source: "request".into(),
            names: vec!["example.org".into(); 100],
            ambiguous: false,
        });
        d.process = Some("p".repeat(10000));
        scope.record(d);
        let event = &j.snapshot(true).events[0];
        assert_eq!(event.process.as_ref().unwrap().len(), 128);
        assert_eq!(event.route.len(), 4);
        assert_eq!(event.name.as_ref().unwrap().names.len(), 2);
        for _ in 0..100 {
            scope.learn_dns(&[]);
        }
        assert_eq!(j.state.lock().unwrap().dns_rate, 32);
    }
    #[test]
    #[ignore = "Explicit diagnostic overhead measurement"]
    fn measure_observation_budget() {
        let j = Arc::new(Journal::default());
        let scope = j.begin_session(vec!["Test".into()], true);
        let now = Instant::now();
        for _ in 0..100_000 {
            std::hint::black_box(scope.token());
        }
        let off = now.elapsed();
        j.configure("start").unwrap();
        let now = Instant::now();
        for n in 0..10_000 {
            if n % 64 == 0 {
                j.state.lock().unwrap().rate_since = Instant::now() - Duration::from_secs(2);
            }
            scope.record(draft());
        }
        println!(
            "disabled token: {} ns; captured entry incl finish: {} ns; ring {}",
            off.as_nanos() / 100_000,
            now.elapsed().as_nanos() / 10_000,
            j.snapshot(true).events.len()
        );
    }
    #[test]
    fn disabled_clear_stop_and_old_sessions_cannot_repopulate_the_journal() {
        let j = Arc::new(Journal::default());
        let scope = j.begin_session(vec!["Entry".into(), "Exit".into()], true);
        assert!(scope.begin(draft()).is_none());
        j.configure("start").unwrap();
        let mut old = scope.begin(draft()).unwrap();
        old.opened();
        j.configure("clear").unwrap();
        old.finish("failed", Some("late 203.0.113.7"));
        assert!(j.snapshot(true).events.is_empty());
        let mut old = scope.begin(draft()).unwrap();
        let next = j.begin_session(vec!["Other".into()], true);
        old.finish("failed", None);
        scope.record(draft());
        assert!(j.snapshot(true).events.is_empty());
        next.record(draft());
        assert_eq!(j.snapshot(true).events[0].route, vec!["Other"]);
        j.configure("stop").unwrap();
        next.record(draft());
        assert_eq!(j.snapshot(true).events.len(), 1);
        j.configure("start").unwrap();
        let mut pending = next.begin(draft()).unwrap();
        pending.opened();
        j.end_session();
        let stopped = serde_json::to_string(&j.snapshot(true)).unwrap();
        pending.blocked();
        assert_eq!(serde_json::to_string(&j.snapshot(true)).unwrap(), stopped);
        let _pending = j.begin_session(vec![], true).begin(draft()).unwrap();
        j.begin_session(vec![], false);
        assert_eq!(j.snapshot(true).events[0].outcome, "session_ended");
    }
    #[test]
    fn redaction_removes_names_targets_and_errors_at_api_boundary() {
        let j = Arc::new(Journal::default());
        j.configure("start").unwrap();
        let scope = j.begin_session(vec![], true);
        let mut d = draft();
        d.name = NameEvidence::exact("request", "private.example");
        let mut item = scope.begin(d).unwrap();
        item.finish("failed", Some("private.example 203.0.113.7"));
        let hidden = serde_json::to_string(&j.snapshot(false)).unwrap();
        assert!(!hidden.contains("private.example"));
        assert!(!hidden.contains("203.0.113.7"));
        assert!(serde_json::to_string(&j.snapshot(true))
            .unwrap()
            .contains("private.example"));
    }
    #[test]
    fn rate_and_ring_are_bounded_and_same_ip_does_not_merge_processes() {
        let j = Arc::new(Journal::default());
        j.configure("start").unwrap();
        let scope = j.begin_session(vec![], true);
        for n in 0..400 {
            if n % 64 == 0 {
                let mut s = j.state.lock().unwrap();
                s.rate_since = Instant::now() - Duration::from_secs(2);
            }
            let mut d = draft();
            d.process = Some(format!("process-{n}"));
            scope.record(d);
        }
        assert_eq!(j.snapshot(true).events.len(), LIMIT);
        assert_eq!(j.snapshot(true).evicted, 144);
        for _ in 0..100 {
            scope.record(draft());
        }
        assert!(j.snapshot(true).dropped > 0);
        assert_ne!(j.snapshot(true).events[0].id, j.snapshot(true).events[1].id);
    }
    #[test]
    fn interceptor_records_entry_not_guessed_ssh_and_keeps_helper_names() {
        let d = parse_interceptor(
            "[CONN] TCP Example.exe (1234) -> 203.0.113.7:443 via SOCKS5 127.0.0.1:1081",
        )
        .unwrap();
        assert_eq!(d.pid, Some(1234));
        assert_eq!(d.proxy_port, Some(1081));
        assert!(d.rule.is_none());
        assert_eq!(
            parse_interceptor(
                "[12:34:56] UDP Example Helper (Renderer) -> [2001:db8::1]:443 via Direct"
            )
            .unwrap()
            .process
            .as_deref(),
            Some("Example Helper (Renderer)")
        );
        assert!(parse_interceptor("user text TCP x -> x via SOCKS").is_none());
        let j = Arc::new(Journal::default());
        j.configure("start").unwrap();
        j.begin_session(vec![], true).record(d);
        assert_eq!(j.snapshot(true).events[0].channel, Channel::Unknown);
    }
}
