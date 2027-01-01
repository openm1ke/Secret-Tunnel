use crate::session_api::{ApiError as StartupError, ErrorCode as StartupCode};
#[path = "ssh_host_trust.rs"]
mod host_trust;
pub use host_trust::{verified_route, HostTrust};
use crate::udp_protocol;
use crate::dns_policy::{DnsPolicy, DnsDatagrams, DnsReply};
use russh::client;
use russh::keys::known_hosts::{check_known_hosts_path, known_host_keys_path, learn_known_hosts};
use russh::keys::{ssh_key, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use secret_tunnel_mux::agent::{self, Capabilities as AgentCapabilities};
pub use secret_tunnel_mux::{FlowWindow, Snapshot as TransportSnapshot};
use secret_tunnel_mux::{Config as MuxConfig, DatagramBuffers, Endpoint, FlowKind, Role};
#[cfg(test)]
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, ToSocketAddrs};

#[cfg(test)]
#[path = "agent_preflight_tests.rs"]
mod agent_preflight_tests;
#[path = "tls_target.rs"]
mod tls_target;
#[path = "ssh_transport.rs"]
mod ssh_transport;
#[path = "jump_stream.rs"]
mod jump_stream;
#[path = "ssh_security.rs"]
pub mod ssh_security;
#[path = "ssh_identity.rs"]
pub mod identity;
#[path = "ssh_setup.rs"]
pub mod setup;
#[path = "devices.rs"]
pub mod devices;

fn is_local_ssh_endpoint(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
#[path = "ipv6.rs"]
mod ipv6;
#[path = "transport_health.rs"]
pub mod transport_health;
pub use ipv6::Ipv6Support;
pub use ssh_transport::{CipherPolicy, SshSnapshot, SshTuning};
use ssh_transport::{ObservedStream, TcpObserver};

#[derive(Clone, Debug)]
pub struct EmbeddedServer {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_path: String,
    pub strict_host_key_checking: String,
}

#[derive(Clone, Debug)]
pub struct EmbeddedProxy {
    pub host: String,
    pub port: u16,
}

pub const MAX_SSH_JUMPS: usize = 3;

#[derive(Clone, Debug)]
pub struct EmbeddedJump {
    pub server: EmbeddedServer,
    pub host_key_sha256: Option<String>,
}

/// Structural causes from route/channel setup, independent of translated text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandErrorKind {
    Timeout,
    Unavailable,
    Authentication,
    HostKey,
    KeyUnavailable,
}
pub struct CommandError {
    pub kind: CommandErrorKind,
    pub message: String,
}
impl From<String> for CommandError {
    fn from(message: String) -> Self {
        Self {
            kind: CommandErrorKind::Unavailable,
            message,
        }
    }
}
impl From<&str> for CommandError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}
impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}
impl std::fmt::Debug for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandError")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}
impl std::error::Error for CommandError {}
impl From<CommandError> for String {
    fn from(error: CommandError) -> Self {
        error.message
    }
}

/// Platform integration without changing desktop defaults. Pinning is mandatory
/// in the Android adapter; an empty pin observes the host key but rejects it.
#[derive(Clone, Default)]
pub struct EmbeddedOptions {
    #[doc(hidden)]
    pub on_exit:Option<Arc<dyn Fn(StartupCode)+Send+Sync>>,
    #[doc(hidden)]
    pub host_key_rejected: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Interactive shells use SSH keepalive failure detection without a short idle timeout.
    pub terminal_session: bool,
    #[doc(hidden)]
    pub app_keys: Option<Arc<std::collections::HashMap<String, ssh_key::PrivateKey>>>,
    #[doc(hidden)]
    pub security_observer: Option<Arc<ssh_security::HopObserver>>,
    pub dns: DnsPolicy,
    pub host_key_sha256: Option<String>,
    pub observed_host_key: Option<Arc<std::sync::Mutex<Option<String>>>>,
    pub protect_socket: Option<Arc<dyn Fn(i32) -> bool + Send + Sync>>,
    /// Ordered from the first reachable server to the last relay.
    pub jumps: Vec<EmbeddedJump>,
    pub probe_ipv6: bool,
    pub max_connections: usize,
    /// Application SOCKS listeners owned by the main runtime. Desktop routes
    /// both protocols per app. The Android adapter supplies only UDP here.
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    pub priority_udp: Option<PriorityUdpRouter>,
    /// Override the local UDP receive window without changing the peer's window.
    pub udp_receive_window: Option<FlowWindow>,
    /// Allow the automatic local window to use a lower slot limit advertised by the agent.
    pub cap_default_udp_receive_slots: bool,
    pub agent_udp_receive_window: Option<FlowWindow>,
    pub ssh_tuning: SshTuning,
    /// macOS: bind the SSH socket to the primary physical interface, so the
    /// TUN of another VPN (Clash, v2RayTun) does not carry the tunnel itself.
    pub bind_physical_interface: bool,
    /// Filled by the first hop's connect: how the SSH connection was routed.
    pub route_note: Option<Arc<std::sync::Mutex<Option<String>>>>,
    pub observations: Option<crate::connection_observations::Scope>,
}

#[cfg(any(target_os = "macos", target_os = "android", windows))]
#[path = "app_udp.rs"]
mod app_udp;
#[cfg(any(target_os = "macos", target_os = "android", windows))]
pub use app_udp::{AppSessions, PriorityUdpRouter, MAX_APP_SESSIONS};

#[derive(Debug)]
pub struct EmbeddedTunnelHandle {
    dns: DnsPolicy,
    stop_tx: tokio::sync::watch::Sender<bool>,
    join: Option<JoinHandle<()>>,
    counters: Arc<TrafficCounters>,
    outcome: WorkerOutcome,
    ipv6: Option<Ipv6Support>,
    transport: Endpoint,
    agent: AgentCapabilities,
    outer_tcp: Arc<TcpObserver>,
    ssh_tuning: SshTuning,
    security: ssh_security::Session,
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    priority_udp_port: Option<u16>,
}

impl EmbeddedTunnelHandle {
    #[cfg(windows)]
    pub fn first_peer(&self) -> Option<std::net::SocketAddr> { self.outer_tcp.peer() }
    pub fn ssh_security(&self) -> ssh_security::Snapshot { self.security.snapshot() }
    pub fn dns_policy(&self) -> DnsPolicy { self.dns.clone() }
    pub fn agent_summary(&self) -> String {
        self.agent.summary()
    }
    pub fn transport_stats(&self) -> TransportSnapshot {
        self.transport.snapshot()
    }
    pub fn ssh_stats(&self) -> SshSnapshot {
        SshSnapshot {
            tuning: self.ssh_tuning.clone(),
            outer_tcp: self.outer_tcp.snapshot(),
            #[cfg(target_os = "macos")]
            physical_bound: self.outer_tcp.physical_bound.load(std::sync::atomic::Ordering::Relaxed),
        }
    }
    pub fn ipv6_supported(&self) -> Option<bool> {
        self.ipv6.map(Ipv6Support::enabled)
    }
    pub fn ipv6_status(&self) -> Option<Ipv6Support> {
        self.ipv6
    }
    pub fn try_wait_typed(&self) -> Option<StartupError> { self.outcome.poll_typed() }

    pub fn try_wait(&self) -> Option<String> {
        self.outcome.poll()
    }
    pub fn traffic_totals(&self) -> (u64, u64) {
        self.counters.totals()
    }
    pub fn transport_health(&self) -> transport_health::TransportHealth {
        transport_health::TransportHealth::from(&self.transport.snapshot())
    }
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    pub fn priority_udp_port(&self) -> Option<u16> {
        self.priority_udp_port
    }

    pub fn stop(self) {
        let _ = self.stop_with_stats();
    }
    pub fn stop_with_stats(mut self) -> TransportSnapshot {
        let _ = self.stop_tx.send(true);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        self.transport.snapshot()
    }
}

/// Status is read by both the UI and recovery worker. The first terminal result
/// must survive later polls after its sender has gone away.
#[derive(Debug)]
struct WorkerOutcome(std::sync::Mutex<(Receiver<Result<(), StartupError>>, Option<StartupError>)>);

impl WorkerOutcome {
    fn new(receiver: Receiver<Result<(), StartupError>>) -> Self {
        Self(std::sync::Mutex::new((receiver, None)))
    }

    fn poll(&self) -> Option<String> {
        self.poll_typed().map(|error| error.message)
    }

    fn poll_typed(&self) -> Option<StartupError> {
        let mut state = self.0.lock().unwrap();
        if state.1.is_none() {
            state.1 = match state.0.try_recv() {
                Ok(Err(error)) => Some(error),
                Ok(Ok(())) => Some("Embedded SSH stopped".into()),
                Err(mpsc::TryRecvError::Disconnected) => Some("Embedded SSH worker exited".into()),
                Err(mpsc::TryRecvError::Empty) => None,
            };
        }
        state.1.clone()
    }
}
#[cfg(test)]
mod worker_outcome_tests {
    use super::*;

    #[test]
    fn all_status_readers_keep_the_original_failure_after_sender_exit() {
        let (sender, receiver) = mpsc::channel();
        let outcome = WorkerOutcome::new(receiver);
        assert_eq!(outcome.poll(), None);
        sender.send(Err("End-to-end heartbeat timed out".into())).unwrap();
        drop(sender);
        for _ in 0..4 {
            assert_eq!(outcome.poll().as_deref(), Some("End-to-end heartbeat timed out"));
        }
    }

    #[test]
    fn clean_exit_and_missing_result_are_stable_terminal_states() {
        let (sender, receiver) = mpsc::channel();
        let outcome = WorkerOutcome::new(receiver);
        sender.send(Ok(())).unwrap();
        drop(sender);
        assert_eq!(outcome.poll().as_deref(), Some("Embedded SSH stopped"));
        assert_eq!(outcome.poll().as_deref(), Some("Embedded SSH stopped"));
        let (sender, receiver) = mpsc::channel();
        drop(sender);
        let outcome = WorkerOutcome::new(receiver);
        assert_eq!(outcome.poll().as_deref(), Some("Embedded SSH worker exited"));
        assert_eq!(outcome.poll().as_deref(), Some("Embedded SSH worker exited"));
    }
}

#[derive(Debug, Default)]
struct TrafficCounters {
    rx_total: AtomicU64,
    tx_total: AtomicU64,
}

// A monotonic timestamp shared by both SSH transports. File-only SSH
// sessions and heartbeat frames never pass these payload counters.
static PAYLOAD_MS: AtomicU64 = AtomicU64::new(0);
static BACKOFF_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
fn payload_clock() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}
pub fn mark_payload() {
    PAYLOAD_MS.store(payload_clock(), Ordering::Relaxed);
}
pub fn recent_payload(hold: Duration) -> bool {
    let last = PAYLOAD_MS.load(Ordering::Relaxed);
    last != 0 && payload_clock().saturating_sub(last) < hold.as_millis() as u64
}
pub fn tunnel_delayed() -> bool {
    payload_clock() < BACKOFF_UNTIL_MS.load(Ordering::Relaxed)
}

// Use the RTT of the actual SSH route, relative to its own rolling floor.
// A quiet second SSH connection must not clear a busy route's backoff.
fn delay_backoff(h: &secret_tunnel_mux::HeartbeatSnapshot) -> u64 {
    let Some(base) = h.min_rtt_ms else { return 0 };
    let threshold = base.saturating_add((base / 2).max(60));
    if h.pending_ms.is_some_and(|age| age >= threshold) {
        return 6000;
    }
    if h.last_rtt_ms.is_some_and(|rtt| rtt >= threshold) {
        return 6000u64.saturating_sub(h.last_ack_age_ms.unwrap_or(u64::MAX));
    }
    0
}

#[cfg(test)]
#[test]
fn slower_routes_need_fresh_relative_delay_to_reduce_file_speed() {
    let mut h = secret_tunnel_mux::HeartbeatSnapshot {
        min_rtt_ms: Some(200), last_rtt_ms: Some(270), last_ack_age_ms: Some(500),
        ..Default::default()
    };
    assert_eq!(delay_backoff(&h), 0);
    h.last_rtt_ms = Some(310);
    assert_eq!(delay_backoff(&h), 5500);
    h.last_ack_age_ms = Some(7000);
    assert_eq!(delay_backoff(&h), 0);
    h.pending_ms = Some(315);
    assert_eq!(delay_backoff(&h), 6000);
    h.min_rtt_ms = None;
    assert_eq!(delay_backoff(&h), 0);
}

impl TrafficCounters {
    fn add_rx(&self, bytes: u64) {
        if bytes != 0 { mark_payload(); }
        self.rx_total.fetch_add(bytes, Ordering::Relaxed);
    }

    fn add_tx(&self, bytes: u64) {
        if bytes != 0 { mark_payload(); }
        self.tx_total.fetch_add(bytes, Ordering::Relaxed);
    }

    fn totals(&self) -> (u64, u64) {
        (
            self.rx_total.load(Ordering::Relaxed),
            self.tx_total.load(Ordering::Relaxed),
        )
    }
}

/// Desktop app listeners identify the owner before choosing a transport.
/// Only shared SOCKS connections need best-effort matching to ProxyBridge logs.
pub mod app_usage {
    use std::collections::{HashMap, VecDeque};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// Connections no interception line accounts for.
    pub const UNATTRIBUTED: &str = "Без перехвата (SOCKS)";
    const ROUTE_TTL: Duration = Duration::from_secs(10);
    const ATTRIBUTION_WAIT: Duration = Duration::from_millis(1500);
    const ROUTE_POLL_INTERVAL: Duration = Duration::from_millis(50);
    const MAX_ROUTES: usize = 4096;

    #[derive(Default)]
    pub struct Counter {
        rx: AtomicU64,
        tx: AtomicU64,
        flows: AtomicU64,
    }

    impl Counter {
        pub(super) fn totals(&self) -> (u64, u64, u64) {
            (self.rx.load(Ordering::Relaxed), self.tx.load(Ordering::Relaxed),
             self.flows.load(Ordering::Relaxed))
        }
    }

    struct Route {
        at: Instant,
        udp: bool,
        destination: String,
        app: String,
    }

    #[derive(Default)]
    struct Registry {
        routes: VecDeque<Route>,
        apps: HashMap<String, Arc<Counter>>,
    }

