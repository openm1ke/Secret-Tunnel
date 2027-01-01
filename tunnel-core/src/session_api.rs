//! Versioned tunnel/DNS contract. OS permissions, socket protection and leases
//! belong to adapters. SOCKS readiness never attests to OS interception.
pub use crate::drive::api::{DriveError as ApiError, ErrorCode};
use crate::{
    diagnostics::Probes,
    dns_policy::DnsPolicy,
    embedded_ssh::{self, EmbeddedJump, EmbeddedServer, FlowWindow},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

pub const VERSION: u16 = 1;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_path: String,
    #[serde(default)]
    pub host_key_sha256: String,
    #[serde(default)]
    pub socks_port: u16,
    #[serde(default)]
    pub dns: DnsPolicy,
    #[serde(default)]
    pub ssh_jumps: Vec<JumpConfig>,
    #[serde(default)]
    pub check_agent: Option<bool>,
    #[serde(default)]
    pub device_key_path: String,
    #[serde(default)]
    pub new_session: bool,
    #[serde(default)]
    pub max_connections: usize,
    #[serde(default)]
    pub udp_receive_window: Option<FlowWindow>,
    #[serde(default)]
    pub agent_udp_receive_window: Option<FlowWindow>,
    #[serde(default)]
    pub ssh_tuning: embedded_ssh::SshTuning,
    #[serde(default)]
    pub priority_udp_ssh: bool,
    #[serde(default)]
    pub app_udp_games: Vec<bool>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JumpConfig {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key_path: String,
    pub host_key_sha256: String,
}
impl Config {
    pub fn parse(raw: &str, name: &str) -> Result<Self, ApiError> {
        if raw.len() > 1024 * 1024 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let mut cfg: Self = serde_json::from_str(raw).map_err(|_| ErrorCode::InvalidRequest)?;
        if cfg.name.is_empty() {
            cfg.name = name.into();
        }
        Ok(cfg)
    }
    pub fn validate(&self, start: bool) -> Result<(), ApiError> {
        if self.host.trim().is_empty()
            || self.user.trim().is_empty()
            || self.port == 0
            || self.key_path.is_empty()
            || !self.host_key_sha256.starts_with("SHA256:")
            || start && self.socks_port == 0
        {
            return Err(ErrorCode::InvalidEndpoint.into());
        }
        validate_jumps(&self.ssh_jumps)?;
        self.dns
            .validate()
            .map_err(|message| ApiError::new(ErrorCode::InvalidRequest, message))
    }
}
fn validate_jumps(jumps: &[JumpConfig]) -> Result<(), ApiError> {
    if jumps.len() > embedded_ssh::MAX_SSH_JUMPS
        || jumps.iter().any(|hop| {
            hop.host.trim().is_empty()
                || hop.user.trim().is_empty()
                || hop.port == 0
                || hop.key_path.is_empty()
                || !hop.host_key_sha256.starts_with("SHA256:")
        })
    {
        return Err(ErrorCode::InvalidEndpoint.into());
    }
    Ok(())
}
pub fn jumps(jumps: Vec<JumpConfig>) -> Result<Vec<EmbeddedJump>, ApiError> {
    validate_jumps(&jumps)?;
    Ok(jumps
        .into_iter()
        .map(|hop| EmbeddedJump {
            server: EmbeddedServer {
                name: hop.name,
                host: hop.host,
                port: hop.port,
                user: hop.user,
                key_path: hop.key_path,
                strict_host_key_checking: "yes".into(),
            },
            host_key_sha256: Some(hop.host_key_sha256),
        })
        .collect())
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Stopped,
    Stopping,
    Connecting,
    Reconnecting,
    Connected,
    Failed,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub version: u16,
    pub revision: u64,
    pub generation: u64,
    pub phase: Phase,
    pub rx: u64,
    pub tx: u64,
    pub configured_dns: Option<DnsPolicy>,
    /// Negotiated session policy, not an independent resolver or leak test.
    pub active_dns: Option<DnsPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probes: Option<Probes>,
    pub error: Option<ErrorCode>,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            version: VERSION,
            revision: 0,
            generation: 0,
            phase: Phase::Stopped,
            rx: 0,
            tx: 0,
            configured_dns: None,
            active_dns: None,
            probes: None,
            error: None,
        }
    }
}
#[derive(Default)]
pub struct Source {
    value: Mutex<Snapshot>,
    pub(crate) changed: Condvar,
}
impl Source {
    fn update(&self, apply: impl FnOnce(&mut Snapshot)) {
        let mut value = self.value.lock().unwrap_or_else(|e| e.into_inner());
        let previous = value.clone();
        apply(&mut value);
        if *value != previous {
            value.revision = previous.revision.saturating_add(1);
            self.changed.notify_all();
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.value.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn begin(&self, generation: u64, new_session: bool, dns: DnsPolicy) {
        self.update(|value| {
            if generation <= value.generation {
                return;
            }
            value.phase = if new_session || value.generation == 0 {
                Phase::Connecting
            } else {
                Phase::Reconnecting
            };
            value.generation = generation;
            value.configured_dns = Some(dns);
            value.active_dns = None;
            value.probes = None;
            value.error = None;
            if new_session {
                value.rx = 0;
                value.tx = 0;
            }
        });
    }
    pub fn connected(&self, generation: u64, dns: DnsPolicy) {
        self.update(|value| {
            if generation != value.generation
                || !matches!(value.phase, Phase::Connecting | Phase::Reconnecting)
            {
                return;
            }
            value.phase = Phase::Connected;
            value.active_dns = Some(dns);
            value.error = None;
        });
    }
    pub fn failed(&self, generation: u64, error: ErrorCode) {
        self.update(|value| {
            if generation != value.generation
                || matches!(value.phase, Phase::Stopped | Phase::Stopping)
                || value.phase == Phase::Failed && (value.error != Some(ErrorCode::OperationFailed) || error == ErrorCode::OperationFailed)
            {
                return;
            }
            value.phase = Phase::Failed;
            value.active_dns = None;
            value.probes = None;
            value.error = Some(error);
        });
    }
    pub fn stopping(&self, generation: u64) {
        self.update(|value| {
            if generation < value.generation {
                return;
            }
            value.generation = generation;
            value.phase = Phase::Stopping;
            value.active_dns = None;
            value.probes = None;
            value.error = None;
        });
    }
    pub fn finish_stop(&self, generation: u64) {
        self.update(|value| {
            if generation == value.generation && value.phase == Phase::Stopping {
                value.phase = Phase::Stopped;
            }
        });
    }
    pub fn stopped(&self, generation: u64) {
        self.update(|value| {
            if generation < value.generation {
                return;
            }
            value.generation = generation;
            value.phase = Phase::Stopped;
            value.active_dns = None;
            value.probes = None;
            value.error = None;
        });
    }
    pub fn measured(&self, generation:u64, rx:u64, tx:u64, probes:Option<Probes>) {
        self.update(|value| {
            if generation==value.generation && value.phase==Phase::Connected {
                value.rx=rx;
                value.tx=tx;
                value.probes=probes;
            }
        });
    }
    pub fn totals(&self, generation: u64, rx: u64, tx: u64) {
        self.update(|value| {
            if generation == value.generation {
                value.rx = rx;
                value.tx = tx;
            }
        });
    }
}
static SOURCE: OnceLock<Arc<Source>> = OnceLock::new();
pub fn source() -> Arc<Source> {
    SOURCE.get_or_init(Default::default).clone()
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Start { config: Box<Config> },
    Stop {},
    Snapshot {
        #[serde(default)]
        monitor: bool,
    },
    CheckAgent { config: Box<Config> },
    ValidateDns { policy: DnsPolicy },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    version: u16,
    action: Command,
}
#[derive(Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Output {
    Success {},
    Snapshot(Box<Status>),
    Agent { summary: String },
    Dns { policy: DnsPolicy },
}
#[derive(Serialize)]
pub struct Status {
    pub snapshot: Snapshot,
    pub details: Value,
}
#[derive(Serialize)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
enum ResultBody {
    Ok(Output),
    Error(ApiError),
}
#[derive(Serialize)]
struct Reply {
    version: u16,
    #[serde(flatten)]
    result: ResultBody,
}
pub trait Backend {
    fn start(&mut self, config: Config) -> Result<(), ApiError>;
    fn stop(&mut self);
    fn status(&mut self) -> Status;
    // Platforms can omit the UI-only details between diagnostic samples.
    fn monitor_status(&mut self) -> Status { self.status() }
    fn check(&mut self, config: Config) -> Result<String, ApiError>;
}
pub fn response(result: Result<Output, ApiError>) -> String {
    let result = result.map_err(|mut error| {
        let message = match error.code {
            ErrorCode::InvalidRequest => Some("Не удалось прочитать параметры подключения."),
            ErrorCode::UnsupportedVersion => {
                Some("Версия API туннеля не поддерживается. Обновите приложение.")
            }
            ErrorCode::Internal => Some("Не удалось обработать ответ ядра."),
            _ => None,
        };
        if let Some(message) = message {
            error.message = message.into();
        }
        error
    });
    serde_json::to_string(&Reply {version:VERSION,result:match result {Ok(value)=>ResultBody::Ok(value),Err(error)=>ResultBody::Error(error)}})
        .unwrap_or_else(|_|"{\"version\":1,\"status\":\"error\",\"value\":{\"code\":\"internal\",\"message\":\"Core API error\"}}".into())
}
fn validate_dns_shape(value: Option<&Value>) -> Result<(), ApiError> {
    let Some(value) = value else {
        return Ok(());
    };
    let object = value.as_object().ok_or(ErrorCode::InvalidRequest)?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "resolver" | "domains" | "tls"))
    {
        return Err(ErrorCode::InvalidRequest.into());
    }
    if let Some(tls) = object.get("tls").filter(|tls| !tls.is_null()) {
        let tls = tls.as_object().ok_or(ErrorCode::InvalidRequest)?;
        if tls
            .keys()
            .any(|key| !matches!(key.as_str(), "server_name" | "port"))
        {
            return Err(ErrorCode::InvalidRequest.into());
        }
    }
    Ok(())
}
pub fn dispatch(raw: &str, backend: &mut impl Backend) -> String {
    let mut run = || -> Result<Output, ApiError> {
        if raw.len() > 1024 * 1024 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let value: Value = serde_json::from_str(raw).map_err(|_| ErrorCode::InvalidRequest)?;
        if value.get("version").and_then(Value::as_u64) != Some(VERSION.into()) {
            return Err(ErrorCode::UnsupportedVersion.into());
        }
        validate_dns_shape(value.pointer("/action/policy"))?;
        validate_dns_shape(value.pointer("/action/config/dns"))?;
        let call: Call = serde_json::from_value(value).map_err(|_| ErrorCode::InvalidRequest)?;
        if call.version != VERSION {
            return Err(ErrorCode::UnsupportedVersion.into());
        }
        match call.action {
            Command::Start { config } => {
                config.validate(true)?;
                backend.start(*config)?;
                Ok(Output::Success {})
            }
            Command::Stop {} => {
                backend.stop();
                Ok(Output::Success {})
            }
            Command::Snapshot { monitor } => {
                let mut status = if monitor { backend.monitor_status() } else { backend.status() };
                if let Some(details)=status.details.as_object_mut(){
                    details.insert("diagnostics".into(),serde_json::json!(crate::diagnostics::project(&status.snapshot,None)));
                }
                Ok(Output::Snapshot(Box::new(status)))
            },
            Command::CheckAgent { config } => {
                config.validate(false)?;
                Ok(Output::Agent {
                    summary: backend.check(*config)?,
                })
            }
            Command::ValidateDns { policy } => {
                policy
                    .validate()
                    .map_err(|message| ApiError::new(ErrorCode::InvalidRequest, message))?;
                Ok(Output::Dns { policy })
            }
        }
    };
    response(run())
}