    fn registry() -> &'static Mutex<Registry> {
        static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
        REGISTRY.get_or_init(Default::default)
    }

    fn normalize(destination: &str) -> String {
        destination.trim().trim_start_matches('[').replacen("]:", ":", 1).to_ascii_lowercase()
    }

    /// Parse one engine line; lines for direct routes or of other kinds are ignored.
    pub fn note_route(line: &str) {
        note_shared_route(line, None);
    }

    /// Do not let an app listener's route claim a shared flow to the same host.
    pub fn note_shared_route(line: &str, main_port: Option<u16>) {
        let Some((left, right)) = line.split_once(" -> ") else { return };
        if !right.contains("SOCKS") {
            return;
        }
        let reported_port = right.split_once(" via SOCKS")
            .and_then(|(_, via)| via.split_whitespace().find_map(|s| s.rsplit_once(':')?.1.parse::<u16>().ok()));
        if main_port.zip(reported_port).is_some_and(|(main, port)| main != port) {
            return;
        }
        let Some(destination) = right.split_whitespace().next().filter(|d| !d.contains("unknown")) else { return };
        let words: Vec<&str> = left.split_whitespace().filter(|word| !(word.starts_with('[') && word.ends_with(']'))).collect();
        let protocol = words.iter().position(|word| word.eq_ignore_ascii_case("TCP") || word.eq_ignore_ascii_case("UDP"));
        let udp = protocol.is_some_and(|index| words[index].eq_ignore_ascii_case("UDP"));
        let app = match protocol {
            Some(index) => words[index + 1..].join(" "),
            None => words.join(" "),
        };
        // Windows lines may append the process id: `Discord.exe (1234)`.
        // Only a numeric suffix is a pid; "Codex (Renderer)" keeps its name.
        let app = app.trim();
        let app = match app.rsplit_once(" (") {
            Some((name, pid)) if pid.strip_suffix(')').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => name,
            _ => app,
        }
        .trim()
        .to_owned();
        if app.is_empty() {
            return;
        }
        let mut registry = registry().lock().unwrap();
        let now = Instant::now();
        while registry.routes.front().is_some_and(|route| now.duration_since(route.at) > ROUTE_TTL) || registry.routes.len() >= MAX_ROUTES {
            registry.routes.pop_front();
        }
        registry.routes.push_back(Route { at: now, udp, destination: normalize(destination), app });
    }

    /// The application of the oldest unmatched line for this destination.
    fn claim(udp: bool, destination: &str) -> Option<String> {
        let destination = normalize(destination);
        let mut registry = registry().lock().unwrap();
        let index = registry.routes.iter().position(|route| route.udp == udp
            && route.destination == destination && route.at.elapsed() <= ROUTE_TTL)?;
        registry.routes.remove(index).map(|route| route.app)
    }

    fn counter(app: &str) -> Arc<Counter> {
        registry().lock().unwrap().apps.entry(app.to_owned()).or_default().clone()
    }

    /// Start counting a new tunnel session from zero.
    pub fn reset() {
        let mut registry = registry().lock().unwrap();
        registry.apps.clear();
        registry.routes.clear();
    }

    /// Bytes received and sent and connections per application this session.
    pub fn snapshot() -> Vec<(String, u64, u64, u64)> {
        registry().lock().unwrap().apps.iter()
            .map(|(name, c)| {
                let (rx, tx, flows) = c.totals();
                (name.clone(), rx, tx, flows)
            })
            .collect()
    }

    /// One connection's bytes. The engine may print its line a little after
    /// it connects, so bytes wait here until the application is known.
    pub struct FlowUsage {
        app: OnceLock<Arc<Counter>>,
        rx: AtomicU64,
        tx: AtomicU64,
    }

    impl FlowUsage {
        pub(super) fn for_listener(route: Option<&super::AppRoute>, udp: bool, destination: &str) -> Arc<Self> {
            #[cfg(any(windows, target_os = "macos"))]
            if let Some((router, index)) = route {
                let counter = router.usage(*index);
                counter.flows.fetch_add(1, Ordering::Relaxed);
                return Arc::new(Self {
                    app: OnceLock::from(counter),
                    rx: AtomicU64::new(0),
                    tx: AtomicU64::new(0),
                });
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            let _ = route;
            Self::start(udp, destination)
        }

        pub fn start(udp: bool, destination: &str) -> Arc<Self> {
            let flow = Arc::new(Self { app: OnceLock::new(), rx: AtomicU64::new(0), tx: AtomicU64::new(0) });
            if let Some(app) = claim(udp, destination) {
                flow.bind(&app);
            } else if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let pending = flow.clone();
                let destination = destination.to_owned();
                let deadline = tokio::time::Instant::now() + ATTRIBUTION_WAIT;
                runtime.spawn(async move {
                    loop {
                        if let Some(app) = claim(udp, &destination) {
                            pending.bind(&app);
                            return;
                        }
                        let now = tokio::time::Instant::now();
                        if now >= deadline {
                            break;
                        }
                        tokio::time::sleep_until((now + ROUTE_POLL_INTERVAL).min(deadline)).await;
                    }
                    pending.bind(UNATTRIBUTED);
                });
            } else {
                flow.bind(UNATTRIBUTED);
            }
            flow
        }

        fn bind(&self, app: &str) {
            let counter = counter(app);
            counter.flows.fetch_add(1, Ordering::Relaxed);
            if self.app.set(counter.clone()).is_ok() {
                counter.rx.fetch_add(self.rx.swap(0, Ordering::Relaxed), Ordering::Relaxed);
                counter.tx.fetch_add(self.tx.swap(0, Ordering::Relaxed), Ordering::Relaxed);
            }
        }

        pub fn add_rx(&self, bytes: u64) {
            match self.app.get() {
                Some(counter) => counter.rx.fetch_add(bytes, Ordering::Relaxed),
                None => self.rx.fetch_add(bytes, Ordering::Relaxed),
            };
        }

        pub fn add_tx(&self, bytes: u64) {
            match self.app.get() {
                Some(counter) => counter.tx.fetch_add(bytes, Ordering::Relaxed),
                None => self.tx.fetch_add(bytes, Ordering::Relaxed),
            };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[tokio::test]
        async fn connections_are_attributed_to_the_engine_lines() {
            reset();
            note_shared_route("[CONN] TCP Game.exe (7) -> 192.0.2.4:443 via SOCKS5 127.0.0.1:1081", Some(1080));
            assert!(claim(false, "192.0.2.4:443").is_none());
            note_route("[11:13:48] TCP Telegram -> 149.154.167.51:443 via SOCKS5 127.0.0.1:1080");
            note_route("[11:13:48] UDP Discord Helper (Renderer) -> [2606:4700::1]:50001 via SOCKS5");
            note_route("[11:13:48] UDP DirectProbe -> unknown:unknown via Direct");
            note_route("[CONN] TCP Discord.exe (4321) -> 1.2.3.4:443 via SOCKS5 proxy");
            let telegram = FlowUsage::start(false, "149.154.167.51:443");
            telegram.add_rx(1000);
            telegram.add_tx(10);
            FlowUsage::start(true, "[2606:4700::1]:50001").add_rx(300);
            FlowUsage::start(false, "1.2.3.4:443").add_tx(7);
            // No line: counted after the wait as a direct proxy client.
            let browser = FlowUsage::start(false, "example.org:443");
            browser.add_rx(50);
            tokio::time::timeout(Duration::from_secs(5), async {
                while browser.app.get().is_none() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("SOCKS flow should be attributed after the routing deadline");
            browser.add_rx(5);
            // Other tests relay through SOCKS concurrently and add to the
            // shared unattributed counter, so that one is checked as a floor.
            let mut usage = snapshot();
            usage.sort();
            let unattributed = usage.iter().find(|entry| entry.0 == UNATTRIBUTED).unwrap().1;
            assert!(unattributed >= 55, "unattributed rx {unattributed}");
            usage.retain(|entry| entry.0 != UNATTRIBUTED);
            assert_eq!(usage, vec![
                ("Discord Helper (Renderer)".to_owned(), 300, 0, 1),
                ("Discord.exe".to_owned(), 0, 7, 1),
                ("Telegram".to_owned(), 1000, 10, 1),
            ]);
        }
    }
}

struct SshClient {
    host: String,
    port: u16,
    strict_host_key_checking: String,
    options: EmbeddedOptions,
}

// Like OpenSSH, use an existing host-wide trust entry on a nonstandard port
// only when there is no port-specific entry. A changed scoped key still fails.
fn check_desktop_host_key_at(
    host: &str,
    port: u16,
    key: &ssh_key::PublicKey,
    path: &std::path::Path,
) -> Result<bool, russh::keys::Error> {
    let scoped = known_host_keys_path(host, port, path)?;
    let trust_port = if port != 22 && scoped.is_empty() {
        22
    } else {
        port
    };
    check_known_hosts_path(host, trust_port, key, path)
}

fn check_desktop_host_key(
    host: &str,
    port: u16,
    key: &ssh_key::PublicKey,
) -> Result<bool, russh::keys::Error> {
    let path = std::env::home_dir()
        .ok_or(russh::keys::Error::NoHomeDir)?
        .join(".ssh/known_hosts");
    check_desktop_host_key_at(host, port, key, &path)
}

impl client::Handler for SshClient {
    #[cfg(test)]
    async fn data(&mut self, _: russh::ChannelId, data: &[u8], _: &mut client::Session) -> Result<(), Self::Error> {
        agent_preflight_tests::lab::lab_io::delivered(self.port, data.len());
        Ok(())
    }

    type Error = russh::Error;

    async fn kex_done(&mut self, _shared_secret: Option<&[u8]>, names: &russh::Names, _session: &mut client::Session) -> Result<(), Self::Error> {
        if let Some(observer) = &self.options.security_observer { observer.negotiated(names); }
        Ok(())
    }

    async fn check_server_key(
        &mut self,
        identity: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Trust the actual host key, including when carried in a certificate.
        // A certificate authority is not an implicit alternative to our pin.
        let server_public_key = identity.public_key();
        let fingerprint = server_public_key
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string();
        if let Some(observed) = &self.options.observed_host_key {
            if let Ok(mut observed) = observed.lock() {
                *observed = Some(fingerprint.clone());
            }
        }
        if let Some(expected) = &self.options.host_key_sha256 {
            let accepted = !expected.is_empty() && expected == &fingerprint;
            if accepted { if let Some(observer) = &self.options.security_observer { observer.trust(ssh_security::Trust::Pinned); } }
            if !accepted { if let Some(rejected) = &self.options.host_key_rejected { rejected.store(true, std::sync::atomic::Ordering::Relaxed); } }
            return Ok(accepted);
        }
        let (accepted, trust) = match self.strict_host_key_checking.as_str() {
            "no" => (true, ssh_security::Trust::Unverified),
            "accept-new" => {
                match check_desktop_host_key(&self.host, self.port, &server_public_key) {
                    Ok(true) => (true, ssh_security::Trust::KnownHosts),
                    Ok(false) => (learn_known_hosts(&self.host, self.port, &server_public_key).is_ok(), ssh_security::Trust::AcceptedNew),
                    Err(_) => (false, ssh_security::Trust::Unverified),
                }
            }
            _ => (check_desktop_host_key(&self.host, self.port, &server_public_key).unwrap_or(false), ssh_security::Trust::KnownHosts),
        };
        if accepted { if let Some(observer) = &self.options.security_observer { observer.trust(trust); } }
        if !accepted { if let Some(rejected) = &self.options.host_key_rejected { rejected.store(true, std::sync::atomic::Ordering::Relaxed); } }
        Ok(accepted)
    }
}

struct SshRoute {
    destination: client::Handle<SshClient>,
    jumps: Vec<client::Handle<SshClient>>,
    // The innermost jump reached over sshd forwarding. Fixed relays
    // already request quick ACKs on their own sockets.
    udp_ack_hop: Option<usize>,
    security: ssh_security::Session,
    outer_tcp: Arc<TcpObserver>,
}

impl SshRoute {
    async fn disconnect(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            for session in std::iter::once(&self.destination).chain(self.jumps.iter().rev()) {
                let _ = session
                    .disconnect(russh::Disconnect::ByApplication, "", "English")
                    .await;
            }
        })
        .await;
    }
}

#[cfg(test)]
mod platform_tests {
    use super::*;
    #[test]
    fn cancellation_interrupts_a_stalled_ssh_handshake_and_closes_the_socket() {
        use std::io::Read;
        use std::sync::atomic::AtomicBool;
        use std::time::Instant;
        // Deliberately public fixture seed: never a user credential or trusted key.
        let key: ssh_key::PrivateKey =
            ssh_key::private::Ed25519Keypair::from_seed(&[23; 32]).into();
        let path = std::env::temp_dir().join(format!("st-cancel-test-{}.key", std::process::id()));
        std::fs::write(
            &path,
            key.to_openssh(ssh_key::LineEnding::LF).unwrap().as_bytes(),
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancelled = Arc::new(AtomicBool::new(false));
        let signal = cancelled.clone();
        let key_path = path.to_string_lossy().into_owned();
        let worker = thread::spawn(move || {
            start_cancellable(
                EmbeddedServer {
                    name: "fixture".into(),
                    host: "127.0.0.1".into(),
                    port,
                    user: "fixture".into(),
                    key_path,
                    strict_host_key_checking: "yes".into(),
                },
                EmbeddedProxy {
                    host: "127.0.0.1".into(),
                    port: 0,
                },
                Arc::new(std::sync::Mutex::new(Vec::new())),
                &|| signal.load(Ordering::SeqCst),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let accepted = loop {
            match listener.accept() {
                Ok((socket, _)) => break Some(socket),
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                _ => break None,
            }
        };
        if accepted.is_none() {
            cancelled.store(true, Ordering::SeqCst);
            let result = worker.join();
            let _ = std::fs::remove_file(&path);
            panic!("Client did not reach the fixture: {result:?}");
        }
        let mut socket = accepted.unwrap();
        // Windows can inherit the listener's nonblocking mode on accept.
        // The fixture uses blocking reads with a deadline below.
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        // Observe the client identification; intentionally never send a server banner.
        let mut byte = [0];
        socket.read_exact(&mut byte).unwrap();
        let started = Instant::now();
        cancelled.store(true, Ordering::SeqCst);
        let result = worker.join().unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(result.unwrap_err().contains("cancelled"));
        assert!(started.elapsed() < Duration::from_secs(2));
        let mut remaining = Vec::new();
        socket.read_to_end(&mut remaining).unwrap(); // Must reach EOF, not a read timeout.
    }
    #[test]
    fn host_wide_trust_never_overrides_a_changed_port_specific_key() {
        let make_key = |byte| {
            let mut wire = Vec::new();
            wire.extend_from_slice(&11u32.to_be_bytes());
            wire.extend_from_slice(b"ssh-ed25519");
            wire.extend_from_slice(&32u32.to_be_bytes());
            wire.extend_from_slice(&[byte; 32]);
            ssh_key::PublicKey::from_bytes(&wire).unwrap()
        };
        let key = make_key(7);
        let changed = make_key(8);
        let path = std::env::temp_dir().join(format!("secret-tunnel-trust-{}", std::process::id()));
        std::fs::write(
            &path,
            format!("example.test {}\n", key.to_openssh().unwrap()),
        )
        .unwrap();
        assert!(check_desktop_host_key_at("example.test", 2222, &key, &path).unwrap());
        assert!(check_desktop_host_key_at("example.test", 2222, &changed, &path).is_err());
        std::fs::write(
            &path,
            format!(
                "example.test {}\n[example.test]:2222 {}\n",
                key.to_openssh().unwrap(),
                changed.to_openssh().unwrap()
            ),
        )
        .unwrap();
        assert!(check_desktop_host_key_at("example.test", 2222, &key, &path).is_err());
        assert!(check_desktop_host_key_at("example.test", 2222, &changed, &path).unwrap());
        assert!(!check_desktop_host_key_at("unknown.test", 2222, &key, &path).unwrap());
        std::fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn explicit_host_pin_never_falls_back_to_accept_all() {
        let mut wire = Vec::new();
        wire.extend_from_slice(&11u32.to_be_bytes());
        wire.extend_from_slice(b"ssh-ed25519");
        wire.extend_from_slice(&32u32.to_be_bytes());
        wire.extend_from_slice(&[7u8; 32]);
        let key = ssh_key::PublicKey::from_bytes(&wire).unwrap();
        let fingerprint = key.fingerprint(ssh_key::HashAlg::Sha256).to_string();
        let identity = PublicKeyOrCertificate::from(key);
        let observed = Arc::new(std::sync::Mutex::new(None));
        let mut handler = SshClient {
            host: "example.test".into(),
            port: 22,
            strict_host_key_checking: "no".into(),
            options: EmbeddedOptions {
                host_key_sha256: Some(String::new()),
                observed_host_key: Some(observed.clone()),
                ..Default::default()
            },
        };
        assert!(!client::Handler::check_server_key(&mut handler, &identity)
            .await
            .unwrap());
        assert_eq!(*observed.lock().unwrap(), Some(fingerprint.clone()));
        handler.options.host_key_sha256 = Some(fingerprint);
        assert!(client::Handler::check_server_key(&mut handler, &identity)
            .await
            .unwrap());
        handler.options.host_key_sha256 = Some("SHA256:wrong".into());
        assert!(!client::Handler::check_server_key(&mut handler, &identity)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn host_certificate_uses_the_subject_pin_without_trusting_its_authority() {
        // Public fixture seeds only; neither key is a user credential.
        let subject: ssh_key::PrivateKey =
            ssh_key::private::Ed25519Keypair::from_seed(&[31; 32]).into();
        let authority: ssh_key::PrivateKey =
            ssh_key::private::Ed25519Keypair::from_seed(&[32; 32]).into();
        let mut certificate = ssh_key::certificate::Builder::new(
            vec![1; 32], subject.public_key().key_data().clone(), 0, u64::MAX,
        ).unwrap();
        certificate.cert_type(ssh_key::certificate::CertType::Host).unwrap();
        certificate.valid_principal("example.test").unwrap();
        let identity = PublicKeyOrCertificate::from(certificate.sign(&authority).unwrap());
        let observed = Arc::new(std::sync::Mutex::new(None));
        let pin = subject.public_key().fingerprint(ssh_key::HashAlg::Sha256).to_string();
        let mut handler = SshClient {
            host: "example.test".into(), port: 22,
            strict_host_key_checking: "no".into(),
            options: EmbeddedOptions {
                host_key_sha256: Some(pin.clone()),
                observed_host_key: Some(observed.clone()),
                ..Default::default()
            },
        };
        assert!(client::Handler::check_server_key(&mut handler, &identity).await.unwrap());
        assert_eq!(*observed.lock().unwrap(), Some(pin));
        handler.options.host_key_sha256 = Some(
            authority.public_key().fingerprint(ssh_key::HashAlg::Sha256).to_string(),
        );
        assert!(!client::Handler::check_server_key(&mut handler, &identity).await.unwrap());
        handler.options.host_key_sha256 = Some(String::new());
        assert!(!client::Handler::check_server_key(&mut handler, &identity).await.unwrap());
    }
}

fn friendly_connect_error(server: &EmbeddedServer, error: impl std::fmt::Display) -> String {
    let raw = error.to_string();
    let lower = raw.to_lowercase();
    if lower.contains("key") && lower.contains("reject")
        || lower.contains("unknownkey")
        || lower.contains("unknown server key")
    {
        return format!(
            "Embedded SSH rejected the server host key for {}:{}. Verify the server fingerprint and update the trusted host key before reconnecting.",
            server.host, server.port
        );
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return format!(
            "Embedded SSH timed out connecting to {}:{}. Check host, port, firewall, and network reachability.",
            server.host, server.port
        );
    }
    if lower.contains("connection refused") {
        return format!(
            "Embedded SSH connection refused by {}:{}. Check the SSH port and server firewall.",
            server.host, server.port
        );
    }
    format!(
        "Embedded SSH connect failed for '{}' at {}:{}: {raw}",
        server.name, server.host, server.port
    )
}

fn friendly_auth_error(server: &EmbeddedServer, error: impl std::fmt::Display) -> String {
    let raw = error.to_string();
    format!(
        "Embedded SSH public key authentication failed for {}@{}: {raw}. Check username, key path, authorized_keys, and key permissions.",
        server.user, server.host
    )
}

pub fn start(
    server: EmbeddedServer,
    proxy: EmbeddedProxy,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
) -> Result<EmbeddedTunnelHandle, String> {
    start_with_options(server, proxy, logs, EmbeddedOptions::default())
}

pub fn start_with_options(
    server: EmbeddedServer,
    proxy: EmbeddedProxy,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    options: EmbeddedOptions,
) -> Result<EmbeddedTunnelHandle, String> {
    start_with_options_cancellable(server, proxy, logs, options, &|| false)
}

pub fn start_cancellable(
    server: EmbeddedServer,
    proxy: EmbeddedProxy,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    cancelled: &dyn Fn() -> bool,
) -> Result<EmbeddedTunnelHandle, String> {
    start_with_options_cancellable(server, proxy, logs, EmbeddedOptions::default(), cancelled)
}

pub fn start_with_options_cancellable(
    server: EmbeddedServer,
    proxy: EmbeddedProxy,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    options: EmbeddedOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<EmbeddedTunnelHandle, String> {
    start_typed_cancellable(server, proxy, logs, options, cancelled).map_err(|error| error.message)
}

/// Stable startup causes survive worker transfer; legacy APIs only render messages.
pub fn start_typed_cancellable(
    server: EmbeddedServer,
    proxy: EmbeddedProxy,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    options: EmbeddedOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<EmbeddedTunnelHandle, StartupError> {
    options
        .ssh_tuning
        .validate()
        .map_err(|e| StartupError::new(StartupCode::InvalidRequest, e))?;
    if !proxy
        .host
        .parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
    {
        return Err(StartupError::new(
            StartupCode::InvalidEndpoint,
            "Embedded SOCKS currently requires a loopback bind address",
        ));
    }
    let address = std::net::SocketAddr::new(
        proxy.host.parse().map_err(|e: std::net::AddrParseError| {
            StartupError::new(StartupCode::InvalidEndpoint, e.to_string())
        })?,
        proxy.port,
    );
    let mut startup = StartupTrace::new(logs.clone(), true);
    let listener =
        reserve_socks(address, startup.socket(proxy.port, None, None)).map_err(|error| {
            StartupError::new(
                StartupCode::Busy,
                format!(
                    "Cannot bind embedded SOCKS listener on {}:{}: {error}",
                    proxy.host, proxy.port
                ),
            )
        })?;
    startup.port = listener.trace.port;
    startup.stage("reserved");
    start_embedded_worker(Some(listener), server, logs, options, cancelled, startup)
}

fn reserve_socks(
    address: std::net::SocketAddr,
    mut trace: SocksTrace,
) -> std::io::Result<SocksReservation> {
    trace.stage("bind_start");
    let socket = if address.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    // Keep std's Unix restart/TIME_WAIT behaviour, then make the long startup
    // reservation exclusive against another SO_REUSEADDR listener.
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(address)?;
    trace.port = Some(socket.local_addr()?.port());
    #[cfg(unix)]
    socket.set_reuseaddr(false)?;
    trace.stage("bound");
    Ok(SocksReservation {
        socket: Some(socket),
        trace,
    })
}

fn listen_socks(mut reserved: SocksReservation) -> std::io::Result<SocksListener> {
    let socket = reserved.socket.take().expect("reserved socket");
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    let listener = socket.listen(1024)?;
    reserved.trace.stage("listening");
    Ok(SocksListener {
        socket: Some(listener),
        trace: reserved.trace.clone(),
        accepted: AtomicU64::new(0),
    })
}

#[cfg(any(target_os = "macos", target_os = "android", windows))]
pub fn start_priority_udp_transport(
    server: EmbeddedServer,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    mut options: EmbeddedOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<EmbeddedTunnelHandle, String> {
    options.priority_udp = None;
    // Desktop now carries the app's TCP connections as well as UDP.
    #[cfg(target_os = "android")]
    { options.max_connections = 64; }
    options.probe_ipv6 = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let startup = StartupTrace::new(logs.clone(), false);
    start_embedded_worker(None, server, logs, options, &|| cancelled() || std::time::Instant::now() >= deadline, startup)
        .map_err(|error| {
            if !cancelled() && std::time::Instant::now() >= deadline {
                "Второй SSH не подключился за 15 секунд".into()
            } else {
                error.message
            }
        })
}

struct ExitNotification(Option<Arc<dyn Fn(StartupCode)+Send+Sync>>);
impl ExitNotification {
    fn notify(&mut self,code:StartupCode) {if let Some(callback)=self.0.take(){let _=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||callback(code)));}}
}
impl Drop for ExitNotification {fn drop(&mut self){self.notify(StartupCode::OperationFailed);}}

fn start_embedded_worker(
    listener: Option<SocksReservation>,
    server: EmbeddedServer,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    options: EmbeddedOptions,
    cancelled: &dyn Fn() -> bool,
    startup: StartupTrace,
) -> Result<EmbeddedTunnelHandle, StartupError> {
    options.dns.validate().map_err(|e| StartupError::new(StartupCode::InvalidRequest,e))?;
    let dns = options.dns.clone();
    let counters = Arc::new(TrafficCounters::default());
    let tunnel_counters = Arc::clone(&counters);
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let (ready_tx, ready_rx) = mpsc::channel();
    // Only an unfinished startup may be interrupted from outside the worker.
    // Once ready, the tunnel must consume Stop and close STMUX and the SSH hops.
    let (cancel_startup, cancelled_startup) = tokio::sync::oneshot::channel();
    let (outcome_tx, outcome) = mpsc::channel();
    let join = thread::spawn(move || {
        let mut exit=ExitNotification(options.on_exit.clone());
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        if options.protect_socket.is_some() || listener.is_none() {
            builder.worker_threads(2);
        }
        let runtime = match builder.enable_all().build() {
            Ok(runtime) => runtime,
            Err(error) => {
                exit.notify(StartupCode::Internal);
                let _ = outcome_tx.send(Err(StartupError::new(StartupCode::Internal,error.to_string())));
                return;
            }
        };

        let result = runtime.block_on(async {
            tokio::select! {
                biased;
                Ok(()) = cancelled_startup => Ok(()),
                result=run_embedded_tunnel(listener,server,stop_rx,tunnel_counters,ready_tx,logs,options,startup) => result,
            }
        });
        // Publish terminal state before Runtime::drop can wait for blocking tasks.
        exit.notify(result.as_ref().err().map_or(StartupCode::OperationFailed, |error| error.code));
        let _ = outcome_tx.send(result);
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(45);
    let readiness = loop {
        if cancelled() {
            break Err(mpsc::RecvTimeoutError::Disconnected);
        }
        match ready_rx.recv_timeout(Duration::from_millis(50)) {
            Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {
                continue
            }
            result => break result,
        }
    };
    if readiness.is_err() {
        let _ = cancel_startup.send(());
        let _ = join.join();
        if cancelled() {
            return Err(StartupError::new(StartupCode::Cancelled,"Tunnel startup cancelled"));
        }
        if matches!(readiness, Err(mpsc::RecvTimeoutError::Timeout)) {
            return Err(StartupError::new(StartupCode::Timeout,"Embedded SSH/agent startup timed out after 45 seconds"));
        }
        return Err(outcome
            .try_recv()
            .ok()
            .and_then(Result::err)
            .unwrap_or_else(|| "Embedded SSH startup failed".into()));
    }

    let (ipv6, transport, agent, outer_tcp, ssh_tuning, _priority_udp_port, security) = readiness.unwrap();
    Ok(EmbeddedTunnelHandle {
        dns,
        stop_tx,
        join: Some(join),
        counters,
        outcome: WorkerOutcome::new(outcome),
        ipv6,
        transport,
        agent,
        outer_tcp,
        ssh_tuning,
        security,
        #[cfg(any(target_os = "macos", target_os = "android", windows))]
        priority_udp_port: _priority_udp_port,
    })
}

type WorkerReady = (Option<Ipv6Support>, Endpoint, AgentCapabilities, Arc<TcpObserver>, SshTuning, Option<u16>, ssh_security::Session);

// These owners record handle release after dropping it. Accepted streams can
// still exist until the runtime stops; this event is specifically the listener.
struct SocksReservation {
    socket: Option<tokio::net::TcpSocket>,
    trace: SocksTrace,
}
impl Drop for SocksReservation {
    fn drop(&mut self) {
        if let Some(socket) = self.socket.take() {
            drop(socket);
            self.trace.stage("socket_released");
        }
    }
}
struct SocksListener {
    socket: Option<tokio::net::TcpListener>,
    trace: SocksTrace,
    accepted: AtomicU64,
}
impl SocksListener {
    fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        self.socket.as_ref().expect("live listener").local_addr()
    }
}
impl Drop for SocksListener {
    fn drop(&mut self) {
        drop(self.socket.take());
        self.trace.stage("socket_released");
    }
}
#[derive(Clone)]
struct SocksTrace {
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    started: std::time::Instant,
    attempt: u64,
    role: &'static str,
    port: Option<u16>,
    peer_port: Option<u16>,
    connection: Option<u64>,
}
impl SocksTrace {
    fn stage(&self, stage: &str) {
        self.event(stage, None);
    }
    fn event(&self, stage: &str, hop: Option<(usize, usize)>) {
        super::log_line(
            &self.logs,
            format!(
                "SSH startup {}",
                serde_json::json!({
                    "attempt":self.attempt,"role":self.role,"stage":stage,
                    "elapsed_ms":self.started.elapsed().as_millis() as u64,
                "emitted_at_ms":secret_tunnel_mux::unix_millis(),
                "port":self.port,"peer_port":self.peer_port,"connection":self.connection,
                    "hop":hop.map(|(index,_)|index),"hops":hop.map(|(_,total)|total)
                })
            ),
        );
    }
}
async fn accept_socks(
    listener: Option<&SocksListener>,
) -> std::io::Result<(TcpStream, std::net::SocketAddr, Option<SocksTrace>)> {
    match listener {
        Some(listener) => {
            let (stream, peer) = listener
                .socket
                .as_ref()
                .expect("live listener")
                .accept()
                .await?;
            let number = listener.accepted.fetch_add(1, Ordering::Relaxed) + 1;
            // Trace the first few connections only, never every application flow.
            let trace = (number <= 8).then(|| {
                let mut trace = listener.trace.clone();
                trace.peer_port = Some(peer.port());
                trace.connection = Some(number);
                trace.stage("accepted");
                trace
            });
            Ok((stream, peer, trace))
        }
        None => std::future::pending().await,
    }
}

struct StartupTrace {
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    started: std::time::Instant,
    attempt: u64,
    role: &'static str,
    ready: bool,
    port: Option<u16>,
}
impl StartupTrace {
    fn new(logs: Arc<std::sync::Mutex<Vec<String>>>, main: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let trace = Self {
            logs,
            started: std::time::Instant::now(),
            attempt: NEXT.fetch_add(1, Ordering::Relaxed),
            role: if main { "main" } else { "priority" },
            ready: false,
            port: None,
        };
        trace.stage("starting");
        trace
    }
    fn socket(&self, port: u16, peer_port: Option<u16>, connection: Option<u64>) -> SocksTrace {
        SocksTrace {
            logs: self.logs.clone(),
            started: self.started,
            attempt: self.attempt,
            role: self.role,
            port: Some(port),
            peer_port,
            connection,
        }
    }
    fn stage(&self, stage: &str) {
        let mut trace = self.socket(0, None, None);
        trace.port = self.port;
        trace.stage(stage);
    }
}
impl Drop for StartupTrace {
    fn drop(&mut self) {
        if !self.ready {
            self.stage("aborted");
        }
    }
}

// A continuing stream already carries ACKs. Collapse each UDP burst into
// one hint and leave no periodic timer running when UDP is idle.
async fn wait_for_udp_tail(
    sent: &mut tokio::sync::watch::Receiver<()>,
    earliest: tokio::time::Instant,
) -> bool {
    while sent.changed().await.is_ok() {
        let quiet = tokio::time::Instant::now() + Duration::from_millis(2);
        tokio::time::sleep_until(quiet.max(earliest)).await;
        if !sent.has_changed().unwrap_or(true) {
            return true;
        }
    }
    false
}

async fn run_embedded_tunnel(
    listener: Option<SocksReservation>,
    server: EmbeddedServer,
    mut stop: tokio::sync::watch::Receiver<bool>,
    counters: Arc<TrafficCounters>,
    ready: Sender<WorkerReady>,
    logs: Arc<std::sync::Mutex<Vec<String>>>,
    options: EmbeddedOptions,
    mut startup: StartupTrace,
) -> Result<(), StartupError> {
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let priority_udp = options.priority_udp.clone();
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let reserved_apps = match &priority_udp {
        Some(router) => router.reserve(listener.as_ref().expect("main listener"), &startup)?,
        None => Vec::new(),
    };
    let observations = options.observations.clone();
    let dns = options.dns.clone();
    let probe_ipv6 = options.probe_ipv6;
    let log_tcp = options.protect_socket.is_none();
    let ssh_tuning = options.ssh_tuning.clone();
    let udp_receive_window = options.udp_receive_window;
    let cap_default_udp_receive_slots = options.cap_default_udp_receive_slots;
    let agent_udp_receive_window = options.agent_udp_receive_window;
    let requested = if options.max_connections == 0 {
        1024
    } else {
        options.max_connections.clamp(64, 4096)
    };
    let max_connections = secret_tunnel_mux::socket_capacity(requested);
    if max_connections < 32 {
        return Err("Not enough file descriptors for the tunnel".into());
    }
    let route_description = options.jumps.iter().map(|jump| jump.server.name.as_str())
        .chain(std::iter::once(server.name.as_str())).collect::<Vec<_>>().join(" → ");
    if !options.jumps.is_empty() {
        super::log_line(&logs, format!("SSH-маршрут: {route_description}"));
    }
    let route_note = options.route_note.clone();
    startup.stage("route_connect");
    let connect_limit = route_connect_timeout(&options);
    let mut route_trace = startup.socket(0, None, None);
    route_trace.port = startup.port;
    let route = connect_route_startup(&server, options, Some(connect_limit), Some(route_trace)).await?;
    if let Some(note) = route_note.and_then(|note| note.lock().ok().and_then(|mut slot| slot.take())) {
        super::log_line(&logs, note);
    }
    super::log_line(&logs, "SSH и ключ проверены; проверяем серверный агент");
    startup.stage("agent_preflight");
    let tcp_interactive_bytes = ssh_tuning.tcp_interactive_bytes;
    let (transport, agent) = start_agent_transport_qos_typed(
        &route.destination, AgentTransportConfig{
        max_connections, udp_receive_window, agent_udp_receive_window,
        cap_default_udp_receive_slots, tcp_interactive_bytes,
        tcp_receive_window: ssh_tuning.tcp_receive_window_bytes, dns:dns.clone(),
        },
    )
    .await?;
    #[cfg(test)]
    agent_preflight_tests::lab::mark("stmux_ready");
    super::log_line(&logs, agent.summary());
    super::log_line(
        &logs,
        format!(
            "Transport v3 ready: one SSH channel, {} flows, bounded credit windows",
            transport.snapshot().limit
        ),
    );
    let ipv6 = if probe_ipv6 {
        startup.stage("ipv6_probe");
        let support = ipv6::probe(&transport, dns.tls.is_some()).await;
        super::log_line(&logs, format!("IPv6 через SSH: TCP {} · UDP {}. Недоступный IPv6 не отправляется напрямую.",
            if support.tcp { "доступен" } else { "недоступен" },
            if support.udp { "доступен" } else { "недоступен" }));
        Some(support)
    } else {
        None
    };
    let buffers = DatagramBuffers::default();
    let connection_limit = Arc::new(tokio::sync::Semaphore::new(transport.snapshot().limit + 32));
    let capacity = Arc::new(CapacityRejections::default());
    // No accepted TCP sockets or queued SOCKS greetings before SSH/agent/IPv6
    // readiness. A bound, non-listening socket still reserves the chosen port.
    let listener = listener.map(listen_socks).transpose().map_err(|e| e.to_string())?;
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let app_listeners = reserved_apps.into_iter().map(listen_socks)
        .collect::<std::io::Result<Vec<_>>>().map_err(|e| e.to_string())?;
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let priority_udp_port = app_listeners.first().and_then(|l| l.local_addr().ok()).map(|a| a.port());
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let mut next_app = 0;
    #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
    let priority_udp_port = None;
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    if let Some(router) = &priority_udp {
        router.manage_downloads(&transport);
    }
    startup.stage("socks_ready");
    startup.ready = true;
    let _ = ready.send((ipv6, transport.clone(), agent, route.outer_tcp.clone(), ssh_tuning, priority_udp_port, route.security.clone()));
    let mut tcp_tick = tokio::time::interval(Duration::from_secs(5));
    tcp_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // On the TCP link between two jumps, a small SSH frame can leave the
    // last UDP replies stuck behind Nagle until a delayed ACK (~40 ms).
    // Traffic to the inner jump carries that ACK back without involving
    // the exit agent. Never ask for a reply or interfere with liveness.
    let ack_hop = route.udp_ack_hop.and_then(|index| route.jumps.get(index));
    let udp_tail = async {
        if let Some(hop) = ack_hop {
            let mut sent = transport.subscribe_udp_writes();
            let mut earliest = tokio::time::Instant::now();
            while wait_for_udp_tail(&mut sent, earliest).await {
                if hop.send_global_request("keepalive@openssh.com", &[], false).await.is_err() {
                    break;
                }
                // Bound overhead even when an application sends short periodic bursts.
                earliest = tokio::time::Instant::now() + Duration::from_millis(10);
            }
        }
        // Losing the optional hint path must not stop the tunnel.
        std::future::pending::<()>().await
    };
    tokio::pin!(udp_tail);
    loop {
        if *stop.borrow() {
            break;
        }
        tokio::select! {
            _ = &mut udp_tail => break,
            _ = tcp_tick.tick(), if log_tcp => {
                if let Ok(snapshot) = serde_json::to_string(&route.outer_tcp.snapshot()) {
                    super::log_line(&logs, format!("SSH TCP {snapshot}"));
                }
                let heartbeat = transport.snapshot().diagnostics.heartbeat;
                {
                    let delay = delay_backoff(&heartbeat);
                    if delay > 0 {
                        BACKOFF_UNTIL_MS.fetch_max(payload_clock() + delay, Ordering::Relaxed);
                    }
                }
                if let Ok(snapshot) = serde_json::to_string(&heartbeat) {
                    super::log_line(&logs, format!("SSH heartbeat {snapshot}"));
                }
            }
            accepted = async {
                #[cfg(any(target_os = "macos", target_os = "android", windows))]
                {
                    tokio::select! {
                        conn = accept_socks(listener.as_ref()) => (conn, None),
                        conn = app_udp::accept(&app_listeners, &mut next_app) => conn,
                    }
                }
                #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
                { (accept_socks(listener.as_ref()).await, None::<usize>) }
            } => {
                let (conn, app_index) = accepted;
                #[cfg(any(target_os = "macos", target_os = "android", windows))]
                let app_route=app_index.and_then(|i|priority_udp.clone().map(|r|(r,i)));
                #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
                let app_route=app_index.map(|_|());
                let (stream, originator_addr, socket_trace) = conn.map_err(|error| StartupError::new(StartupCode::NetworkUnavailable,error.to_string()))?;
                let permit = match Arc::clone(&connection_limit).try_acquire_owned() {
                    Ok(permit) => permit,
                    Err(_) => { super::log_line(&logs, "SOCKS admission capacity reached"); continue; }
                };
                let transport = transport.clone();
                let counters = counters.clone();
                let channel = crate::connection_observations::Channel::Main;
                let observation_scope = observations.as_ref().map(|scope| scope.with_channel(channel));
                let logs = logs.clone(); let buffers = buffers.clone();
                let capacity = capacity.clone();
                let dns = dns.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Err(error) = handle_socks_client(stream, originator_addr, transport, counters, &logs, buffers, app_route, ipv6, observation_scope, dns, socket_trace).await {
                        if CapacityRejections::is_capacity(&error) {
                            capacity.note(&logs, &error);
                        } else if !secret_tunnel_mux::is_flow_cancellation(&error) {
                            super::log_line(&logs, format!("SOCKS connection: {error}"));
                        }
                    }
                });
            }
            _ = stop.changed() => break,
            _ = transport.closed() => {
                let code = if transport.snapshot().diagnostics.heartbeat.timeouts > 0 {
                    StartupCode::TransportHeartbeatTimeout
                } else {
                    StartupCode::NetworkUnavailable
                };
                return Err(StartupError::new(code, transport.error().unwrap_or_else(|| "Transport stopped".into())));
            },
        }
    }
    drop(listener);
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    drop(app_listeners);
    transport.shutdown();
    // A vanished physical path may have blocked the SSH writer. Do not spend
    // the whole diagnostic disconnect timeout before Android can reconnect.
    let _ = tokio::time::timeout(Duration::from_millis(100), route.disconnect()).await;
    Ok(())
}

/// The transport refuses new flows in bursts of hundreds once a session budget
/// is exhausted. Name the cause once per interval instead of filling the bounded
/// log with identical lines; the tunnel itself keeps running.
#[derive(Default)]
struct CapacityRejections {
    total: AtomicU64,
    reported_at_ms: AtomicU64,
}

impl CapacityRejections {
    const REPORT_INTERVAL_MS: u64 = 10_000;

    /// Reasons produced by either multiplexer endpoint when it cannot admit a flow.
    fn is_capacity(error: &str) -> bool {
        matches!(
            error,
            "Receive buffer budget reached"
                | "Receive packet budget reached"
                | "Connection capacity reached"
                | "Accept queue capacity reached"
        )
    }

    fn note(&self, logs: &Arc<std::sync::Mutex<Vec<String>>>, error: &str) {
        let total = self.total.fetch_add(1, Ordering::Relaxed) + 1;
        let now = secret_tunnel_mux::unix_millis();
        let reported = self.reported_at_ms.load(Ordering::Relaxed);
        if now.saturating_sub(reported) >= Self::REPORT_INTERVAL_MS
            && self
                .reported_at_ms
                .compare_exchange(reported, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            super::log_line(
                logs,
                format!(
                    "Туннель отклоняет новые соединения: достигнут предел потоков сеанса ({error}). Отказов с начала сеанса: {total}"
                ),
            );
        }
    }
}

#[cfg(test)]
async fn discover_agent(session: &client::Handle<SshClient>) -> Result<AgentCapabilities, String> {
    discover_command(session, agent::QUERY_COMMAND).await
}

#[cfg(any(test,target_os="macos",windows))]
async fn discover_command(session: &client::Handle<SshClient>, query: &str) -> Result<AgentCapabilities, String> {
    discover_command_typed(session,query).await.map_err(|error|error.message)
}
async fn discover_command_typed(
    session: &client::Handle<SshClient>,
    query: &str,
) -> Result<AgentCapabilities, StartupError> {
    #[cfg(test)]
    agent_preflight_tests::lab::mark("open_start");
    let channel = tokio::time::timeout(Duration::from_secs(4), session.channel_open_session())
        .await
        .map_err(|_| {
            StartupError::new(
                StartupCode::ChannelOpenTimeout,
                "AGENT_CHECK_TIMEOUT: SSH-аутентификация успешна, но сервер не подтвердил открытие канала.",
            )
        })?
        .map_err(|e| {
            StartupError::new(
                StartupCode::SshUnavailable,
                format!("SSH agent channel: {e}"),
            )
        })?;
    #[cfg(test)]
    agent_preflight_tests::lab::mark("open_confirmed");
    let (exit, stdout, stderr) = probe_command_typed(channel, query).await?;
    #[cfg(test)]
    agent_preflight_tests::lab::mark("probe_complete");
    agent::parse_typed(exit, &stdout, &stderr).map_err(|error| {
        StartupError::new(
            match error.kind {
                agent::DiscoveryErrorKind::ResourceLimit => StartupCode::Busy,
                _ => StartupCode::AgentIncompatible,
            },
            error.message,
        )
    })
}

#[cfg(any(test, target_os = "macos", windows))]
async fn probe_command(
    channel: russh::Channel<client::Msg>,
    command: &str,
) -> Result<(Option<u32>, Vec<u8>, Vec<u8>), String> {
    probe_command_typed(channel, command)
        .await
        .map_err(|error| error.message)
}
async fn probe_command_typed(
    mut channel: russh::Channel<client::Msg>,
    command: &str,
) -> Result<(Option<u32>, Vec<u8>, Vec<u8>), StartupError> {
    let result = tokio::time::timeout(Duration::from_secs(4), async {
        channel
            .exec(true, command)
            .await
            .map_err(|e| e.to_string())?;
        #[cfg(test)]
        agent_preflight_tests::lab::mark("exec_queued");
        // Noninteractive even with pre-metadata agents; no stdin is required.
        channel.eof().await.map_err(|e| e.to_string())?;
        let (mut stdout, mut stderr, mut exit) = (Vec::new(), Vec::new(), None);
        while let Some(message) = channel.wait().await {
            match message {
                #[cfg(test)]
                russh::ChannelMsg::Success => agent_preflight_tests::lab::mark("exec_ack"),
                russh::ChannelMsg::Data { data } => {
                    if stdout.len() + stderr.len() + data.len() > agent::OUTPUT_LIMIT {
                        return Err(StartupError::new(
                            StartupCode::AgentIncompatible,
                            agent::invalid_response(),
                        ));
                    }
                    #[cfg(test)]
                    agent_preflight_tests::lab::mark("agent_data");
                    stdout.extend_from_slice(&data);
                }
                russh::ChannelMsg::ExtendedData { data, .. } => {
                    if stdout.len() + stderr.len() + data.len() > agent::OUTPUT_LIMIT {
                        return Err(StartupError::new(
                            StartupCode::AgentIncompatible,
                            agent::invalid_response(),
                        ));
                    }
                    stderr.extend_from_slice(&data);
                }
                russh::ChannelMsg::ExitStatus { exit_status } => exit = Some(exit_status),
                russh::ChannelMsg::Close => break,
                russh::ChannelMsg::Failure => {
                    return Err(StartupError::new(
                        StartupCode::AgentExecFailed,
                        "AGENT_CHECK_FAILED: Сервер запретил запуск диагностики агента",
                    ))
                }
                _ => {}
            }
        }
        Ok((exit, stdout, stderr))
    })
    .await
    .map_err(|_| {
        StartupError::new(
            StartupCode::AgentResponseTimeout,
            "AGENT_CHECK_TIMEOUT: SSH и ключ проверены; агент не ответил за 4 секунды",
        )
    });
    let _ = channel.close().await;
    result?
}

/// Probe an optional module over the same authenticated route as discovery.
/// Only explicit requests use this path. Tunnel startup never waits for a worker.
#[cfg(any(target_os = "macos", windows))]
pub async fn probe_share(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    protocol: u16,
    query: &'static str,
    command: &'static str,
) -> Result<(Option<u16>, Option<Vec<u8>>), String> {
    let limit = route_connect_timeout(&options);
    let route = connect_route_with_limit(&server, options, limit, None).await?;
    let result = async {
        let version = discover_command(&route.destination, query).await?.share_protocol;
        if version != Some(protocol) {
            return Ok((version, None));
        }
        let channel = tokio::time::timeout(
            Duration::from_secs(4),
            open_agent_session(&route.destination),
        )
        .await
        .map_err(|_| "Сервер не ответил вовремя".to_string())?
        .map_err(|e| e.to_string())?;
        let (exit, stdout, stderr) = probe_command(channel, command).await?;
        Ok((
            version,
            (exit == Some(0) && stderr.is_empty()).then_some(stdout),
        ))
    }
    .await;
    route.disconnect().await;
    result
}

async fn open_agent_session(
    session: &client::Handle<SshClient>,
) -> Result<russh::Channel<client::Msg>, russh::Error> {
    // OpenSSH can send CHANNEL_CLOSE before reaping the discovery process.
    // With MaxSessions=1 the slot is briefly busy even after that close.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        match session.channel_open_session().await {
            Err(error @ russh::Error::ChannelOpenFailure(
                russh::ChannelOpenFailure::ConnectFailed | russh::ChannelOpenFailure::ResourceShortage,
            )) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(error);
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            result => return result,
        }
    }
}

#[cfg(test)]
async fn start_agent_transport(
    session: &client::Handle<SshClient>,
    max_connections: usize,
    udp_receive_window: Option<FlowWindow>,
    agent_udp_receive_window: Option<FlowWindow>,
    cap_default_udp_receive_slots: bool,
) -> Result<(Endpoint, AgentCapabilities), String> {
    start_agent_transport_qos(
        session,
        max_connections,
        udp_receive_window,
        agent_udp_receive_window,
        cap_default_udp_receive_slots,
        None,
        secret_tunnel_mux::TCP_RECEIVE_WINDOW,
        DnsPolicy::default(),
    )
    .await
}

async fn start_agent_transport_qos(
    session: &client::Handle<SshClient>,
    max_connections: usize,
    udp_receive_window: Option<FlowWindow>,
    agent_udp_receive_window: Option<FlowWindow>,
    cap_default_udp_receive_slots: bool,
    tcp_interactive_bytes: Option<usize>,
    tcp_receive_window: usize,
    dns: DnsPolicy,
) -> Result<(Endpoint, AgentCapabilities), String> {
    start_agent_transport_qos_typed(session,AgentTransportConfig{max_connections,udp_receive_window,agent_udp_receive_window,cap_default_udp_receive_slots,tcp_interactive_bytes,tcp_receive_window,dns}).await.map_err(|error|error.message)
}

struct AgentTransportConfig {
    max_connections: usize,
    udp_receive_window: Option<FlowWindow>,
    agent_udp_receive_window: Option<FlowWindow>,
    cap_default_udp_receive_slots: bool,
    tcp_interactive_bytes: Option<usize>,
    tcp_receive_window: usize,
    dns: DnsPolicy,
}
async fn start_agent_transport_qos_typed(
    session: &client::Handle<SshClient>, config: AgentTransportConfig,
) -> Result<(Endpoint, AgentCapabilities), StartupError> {
    let AgentTransportConfig {max_connections,udp_receive_window,agent_udp_receive_window,cap_default_udp_receive_slots,tcp_interactive_bytes,tcp_receive_window,dns}=config;
    let discovery = discover_command_typed(session, agent::QUERY_COMMAND).await?;
    if dns.tls.is_some() && !discovery.dns_tls {
        return Err(StartupError::new(
            StartupCode::AgentIncompatible,
            "AGENT_INCOMPATIBLE: Обновите агент: сервер не поддерживает DNS over TLS",
        ));
    }
    if dns.domains == crate::dns_policy::DomainDns::Selected && !discovery.domain_dns {
        return Err(StartupError::new(StartupCode::AgentIncompatible,"AGENT_INCOMPATIBLE: Для выбранного DNS доменных адресов SOCKS обновите серверный агент."));
    }
    if tcp_interactive_bytes.is_some() && !discovery.qos {
        return Err(StartupError::new(
            StartupCode::AgentIncompatible,
            "AGENT_INCOMPATIBLE: Для приоритета UDP обновите серверный агент.",
        ));
    }
    let udp_receive_window = udp_receive_window.map(|mut window| {
        if cap_default_udp_receive_slots {
            window.slots = window.slots.min(discovery.max_udp_slots);
        }
        window
    });
    if agent_udp_receive_window.is_some() && (!discovery.flow_control || !discovery.udp_config) {
        return Err(StartupError::new(StartupCode::AgentIncompatible,"AGENT_INCOMPATIBLE: Для настройки окна отправки UDP обновите серверный агент или выберите окно сервера по умолчанию."));
    }
    if [udp_receive_window, agent_udp_receive_window]
        .into_iter()
        .flatten()
        .any(|window| !discovery.flow_control || window.slots > discovery.max_udp_slots)
    {
        return Err(StartupError::new(StartupCode::AgentIncompatible,format!(
            "AGENT_INCOMPATIBLE: Серверный агент не поддерживает выбранное окно UDP. Лимит агента — {} слотов.",
            discovery.max_udp_slots
        )));
    }
    let transport = tokio::time::timeout(Duration::from_secs(10), async {
        #[cfg(test)]
        agent_preflight_tests::lab::mark("mux_open_start");
        let channel = open_agent_session(session)
            .await
            .map_err(|e| StartupError::new(StartupCode::SshUnavailable, e.to_string()))?;
        #[cfg(test)]
        agent_preflight_tests::lab::mark("mux_open_confirmed");
        let command = if tcp_interactive_bytes.is_some() {
            agent::QOS_COMMAND
        } else if agent_udp_receive_window.is_some() {
            agent::UDP_CONFIG_COMMAND
        } else if discovery.flow_control {
            agent::FLOW_CONTROL_COMMAND
        } else if discovery.diagnostics {
            agent::DIAGNOSTICS_COMMAND
        } else {
            agent::START_COMMAND
        };
        // Both ends must grow TCP sending gradually before either announces a
        // window above the baseline; an older agent keeps the 64 KiB behaviour.
        let elastic_tcp = discovery.elastic_tcp;
        channel
            .exec(true, {
                let command = agent::command(command, elastic_tcp);
                if discovery.domain_dns {
                    format!("{command} {}", agent::DNS_CONFIG_FLAG)
                } else {
                    command
                }
            })
            .await
            .map_err(|e| StartupError::new(StartupCode::NetworkUnavailable, e.to_string()))?;
        #[cfg(test)]
        agent_preflight_tests::lab::mark("mux_exec_queued");
        let stream = channel.into_stream();
        #[cfg(test)]
        let stream = agent_preflight_tests::lab::lab_io::Meter::new(stream, 3);
        let mut stream = stream;
        if discovery.domain_dns {
            agent::write_dns_settings(&mut stream, dns)
                .await
                .map_err(|e| e.to_string())?;
        }
        if let Some(bytes) = tcp_interactive_bytes {
            agent::write_session_settings(
                &mut stream,
                agent::SessionSettings {
                    udp_window: agent_udp_receive_window.unwrap_or(secret_tunnel_mux::UDP_WINDOW),
                    tcp_interactive_bytes: bytes,
                },
            )
            .await
            .map_err(|e| StartupError::new(StartupCode::NetworkUnavailable, e.to_string()))?;
        } else if let Some(window) = agent_udp_receive_window {
            agent::write_udp_window_request(&mut stream, window)
                .await
                .map_err(|e| StartupError::new(StartupCode::NetworkUnavailable, e.to_string()))?;
        }
        let transport = Endpoint::start_typed(
            stream,
            Role::Client,
            MuxConfig {
                max_flows: max_connections,
                // Our receive window bounds the download rate of each connection.
                receive_window: if elastic_tcp {
                    tcp_receive_window
                } else {
                    secret_tunnel_mux::BASE_TCP_WINDOW
                },
                heartbeat_initiator: discovery.heartbeat,
                tcp_interactive_bytes,
                udp_window: discovery
                    .flow_control
                    .then_some(udp_receive_window.unwrap_or(secret_tunnel_mux::UDP_WINDOW)),
                ..Default::default()
            },
        )
        .await
        .map_err(|error| {
            let code = match &error {
                secret_tunnel_mux::StartError::Timeout => StartupCode::StmuxHandshakeFailed,
                secret_tunnel_mux::StartError::InvalidConfig(_) => StartupCode::InvalidRequest,
                secret_tunnel_mux::StartError::Handshake(error)
                    if error.kind() == std::io::ErrorKind::InvalidData =>
                {
                    StartupCode::AgentIncompatible
                }
                _ => StartupCode::StmuxHandshakeFailed,
            };
            StartupError::new(code, error.to_string())
        })?;
        if agent_udp_receive_window
            .is_some_and(|window| transport.snapshot().peer_udp_window != Some(window))
        {
            return Err(StartupError::new(
                StartupCode::AgentIncompatible,
                "Серверный агент вернул другое окно отправки UDP",
            ));
        }
        Ok::<_, StartupError>(transport)
    })
    .await
    .map_err(|_| {
        StartupError::new(
            StartupCode::Timeout,
            "AGENT_START_TIMEOUT: SSH и ключ проверены; агент не начал STMUX003 за 10 секунд",
        )
    })?
    .map_err(|mut error| {
        let prefix = if error.code == StartupCode::AgentIncompatible {
            "AGENT_INCOMPATIBLE: SSH и ключ проверены; обновите агент."
        } else {
            "AGENT_START_FAILED: SSH и ключ проверены; соединение с агентом прервалось."
        };
        error.message = format!("{prefix} {}", error.message);
        error
    })?;

    Ok((transport, discovery))
}

/// Authenticate and verify the data handshake without binding SOCKS or routes.
pub fn diagnose_server(server: EmbeddedServer, pin: Option<String>) -> Result<String, String> {
    diagnose_server_with_options(
        server,
        EmbeddedOptions { host_key_sha256: pin, ..Default::default() },
        true,
    )
}

pub fn diagnose_server_with_options(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    check_agent: bool,
) -> Result<String, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let timeout = route_connect_timeout(&options) + Duration::from_secs(15);
    let dns=options.dns.clone();
    let tcp_interactive_bytes = options.ssh_tuning.tcp_interactive_bytes;
    let tcp_receive_window = options.ssh_tuning.tcp_receive_window_bytes;
    runtime.block_on(async {
        tokio::time::timeout(timeout, async {
            let connect_limit = route_connect_timeout(&options);
            let route = connect_route_with_limit(&server, options, connect_limit, None).await?;
            let result = if check_agent {
                match start_agent_transport_qos(
                    &route.destination,64,None,None,false,tcp_interactive_bytes,tcp_receive_window,dns.clone(),
                ).await {
                    Ok((transport,discovery))=> {
                        let check=if dns.tls.is_some() {probe_agent_dns(&transport,&dns).await} else {Ok(())};
                        transport.shutdown();
                        check.map(|_|format!("SSH и ключ: OK. {}. Проверка STMUX003: OK.{}",discovery.summary(),if dns.tls.is_some(){" DNS over TLS: OK."}else{""}))
                    },
                    Err(error)=>Err(error)
                }
            } else {
                Ok("SSH и ключ: OK.".into())
            };
            route.disconnect().await;
            result
        })
        .await
        .map_err(|_| format!("Проверка SSH/агента не завершилась за {} с", timeout.as_secs()))?
    })
}

/// A policy-aware data check: a capability alone cannot prove TLS reachability.
async fn probe_agent_dns(transport:&Endpoint, dns:&DnsPolicy)->Result<(),String> {
    tokio::time::timeout(Duration::from_secs(3),async {
        let mut flow=transport.probe_udp().await?;
        let query=crate::connection_checks::dns_probe_query(rand::random());
        flow.sender().send(udp_protocol::encode_packet(dns.endpoint(),&query).map_err(|e|e.to_string())?).await?;
        while let Some(packet)=flow.recv().await? {
            if let Ok(reply)=udp_protocol::parse_packet(&packet) {
                if reply.address==udp_protocol::PacketAddress::Socket(dns.endpoint()) && crate::connection_checks::dns_probe_succeeded(reply.payload,&query) {return Ok::<_,String>(());}
            }
        }
        Err("DNS over TLS: поток закрыт без ответа".into())
    }).await.map_err(|_|"DNS over TLS: нет ответа за 3 с; обычный DNS не включён".to_owned())?
}

/// The primary physical interface macOS reports (`scutil --nwi`), with its
/// IPv4 address. Other VPNs' TUN interfaces are not listed there.
#[cfg(target_os = "macos")]
fn primary_interface() -> Option<(String, Option<std::net::IpAddr>)> {
    let output = std::process::Command::new("/usr/sbin/scutil").arg("--nwi").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut name = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if name.is_none() {
            if let Some((interface, rest)) = trimmed.split_once(" : flags") {
                if !interface.is_empty() && !interface.contains(' ') && rest.contains("IPv4") {
                    name = Some(interface.to_string());
                }
            }
        } else if let Some(address) = trimmed.strip_prefix("address") {
            let address = address.trim_start_matches([' ', ':']).trim().parse().ok();
            return name.map(|name| (name, address));
        } else if trimmed.contains(" : flags") {
            break;
        }
    }
    name.map(|name| (name, None))
}

#[cfg(target_os = "macos")]
fn bind_to_interface(socket: &tokio::net::TcpSocket, name: &str, ipv6: bool) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let c_name = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
    let index = unsafe { libc::if_nametoindex(c_name.as_ptr()) };
    if index == 0 {
        return Err(format!("интерфейс {name} не найден"));
    }
    let (level, option) = if ipv6 { (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF) } else { (libc::IPPROTO_IP, libc::IP_BOUND_IF) };
    let index = index as libc::c_int;
    let result = unsafe {
        libc::setsockopt(socket.as_raw_fd(), level, option, &index as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t)
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

async fn handshake<A: ToSocketAddrs>(
    server: &EmbeddedServer,
    addrs: A,
    options: EmbeddedOptions,
    observer: Arc<TcpObserver>,
    progress: Option<&RouteProgress>,
) -> Result<client::Handle<SshClient>, String> {
    // Create and protect the transport before connect: VPN routes must never
    // capture their own SSH connection. No extra transport connection is made.
    let mut connected = None;
    let mut last_error = "SSH hostname has no addresses".to_string();
    #[cfg(target_os = "macos")]
    let primary = (options.protect_socket.is_none()).then(primary_interface).flatten();
    #[cfg(target_os = "macos")]
    let mut bound_to: Option<String> = None;
    for addr in tokio::net::lookup_host(addrs)
        .await
        .map_err(|e| e.to_string())?
    {
        let socket = if addr.is_ipv4() {
            tokio::net::TcpSocket::new_v4()
        } else {
            tokio::net::TcpSocket::new_v6()
        }
        .map_err(|e| e.to_string())?;
        // An unsuccessful address may have bound a different socket.
        #[cfg(target_os = "macos")]
        { bound_to = None; }
        #[cfg(target_os = "macos")]
        if options.bind_physical_interface {
            if let Some((name, _)) = &primary {
                match bind_to_interface(&socket, name, addr.is_ipv6()) {
                    Ok(()) => bound_to = Some(name.clone()),
                    Err(error) => last_error = format!("Не удалось привязать SSH к {name}: {error}"),
                }
            }
        }
        if let Some(protect) = &options.protect_socket {
            #[cfg(unix)]
            {
                use std::os::fd::AsRawFd;
                if !protect(socket.as_raw_fd()) {
                    return Err("Android refused to protect SSH socket".into());
                }
            }
            #[cfg(not(unix))]
            {
                let _ = protect;
                return Err("Socket protection is only supported on Unix".into());
            }
        }
        match socket.connect(addr).await {
            Ok(stream) => {
                connected = Some(stream);
                break;
            }
            Err(e) => last_error = e.to_string(),
        }
    }
    let stream = connected.ok_or_else(|| {
        if let Some(progress) = progress { progress.unavailable(StartupCode::TcpConnectFailed); }
        last_error
    })?;
    if let Some(progress) = progress { progress.enter(1, &server.name, "route_entry_handshake"); }
    #[cfg(test)]
    agent_preflight_tests::lab::mark("tcp_connected");
    let _ = stream.set_nodelay(true);
    #[cfg(target_os = "macos")]
    if let Some(note) = &options.route_note {
        let local = stream.local_addr().ok().map(|addr| addr.ip());
        let text = match (&bound_to, &primary) {
            (Some(name), _) => Some(format!("SSH идёт напрямую через {name}, мимо других VPN")),
            (None, Some((name, Some(address)))) if local.is_some_and(|local| local != *address) => Some(format!(
                "SSH к серверу идёт через другой VPN или TUN (локальный адрес {}, а у {name} — {address}). Скорость может быть ниже: включите «SSH мимо других VPN» в настройках или исключите сервер в правилах того VPN.",
                local.unwrap()
            )),
            _ => None,
        };
        if let Ok(mut slot) = note.lock() {
            *slot = text;
        }
    }
    #[cfg(target_os = "macos")]
    observer.physical_bound.store(bound_to.is_some(), std::sync::atomic::Ordering::Relaxed);
    let stream = ObservedStream::new(stream, observer);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let stream = if progress.is_some_and(|route| route.total > 1) {
        stream.jump()
    } else {
        stream
    };
    #[cfg(test)]
    let stream = agent_preflight_tests::lab::lab_io::Meter::new(stream, 0);
    handshake_stream(server, stream, options).await
}

async fn handshake_stream<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    server: &EmbeddedServer,
    stream: S,
    options: EmbeddedOptions,
) -> Result<client::Handle<SshClient>, String> {
    options.ssh_tuning.validate()?;
    let mut config = client::Config {
        nodelay: true,
        channel_buffer_size: 32,
        inactivity_timeout: if options.terminal_session {None}else{Some(Duration::from_secs(30))},
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 3,
        ..Default::default()
    };
    options.ssh_tuning.configure(&mut config);
    #[cfg(test)]
    if server.port == 32101 && std::env::var("ST_LAB_FRAGMENT").as_deref() == Ok("1") {
        config.maximum_packet_size = 4096;
    }
    let config = Arc::new(config);
    let handler = SshClient {
        host: server.host.clone(),
        port: server.port,
        strict_host_key_checking: server.strict_host_key_checking.clone(),
        options,
    };
    client::connect_stream(config, stream, handler)
        .await
        .map_err(|error| friendly_connect_error(server, error))
}

/// Observe a host key without loading credentials or authenticating. The handler
/// rejects the key: discovery must never implicitly establish trust.
pub fn probe_server(host: &str, port: u16, jumps: Vec<EmbeddedJump>) -> Result<String, String> {
    let observed = Arc::new(std::sync::Mutex::new(None));
    let server = EmbeddedServer {
        name: "Android".into(),
        host: host.into(),
        port,
        user: String::new(),
        key_path: String::new(),
        strict_host_key_checking: "yes".into(),
    };
    let options = EmbeddedOptions {
        host_key_sha256: Some(String::new()),
        observed_host_key: Some(observed.clone()),
        jumps,
        ..Default::default()
    };
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let result = runtime.block_on(async {
        tokio::time::timeout(route_connect_timeout(&options), route_handshake(&server, options)).await
    });
    let seen = observed.lock().map_err(|e| e.to_string())?.clone();
    if let Some(pin) = seen {
        return Ok(pin);
    }
    Err(match result {
        Ok(Err(e)) => e,
        _ => "SSH server did not present a key before the connection timeout".into(),
    })
}

pub fn verify_login(server: EmbeddedServer, pin: String, jumps: Vec<EmbeddedJump>) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let options = EmbeddedOptions { host_key_sha256: Some(pin), jumps, ..Default::default() };
    runtime.block_on(async {
        let connect_limit = route_connect_timeout(&options);
        let route = connect_route_with_limit(&server, options, connect_limit, None).await?;
        route.disconnect().await;
        Ok(())
    })
}

/// Register one device key after authenticating with the existing account key.
/// Preserve all pre-existing authorized_keys entries; never touch server services.
pub fn register_device_key(
    server: EmbeddedServer,
    pin: String,
    public_key: String,
    jumps: Vec<EmbeddedJump>,
) -> Result<(), String> {
    if !public_key.starts_with("ssh-ed25519 ")
        || public_key.len() > 512
        || !public_key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " +/=@._-".contains(c))
    {
        return Err("Invalid device public key".into());
    }
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let options = EmbeddedOptions { host_key_sha256: Some(pin), jumps, ..Default::default() };
    let timeout = route_connect_timeout(&options) + Duration::from_secs(5);
    runtime.block_on(async {
        tokio::time::timeout(timeout, async {
            let route = connect_route(&server, options).await?;
            let mut channel = route.destination.channel_open_session().await.map_err(|e| e.to_string())?;
            let command = setup::key_command(&public_key)?;
            channel.exec(true, command).await.map_err(|e| e.to_string())?;
            let mut success = false;
            while let Some(message) = channel.wait().await {
                if let russh::ChannelMsg::ExitStatus { exit_status } = message { success = exit_status == 0; }
            }
            route.disconnect().await;
            if success { Ok(()) } else { Err("Could not add device key to authorized_keys".into()) }
        }).await.map_err(|_| "Device registration timed out".to_string())?
    })
}

/// Runs `command` on the last server of the route, feeding it `input`, and
/// returns its exit status, stdout and stderr. Used to read and update the agent.
pub async fn run_on_server(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    command: &str,
    input: Vec<u8>,
    limit: Duration,
) -> Result<(u32, String, String), String> {
    run_on_server_typed(server, options, command, input, limit)
        .await
        .map_err(String::from)
}
pub async fn run_on_server_typed(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    command: &str,
    input: Vec<u8>,
    limit: Duration,
) -> Result<(u32, String, String), CommandError> {
    let output_limit=if command==agent::devices::MANAGE { 192*1024 } else {64*1024};
    let timeout = route_connect_timeout(&options) + limit;
    tokio::time::timeout(timeout, async {
        let route = connect_route_typed(&server, options, None).await?;
        let channel = route
            .destination
            .channel_open_session()
            .await
            .map_err(|e| CommandError::from(e.to_string()))?;
        channel
            .exec(true, command)
            .await
            .map_err(|e| CommandError::from(e.to_string()))?;
        let (mut reader, writer) = channel.split();
        // SSH windows can stall either side if we send before reading output.
        let send = async {
            writer
                .data_bytes(input)
                .await
                .map_err(|e| CommandError::from(e.to_string()))?;
            writer
                .eof()
                .await
                .map_err(|e| CommandError::from(e.to_string()))
        };
        let receive = async {
            let (mut stdout, mut stderr, mut status) = (Vec::new(), Vec::new(), None);
            while let Some(message) = reader.wait().await {
                match message {
                    russh::ChannelMsg::Data { data } => {
                        stdout.extend_from_slice(
                            &data[..data.len().min(output_limit - stdout.len())],
                        );
                    }
                    russh::ChannelMsg::ExtendedData { data, .. } => {
                        stderr.extend_from_slice(
                            &data[..data.len().min(output_limit - stderr.len())],
                        );
                    }
                    russh::ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
                    russh::ChannelMsg::Failure => {
                        return Err("Сервер отклонил запуск команды".into())
                    }
                    _ => {}
                }
            }
            let status = status.ok_or("Сервер закрыл SSH-канал без кода завершения")?;
            Ok((
                status,
                String::from_utf8_lossy(&stdout).into_owned(),
                String::from_utf8_lossy(&stderr).into_owned(),
            ))
        };
        let result = tokio::try_join!(send, receive).map(|(_, result)| result);
        route.disconnect().await;
        result
    })
    .await
    .map_err(|_| CommandError {
        kind: CommandErrorKind::Timeout,
        message: "Сервер не ответил вовремя".into(),
    })?
}

/// Execute a streaming command on a dedicated authenticated SSH route.
pub async fn with_command_stream<T, F, Fut>(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    command: &str,
    use_stream: F,
) -> Result<T, String>
where
    F: FnOnce(russh::ChannelStream<client::Msg>) -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    with_command_stream_typed(server, options, command, use_stream).await
}