pub mod events {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::atomic::{AtomicBool, AtomicU64, Ordering},
        thread::{self, JoinHandle},
    };
    pub struct Subscription {
        stop: Arc<AtomicBool>,
        source: Arc<Source>,
        thread: Option<JoinHandle<()>>,
    }
    impl Drop for Subscription {
        fn drop(&mut self) {
            // Pair cancellation with the wait mutex; otherwise notify can be lost
            // between the worker's stop check and its Condvar::wait.
            {
                let _value = self.source.value.lock().unwrap_or_else(|e| e.into_inner());
                self.stop.store(true, Ordering::Release);
                self.source.changed.notify_all();
            }
            if let Some(worker) = self.thread.take() {
                if worker.thread().id() != thread::current().id() {
                    let _ = worker.join();
                }
            }
        }
    }
    pub fn subscribe(
        source: Arc<Source>,
        mut callback: impl FnMut(Snapshot) -> bool + Send + 'static,
    ) -> std::io::Result<Subscription> {
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let hub = source.clone();
        let worker = thread::Builder::new()
            .name("core-session-events".into())
            .spawn(move || {
                let mut revision = None;
                loop {
                    let mut value = hub.value.lock().unwrap_or_else(|e| e.into_inner());
                    while !cancelled.load(Ordering::Acquire) && revision == Some(value.revision) {
                        value = hub.changed.wait(value).unwrap_or_else(|e| e.into_inner());
                    }
                    if cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    let snapshot = value.clone();
                    drop(value);
                    revision = Some(snapshot.revision);
                    if !std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        callback(snapshot)
                    }))
                    .unwrap_or(false)
                    {
                        break;
                    }
                }
            })?;
        Ok(Subscription {
            stop,
            source,
            thread: Some(worker),
        })
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    static LISTENERS: OnceLock<Mutex<BTreeMap<u64, Subscription>>> = OnceLock::new();
    pub fn start(callback: impl FnMut(Snapshot) -> bool + Send + 'static) -> Result<u64, ApiError> {
        let mut listeners = LISTENERS
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| ErrorCode::Internal)?;
        if listeners.len() >= 16 {
            return Err(ErrorCode::Busy.into());
        }
        let sub = subscribe(source(), callback).map_err(|_| ErrorCode::Internal)?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        listeners.insert(id, sub);
        Ok(id)
    }
    pub fn stop(handle: u64) {
        let sub = LISTENERS
            .get_or_init(Default::default)
            .lock()
            .ok()
            .and_then(|mut listeners| listeners.remove(&handle));
        drop(sub);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    #[test]
    fn shared_snapshots_decode_without_losing_dns_or_u64_counters() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../fixtures/session-api/session-contract.json"
        ))
        .unwrap();
        for row in fixture["snapshots"].as_array().unwrap() {
            let value: Snapshot = serde_json::from_value(row.clone()).unwrap();
            assert_eq!(value.rx, 4294967297);
            assert_eq!(value.active_dns.is_some(), value.phase == Phase::Connected);
            assert_eq!(
                value.configured_dns.unwrap().tls.unwrap().server_name,
                "dns.adguard-dns.com"
            );
        }
    }
    #[test]
    fn stale_start_and_worker_exit_cannot_change_a_new_session() {
        let source = Source::default();
        source.begin(1, true, DnsPolicy::default());
        source.stopping(2);
        source.begin(3, false, DnsPolicy::default());
        source.connected(1, DnsPolicy::default());
        source.failed(1, ErrorCode::OperationFailed);
        source.finish_stop(2);
        assert_eq!(source.snapshot().phase, Phase::Reconnecting);
        source.connected(3, DnsPolicy::default());
        assert_eq!(source.snapshot().active_dns, Some(DnsPolicy::default()));
        source.failed(3, ErrorCode::Timeout);
        source.connected(3, DnsPolicy::default());
        assert_eq!(source.snapshot().phase, Phase::Failed);
        assert!(source.snapshot().active_dns.is_none());
        source.stopping(4);
        assert_eq!(source.snapshot().phase, Phase::Stopping);
        source.finish_stop(4);
        assert_eq!(source.snapshot().phase, Phase::Stopped);
    }
    #[test]
    fn subscription_is_idle_bounded_and_close_joins() {
        let source = Arc::new(Source::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let sub = events::subscribe(source.clone(), move |_| {
            seen.fetch_add(1, Ordering::Relaxed);
            true
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while calls.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        for n in 1..1000 {
            source.totals(0, n, n);
        }
        drop(sub);
        let count = calls.load(Ordering::Relaxed);
        source.totals(0, 2000, 2000);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(calls.load(Ordering::Relaxed), count);
    }
    #[test]
    fn slow_listener_does_not_block_producers_and_receives_latest_state() {
        let source = Arc::new(Source::default());
        let (entered, wait) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let (sent, received) = std::sync::mpsc::channel();
        let mut first = true;
        let sub = events::subscribe(source.clone(), move |value| {
            if first {
                first = false;
                entered.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(30)).unwrap();
            } else {
                sent.send(value.rx).unwrap();
            }
            true
        })
        .unwrap();
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        for n in 1..1000 {
            source.totals(0, n, n);
        }
        release.send(()).unwrap();
        assert_eq!(received.recv_timeout(Duration::from_secs(2)).unwrap(), 999);
        drop(sub);
    }
    #[test]
    fn malformed_calls_do_not_reach_adapter_or_echo_secrets() {
        struct BackendStub;
        impl Backend for BackendStub {
            fn start(&mut self, _: Config) -> Result<(), ApiError> {
                panic!("invalid request reached adapter")
            }
            fn stop(&mut self) {
                panic!("invalid request reached adapter")
            }
            fn status(&mut self) -> Status {
                panic!("invalid request reached adapter")
            }
            fn check(&mut self, _: Config) -> Result<String, ApiError> {
                panic!("invalid request reached adapter")
            }
        }
        for raw in [
            "{\"version\":2,\"password\":\"DO-NOT-ECHO\"}",
            "{\"version\":1,\"action\":{\"op\":\"snapshot\",\"password\":\"DO-NOT-ECHO\"}}",
            "{}",
        ] {
            let response = dispatch(raw, &mut BackendStub);
            assert!(!response.contains("DO-NOT-ECHO"));
            assert_eq!(
                serde_json::from_str::<Value>(&response).unwrap()["status"],
                "error"
            );
        }
    }
    #[test]
    fn definitive_failure_refines_exit_notification_but_never_another_cause() {
        let source=Source::default();source.begin(1,true,DnsPolicy::default());
        source.failed(1,ErrorCode::OperationFailed);source.failed(1,ErrorCode::HostKeyRejected);
        assert_eq!(source.snapshot().error,Some(ErrorCode::HostKeyRejected));
        source.failed(1,ErrorCode::Timeout);source.failed(1,ErrorCode::OperationFailed);
        assert_eq!(source.snapshot().error,Some(ErrorCode::HostKeyRejected));
        source.begin(2,false,DnsPolicy::default());source.failed(1,ErrorCode::SshAuthentication);
        assert_eq!(source.snapshot().phase,Phase::Reconnecting);
        source.stopping(3);source.failed(3,ErrorCode::HostKeyRejected);
        assert_eq!(source.snapshot().phase,Phase::Stopping);
    }

}