/// Preserve domain failures from the stream callback instead of reducing them to text.
pub async fn with_command_stream_typed<T, E, F, Fut>(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    command: &str,
    use_stream: F,
) -> Result<T, E>
where
    E: From<CommandError>,
    F: FnOnce(russh::ChannelStream<client::Msg>) -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
{
    let limit = route_connect_timeout(&options);
    let route = connect_route_typed(&server, options, Some(limit))
        .await
        .map_err(E::from)?;
    let result = async {
        let open = tokio::time::timeout(Duration::from_secs(8), async {
            let channel = route
                .destination
                .channel_open_session()
                .await
                .map_err(|e| CommandError {
                    kind: CommandErrorKind::Unavailable,
                    message: e.to_string(),
                })?;
            channel
                .exec(true, command)
                .await
                .map_err(|e| CommandError {
                    kind: CommandErrorKind::Unavailable,
                    message: e.to_string(),
                })?;
            Ok::<_, CommandError>(channel)
        })
        .await
        .map_err(|_| CommandError {
            kind: CommandErrorKind::Timeout,
            message: "Сервер не открыл файловый канал SSH вовремя".into(),
        });
        let channel = open.map_err(E::from)?.map_err(E::from)?;
        use_stream(channel.into_stream()).await
    }
    .await;
    route.disconnect().await;
    result
}

/// Android calls this from a worker thread outside the tunnel runtime.
pub async fn with_terminal_channel<F, Fut>(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    cancel: tokio::sync::watch::Receiver<bool>,
    action: F,
) -> Result<(), String>
where
    F: FnOnce(russh::Channel<client::Msg>) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    with_terminal_channel_typed(server, options, cancel, move |channel| async move {
        action(channel).await.map_err(StartupError::operation)
    })
    .await
    .map_err(|error| error.message)
}
pub async fn with_terminal_channel_typed<F, Fut>(
    server: EmbeddedServer,
    mut options: EmbeddedOptions,
    mut cancel: tokio::sync::watch::Receiver<bool>,
    action: F,
) -> Result<(), StartupError>
where
    F: FnOnce(russh::Channel<client::Msg>) -> Fut,
    Fut: std::future::Future<Output = Result<(), StartupError>>,
{
    options.terminal_session = true;
    let first = options.jumps.first().map_or(&server, |hop| &hop.server);
    // A loopback SSH endpoint belongs to this machine, never a physical NIC.
    if is_local_ssh_endpoint(&first.host) {
        options.bind_physical_interface = false;
    }
    if *cancel.borrow() {
        return Ok(());
    }
    let limit = route_connect_timeout(&options);
    let route = tokio::select! {
        biased;
        _=cancel.changed()=>return Ok(()),
        value=connect_route_startup(&server,options,Some(limit),None)=>value?,
    };
    let result = tokio::select! {
        biased;
        _=cancel.changed()=>Ok(()),
        value=async{
            let channel=tokio::time::timeout(Duration::from_secs(8),route.destination.channel_open_session())
                .await.map_err(|_|StartupError::new(StartupCode::Timeout,"Сервер не открыл терминал вовремя."))?.map_err(|_|StartupError::new(StartupCode::PermissionDenied,"Сервер отклонил терминал."))?;
            action(channel).await
        }=>value,
    };
    route.disconnect().await;
    result
}

/// Android calls this from a worker thread outside the tunnel runtime.
pub fn run_on_server_blocking(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    command: &str,
    input: Vec<u8>,
    limit: Duration,
) -> Result<(u32, String, String), String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(run_on_server(server, options, command, input, limit))
}

#[cfg(test)]
async fn connect_ssh<A: ToSocketAddrs>(
    server: &EmbeddedServer,
    addrs: A,
    options: EmbeddedOptions,
) -> Result<client::Handle<SshClient>, String> {
    let key_pair = load_identity(server)?;
    let mut session = handshake(server, addrs, options, Arc::new(TcpObserver::default()), None).await?;
    authenticate_ssh(server, &mut session, key_pair).await?;
    Ok(session)
}

fn route_identity(server: &EmbeddedServer, options: &EmbeddedOptions) -> Result<ssh_key::PrivateKey, String> {
    match &options.app_keys {
        Some(keys) => keys.get(&server.key_path).cloned().ok_or_else(|| "Ключ маршрута недоступен".into()),
        None => load_identity(server),
    }
}

fn load_identity(server: &EmbeddedServer) -> Result<ssh_key::PrivateKey, String> {
    identity::load(std::path::Path::new(&server.key_path))
}

async fn authenticate_ssh(
    server: &EmbeddedServer,
    session: &mut client::Handle<SshClient>,
    key_pair: ssh_key::PrivateKey,
) -> Result<(), String> {
    authenticate_ssh_observed(server, session, key_pair, None).await
}
async fn authenticate_ssh_observed(
    server: &EmbeddedServer,
    session: &mut client::Handle<SshClient>,
    key_pair: ssh_key::PrivateKey,
    progress: Option<&RouteProgress>,
) -> Result<(), String> {
    #[cfg(test)]
    agent_preflight_tests::lab::mark("auth_start");
    let hash = session
        .best_supported_rsa_hash()
        .await
        .map_err(|error| error.to_string())?
        .flatten();
    let auth = session
        .authenticate_publickey(
            server.user.clone(),
            PrivateKeyWithHashAlg::new(Arc::new(key_pair), hash),
        )
        .await
        .map_err(|error| { if matches!(error, russh::Error::NoAuthMethod | russh::Error::NotAuthenticated) { if let Some(progress)=progress {progress.failed(CommandErrorKind::Authentication);} } friendly_auth_error(server,error) })?;

    if !auth.success() {
        if let Some(progress) = progress {
            progress.failed(CommandErrorKind::Authentication);
        }
        return Err(format!(
            "Embedded SSH public key authentication failed for {}@{}. Check username, key path, authorized_keys, and key permissions.",
            server.user, server.host
        ));
    }

    #[cfg(test)]
    agent_preflight_tests::lab::mark("auth_ok");
    Ok(())
}

fn route_connect_timeout(options: &EmbeddedOptions) -> Duration {
    Duration::from_secs(if options.jumps.is_empty() { 15 } else { 25 })
}

/// A timeout must identify the blocked hop, without publishing keys or addresses.
struct RouteProgress {
    unavailable_code: std::sync::Mutex<Option<StartupCode>>,
    failure: std::sync::Mutex<Option<CommandErrorKind>>,
    total: usize,
    current: std::sync::Mutex<Option<(usize, String, &'static str, std::time::Instant)>>,
    trace: Option<SocksTrace>,
}
impl RouteProgress {
    fn new(total: usize, trace: Option<SocksTrace>) -> Self {
        Self { unavailable_code: Default::default(), total, current: Default::default(), trace, failure: Default::default() }
    }
    fn enter(&self, hop: usize, name: &str, phase: &'static str) {
        *self.current.lock().unwrap() = Some((hop, name.into(), phase, std::time::Instant::now()));
        if let Some(trace) = &self.trace {
            trace.event(phase, Some((hop, self.total)));
        }
    }
    fn failed(&self, kind: CommandErrorKind) { if let Ok(mut failure)=self.failure.lock() { *failure=Some(kind); } }
    fn unavailable(&self, code: StartupCode) {
        *self.unavailable_code.lock().unwrap() = Some(code);
    }
    fn waiting(&self) -> String {
        let current = self.current.lock().unwrap();
        let Some((hop, name, phase, since)) = current.as_ref() else {
            return "Проверяем SSH-маршрут".into();
        };
        let detail = match *phase {
            "route_key_load" => "загрузка ключа",
            "route_direct_tcpip" => "открытие direct-tcpip на предыдущем сервере",
            "route_handshake" => "SSH-handshake через промежуточный сервер",
            "route_entry_handshake" => "SSH-handshake входного сервера",
            "route_entry" => "TCP входного сервера",
            "route_authentication" => "аутентификация SSH",
            _ => "подключение SSH",
        };
        format!("SSH-звено {hop}/{} ({name}). Этап: {detail}; ожидание {} мс", self.total, since.elapsed().as_millis())
    }
}

async fn connect_route_typed(
    server: &EmbeddedServer,
    options: EmbeddedOptions,
    limit: Option<Duration>,
) -> Result<SshRoute, CommandError> {
    connect_route_startup(server, options, limit, None)
        .await
        .map_err(|error| CommandError {
            kind: match error.code {
                StartupCode::HostKeyRejected => CommandErrorKind::HostKey,
                StartupCode::KeyUnavailable => CommandErrorKind::KeyUnavailable,
                StartupCode::SshAuthentication => CommandErrorKind::Authentication,
                StartupCode::Timeout => CommandErrorKind::Timeout,
                _ => CommandErrorKind::Unavailable,
            },
            message: error.message,
        })
}

async fn connect_route_startup(
    server: &EmbeddedServer,
    mut options: EmbeddedOptions,
    limit: Option<Duration>,
    trace: Option<SocksTrace>,
) -> Result<SshRoute, StartupError> {
    options
        .ssh_tuning
        .validate()
        .map_err(|e| StartupError::new(StartupCode::InvalidRequest, e))?;
    if options.jumps.len() > MAX_SSH_JUMPS {
        return Err(StartupCode::InvalidEndpoint.into());
    }
    let mut endpoints =
        std::collections::HashSet::from([(server.host.to_ascii_lowercase(), server.port)]);
    if options
        .jumps
        .iter()
        .any(|jump| !endpoints.insert((jump.server.host.to_ascii_lowercase(), jump.server.port)))
    {
        return Err(StartupCode::InvalidEndpoint.into());
    }
    let rejected = Arc::new(std::sync::atomic::AtomicBool::new(false));
    options.host_key_rejected = Some(rejected.clone());
    let progress = RouteProgress::new(options.jumps.len() + 1, trace);
    let outcome = match limit {
        Some(limit) => {
            tokio::time::timeout(limit, connect_route_observed(server, options, &progress)).await
        }
        None => Ok(connect_route_observed(server, options, &progress).await),
    };
    match outcome {
        Err(_) => Err(StartupError {
            code: StartupCode::Timeout,
            message: format!(
                "Embedded SSH connect/authentication timed out. {}",
                progress.waiting()
            ),
        }),
        Ok(Err(message)) => {
            let kind = if rejected.load(std::sync::atomic::Ordering::Relaxed) {
                CommandErrorKind::HostKey
            } else {
                progress
                    .failure
                    .lock()
                    .ok()
                    .and_then(|v| *v)
                    .unwrap_or(CommandErrorKind::Unavailable)
            };
            Err(StartupError::new(
                match kind {
                    CommandErrorKind::HostKey => StartupCode::HostKeyRejected,
                    CommandErrorKind::KeyUnavailable => StartupCode::KeyUnavailable,
                    CommandErrorKind::Authentication => StartupCode::SshAuthentication,
                    CommandErrorKind::Timeout => StartupCode::Timeout,
                    CommandErrorKind::Unavailable => progress.unavailable_code.lock().unwrap().unwrap_or(StartupCode::SshUnavailable),
                },
                message,
            ))
        }
        Ok(Ok(route)) => Ok(route),
    }
}

async fn connect_route_with_limit(
    server: &EmbeddedServer,
    options: EmbeddedOptions,
    limit: Duration,
    trace: Option<SocksTrace>,
) -> Result<SshRoute, String> {
    let progress = RouteProgress::new(options.jumps.len() + 1, trace);
    tokio::time::timeout(limit, connect_route_observed(server, options, &progress)).await
        .map_err(|_| format!("Embedded SSH connect/authentication timed out. {}", progress.waiting()))?
}

async fn handshake_via(
    fixed_relay: bool,
    server: &EmbeddedServer,
    options: EmbeddedOptions,
    previous: Option<&client::Handle<SshClient>>,
    observer: Arc<TcpObserver>,
    progress: &RouteProgress,
    hop: usize,
) -> Result<client::Handle<SshClient>, String> {
    let result = if let Some(previous) = previous {
        progress.enter(hop, &server.name, "route_direct_tcpip");
        let channel = if fixed_relay {
            let channel = previous.channel_open_session().await.map_err(|e|e.to_string())?;
            channel.exec(true,secret_tunnel_mux::agent::devices::RELAY).await.map_err(|e|e.to_string())?;
            channel
        } else {
            previous.channel_open_direct_tcpip(&server.host, server.port.into(), "127.0.0.1", 0)
            .await
            .map_err(|error| format!("SSH-проброс до {}:{} отклонён или недоступен: {error}", server.host, server.port))?
        };
        progress.enter(hop, &server.name, "route_handshake");
        let stream = channel.into_stream();
        #[cfg(test)]
        let stream = agent_preflight_tests::lab::lab_io::Meter::new(stream, hop - 1);
        #[cfg(test)]
        let bypass = std::env::var("ST_LAB_ORIGINAL").as_deref() == Ok("1");
        #[cfg(test)]
        if bypass {
            return handshake_stream(server, stream, options).await;
        }
        handshake_stream(server, jump_stream::JumpStream::new(stream), options).await
    } else {
        progress.enter(hop, &server.name, "route_entry");
        handshake(server, (server.host.as_str(), server.port), options, observer, Some(progress)).await
    };
    if result.is_err() && progress.current.lock().unwrap().as_ref().is_some_and(|v| matches!(v.2,"route_handshake" | "route_entry_handshake")) {
        progress.unavailable(StartupCode::SshHandshakeFailed);
    }
    result
}

async fn route_handshake(server: &EmbeddedServer, options: EmbeddedOptions) -> Result<SshRoute, String> {
    let progress = RouteProgress::new(options.jumps.len() + 1, None);
    route_handshake_observed(server, options, &progress).await
}

async fn route_handshake_observed(server: &EmbeddedServer, mut options: EmbeddedOptions, progress: &RouteProgress) -> Result<SshRoute, String> {
    options.ssh_tuning.validate()?;
    let outer_tcp = Arc::new(TcpObserver::default());
    let jumps = std::mem::take(&mut options.jumps);
    if jumps.len() > MAX_SSH_JUMPS {
        return Err(format!("Допустимо не более {MAX_SSH_JUMPS} промежуточных SSH-серверов"));
    }
    let mut endpoints = std::collections::HashSet::from([(server.host.to_ascii_lowercase(), server.port)]);
    for jump in &jumps {
        if !endpoints.insert((jump.server.host.to_ascii_lowercase(), jump.server.port)) {
            return Err("SSH-маршрут повторяет адрес сервера".into());
        }
    }
    let entry = jumps.first().map(|jump| &jump.server).unwrap_or(server);
    let mut security = ssh_security::Session { hops: Vec::with_capacity(jumps.len() + 1), bootstrap_dns: entry.host.parse::<std::net::IpAddr>().is_err() };
    let mut sessions = Vec::with_capacity(jumps.len());
    let mut fixed_relay = false;
    let mut udp_ack_hop = None;
    for (index, jump) in jumps.into_iter().enumerate() {
        if index > 0 && !fixed_relay {
            udp_ack_hop = Some(index);
        }
        let observer = ssh_security::HopObserver::new(&jump.server.name);
        security.hops.push(observer.clone());
        let hop_options = EmbeddedOptions {
            terminal_session: options.terminal_session,
            security_observer: Some(observer),
            host_key_rejected: options.host_key_rejected.clone(),
            ssh_tuning: options.ssh_tuning.clone(),
            host_key_sha256: jump.host_key_sha256,
            protect_socket: options.protect_socket.clone(),
            bind_physical_interface: options.bind_physical_interface,
            route_note: options.route_note.clone(),
            ..Default::default()
        };
        let result = async {
            progress.enter(index + 1, &jump.server.name, "route_key_load");
            let identity = route_identity(&jump.server, &options).inspect_err(|_| { progress.failed(CommandErrorKind::KeyUnavailable); })?;
            let mut session = handshake_via(fixed_relay, &jump.server, hop_options, sessions.last(), outer_tcp.clone(), progress, index + 1).await?;
            progress.enter(index + 1, &jump.server.name, "route_authentication");
            fixed_relay = identity.comment().as_bytes() == secret_tunnel_mux::agent::devices::RELAY.as_bytes();
            authenticate_ssh_observed(&jump.server, &mut session, identity, Some(progress)).await?;
            Ok::<_, String>(session)
        }.await;
        sessions.push(result.map_err(|error| format!("SSH-звено {} ({}): {error}", index + 1, jump.server.name))?);
    }
    let observer = ssh_security::HopObserver::new(&server.name);
    security.hops.push(observer.clone());
    options.security_observer = Some(observer);
    let destination = handshake_via(fixed_relay, server, options, sessions.last(), outer_tcp.clone(), progress, security.hops.len()).await?;
    Ok(SshRoute { destination, jumps: sessions, udp_ack_hop, outer_tcp, security })
}

async fn connect_route(server: &EmbeddedServer, options: EmbeddedOptions) -> Result<SshRoute, String> {
    let progress = RouteProgress::new(options.jumps.len() + 1, None);
    connect_route_observed(server, options, &progress).await
}

async fn connect_route_observed(server: &EmbeddedServer, options: EmbeddedOptions, progress: &RouteProgress) -> Result<SshRoute, String> {
    progress.enter(options.jumps.len() + 1, &server.name, "route_key_load");
    let identity = route_identity(server, &options).inspect_err(|_| { progress.failed(CommandErrorKind::KeyUnavailable); })?;
    let mut route = route_handshake_observed(server, options, progress).await?;
    progress.enter(progress.total, &server.name, "route_authentication");
    authenticate_ssh_observed(server, &mut route.destination, identity, Some(progress)).await?;
    Ok(route)
}

#[cfg(any(target_os = "macos", target_os = "android", windows))]
type AppRoute=(PriorityUdpRouter,usize);
#[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
type AppRoute=();

async fn handle_socks_client(
    mut stream: TcpStream,
    originator_addr: std::net::SocketAddr,
    transport: Endpoint,
    counters: Arc<TrafficCounters>,
    logs: &Arc<std::sync::Mutex<Vec<String>>>,
    buffers: DatagramBuffers,
    app_route: Option<AppRoute>,
    ipv6: Option<Ipv6Support>,
    observations: Option<crate::connection_observations::Scope>,
    dns: DnsPolicy,
    socket_trace: Option<SocksTrace>,
) -> Result<(), String> {
    let mut request =
        match tokio::time::timeout(Duration::from_secs(10), read_socks5_request(&mut stream, socket_trace.as_ref()))
            .await
            .map_err(|_| "SOCKS handshake timed out".to_string())?
        {
            Ok(request) => request,
            Err(error) => {
                let _ = stream.shutdown().await;
                return Err(error);
            }
        };

    if request.command == 0x03 {
        return relay_udp_association(
            stream,
            originator_addr,
            request.port,
            app_route,
            transport,
            counters,
            buffers,
            DNS_IDLE,
            ipv6,
            observations,
            dns,
        )
        .await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    if app_route.is_some() {
        write_socks5_reply(&mut stream, 0x07).await?;
        return Ok(());
    }

    // A final short SOCKS write must not wait for the local peer's delayed ACK.
    let _ = stream.set_nodelay(true);
    let probe = stream.local_addr().is_ok_and(|addr| crate::connection_checks::is_probe(originator_addr, addr));
    let requested = request.host.clone();
    let mut observation = observations.as_ref().filter(|scope| scope.token() != 0).and_then(|scope| scope.begin(crate::connection_observations::Draft {
        protocol: "TCP".into(), destination: Some(request.host.clone()), port: Some(request.port),
        name: if request.host.parse::<std::net::IpAddr>().is_err() { crate::connection_observations::NameEvidence::exact("request", &request.host) } else { None },
        action: crate::connection_observations::Action::Tunnel, ..Default::default()
    }));
    let result: Result<(), String> = async {
    // DNS over TCP goes to the same reachable resolver as DNS over UDP.
    if request.port == 53 {
        request.host = dns.resolver.to_string();
    }

    if request.host.parse::<std::net::IpAddr>().is_ok_and(|ip| !ipv6::allowed(ipv6, FlowKind::Tcp,
        udp_protocol::PacketAddress::Socket(std::net::SocketAddr::new(ip, request.port)))) {
        if let Some(item) = &mut observation { item.blocked(); }
        write_socks5_reply(&mut stream, 0x08).await?;
        return Ok(());
    }
    let fake_ip = tls_target::is_fake_ip(&request.host);
    let (destination, preface) = if fake_ip {
        // The proxy client sends ClientHello only after SOCKS CONNECT succeeds.
        // Delay opening the SSH channel until its visible server name is known.
        write_socks5_reply(&mut stream, 0x00).await?;
        let recovered = tokio::time::timeout(
            Duration::from_secs(10),
            tls_target::read_server_name(&mut stream),
        )
        .await
        .map_err(|_| "Timed out recovering TLS server name for local fake-IP destination")??;
        super::log_line(
            logs,
            "SOCKS: local fake-IP destination restored from TLS server name",
        );
        recovered
    } else {
        (request.host.clone(), Vec::new())
    };
    if std::env::var_os("SECRET_TUNNEL_TRACE_DESTINATIONS").is_some() {
        super::log_line(
            logs,
            format!(
                "SOCKS destination: {}:{} -> {}:{}",
                request.host, request.port, destination, request.port
            ),
        );
    }

    if let Some(item) = &observation {
        item.target(&destination, (requested != destination).then_some(requested.as_str()),
            if fake_ip { crate::connection_observations::NameEvidence::exact("tls", &destination) }
            else if request.host.parse::<std::net::IpAddr>().is_err() { crate::connection_observations::NameEvidence::exact("request", &destination) } else { None });
    }
    let target =
        udp_protocol::encode_target(&destination, request.port).map_err(|e| e.to_string())?;
    #[cfg(any(windows, target_os = "macos"))]
    let dedicated = match app_route.as_ref().filter(|_| !probe) {
        Some((router, index)) => router.acquire(*index).await,
        None => None,
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let dedicated: Option<(Endpoint, Arc<TrafficCounters>)> = None;
    // A failed transport can be retried only before giving the relay any
    // application bytes. Do not retry a refusal from the target itself.
    let (opening, counters, selected) = if let Some((route, stats)) = dedicated {
        match route.open(FlowKind::Tcp, target.clone()).await {
            Err(_) if route.error().is_some() => {
                (transport.open(FlowKind::Tcp, target).await, counters, false)
            }
            result => (result, stats, true),
        }
    } else if probe {
        (transport.probe_tcp(target).await, counters, false)
    } else {
        (transport.open(FlowKind::Tcp, target).await, counters, false)
    };
    if selected {
        if let Some(item) = &observation {
            item.set_channel(crate::connection_observations::Channel::PriorityUdp);
        }
    }
    #[cfg(all(debug_assertions, feature = "dbd-qa", any(windows, target_os = "macos")))]
    if let Some((_, index)) = &app_route {
        secret_tunnel_mux::dbd_qa::record("tcp", [
            *index as u64 + 1, selected as u64, opening.is_ok() as u64, 0, 0, 0,
        ]);
    }
    let mut flow = match opening {
        Ok(flow) => flow,
        Err(error) => {
            if !fake_ip {
                let _ = write_socks5_reply(&mut stream, 0x04).await;
            }
            return Err(error);
        }
    };

    if let Some(item) = &observation { item.opened(); }
    if !fake_ip {
        write_socks5_reply(&mut stream, 0x00).await?;
    }
    let usage = app_usage::FlowUsage::for_listener(app_route.as_ref().filter(|_| !probe), false,
        &format!("{}:{}", request.host, request.port));
    if !preface.is_empty() {
        for chunk in preface.chunks(secret_tunnel_mux::TCP_CHUNK) {
            flow.sender().send(chunk.to_vec()).await?;
        }
        counters.add_tx(preface.len() as u64);
        usage.add_tx(preface.len() as u64);
    }
    let relay_started = std::time::Instant::now();
    let result = secret_tunnel_mux::relay(&mut flow, &mut stream, |direction, count| match direction {
        secret_tunnel_mux::Direction::Upload => {
            counters.add_tx(count as u64);
            usage.add_tx(count as u64);
        }
        secret_tunnel_mux::Direction::Download => {
            counters.add_rx(count as u64);
            usage.add_rx(count as u64);
        }
    })
    .await;
    if let Err(error) = &result {
        flow.record_tcp(secret_tunnel_mux::TcpStage::Relay, relay_started.elapsed(), Err(error));
    }
    result
    }.await;
    if let Some(item) = &mut observation { item.finish(if result.is_ok() { "closed" } else { "failed" }, result.as_ref().err().map(String::as_str)); }
    result
}

#[derive(Clone, Debug)]
struct SocksRequest {
    command: u8,
    host: String,
    port: u16,
}

async fn read_socks5_request(stream: &mut TcpStream, trace: Option<&SocksTrace>) -> Result<SocksRequest, String> {
    let mut greeting = [0_u8; 2];
    stream
        .read_exact(&mut greeting)
        .await
        .map_err(|error| error.to_string())?;
    if greeting[0] != 0x05 {
        return Err("Unsupported SOCKS version".to_string());
    }

    let methods_len = greeting[1] as usize;
    let mut methods = vec![0_u8; methods_len];
    stream
        .read_exact(&mut methods)
        .await
        .map_err(|error| error.to_string())?;
    if !methods.contains(&0x00) {
        stream
            .write_all(&[0x05, 0xff])
            .await
            .map_err(|error| error.to_string())?;
        return Err("SOCKS client did not offer no-auth method".to_string());
    }
    stream
        .write_all(&[0x05, 0x00])
        .await
        .map_err(|error| error.to_string())?;
    if let Some(trace) = trace { trace.stage("greeting_sent"); }

    let mut head = [0_u8; 4];
    stream
        .read_exact(&mut head)
        .await
        .map_err(|error| error.to_string())?;
    if head[0] != 0x05 {
        return Err("Unsupported SOCKS request version".to_string());
    }
    if head[2] != 0 || !matches!(head[1], 0x01 | 0x03) {
        write_socks5_reply(stream, 0x07).await?;
        return Err("Only SOCKS CONNECT and UDP ASSOCIATE are supported".to_string());
    }

    let host = match head[3] {
        0x01 => {
            let mut octets = [0_u8; 4];
            stream
                .read_exact(&mut octets)
                .await
                .map_err(|error| error.to_string())?;
            format!("{}.{}.{}.{}", octets[0], octets[1], octets[2], octets[3])
        }
        0x03 => {
            let mut len = [0_u8; 1];
            stream
                .read_exact(&mut len)
                .await
                .map_err(|error| error.to_string())?;
            let mut name = vec![0_u8; len[0] as usize];
            stream
                .read_exact(&mut name)
                .await
                .map_err(|error| error.to_string())?;
            String::from_utf8(name).map_err(|error| error.to_string())?
        }
        0x04 => {
            let mut octets = [0_u8; 16];
            stream
                .read_exact(&mut octets)
                .await
                .map_err(|error| error.to_string())?;
            std::net::Ipv6Addr::from(octets).to_string()
        }
        _ => {
            write_socks5_reply(stream, 0x08).await?;
            return Err("Unsupported SOCKS address type".to_string());
        }
    };

    let mut port = [0_u8; 2];
    stream
        .read_exact(&mut port)
        .await
        .map_err(|error| error.to_string())?;

    Ok(SocksRequest {
        command: head[1],
        host,
        port: u16::from_be_bytes(port),
    })
}

/// Idle limits for an association whose every datagram went to port 53.
///
/// A DNS exchange ends within milliseconds, yet a TUN adapter keeps the SOCKS
/// association for its own idle timeout (60 s in hev-socks5-tunnel) and each
/// resolver query opens a new one. Every association holds a flow and a whole
/// receive window on both ends, so a burst of lookups could exhaust the session.
/// Closing a quiet DNS association early returns those; the adapter transparently
/// opens a new association for a later datagram from the same socket.
#[derive(Clone, Copy)]
struct DnsIdle {
    /// After at least one reply was relayed back.
    answered: Duration,
    /// While no reply has arrived: covers resolver retransmissions.
    unanswered: Duration,
}

const DNS_IDLE: DnsIdle = DnsIdle {
    answered: Duration::from_secs(5),
    unanswered: Duration::from_secs(15),
};

#[cfg(test)]
const TUNNEL_DNS: std::net::SocketAddr =
    std::net::SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::new(1, 1, 1, 1)), 53);
#[derive(PartialEq)]
enum ObservedTarget { Socket(std::net::SocketAddr), Domain(String,u16) }
impl ObservedTarget {
    fn matches(&self,address:udp_protocol::PacketAddress<'_>)->bool {
        match (self,address) { (Self::Socket(a),udp_protocol::PacketAddress::Socket(b))=>*a==b,
            (Self::Domain(a,p),udp_protocol::PacketAddress::Domain(b,q))=>a==b && *p==q,_=>false }
    }
}
struct UdpObservations {
    scope: Option<crate::connection_observations::Scope>,token:u64,
    targets: Vec<(ObservedTarget,Option<crate::connection_observations::Observation>,bool)>,
    dns: DnsPolicy,
}
impl UdpObservations {
    fn new(scope:Option<crate::connection_observations::Scope>,dns:DnsPolicy)->Self {Self {scope,token:0,targets:Vec::new(),dns}}
    fn packet(&mut self,address:udp_protocol::PacketAddress<'_>,allowed:bool)->Option<usize> {
        let scope=self.scope.as_ref()?;let token=scope.token();if token==0 {return None}
        if token!=self.token {self.targets.clear();self.token=token;}
        if let Some(index)=self.targets.iter().position(|(target,_,_)|target.matches(address)) {return Some(index)}
        if self.targets.len()>=8 {return None}
        let (key,host,port)=match address {
            udp_protocol::PacketAddress::Socket(a)=>(ObservedTarget::Socket(a),a.ip().to_string(),a.port()),
            udp_protocol::PacketAddress::Domain(h,p)=>(ObservedTarget::Domain(h.into(),p),h.to_owned(),p),
        };
        let actual=if port==53 {self.dns.resolver.to_string()} else {host.clone()};
        let name=if actual.parse::<std::net::IpAddr>().is_err() {crate::connection_observations::NameEvidence::exact("request",&actual)} else {None};
        let mut item=scope.begin(crate::connection_observations::Draft {protocol:"UDP".into(),destination:Some(actual.clone()),requested_destination:(actual!=host).then_some(host),port:Some(port),name,
            action:crate::connection_observations::Action::Tunnel,..Default::default()});
        if !allowed {if let Some(item)=&mut item {item.blocked();}}
        self.targets.push((key,item,false));Some(self.targets.len()-1)
    }
    fn queued(&mut self,index:Option<usize>) {
        if let Some((_,Some(item),queued))=index.and_then(|i|self.targets.get_mut(i)) {if !*queued {item.queued();*queued=true;}}
    }
    fn finish(&mut self,result:&Result<(),String>) {for (_,item,_) in &mut self.targets {if let Some(item)=item {item.finish(if result.is_ok() {"closed"} else {"failed"},result.as_ref().err().map(String::as_str));}}}
}

async fn relay_udp_association(
    mut control: TcpStream,
    peer: std::net::SocketAddr,
    requested_port: u16,
    app_route: Option<AppRoute>,
    transport: Endpoint,
    counters: Arc<TrafficCounters>,
    buffers: DatagramBuffers,
    dns_idle: DnsIdle,
    ipv6: Option<Ipv6Support>,
    observations: Option<crate::connection_observations::Scope>,
    dns: DnsPolicy,
) -> Result<(), String> {
    let probe = control
        .local_addr()
        .is_ok_and(|addr| crate::connection_checks::is_probe(peer, addr));
    let mut primary = if app_route.is_none() || probe {
        let opening = if probe {
            transport.probe_udp().await
        } else {
            transport.open(FlowKind::Udp, Vec::new()).await
        };
        match opening {
            Ok(flow) => Some(flow),
            Err(error) => {
                let _ = write_socks5_reply(&mut control, 0x01).await;
                return Err(error);
            }
        }
    } else {
        None
    };
    let local = control.local_addr().map_err(|e| e.to_string())?;
    let socket = tokio::net::UdpSocket::bind((local.ip(), 0))
        .await
        .map_err(|e| e.to_string())?;
    let bound = socket.local_addr().map_err(|e| e.to_string())?;
    let mut reply = udp_protocol::encode_packet(bound, &[]).map_err(|e| e.to_string())?;
    reply[0] = 5;
    control.write_all(&reply).await.map_err(|e| e.to_string())?;
    let mut control_buffer = [0; 1];
    let mut endpoint = if requested_port == 0 {
        None
    } else {
        Some(std::net::SocketAddr::new(peer.ip(), requested_port))
    };
    // Keep the local SOCKS association across an app SSH restart. On Android,
    // only a validated datagram may wake the independent route.
    let mut carry = None;
    let mut replacement = None;
    // Accounting belongs to the local association, including route changes.
    let mut usage: Option<Arc<app_usage::FlowUsage>> = None;
    loop {
        let mut first = carry.take();
        #[cfg(any(target_os = "macos", target_os = "android", windows))]
        let dedicated = if let Some((router, index)) = app_route.as_ref().filter(|_| !probe && replacement.is_none()) {
            while first.is_none() {
                let (packet, source) = tokio::select! {
                    _=control.read(&mut control_buffer)=>return Ok(()),
                    result=buffers.recv(&socket)=>result.map_err(|e|e.to_string())?,
                };
                if source.ip() != peer.ip()
                    || endpoint.is_some_and(|expected| expected != source)
                    || udp_protocol::parse_packet(&packet).is_err()
                {
                    continue;
                }
                endpoint = Some(source);
                first = Some((packet, source));
            }
            #[cfg(all(debug_assertions, feature = "dbd-qa"))]
            let started = std::time::Instant::now();
            let chosen = router.acquire(*index).await;
            #[cfg(all(debug_assertions, feature = "dbd-qa"))]
            secret_tunnel_mux::dbd_qa::record("acquire", [
                *index as u64 + 1, chosen.is_some() as u64, started.elapsed().as_micros() as u64, 0, 0, 0,
            ]);
            chosen
        } else {
            None
        };
        #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
        let dedicated: Option<(Endpoint, Arc<TrafficCounters>)> = None;
        let (dedicated, mut flow) = match (replacement.take(), dedicated, primary.take()) {
            (Some((route, flow)), _, _) => (Some(route), flow),
            (_, Some((route, stats)), _) => match route.open(FlowKind::Udp, Vec::new()).await {
                Ok(flow) => (Some((route, stats)), flow),
                // OpenUdp does not specify a target. Failure here cannot
                // represent a refusal from the game's server.
                Err(_) if cfg!(any(windows, target_os = "macos")) || route.error().is_some() => {
                    (None, transport.open(FlowKind::Udp, Vec::new()).await?)
                }
                Err(error) => return Err(error),
            },
            (_, None, Some(flow)) => (None, flow),
            (_, None, None) => (None, transport.open(FlowKind::Udp, Vec::new()).await?),
        };
        let selected = dedicated.is_some();
        let (route, counters) = dedicated.unwrap_or_else(|| (transport.clone(), counters.clone()));
        let observations = observations.as_ref().map(|s| {
            if selected {
                s.with_channel(crate::connection_observations::Channel::PriorityUdp)
            } else {
                s.clone()
            }
        });
        let sender = flow.sender();
        #[cfg(any(target_os = "macos", target_os = "android", windows))]
        let mut activity = std::time::Instant::now();
        // True while every datagram of this association went to port 53.
        let mut dns_only = true;
        let mut dns_datagrams = DnsDatagrams::new(dns.clone());
        let mut sent = false;
        let mut answered = false;
        let mut last_activity = tokio::time::Instant::now();
        let mut observed = UdpObservations::new(observations.clone(), dns.clone());
        let mut remote_closed = false;
        let recovery = async {
            #[cfg(any(windows, target_os = "macos"))]
            if let Some((router, index)) = &app_route {
                return router.recover_udp(*index).await;
            }
            std::future::pending().await
        };
        tokio::pin!(recovery);
        let result: Result<(),String> = async { loop {
        #[cfg(any(target_os = "macos", target_os = "android", windows))]
        if let Some((router,index))=&app_route {
            if activity.elapsed()>=Duration::from_secs(1) && last_activity.elapsed()<Duration::from_secs(1) {
                router.activity(*index);
                activity=std::time::Instant::now();
            }
        }
        let dns_deadline = last_activity + if answered { dns_idle.answered } else { dns_idle.unanswered };
        tokio::select! {
            _ = control.read(&mut control_buffer) => return Ok(()),
            ready = &mut recovery, if !selected && sent && !probe && app_route.is_some() => {
                replacement = Some(ready);
                return Ok(());
            }
            // Returning closes the control connection, which ends the association (RFC 1928).
            _ = tokio::time::sleep_until(dns_deadline), if dns_only && sent => return Ok(()),
            received = async {match first.take(){Some(packet)=>Ok(packet),None=>buffers.recv(&socket).await}} => {
                let (packet, source) = received.map_err(|error| {
                    sender.note_udp_failure(secret_tunnel_mux::UdpFailure::Receive, &format!("UDP local receive: {error}"));
                    error.to_string()
                })?;
                if source.ip() != peer.ip() || endpoint.is_some_and(|expected| expected != source) { continue; }
                // Keep the SOCKS socket and carry only the not-yet-sent packet
                // across a route change. Never replay a packet already queued.
                #[cfg(any(windows, target_os = "macos"))]
                if selected && sender.is_closed() && udp_protocol::parse_packet(&packet).is_ok() {
                    carry = Some((packet, source));
                    return Ok(());
                }
                let (payload, port, observation_index) = match udp_protocol::parse_packet(&packet) {
                    Ok(parsed) => {
                        // Numeric DNS is redirected below to the tunnel's IPv4
                        // resolver, so it needs no IPv6 egress on the server.
                        let egress = match parsed.address {
                            address if address.port() == 53 => udp_protocol::PacketAddress::Socket(dns.endpoint()),
                            address => address,
                        };
                        if !ipv6::allowed(ipv6, FlowKind::Udp, egress) {
                            observed.packet(parsed.address,false);
                            sender.note_udp_failure(secret_tunnel_mux::UdpFailure::Send, "IPv6 UDP blocked: exit probe failed");
                            continue;
                        }
                        if usage.is_none() {
                            let destination = match parsed.address {
                                udp_protocol::PacketAddress::Socket(address) => address.to_string(),
                                udp_protocol::PacketAddress::Domain(host, port) => format!("{host}:{port}"),
                            };
                            usage = Some(app_usage::FlowUsage::for_listener(
                                app_route.as_ref().filter(|_| !probe), true, &destination));
                        }
                        let index=observed.packet(parsed.address,true);
                        (parsed.payload.len(), parsed.address.port(), index)
                    }
                    Err(_) => continue,
                };
                endpoint = Some(source);
                dns_only &= port == 53;
                // Use the validated port of this datagram, never the association's
                // past traffic. A mixed socket still needs every DNS request rewritten.
                let (packet, dns_ticket) = if port == 53 {
                    match dns_datagrams.outgoing(&packet, std::time::Instant::now()) {
                        Ok(Some(request)) => (request.packet, request.ticket),
                        Ok(None) => continue,
                        Err(error) => {
                            sender.note_udp_failure(secret_tunnel_mux::UdpFailure::Dns, error);
                            continue;
                        }
                    }
                } else {
                    (packet, None)
                };
                sent = true;
                last_activity = tokio::time::Instant::now();
                #[cfg(all(debug_assertions, feature = "dbd-qa", any(target_os = "macos", windows)))]
                let frame_len = packet.len();
                let queued = sender.try_send_datagram(packet)?;
                #[cfg(all(debug_assertions, feature = "dbd-qa", any(target_os = "macos", windows)))]
                if let Some((_, index)) = &app_route {
                    secret_tunnel_mux::dbd_qa::record("datagram", [
                        *index as u64 + 1, selected as u64, queued as u64, frame_len as u64,
                        payload as u64, (!probe && port != 53 && frame_len <= 512) as u64,
                    ]);
                }
                if queued {
                    observed.queued(observation_index);
                    counters.add_tx(payload as u64);
                    if let Some(usage) = &usage { usage.add_tx(payload as u64); }
                } else {dns_datagrams.discard_unsent(dns_ticket);}
            }
            received = flow.recv() => {
                let packet=match received {
                    Ok(Some(packet))=>packet,
                    closed=>{remote_closed=true;return closed.map(|_|());}
                };
                // Reuse the validated payload for accounting. DNS restoration
                // changes only the SOCKS source header, never the payload.
                let Ok(parsed) = udp_protocol::parse_packet(&packet) else { continue };
                let restored = if parsed.address.port() == 53 {
                    match dns_datagrams.incoming(&packet, std::time::Instant::now()) {
                        DnsReply::Restored(data) if data.len() <= udp_protocol::MAX_FRAME => Some(data),
                        _ => continue,
                    }
                } else {
                    None
                };
                let datagram: &[u8] = restored.as_deref().unwrap_or(&packet);
                if let Some(endpoint) = endpoint {
                    secret_tunnel_mux::send_datagram(&sender, &socket, datagram, endpoint)
                        .await.map_err(|error| {
                            if !sender.is_closed() {
                                sender.note_udp_failure(secret_tunnel_mux::UdpFailure::Send, &format!("UDP local send: {error}"));
                            }
                            error.to_string()
                        })?;
                    if restored.is_some() {
                        if let Some(scope) = &observations { scope.learn_dns(parsed.payload); }
                    }
                    counters.add_rx(parsed.payload.len() as u64);
                    if let Some(usage) = &usage { usage.add_rx(parsed.payload.len() as u64); }
                }
                answered = true;
                last_activity = tokio::time::Instant::now();
                drop(packet);
            }
        }
    }}.await;
        observed.finish(&result);
        if carry.is_some() || replacement.is_some() {
            continue;
        }
        if !selected || (!remote_closed && route.error().is_none()) {
            return result;
        }
    }
}

async fn write_socks5_reply(stream: &mut TcpStream, status: u8) -> Result<(), String> {
    stream
        .write_all(&[0x05, status, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod udp_association_tests {
    use super::*;
    use secret_tunnel_mux::UDP_WINDOW;
    use std::net::SocketAddr;
    use tokio::net::{TcpListener, UdpSocket};

    const FAST: DnsIdle = DnsIdle {
        answered: Duration::from_millis(200),
        unanswered: Duration::from_millis(600),
    };

    struct Association {
        transport: Endpoint,
        app_control: TcpStream,
        app_udp: UdpSocket,
        relay: SocketAddr,
        task: tokio::task::JoinHandle<Result<(), String>>,
        targets: Arc<std::sync::Mutex<Vec<SocketAddr>>>,
    }

    /// A real multiplexer pair in memory whose server side echoes datagrams
    /// (or stays silent), and one SOCKS UDP association over loopback sockets.
    async fn association(dns_idle: DnsIdle, echo: bool) -> Association {
        association_with_ipv6(dns_idle, echo, None).await
    }

    async fn association_with_ipv6(dns_idle: DnsIdle, echo: bool, ipv6: Option<Ipv6Support>) -> Association {
        association_using_dns(dns_idle,echo,ipv6,DnsPolicy::default()).await
    }
    async fn association_using_dns(dns_idle: DnsIdle, echo: bool, ipv6: Option<Ipv6Support>, dns:DnsPolicy) -> Association {
        association_with_route(dns_idle,echo,ipv6,dns,None).await
    }
    async fn association_with_route(dns_idle: DnsIdle, echo: bool, ipv6: Option<Ipv6Support>, dns:DnsPolicy, app:Option<AppRoute>) -> Association {
        let targets=Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured=targets.clone();
        let (a, b) = tokio::io::duplex(1 << 16);
        let config = MuxConfig {
            max_flows: 8,
            udp_window: Some(UDP_WINDOW),
            ..Default::default()
        };
        let (transport, server) = tokio::join!(
            Endpoint::start(a, Role::Client, config.clone()),
            Endpoint::start(b, Role::Server, config)
        );
        let (transport, server) = (transport.unwrap(), server.unwrap());
        tokio::spawn(async move {
            while let Some(incoming) = server.accept().await {
                let captured=captured.clone();
                tokio::spawn(async move {
                    let mut flow = incoming.flow;
                    flow.accept().unwrap();
                    let sender = flow.sender();
                    if incoming.kind == FlowKind::Tcp {
                        while let Ok(Some(packet)) = flow.recv().await {
                            if sender.send(packet.to_vec()).await.is_err() { return; }
                        }
                        let _ = sender.eof().await;
                        let _ = flow.finish().await;
                        return;
                    }
                    while let Ok(Some(packet)) = flow.recv().await {
                        if let udp_protocol::PacketAddress::Socket(target)=udp_protocol::parse_packet(&packet).unwrap().address {captured.lock().unwrap().push(target);}
                        if echo {
                            let _ = sender.try_send_datagram(packet.to_vec());
                        }
                    }
                });
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut app_control = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        let (proxy_control, peer) = listener.accept().await.unwrap();
        let task = tokio::spawn(relay_udp_association(
            proxy_control,
            peer,
            0,
            app,
            transport.clone(),
            Arc::new(TrafficCounters::default()),
            DatagramBuffers::default(),
            dns_idle,
            ipv6,
            None,
            dns,
        ));
        let mut reply = [0_u8; 10];
        app_control.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[..4], [5, 0, 0, 1]);
        let relay = SocketAddr::from(([127, 0, 0, 1], u16::from_be_bytes([reply[8], reply[9]])));
        let app_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        Association { transport, app_control, app_udp, relay, task, targets }
    }

    async fn exchange(association: &Association, port: u16) {
        let packet = udp_protocol::encode_packet(([1, 1, 1, 1], port).into(), &crate::connection_checks::dns_probe_query([1,1])).unwrap();
        association.app_udp.send_to(&packet, association.relay).await.unwrap();
        let mut buffer = [0_u8; 128];
        let (count, _) = tokio::time::timeout(
            Duration::from_secs(2),
            association.app_udp.recv_from(&mut buffer),
        )
        .await
        .expect("echo through the multiplexer")
        .unwrap();
        assert_eq!(&buffer[..count], &packet[..]);
    }

    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    #[tokio::test]
    async fn only_valid_udp_wakes_its_own_route_and_delivers_the_first_packet() {
        let router=PriorityUdpRouter::build(&[false,true],&[],false).unwrap();
        let dedicated=association(FAST,true).await;
        router.mock_route(1,dedicated.transport.clone());
        let client=association_with_route(FAST,false,None,DnsPolicy::default(),Some((router.clone(),1))).await;
        client.app_udp.send_to(b"invalid",client.relay).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!router.demanded(1));
        exchange(&client,443).await;
        assert!(router.demanded(1));
        assert!(!router.demanded(0));
        assert!(client.targets.lock().unwrap().is_empty());
        assert_eq!(dedicated.targets.lock().unwrap().len(),1);
    }

    #[cfg(any(windows, target_os = "macos"))]
    async fn tcp_echo(primary: &Association, route: Option<AppRoute>) -> (u64, u64) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut socket = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        let (stream, peer) = listener.accept().await.unwrap();
        let main = primary.transport.clone();
        let counters = Arc::new(TrafficCounters::default());
        let stats = counters.clone();
        let task = tokio::spawn(async move {
            handle_socks_client(stream, peer, main, stats, &Default::default(),
                DatagramBuffers::default(), route, None, None, DnsPolicy::default(), None).await
        });
        socket.write_all(&[5, 1, 0, 5, 1, 0, 1, 192, 0, 2, 1, 1, 187]).await.unwrap();
        let mut reply = [0; 12];
        socket.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply[..4], &[5, 0, 5, 0]);
        socket.write_all(b"echo").await.unwrap();
        let mut buf = [0; 4];
        socket.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"echo");
        socket.shutdown().await.unwrap();
        task.await.unwrap().unwrap();
        counters.totals()
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    async fn desktop_tcp_uses_its_own_slot_then_main_and_back_on_new_connects() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let router = PriorityUdpRouter::new(&[false, true], &[]).unwrap();
            let main = association(FAST, true).await;
            let voice = association(FAST, true).await;
            let game = association(FAST, true).await;
            router.mock_route(0, voice.transport.clone());
            router.mock_route(1, game.transport.clone());
            assert_eq!(tcp_echo(&main, None).await, (4, 4));
            assert_eq!(tcp_echo(&main, Some((router.clone(), 1))).await, (0, 0));
            assert_eq!(router.active(1).unwrap().1.totals(), (4, 4));
            assert_eq!(router.usage(1).totals(), (4, 4, 1));
            assert_eq!(router.active(0).unwrap().1.totals(), (0, 0));
            game.transport.shutdown();
            assert_eq!(tcp_echo(&main, Some((router.clone(), 1))).await, (4, 4));
            assert_eq!(tcp_echo(&main, Some((router.clone(), 0))).await, (0, 0));
            assert_eq!(router.active(0).unwrap().1.totals(), (4, 4));
            let restored = association(FAST, true).await;
            router.mock_route(1, restored.transport.clone());
            assert_eq!(tcp_echo(&main, Some((router.clone(), 1))).await, (0, 0));
            assert_eq!(router.active(1).unwrap().1.totals(), (4, 4));
            assert_eq!(router.usage(1).totals(), (12, 12, 3));
            assert_eq!(router.usage(0).totals(), (4, 4, 1));
        }).await.expect("TCP route transition stalled");
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    async fn desktop_udp_returns_to_recovered_slot_on_the_same_socks_socket() {
        for game in [false, true] {
            check_desktop_udp_recovery(game).await;
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    async fn check_desktop_udp_recovery(game: bool) {
        let router = PriorityUdpRouter::new(&[game], &[]).unwrap();
        let dedicated = association(FAST, true).await;
        router.mock_route(0, dedicated.transport.clone());
        let client = association_with_route(FAST, true, None, DnsPolicy::default(), Some((router.clone(), 0))).await;
        exchange(&client, 443).await;
        dedicated.transport.shutdown();
        exchange(&client, 444).await;
        // Even a connected SSH can temporarily have no free flow slots.
        // Keep the main relay live while waiting for OpenUdp to succeed.
        let full = association(FAST, true).await;
        let mut held = Vec::new();
        while full.transport.snapshot().active < full.transport.snapshot().limit {
            held.push(full.transport.open(FlowKind::Udp, Vec::new()).await.unwrap());
        }
        router.mock_route(0, full.transport.clone());
        tokio::time::timeout(Duration::from_secs(2), async {
            while full.transport.snapshot().rejected == 0 { tokio::task::yield_now().await; }
        }).await.expect("no attempt to restore dedicated UDP");
        exchange(&client, 446).await;
        let restored = association(FAST, true).await;
        router.mock_route(0, restored.transport.clone());
        tokio::time::timeout(Duration::from_secs(2), async {
            while client.transport.snapshot().active > 0 { tokio::task::yield_now().await; }
        }).await.expect("main relay not retired after recovery");
        exchange(&client, 445).await;
        let expected = 4 * crate::connection_checks::dns_probe_query([1, 1]).len() as u64;
        assert_eq!(router.usage(0).totals(), (expected, expected, 1));
        assert_eq!(router.active(0).unwrap().1.totals(), (expected / 4, expected / 4));
        let fallback: Vec<_> = client.targets.lock().unwrap().iter().map(SocketAddr::port).collect();
        assert_eq!(fallback, [444, 446]);
        for (path, port) in [(&dedicated, 443), (&restored, 445)] {
            let targets = path.targets.lock().unwrap();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].port(), port);
        }
    }

    #[tokio::test]
    async fn unavailable_ipv6_udp_is_not_forwarded_and_ipv4_still_works() {
        for allowed in [false, true] {
            let support = Some(Ipv6Support { tcp: true, udp: allowed, checked_at_ms: 1 });
            let association = association_with_ipv6(FAST, true, support).await;
            let packet = udp_protocol::encode_packet("[2001:db8::1]:443".parse().unwrap(), b"v6").unwrap();
            association.app_udp.send_to(&packet, association.relay).await.unwrap();
            let mut buffer = [0; 128];
            if allowed {
                let (length, _) = tokio::time::timeout(Duration::from_secs(2), association.app_udp.recv_from(&mut buffer)).await.unwrap().unwrap();
                assert_eq!(&buffer[..length], packet);
            } else {
                assert!(tokio::time::timeout(Duration::from_millis(100), association.app_udp.recv_from(&mut buffer)).await.is_err());
                assert_eq!(association.transport.snapshot().bytes_tx, 0, "blocked IPv6 reached the server");
            }
            exchange(&association, 443).await;
            let dns = udp_protocol::encode_packet("[2001:db8::53]:53".parse().unwrap(), &crate::connection_checks::dns_probe_query([1,1])).unwrap();
            association.app_udp.send_to(&dns, association.relay).await.unwrap();
            let (length, _) = tokio::time::timeout(Duration::from_secs(2), association.app_udp.recv_from(&mut buffer)).await.unwrap().unwrap();
            assert_eq!(&buffer[..length], dns, "IPv6 DNS must use the tunneled IPv4 resolver and restore its source");
            drop(association.app_control);
            association.task.await.unwrap().unwrap();
        }
    }

    #[tokio::test]
    async fn unavailable_ipv6_tcp_is_rejected_before_opening_an_agent_flow() {
        for (destination, allowed, expected) in [("[2001:db8::1]:443", false, 8), ("203.0.113.1:443", false, 0), ("[2001:db8::1]:443", true, 0), ("[2001:db8::53]:53", false, 0), ("[::ffff:203.0.113.1]:443", false, 0)] {
            let (a, b) = tokio::io::duplex(65536);
            let (client, server) = tokio::join!(Endpoint::start(a, Role::Client, MuxConfig::default()), Endpoint::start(b, Role::Server, MuxConfig::default()));
            let (client, server) = (client.unwrap(), server.unwrap());
            let server_owner = server.clone();
            let remote = tokio::spawn(async move {
                if let Some(incoming) = server.accept().await {
                    if destination.ends_with(":53") {
                        assert_eq!(udp_protocol::parse_packet(&incoming.target).unwrap().address, udp_protocol::PacketAddress::Socket("9.9.9.9:53".parse().unwrap()));
                    }
                    let mut flow = incoming.flow;
                    flow.accept().unwrap();
                    while let Ok(Some(_)) = flow.recv().await {}
                    flow.sender().eof().await.unwrap();
                    let _ = flow.finish().await;
                }
            });
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut socket = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
            let (stream, peer) = listener.accept().await.unwrap();
            // Observe the accepted side, not the SOCKS application's socket.
            let std_stream = stream.into_std().unwrap();
            std_stream.set_nodelay(false).unwrap();
            let option_check = std_stream.try_clone().unwrap();
            let stream = TcpStream::from_std(std_stream).unwrap();
            let transport = client.clone();
            let task = tokio::spawn(async move {
                handle_socks_client(stream, peer, transport, Arc::new(TrafficCounters::default()), &Default::default(), DatagramBuffers::default(), None,
                    Some(Ipv6Support { tcp: allowed, udp: allowed, checked_at_ms: 1 }), None, DnsPolicy {resolver:"9.9.9.9".parse().unwrap(),..Default::default()}, None).await
            });
            socket.write_all(&[5, 1, 0]).await.unwrap();
            let mut method = [0; 2]; socket.read_exact(&mut method).await.unwrap();
            assert_eq!(method, [5, 0]);
            let mut request = udp_protocol::encode_packet(destination.parse().unwrap(), &[]).unwrap();
            request[..3].copy_from_slice(&[5, 1, 0]);
            socket.write_all(&request).await.unwrap();
            let mut reply = [0; 10]; socket.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply[1], expected);
            if expected == 0 {
                assert!(option_check.nodelay().unwrap());
            }
            drop(option_check);
            drop(socket);
            task.await.unwrap().unwrap();
            if expected == 8 { assert_eq!(client.snapshot().peak, 0); }
            remote.abort(); client.shutdown(); server_owner.shutdown();
        }
    }

    #[tokio::test]
    async fn custom_dns_uses_only_the_chosen_mux_destination_and_preserves_concurrent_sources() {
        let dns=DnsPolicy {resolver:"9.9.9.9".parse().unwrap(),..Default::default()};
        let association=association_using_dns(FAST,true,Some(Ipv6Support {tcp:false,udp:false,checked_at_ms:1}),dns.clone()).await;
        let first=udp_protocol::encode_packet("192.168.1.1:53".parse().unwrap(),&crate::connection_checks::dns_probe_query([1,1])).unwrap();
        let second=udp_protocol::encode_packet("[fd00::53]:53".parse().unwrap(),&crate::connection_checks::dns_probe_query([2,2])).unwrap();
        for packet in [&first,&second] {association.app_udp.send_to(packet,association.relay).await.unwrap();}
        let mut replies=Vec::new();
        for _ in 0..2 {
            let mut buffer=[0;512];
            let (n,_)=tokio::time::timeout(Duration::from_secs(2),association.app_udp.recv_from(&mut buffer)).await.unwrap().unwrap();
            replies.push(buffer[..n].to_vec());
        }
        replies.sort();let mut expected=vec![first,second];expected.sort();assert_eq!(replies,expected);
        assert_eq!(*association.targets.lock().unwrap(),vec![dns.endpoint(),dns.endpoint()]);
        drop(association.app_control);association.task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn mixed_udp_still_redirects_dns_and_rejects_malformed_queries() {
        let dns = DnsPolicy { resolver: "9.9.9.9".parse().unwrap(), ..Default::default() };
        let association = association_using_dns(FAST, true, None, dns.clone()).await;
        exchange(&association, 443).await;
        let bad = udp_protocol::encode_packet(([1, 1, 1, 1], 53).into(), b"invalid").unwrap();
        association.app_udp.send_to(&bad, association.relay).await.unwrap();
        exchange(&association, 53).await;
        exchange(&association, 123).await;
        assert_eq!(*association.targets.lock().unwrap(), vec![
            ([1, 1, 1, 1], 443).into(), dns.endpoint(), ([1, 1, 1, 1], 123).into(),
        ]);
        drop(association.app_control);
        association.task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn an_answered_dns_association_closes_early_and_frees_its_flow() {
        let mut association = association(FAST, true).await;
        exchange(&association, 53).await;
        assert_eq!(association.transport.snapshot().active, 1);
        let result = tokio::time::timeout(Duration::from_secs(2), &mut association.task)
            .await
            .expect("DNS association must end after its idle limit");
        assert_eq!(result.unwrap(), Ok(()));
        // The adapter sees the association end as its control connection closing.
        let mut byte = [0_u8; 1];
        assert_eq!(association.app_control.read(&mut byte).await.unwrap(), 0);
        assert_eq!(association.transport.snapshot().active, 0);
    }

    #[tokio::test]
    async fn an_unanswered_dns_association_waits_for_the_longer_limit() {
        let mut association = association(FAST, false).await;
        let packet = udp_protocol::encode_packet(([1, 1, 1, 1], 53).into(), &crate::connection_checks::dns_probe_query([1,1])).unwrap();
        association.app_udp.send_to(&packet, association.relay).await.unwrap();
        // No reply yet: a resolver may still retransmit on this socket.
        tokio::time::sleep(FAST.answered * 2).await;
        assert!(!association.task.is_finished(), "closed before the unanswered limit");
        let result = tokio::time::timeout(Duration::from_secs(2), &mut association.task)
            .await
            .expect("unanswered DNS association must still end");
        assert_eq!(result.unwrap(), Ok(()));
        assert_eq!(association.transport.snapshot().active, 0);
    }

    #[tokio::test]
    async fn dns_to_a_local_resolver_goes_to_the_tunnel_resolver_and_returns_from_it() {
        // The echo server answers from wherever the datagram was sent.
        let association = association(FAST, true).await;
        let asked = SocketAddr::from(([114, 114, 114, 114], 53));
        let packet = udp_protocol::encode_packet(asked, &crate::connection_checks::dns_probe_query([1,1])).unwrap();
        let mut routing=DnsDatagrams::new(DnsPolicy::default());
        let redirected=routing.outgoing(&packet,std::time::Instant::now()).unwrap().unwrap().packet;
        let parsed = udp_protocol::parse_packet(&redirected).unwrap();
        assert_eq!(parsed.address, udp_protocol::PacketAddress::Socket(TUNNEL_DNS));
        assert_eq!(parsed.payload, &crate::connection_checks::dns_probe_query([1,1]));
        association.app_udp.send_to(&packet, association.relay).await.unwrap();
        let mut buffer = [0_u8; 128];
        let (count, _) = tokio::time::timeout(Duration::from_secs(2), association.app_udp.recv_from(&mut buffer))
            .await
            .expect("answer through the multiplexer")
            .unwrap();
        // The application sees the answer from the server it asked.
        assert_eq!(&buffer[..count], &packet[..]);
        // Other traffic is untouched.
        assert!(routing.outgoing(&udp_protocol::encode_packet(([9, 9, 9, 9], 443).into(), b"x").unwrap(), std::time::Instant::now()).unwrap().is_none());
    }

    #[tokio::test]
    async fn other_udp_associations_follow_only_their_control_connection() {
        for ports in [vec![443], vec![53, 443]] {
            let mut association = association(FAST, true).await;
            for port in ports {
                exchange(&association, port).await;
            }
            tokio::time::sleep(FAST.unanswered * 2).await;
            assert!(!association.task.is_finished(), "non-DNS association closed on idle");
            assert_eq!(association.transport.snapshot().active, 1);
            drop(association.app_control);
            let result = tokio::time::timeout(Duration::from_secs(2), &mut association.task)
                .await
                .unwrap();
            assert_eq!(result.unwrap(), Ok(()));
        }
    }

    #[test]
    fn capacity_rejections_are_recognised_and_reported_once_per_interval() {
        for reason in [
            "Receive buffer budget reached",
            "Receive packet budget reached",
            "Connection capacity reached",
            "Accept queue capacity reached",
        ] {
            assert!(CapacityRejections::is_capacity(reason));
        }
        assert!(!CapacityRejections::is_capacity("TCP connect timeout"));
        let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rejections = CapacityRejections::default();
        for _ in 0..500 {
            rejections.note(&logs, "Receive buffer budget reached");
        }
        let logs = logs.lock().unwrap();
        assert_eq!(logs.len(), 1);
        assert!(logs[0].contains("Receive buffer budget reached"));
        assert_eq!(rejections.total.load(Ordering::Relaxed), 500);
    }
}

#[tokio::test]
async fn udp_tail_coalesces_writes_and_stops_on_close() {
    let (tx, mut rx) = tokio::sync::watch::channel(());
    tx.send_replace(());
    tx.send_replace(());
    let earliest = tokio::time::Instant::now() + Duration::from_millis(10);
    assert!(wait_for_udp_tail(&mut rx, earliest).await);
    assert!(tokio::time::Instant::now() >= earliest);
    let idle = wait_for_udp_tail(&mut rx, earliest);
    assert!(tokio::time::timeout(Duration::from_millis(10), idle).await.is_err());
    drop(tx);
    assert!(!wait_for_udp_tail(&mut rx, earliest).await);
}
