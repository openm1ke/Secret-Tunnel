#[cfg(all(feature = "qa-webdriver", not(debug_assertions)))]
compile_error!("qa-webdriver is debug-only and must never be enabled in a release");
#[cfg(any(test, feature = "qa-webdriver"))]
mod qa_webdriver;

use secret_tunnel_session_control::{PolicyController as Controller, Phase};
use secret_tunnel_core::desktop_recovery::DesktopRetry;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{Manager, State, WindowEvent};

// Console utilities must stay in the background when launched by the GUI.
fn background_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

use secret_tunnel_core::embedded_ssh;
use secret_tunnel_core::server_monitor;
use secret_tunnel_core::ssh_terminal;
use secret_tunnel_core::connection_checks;
#[cfg(any(windows, test))]
mod startup_trace;
use secret_tunnel_core::dns_policy;
mod windows_dns_guard;
#[cfg(windows)]
mod windows_recovery;
#[cfg(windows)]
mod windows_tun;
pub use secret_tunnel_core::connection_observations;
mod speedtest;
mod updater;
#[cfg(any(windows, test))]
mod windows_update;
use secret_tunnel_core::agent_update;
mod icon_png;
mod stats;
#[cfg(windows)]
mod windows_icons;
mod tray;

#[cfg_attr(target_os = "macos", allow(dead_code))]
mod app_redirect;
mod installed_apps;
#[cfg(target_os = "macos")]
mod macos_apps;
#[cfg(target_os = "macos")]
mod macos_redirect;
#[cfg(target_os = "macos")]
mod macos_recovery;
#[cfg(not(target_os = "macos"))]
use app_redirect as platform_redirect;
pub use installed_apps::InstalledApp;
#[cfg(target_os = "macos")]
use macos_redirect as platform_redirect;
#[cfg(target_os = "macos")]
pub use macos_redirect::guardian_if_requested as run_redirect_guardian_if_requested;
#[cfg(target_os = "macos")]
pub use macos_redirect::profile as macos_application_profile;

#[cfg(windows)]
const WINDOWS_GUARD_MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/windows-guard-manifest.json"));
#[cfg(windows)]
pub fn run_windows_guard_service() -> Result<(), String> {
    secret_tunnel_windows_guard::run_service(WINDOWS_GUARD_MANIFEST)
}
#[cfg(windows)]
pub fn run_windows_guard_control()->bool {
    let args:Vec<_>=std::env::args().skip(1).collect();
    let Some(result)=secret_tunnel_windows_guard::control_cli(&args) else{return false;};
    match result {
        Ok(status)=>println!("{}",serde_json::to_string(&status).unwrap_or_default()),
        Err(error)=>{eprintln!("{error}");std::process::exit(1);}
    }
    true
}
#[cfg(all(windows,feature="windows-guard-test"))]
pub fn run_windows_guard_qa()->bool {
    secret_tunnel_windows_guard::qa::run_cli(std::env::args().skip(1).collect(),WINDOWS_GUARD_MANIFEST)
}

/// Local application inventory, also used by the diagnostic example.
pub fn application_catalog() -> Result<Vec<InstalledApp>, String> {
    installed_apps::scan()
}

mod setup_wizard;
mod terminal_viewer;
mod key_unlock;
mod key_store;
mod profile_transfer;
#[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
mod desktop_files;

#[tauri::command]
fn desktop_files_available() -> bool {
    cfg!(all(feature = "desktop-files", any(target_os = "macos", windows)))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ServerProfile {
    id: String,
    name: String,
    host: String,
    port: u16,
    user: String,
    key_path: String,
    #[serde(default)]
    host_key_sha256: Option<String>,
    #[serde(default)]
    jump_server_id: Option<String>,
    #[serde(default)]
    compression: bool,
    #[serde(default = "default_strict_host_key_checking")]
    strict_host_key_checking: String,
    #[serde(default = "default_connect_timeout")]
    connect_timeout: u16,
    #[serde(default = "default_server_alive_interval")]
    server_alive_interval: u16,
    #[serde(default = "default_server_alive_count_max")]
    server_alive_count_max: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ProxyProfile {
    id: String,
    name: String,
    host: String,
    port: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum WindowsRouteMode {
    #[default]
    Selected,
    AllApps,
    Tun,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct AppUdpRoute {
    patterns: Vec<String>,
    game: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct AppSettings {
    #[serde(default)]
    dns: dns_policy::DnsPolicy,
    #[serde(default)]
    windows_system_dns: bool,
    #[serde(default)]
    windows_app_guard: bool,
    #[serde(default)]
    windows_route_mode: WindowsRouteMode,
    #[serde(default)]
    macos_app_guard: bool,
    #[serde(default = "default_redirect_cli_setting")]
    redirect_cli_path: String,
    #[serde(default = "default_redirect_processes")]
    redirect_processes: Vec<String>,
    #[serde(default)]
    domain_rules: Vec<secret_tunnel_routing::DomainRule>,
    ipinfo_token: String,
    #[serde(default = "default_ssh_engine", deserialize_with = "read_ssh_engine")]
    ssh_engine: String,
    #[serde(default)]
    ssh_tuning: Option<Value>,
    #[serde(default)]
    priority_udp_ssh: bool,
    #[serde(default)]
    priority_udp_processes: Vec<String>,
    #[serde(default)]
    app_udp_routes: Vec<AppUdpRoute>,
    #[serde(default = "default_true")]
    hide_sensitive: bool,
    #[serde(default = "default_true")]
    verify_proxy_on_start: bool,
    #[serde(default)]
    auto_reconnect: bool,
    #[serde(default)]
    backup_server_id: Option<String>,
    #[serde(default = "default_reconnect_delay_seconds")]
    reconnect_delay_seconds: u16,
    #[serde(default)]
    start_tunnel_on_launch: bool,
    #[serde(default)]
    clear_logs_on_start: bool,
    /// macOS: SSH to the server bypasses other VPNs' TUN interfaces.
    #[serde(default = "default_true")]
    bypass_vpn_for_ssh: bool,
    /// macOS: programs the selected applications start get a rule while
    /// running, applied without dropping connections.
    #[serde(default = "default_true")]
    follow_child_processes: bool,
    /// Closing the window keeps the app and the tunnel running in the tray
    /// or menu bar; "Выйти" in its menu quits.
    #[serde(default = "default_true")]
    close_to_tray: bool,
    /// UDP receive window of each flow on this computer; `None` is the
    /// automatic 1 MiB / 512 slots, lowered to what an older agent allows.
    #[serde(default)]
    udp_receive_window: Option<UdpWindowSetting>,
    /// UDP receive window asked of the agent, for uploads; `None` keeps the agent's own.
    #[serde(default)]
    agent_udp_receive_window: Option<UdpWindowSetting>,
    /// When each application was marked for the tunnel, by its picker id.
    #[serde(default)]
    app_added_at: std::collections::BTreeMap<String, u64>,
    /// Look for a new release on start and offer to install it.
    #[serde(default = "default_true")]
    check_updates: bool,
}

/// A UDP flow window as the Android app stores it: bytes and datagram slots.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
struct UdpWindowSetting {
    bytes: usize,
    slots: usize,
}

impl UdpWindowSetting {
    fn validate(&self, title: &str) -> Result<(), String> {
        if !(65536..=1048576).contains(&self.bytes) || self.bytes % 1024 != 0 {
            return Err(format!("{title}: окно UDP должно быть от 64 до 1024 КиБ"));
        }
        if !(4..=512).contains(&self.slots) {
            return Err(format!("{title}: слотов UDP должно быть от 4 до 512"));
        }
        Ok(())
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            dns: Default::default(),
            windows_system_dns: false,
            windows_app_guard: false,
            windows_route_mode: WindowsRouteMode::Selected,
            macos_app_guard: false,
            redirect_cli_path: default_redirect_cli_setting(),
            redirect_processes: default_redirect_processes(),
            domain_rules: Vec::new(),
            ipinfo_token: String::new(),
            ssh_engine: default_ssh_engine(),
            ssh_tuning: None,
            priority_udp_ssh: false,
            priority_udp_processes: Vec::new(),
            app_udp_routes: Vec::new(),
            hide_sensitive: true,
            verify_proxy_on_start: true,
            auto_reconnect: false,
            backup_server_id: None,
            reconnect_delay_seconds: default_reconnect_delay_seconds(),
            start_tunnel_on_launch: false,
            clear_logs_on_start: false,
            bypass_vpn_for_ssh: true,
            follow_child_processes: true,
            close_to_tray: true,
            udp_receive_window: None,
            agent_udp_receive_window: None,
            app_added_at: Default::default(),
            check_updates: !windows_dns_test_build() && !privacy_test_build() && !macos_guard_test_build() && !files_test_build() && !cfg!(feature = "qa-webdriver"),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct AppConfig {
    selected_server_id: String,
    selected_proxy_id: String,
    servers: Vec<ServerProfile>,
    proxies: Vec<ProxyProfile>,
    settings: AppSettings,
}

#[derive(Clone, Debug, Default, Serialize)]
struct TunnelStatus {
    diagnostics: Option<secret_tunnel_core::diagnostics::Diagnostics>,
    state: String,
    state_emoji: String,
    app_version: String,
    ssh_engine: String,
    server_id: String,
    server_name: String,
    ssh_route: Vec<String>,
    ssh_transport: Option<embedded_ssh::SshSnapshot>,
    ssh_security: Option<embedded_ssh::ssh_security::Snapshot>,
    priority_udp_security: Option<embedded_ssh::ssh_security::Snapshot>,
    transport_health: Option<embedded_ssh::transport_health::TransportHealth>,
    priority_udp_health: Option<embedded_ssh::transport_health::TransportHealth>,
    proxy_id: String,
    proxy_name: String,
    proxy_host: String,
    proxy_port: u16,
    pid: Option<u32>,
    started_at: Option<u64>,
    ip: String,
    country_code: String,
    country_name: String,
    country_flag: String,
    rx_total: u64,
    tx_total: u64,
    last_error: String,
    checks: connection_checks::Snapshot,
    #[cfg(windows)]
    recovery: Option<windows_recovery::Status>,
    failover: FailoverStatus,
    dns: Option<dns_policy::DnsPolicy>,
    #[cfg(any(target_os = "macos", windows))]
    priority_udp_ssh: Option<PriorityUdpStatus>,
}

#[derive(Clone, Debug, Default, Serialize)]
struct FailoverStatus {
    enabled: bool,
    backup: bool,
    switches: u32,
    retry_in_ms: u64,
    target_name: String,
}

#[cfg(any(target_os = "macos", windows))]
#[derive(Clone, Debug, Serialize)]
struct PriorityUdpStatus {
    channels: Vec<stats::LiveChannel>,
    connected: usize,
    requested: usize,
    separate: bool,
    error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
struct TrafficPoint {
    ts: u64,
    rx_bps: u64,
    tx_bps: u64,
    rx_total: u64,
    tx_total: u64,
    latency_ms: Option<u64>,
}

struct TrafficSample {
    sampled_at: Instant,
    channels: Vec<stats::LiveChannel>,
    rx_total: u64,
    tx_total: u64,
}

#[derive(Clone, Debug, Default)]
struct IpInfo {
    ip: String,
    country_code: String,
    country_name: String,
}

struct TunnelRuntime {
    generation: u64,
    handle: embedded_ssh::EmbeddedTunnelHandle,
    server: ServerProfile,
    proxy: ProxyProfile,
    started_at: u64,
    last_error: String,
    last_traffic: Option<TrafficSample>,
    checks: Arc<connection_checks::Checks>,
    probe_cursor: u64,
    probe_failures: u32,
    next_probe: Instant,
    #[cfg(any(target_os = "macos", windows))]
    priority_udp: Option<embedded_ssh::AppSessions>,
    #[cfg(any(target_os = "macos", windows))]
    app_ports: Vec<(u16, Vec<String>)>,
    #[cfg(any(target_os = "macos", windows))]
    priority_udp_error: Option<String>,
}

impl TunnelRuntime {
    fn dns_policy(&self) -> dns_policy::DnsPolicy {
        self.handle.dns_policy()
    }
    fn check_connection(&self) -> Result<bool, String> {
        let ip = self.proxy.host.parse::<std::net::IpAddr>().map_err(|e| e.to_string())?;
        self.checks
            .start_with_dns((ip, self.proxy.port).into(), true, self.dns_policy())
            .map_err(|e| e.to_string())
    }

    #[cfg(any(target_os = "macos", windows))]
    fn check_priority_udp(&mut self, logs: &Arc<Mutex<Vec<String>>>) {
        let error = self.priority_udp.as_ref().and_then(|group| group.try_wait());
        if self.priority_udp_error.is_none() && error.is_some() {
            log_line(logs, "Отдельный SSH недоступен. Новые TCP-соединения и UDP этого приложения временно идут через основной SSH.");
        } else if self.priority_udp_error.is_some() && error.is_none() {
            log_line(logs, "Отдельный SSH восстановлен. Новые TCP-соединения и UDP снова идут через него.");
        }
        self.priority_udp_error = error;
    }

    fn traffic_channels(&self) -> Vec<stats::Channel> {
        let handle = &self.handle;
        #[cfg(all(debug_assertions, feature = "dbd-qa", any(windows, target_os = "macos")))]
        {
            let (rx, tx) = handle.traffic_totals();
            secret_tunnel_mux::dbd_qa::record("main", [0, rx, tx, 0, 0, 0]);
            secret_tunnel_mux::dbd_qa::sample(0, handle.transport_stats());
            if let Some(group) = &self.priority_udp {
                group.qa_sample();
            }
        }
        #[cfg(all(target_os = "macos", feature = "macos-discord-udp-test"))]
        if self.priority_udp.is_some() || macos_redirect::discord_trace_enabled() {
            self.log_discord_sample("main", self.proxy.port, handle);
            if let Some((port, group)) = handle.priority_udp_port().zip(self.priority_udp.as_ref()) {
                group.with_active(|udp|self.log_discord_sample("discord-udp", port, udp));
            }
        }
        let (rx, tx) = handle.traffic_totals();
        #[allow(unused_mut)]
        let mut channels = vec![stats::Channel { app: None, rx, tx }];
        #[cfg(any(target_os = "macos", windows))]
        if let Some(group) = &self.priority_udp {
            for ((_, patterns), (rx, tx)) in self.app_ports.iter().zip(group.app_bytes()) {
                channels.push(stats::Channel { app: Some(stats::app_name(patterns)), rx, tx });
            }
        }
        channels
    }

    #[cfg(all(target_os = "macos", feature = "macos-discord-udp-test"))]
    fn log_discord_sample(&self, role: &str, port: u16, handle: &embedded_ssh::EmbeddedTunnelHandle) {
        let (rx, tx) = handle.traffic_totals();
        let stats = handle.transport_stats();
        let peer = stats.peer.as_ref();
        eprintln!("DISCORD_SAMPLE {}", serde_json::json!({
            "at_ms": secret_tunnel_mux::unix_millis(),
            "role": role, "port": port, "rx": rx, "tx": tx, "active_flows": stats.active,
            "outer_tcp": handle.ssh_stats().outer_tcp,
            "client_queue_peak": stats.send_queue_peak, "client_udp_drops": stats.udp_drops,
            "client": stats.diagnostics,
            "agent_queue_peak": peer.map(|p| p.send_queue_peak),
            "agent_udp_drops": peer.map(|p| p.udp_drops),
            "agent": peer.and_then(|p| p.diagnostics.as_ref()),
        }));
    }

    fn stop(self, logs: &Arc<Mutex<Vec<String>>>) {
        #[cfg(any(target_os = "macos", windows))]
        if let Some(handle) = self.priority_udp {
            handle.stop();
        }
        log_line(logs, format!("Stopping embedded tunnel '{}'", self.server.name));
        self.handle.stop();
        log_line(logs, "Tunnel stopped");
    }

    #[cfg(any(target_os = "macos", windows))]
    fn priority_udp_status(&self) -> Option<PriorityUdpStatus> {
        if self.priority_udp.is_some() || self.priority_udp_error.is_some() {
            return Some(PriorityUdpStatus {
                channels: self.last_traffic.as_ref().map(|sample| sample.channels.clone()).unwrap_or_default(),
                connected: self.priority_udp.as_ref().map_or(0, |g|g.connected()),
                requested: self.app_ports.len(),
                separate: self.priority_udp.as_ref().is_some_and(|g|g.connected()>0),
                error: self.priority_udp_error.clone(),
            });
        }
        None
    }
}

#[derive(Default)]
struct FailoverSession {
    policy: secret_tunnel_session_control::failover::Failover,
    started: Option<Instant>,
    app_ports: Vec<u16>,
    reason: String,
    generation: u64,
}
impl FailoverSession {
    fn now(&self) -> u64 { self.started.map(|s| s.elapsed().as_millis() as u64).unwrap_or(0) }
}
fn failover_plan(config: &AppConfig, state: &AppState) -> AppConfig {
    let mut plan = config.clone();
    if state.failover.lock().unwrap().policy.backup {
        if let Some(id) = &config.settings.backup_server_id { plan.selected_server_id = id.clone(); }
    }
    plan
}
fn route_failed(state: &AppState, generation: u64, error: &str) {
    route_failed_cause(state,generation,error,secret_tunnel_session_control::retryable(error))
}
fn route_failed_cause(state:&AppState,generation:u64,error:&str,retryable:bool) {
    record_route_failure(state, generation, error, retryable, false)
}
fn record_route_failure(state: &AppState, generation: u64, error: &str, retryable: bool, chain_timeout: bool) {
    let mut f = state.failover.lock().unwrap();
    if f.generation != generation { return; }
    let now = f.now();
    let switched = if chain_timeout && retryable {
        f.policy.chain_heartbeat_timeout(now)
    } else {
        f.policy.failed(retryable, now)
    };
    if switched {
        f.reason = error.chars().take(500).collect();
        *state.ip_cache.lock().unwrap()=None;
        log_line(&state.logs, if chain_timeout && f.policy.backup { "Нет ответа от цепочки SSH. Проверяем резервный маршрут." }
            else if f.policy.backup { "Резервный маршрут: переключаемся после повторного сбоя" } else { "Резервный маршрут недоступен: повторим основной после паузы" });
    }
}

fn default_true() -> bool {
    true
}

fn default_redirect_processes() -> Vec<String> {
    #[cfg(target_os = "macos")]
    return Vec::new();
    #[cfg(not(target_os = "macos"))]
    vec!["Discord.exe".into()]
}

fn default_redirect_cli_setting() -> String {
    // Keep using the component beside the running app if its install location changes.
    #[cfg(windows)]
    return String::new();
    #[cfg(not(windows))]
    default_redirect_cli()
}

#[cfg(not(target_os = "macos"))]
fn bundled_redirect_cli() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let bundled = executable
        .parent()?
        .join("tools/proxybridge/ProxyBridge_CLI.exe");
    bundled.is_file().then_some(bundled)
}

fn default_redirect_cli() -> String {
    #[cfg(target_os = "macos")]
    return macos_redirect::EXECUTABLE.into();
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(bundled) = bundled_redirect_cli() {
            return bundled.to_string_lossy().into_owned();
        }
        app_config_dir("secret-tunnel")
            .map(|dir| {
                dir.join("tools/proxybridge/ProxyBridge_CLI.exe")
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default()
    }
}

#[cfg(windows)]
fn migrate_legacy_redirect_cli(path: &mut String, config_dir: &Path, bundled: Option<&Path>) {
    let legacy = config_dir.join("tools/proxybridge-domains/ProxyBridge_CLI.exe");
    let configured = path.trim().replace('/', "\\");
    let legacy = legacy.to_string_lossy().replace('/', "\\");
    if !configured.eq_ignore_ascii_case(&legacy) {
        return;
    }

    // Older installs saved this per-user component even after setup supplied its replacement.
    let dns_profile = serde_json::json!({"SecretTunnelSystemDns": true});
    if bundled.is_some_and(|cli| {
        app_redirect::RedirectState::validate_component_files(cli, &dns_profile).is_ok()
    }) {
        path.clear();
    }
}

fn default_ssh_engine() -> String {
    "embedded".into()
}

// Accept the old setting without ever starting an external process.
fn read_ssh_engine<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    match String::deserialize(input)?.as_str() {
        "system" | "embedded" => Ok(default_ssh_engine()),
        _ => Err(serde::de::Error::custom("Unknown SSH engine")),
    }
}

fn default_strict_host_key_checking() -> String {
    "yes".to_string()
}

fn default_connect_timeout() -> u16 {
    8
}

fn default_server_alive_interval() -> u16 {
    15
}

fn default_server_alive_count_max() -> u16 {
    3
}

fn default_reconnect_delay_seconds() -> u16 {
    3
}

#[derive(Default)]
struct AppState {
    redirect: Mutex<platform_redirect::RedirectState>,
    runtime: Mutex<Option<TunnelRuntime>>,
    control: Controller<Arc<AppConfig>, DesktopRetry, secret_tunnel_core::session_api::ErrorCode>,
    #[cfg(windows)]
    worker_wake: WorkerWake,
    cached_status: Mutex<TunnelStatus>,
    #[cfg(windows)]
    recovery: Mutex<Option<(u64, windows_recovery::Status)>>,
    closing: AtomicBool,
    latency: Mutex<Option<u64>>,
    logs: Arc<Mutex<Vec<String>>>,
    observations: Arc<connection_observations::Journal>,
    failover: Mutex<FailoverSession>,
    traffic: Mutex<Vec<TrafficPoint>>,
    ip_cache: Mutex<Option<(u64, String, IpInfo)>>,
    sessions: Mutex<stats::SessionStore>,
    speed: Mutex<speedtest::SpeedTests>,
}

// A queued notification covers Start arriving between a stopped snapshot
// and the wait. Multiple changes coalesce: the controller owns the latest state.
#[cfg(windows)]
#[derive(Default)]
struct WorkerWake {
    session: std::sync::OnceLock<std::sync::mpsc::SyncSender<()>>,
    telemetry: std::sync::OnceLock<std::sync::mpsc::SyncSender<()>>,
}

#[cfg(windows)]
impl WorkerWake {
    fn notify(&self) {
        for tx in [&self.session, &self.telemetry].into_iter().filter_map(|s| s.get()) {
            let _ = tx.try_send(());
        }
    }

    fn subscribe(slot: &std::sync::OnceLock<std::sync::mpsc::SyncSender<()>>) -> std::sync::mpsc::Receiver<()> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        slot.set(tx).expect("one subscriber per session worker");
        rx
    }
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[tauri::command]
async fn hosting_request(state: State<'_, AppState>, request: String) -> Result<String, String> {
    let active = state.runtime.lock().map_err(|e| e.to_string())?.is_some()
        || !matches!(state.control.snapshot().phase, Phase::Stopped | Phase::Failed);
    let dir = app_config_dir("secret-tunnel")?.join("catalog");
    tauri::async_runtime::spawn_blocking(move || secret_tunnel_hosting_catalog::request(&request, &dir, active))
        .await.map_err(|e| e.to_string())
}

fn log_line(logs: &Arc<Mutex<Vec<String>>>, message: impl Into<String>) {
    let message = message.into();
    #[cfg(windows)]
    if windows_dns_test_build() || privacy_test_build() {
        startup_trace::enqueue(&message, || app_config_dir("secret-tunnel"));
    }
    let line = format!("[{}] {}", now_epoch(), message);
    if let Ok(mut items) = logs.lock() {
        items.push(line);
        if items.len() > 4000 {
            let overflow = items.len() - 4000;
            items.drain(0..overflow);
        }
    }
}

fn windows_dns_test_build() -> bool {
    cfg!(debug_assertions) && option_env!("SECRET_TUNNEL_TEST_VARIANT") == Some("windows-dns")
}

fn privacy_test_build() -> bool {
    cfg!(debug_assertions) && option_env!("SECRET_TUNNEL_TEST_VARIANT") == Some("privacy-status")
}

fn macos_guard_test_build() -> bool {
    cfg!(debug_assertions) && option_env!("SECRET_TUNNEL_TEST_VARIANT") == Some("macos-guard")
}

fn files_test_build() -> bool {
    cfg!(debug_assertions) && option_env!("SECRET_TUNNEL_TEST_VARIANT") == Some("files")
}

fn config_app_name(app_name: &str) -> &str {
    if windows_dns_test_build() && app_name == "secret-tunnel" {
        "secret-tunnel-windows-dns-test"
    } else if macos_guard_test_build() && app_name == "secret-tunnel" {
        "secret-tunnel-macos-guard-test"
    } else if privacy_test_build() && app_name == "secret-tunnel" {
        "secret-tunnel-privacy-test"
    } else if files_test_build() && app_name == "secret-tunnel" {
        "secret-tunnel-files-test"
    } else {
        app_name
    }
}

fn ensure_app_update_allowed() -> Result<(), String> {
    if cfg!(feature = "qa-webdriver") {
        return Err("QA-сборка обновляется вручную".into());
    }
    if files_test_build() {
        return Err("Тестовая сборка файлов обновляется вручную".into());
    }
    if macos_guard_test_build() {return Err("Тестовая сборка macOS обновляется вручную".into());}
    if privacy_test_build() {
        return Err("Тестовая сборка приватности обновляется вручную".into());
    }
    if windows_dns_test_build() {
        return Err("Тестовая сборка DNS обновляется вручную".into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn app_config_dir(app_name: &str) -> Result<PathBuf, String> {
    #[cfg(feature = "qa-webdriver")]
    if app_name == "secret-tunnel" {
        return qa_webdriver::config_root();
    }
    let app_name = config_app_name(app_name);
    #[cfg(debug_assertions)]
    if app_name == "secret-tunnel" || app_name == "secret-tunnel-privacy-test" {
        if let Some(path) = std::env::var_os("SECRET_TUNNEL_TEST_CONFIG_DIR") {
            return Ok(PathBuf::from(path));
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return Ok(Path::new(&appdata).join(app_name));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        return Ok(Path::new(&profile)
            .join("AppData")
            .join("Roaming")
            .join(app_name));
    }
    Err("APPDATA and USERPROFILE are not set".to_string())
}

#[cfg(not(target_os = "windows"))]
fn app_config_dir(app_name: &str) -> Result<PathBuf, String> {
    #[cfg(feature = "qa-webdriver")]
    if app_name == "secret-tunnel" {
        return qa_webdriver::config_root();
    }
    let app_name = config_app_name(app_name);
    #[cfg(debug_assertions)]
    if app_name == "secret-tunnel" || app_name == "secret-tunnel-privacy-test" {
        if let Some(path) = std::env::var_os("SECRET_TUNNEL_TEST_CONFIG_DIR") {
            return Ok(PathBuf::from(path));
        }
    }
    let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    Ok(Path::new(&home).join(".config").join(app_name))
}

fn config_path() -> Result<PathBuf, String> {
    Ok(app_config_dir("secret-tunnel")?.join("config.json"))
}

fn default_config() -> AppConfig {
    AppConfig {
        selected_server_id: "example".to_string(),
        selected_proxy_id: "local-1080".to_string(),
        servers: vec![ServerProfile {
            id: "example".to_string(),
            name: "Example server".to_string(),
            host: "example.com".to_string(),
            port: 22,
            user: "user".to_string(),
            key_path: "~/.ssh/id_ed25519".to_string(),
            host_key_sha256: None,
            jump_server_id: None,
            compression: false,
            strict_host_key_checking: default_strict_host_key_checking(),
            connect_timeout: default_connect_timeout(),
            server_alive_interval: default_server_alive_interval(),
            server_alive_count_max: default_server_alive_count_max(),
        }],
        proxies: vec![ProxyProfile {
            id: "local-1080".to_string(),
            name: "Local 1080".to_string(),
            host: "127.0.0.1".to_string(),
            port: 1080,
        }],
        settings: AppSettings::default(),
    }
}

fn parse_config(raw: &str) -> Result<AppConfig, String> {
    let value: Value = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    if value.get("proxies").is_some() {
        return serde_json::from_value(value).map_err(|error| error.to_string());
    }

    let servers: Vec<ServerProfile> = serde_json::from_value(
        value
            .get("servers")
            .cloned()
            .ok_or_else(|| "Missing servers in configuration".to_string())?,
    )
    .map_err(|error| error.to_string())?;

    let proxy_value = value
        .get("proxy")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({"host":"127.0.0.1","port":1080}));
    let host = proxy_value
        .get("host")
        .and_then(Value::as_str)
        .unwrap_or("127.0.0.1")
        .to_string();
    let port = proxy_value
        .get("port")
        .and_then(Value::as_u64)
        .unwrap_or(1080) as u16;

    Ok(AppConfig {
        selected_server_id: value
            .get("selected_server_id")
            .and_then(Value::as_str)
            .unwrap_or("fr")
            .to_string(),
        selected_proxy_id: format!("local-{port}"),
        servers,
        proxies: vec![ProxyProfile {
            id: format!("local-{port}"),
            name: format!("Local {port}"),
            host,
            port,
        }],
        settings: AppSettings::default(),
    })
}

static CONFIG_LOCK: Mutex<()> = Mutex::new(());
static CONFIG_RECOVERY_NOTICE: Mutex<bool> = Mutex::new(false);
fn read_config_at(path: &Path) -> Result<AppConfig, String> {
    let primary = fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|raw| parse_config(&raw));
    primary.or_else(|primary_error| {
        let backup = path.with_extension("json.bak");
        let recovered = fs::read_to_string(&backup)
            .map_err(|_| primary_error.clone())
            .and_then(|raw| parse_config(&raw).map_err(|_| primary_error))?;
        *CONFIG_RECOVERY_NOTICE.lock().unwrap() = true;
        Ok(recovered)
    })
}
fn report_config_recovery(state: &AppState) {
    if std::mem::take(&mut *CONFIG_RECOVERY_NOTICE.lock().unwrap()) {
        log_line(&state.logs, "Основной файл настроек повреждён или недоступен. Загружена резервная копия; проверьте профили и сохраните настройки.");
    }
}
fn write_config_at(path: &Path, config: &AppConfig) -> Result<(), String> {
    let raw = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
    if let Ok(previous) = fs::read_to_string(path) {
        if parse_config(&previous).is_ok() {
            secret_tunnel_session_control::storage::replace(
                &path.with_extension("json.bak"),
                previous.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
        }
    }
    secret_tunnel_session_control::storage::replace(path, &raw).map_err(|e| e.to_string())
}
fn load_config_unlocked() -> Result<AppConfig, String> {
    let path = config_path()?;
    if !path.exists() && !path.with_extension("json.bak").exists() {
        let config = default_config();
        write_config_at(&path, &config)?;
        return Ok(config);
    }
    #[allow(unused_mut)]
    let mut config = read_config_at(&path)?;
    #[cfg(windows)]
    if let Some(config_dir) = path.parent() {
        migrate_legacy_redirect_cli(
            &mut config.settings.redirect_cli_path,
            config_dir,
            bundled_redirect_cli().as_deref(),
        );
    }
    Ok(config)
}
fn load_config() -> Result<AppConfig, String> {
    let _guard = CONFIG_LOCK.lock().map_err(|e| e.to_string())?;
    load_config_unlocked()
}
fn save_config(config: AppConfig) -> Result<AppConfig, String> {
    let _guard = CONFIG_LOCK.lock().map_err(|e| e.to_string())?;
    write_config_at(&config_path()?, &config)?;
    Ok(config)
}
fn mutate_config(
    update: impl FnOnce(&mut AppConfig) -> Result<(), String>,
) -> Result<AppConfig, String> {
    let _guard = CONFIG_LOCK.lock().map_err(|e| e.to_string())?;
    let mut config = load_config_unlocked()?;
    update(&mut config)?;
    let path = config_path()?;
    #[cfg(windows)]
    if let Some(config_dir) = path.parent() {
        migrate_legacy_redirect_cli(
            &mut config.settings.redirect_cli_path,
            config_dir,
            bundled_redirect_cli().as_deref(),
        );
    }
    write_config_at(&path, &config)?;
    Ok(config)
}

fn expand_home(path: &str) -> String {
    if let Some(stripped) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{stripped}");
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            return Path::new(&profile)
                .join(stripped)
                .to_string_lossy()
                .to_string();
        }
    }
    path.to_string()
}

fn validate_server(server: &ServerProfile) -> Result<(), String> {
    if server.id.trim().is_empty() || server.name.trim().is_empty() {
        return Err("Server id and name are required".to_string());
    }
    if server.host.trim().is_empty() || server.user.trim().is_empty() {
        return Err("Server host and SSH user are required".to_string());
    }
    if [&server.host, &server.user]
        .iter()
        .any(|value| value.starts_with('-') || value.chars().any(char::is_control))
    {
        return Err("SSH host/user cannot start with '-' or contain control characters".into());
    }
    if server.port == 0 {
        return Err("SSH port must be in range 1..65535".to_string());
    }
    if server.key_path.trim().is_empty() {
        return Err("SSH key path is required".to_string());
    }
    if server.connect_timeout == 0 || server.connect_timeout > 120 {
        return Err("Connect timeout must be in range 1..120 seconds".to_string());
    }
    if server.server_alive_interval == 0 || server.server_alive_interval > 300 {
        return Err("ServerAliveInterval must be in range 1..300 seconds".to_string());
    }
    if server.server_alive_count_max == 0 || server.server_alive_count_max > 20 {
        return Err("ServerAliveCountMax must be in range 1..20".to_string());
    }
    match server.strict_host_key_checking.as_str() {
        "yes" | "accept-new" | "no" => {}
        _ => return Err("StrictHostKeyChecking must be yes, accept-new, or no".to_string()),
    }
    Ok(())
}

fn server_jumps<'a>(config: &'a AppConfig, destination: &ServerProfile) -> Result<Vec<&'a ServerProfile>, String> {
    let mut seen = std::collections::HashSet::from([destination.id.clone()]);
    let mut next = destination.jump_server_id.as_deref();
    let mut jumps = Vec::new();
    while let Some(id) = next {
        if !seen.insert(id.to_owned()) {
            return Err("В цепочке SSH обнаружен цикл".into());
        }
        if jumps.len() == 3 {
            return Err("В цепочке допустимо до трёх промежуточных серверов".into());
        }
        let hop = config.servers.iter().find(|server| server.id == id)
            .ok_or_else(|| format!("Промежуточный SSH-сервер не найден: {id}"))?;
        jumps.push(hop);
        next = hop.jump_server_id.as_deref();
    }
    jumps.reverse();
    Ok(jumps)
}

fn validate_system_dns_bootstrap(config: &AppConfig) -> Result<(), String> {
    let primary = selected_server(config)?;
    let backup = config.settings.backup_server_id.as_ref().map(|id|
        config.servers.iter().find(|s| &s.id == id).ok_or("Резервный сервер не найден")
    ).transpose()?;
    for destination in std::iter::once(&primary).chain(backup) {
        let jumps = server_jumps(config, destination)?;
        let first = jumps.first().copied().unwrap_or(destination);
        if first.host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_err() || first.port == 53 {
            return Err(format!("Для защиты системного DNS укажите числовой IP и порт SSH, отличный от 53, для первого сервера маршрута «{}»", destination.name));
        }
    }
    Ok(())
}

fn system_dns_protected(state: &AppState) -> bool {
    #[cfg(windows)]
    return state.redirect.lock().map(|r| r.protects_system_dns()).unwrap_or(true);
    #[cfg(not(windows))]
    { let _ = state; false }
}

fn embedded_server(profile: &ServerProfile) -> embedded_ssh::EmbeddedServer {
    embedded_ssh::EmbeddedServer {
        name: profile.name.clone(),
        host: profile.host.clone(),
        port: profile.port,
        user: profile.user.clone(),
        key_path: expand_home(&profile.key_path),
        strict_host_key_checking: profile.strict_host_key_checking.clone(),
    }
}

fn embedded_route(config: &AppConfig, destination: &ServerProfile) -> Result<embedded_ssh::EmbeddedOptions, String> {
    let profiles = server_jumps(config, destination)?;
    if !profiles.is_empty() {
        for profile in profiles.iter().copied().chain(std::iter::once(destination)) {
            if profile.strict_host_key_checking == "no" {
                return Err(format!("Для цепочки SSH включите проверку ключа сервера «{}»", profile.name));
            }
        }
    }
    let jumps = profiles.into_iter().map(|hop| {
        validate_server(hop)?;
        Ok(embedded_ssh::EmbeddedJump { server: embedded_server(hop), host_key_sha256: hop.host_key_sha256.clone() })
    }).collect::<Result<Vec<_>, String>>()?;
    let ssh_tuning = config.settings.ssh_tuning.as_ref()
        .map(|value| serde_json::from_value::<embedded_ssh::SshTuning>(value.clone()).map_err(|e| e.to_string()))
        .transpose()?.unwrap_or_default();
    ssh_tuning.validate()?;
    Ok(embedded_ssh::EmbeddedOptions {
        dns: config.settings.dns.clone(),
        host_key_sha256: destination.host_key_sha256.clone(),
        probe_ipv6: true,
        jumps,
        ssh_tuning,
        // QUIC downloads need room for bursts: 128 datagrams per flow capped one
        // at 25 Mbit/s on a 50 ms path. Older agents lower the slots to theirs,
        // unless the window was set by hand.
        udp_receive_window: Some(config.settings.udp_receive_window
            .map(|w| secret_tunnel_mux::FlowWindow { bytes: w.bytes, slots: w.slots })
            .unwrap_or(secret_tunnel_mux::FlowWindow { bytes: 1024 * 1024, slots: 512 })),
        cap_default_udp_receive_slots: config.settings.udp_receive_window.is_none(),
        agent_udp_receive_window: config.settings.agent_udp_receive_window
            .map(|w| secret_tunnel_mux::FlowWindow { bytes: w.bytes, slots: w.slots }),
        bind_physical_interface: config.settings.bypass_vpn_for_ssh,
        route_note: Some(Default::default()),
        ..Default::default()
    })
}

#[cfg(any(target_os = "macos", windows))]
fn app_routes(settings: &AppSettings) -> Vec<AppUdpRoute> {
    if cfg!(windows) && settings.windows_route_mode == WindowsRouteMode::Tun { return vec![]; }
    let mut routes = settings.app_udp_routes.clone();
    if routes.is_empty() && settings.priority_udp_ssh {
        routes.extend(settings.priority_udp_processes.iter().map(|p| AppUdpRoute {
            patterns: vec![p.clone()], game: false,
        }));
    }
    let mut seen = std::collections::HashSet::new();
    for route in &mut routes {
        route.patterns.retain(|p| settings.redirect_processes.iter().any(|id| id.eq_ignore_ascii_case(p))
            && seen.insert(p.to_ascii_lowercase()));
    }
    routes.retain(|r| !r.patterns.is_empty());
    routes
}

fn validate_proxy(proxy: &ProxyProfile) -> Result<(), String> {
    if proxy.id.trim().is_empty() || proxy.name.trim().is_empty() {
        return Err("Proxy id and name are required".to_string());
    }
    if !proxy
        .host
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
    {
        return Err(
            "SOCKS без пароля разрешён только на loopback: используйте 127.0.0.1 или ::1"
                .to_string(),
        );
    }
    if proxy.port == 0 {
        return Err("Proxy port must be in range 1..65535".to_string());
    }
    Ok(())
}

fn validate_settings(settings: &AppSettings) -> Result<(), String> {
    settings.dns.validate()?;
    if let Some(value) = &settings.ssh_tuning {
        let tuning: embedded_ssh::SshTuning = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        tuning.validate()?;
    }
    if let Some(window) = &settings.udp_receive_window {
        window.validate("UDP · загрузка")?;
    }
    if let Some(window) = &settings.agent_udp_receive_window {
        window.validate("UDP · отправка")?;
    }
    secret_tunnel_routing::validate(&settings.domain_rules)?;
    if !settings.redirect_processes.is_empty() || !settings.domain_rules.is_empty() {
        #[cfg(target_os = "macos")]
        macos_redirect::validate_ids(&settings.redirect_processes)?;
        #[cfg(not(target_os = "macos"))]
        {
            let current = std::env::current_exe().map_err(|e| e.to_string())?;
            let own_exe = current
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("secret-tunnel.exe");
            app_redirect::domain_profile(
                &settings.redirect_processes,
                &settings.domain_rules,
                "127.0.0.1",
                1080,
                own_exe,
            )?;
        }
    }
    if settings.ssh_engine != "embedded" {
        return Err("Unknown SSH engine".into());
    }
    if settings.reconnect_delay_seconds == 0 || settings.reconnect_delay_seconds > 120 {
        return Err("Reconnect delay must be in range 1..120 seconds".to_string());
    }
    Ok(())
}

fn selected_server(config: &AppConfig) -> Result<ServerProfile, String> {
    config
        .servers
        .iter()
        .find(|server| server.id == config.selected_server_id)
        .cloned()
        .or_else(|| config.servers.first().cloned())
        .ok_or_else(|| "Add at least one server profile".to_string())
}

fn selected_proxy(config: &AppConfig) -> Result<ProxyProfile, String> {
    config
        .proxies
        .iter()
        .find(|proxy| proxy.id == config.selected_proxy_id)
        .cloned()
        .or_else(|| config.proxies.first().cloned())
        .ok_or_else(|| "Add at least one local proxy profile".to_string())
}

fn tcp_connects(host: &str, port: u16, timeout: Duration) -> bool {
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    addrs
        .into_iter()
        .any(|addr| TcpStream::connect_timeout(&addr, timeout).is_ok())
}

fn tcp_latency_ms(host: &str, port: u16, timeout: Duration) -> Option<u64> {
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return None;
    };

    for addr in addrs {
        let started = Instant::now();
        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
            return Some(started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        }
    }
    None
}

fn attach_log_reader(label: &'static str, reader: impl Read + Send + 'static, logs: Arc<Mutex<Vec<String>>>) {
    thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                log_line(&logs, format!("{label}: {line}"));
            }
        }
    });
}

fn update_traffic(state: &AppState, runtime: &mut TunnelRuntime) {
    let now = now_epoch();
    let sampled_at = Instant::now();
    let channels = runtime.traffic_channels();
    // Count each transport once. App usage is a different view of these bytes.
    let (rx_total, tx_total) = stats::channel_totals(&channels);
    let last = runtime.last_traffic.as_ref();
    let seconds = last.map_or(0.0, |p| sampled_at.duration_since(p.sampled_at).as_secs_f64());
    if let Some(previous) = last.filter(|_| seconds > 0.0) {
        let rate = |bytes: u64| (bytes as f64 / seconds).round() as u64;
        let latency_ms = state.latency.lock().ok().and_then(|value| *value);
        if let Ok(mut traffic) = state.traffic.lock() {
            traffic.push(TrafficPoint {
                ts: now,
                rx_bps: rate(rx_total.saturating_sub(previous.rx_total)),
                tx_bps: rate(tx_total.saturating_sub(previous.tx_total)),
                rx_total,
                tx_total,
                latency_ms,
            });
            if traffic.len() > 120 {
                let overflow = traffic.len() - 120;
                traffic.drain(0..overflow);
            }
        }
    }
    let live = channels.iter().enumerate().map(|(i, row)| {
        let before = last.and_then(|p| p.channels.get(i)).map(|c| &c.totals);
        row.live(before, seconds)
    }).collect();
    runtime.last_traffic = Some(TrafficSample { sampled_at, channels: live, rx_total, tx_total });
    record_session(state, runtime, channels, now);
}

/// Keep the running session's totals and per-application traffic in history.
fn record_session(state: &AppState, runtime: &TunnelRuntime, mut channels: Vec<stats::Channel>, now: u64) {
    let (rx, tx) = stats::channel_totals(&channels);
    #[allow(unused_mut)]
    let mut apps: Vec<_> = embedded_ssh::app_usage::snapshot()
        .into_iter()
        .map(|(name, rx, tx, flows)| stats::AppUsage { name, rx, tx, flows })
        .collect();
    #[cfg(any(target_os = "macos", windows))]
    if let Some(group) = &runtime.priority_udp {
        for (channel, (rx, tx, flows)) in channels.iter().skip(1).zip(group.listener_usage()) {
            if let Some(name) = &channel.app {
                apps.push(stats::AppUsage { name: name.clone(), rx, tx, flows });
            }
        }
    }
    // A session without app routes already stores its single pair of totals.
    if channels.len() == 1 { channels.clear(); }
    let (route, country) = state
        .cached_status
        .lock()
        .map(|status| (status.ssh_route.clone(), status.country_code.clone()))
        .unwrap_or_default();
    let id = format!("{}-{}", runtime.started_at, runtime.generation);
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.observe(
            stats::Observation { id: &id, started_at: runtime.started_at, server: &runtime.server.name, route: &route, country: &country, rx, tx, apps, channels },
            now,
        );
    }
}

fn finish_session(state: &AppState) {
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.finish(now_epoch());
    }
}

/// Start a speed test of the running tunnel through its local proxy.
#[tauri::command]
fn speedtest_start(app: tauri::AppHandle, state: State<'_, AppState>, kind: String, direct: Option<bool>, provider: Option<String>) -> Result<(), String> {
    let provider = provider.unwrap_or_else(|| "cloudflare".into());
    let target = if direct.unwrap_or(false) {
        // The computer's own connection, for comparison with the tunnel.
        speedtest::Target { proxy: None, provider, server: String::new(), route: Vec::new(), country: String::new() }
    } else {
        let (host, port, server) = {
            let mut runtime = state.runtime.lock().map_err(|e| e.to_string())?;
            let runtime = runtime.as_mut().ok_or("Сначала подключите туннель")?;
            if let Some(error) = runtime.handle.try_wait() {
                return Err(format!("Туннель завершился: {error}"));
            }
            (runtime.proxy.host.clone(), runtime.proxy.port, runtime.server.name.clone())
        };
        let (route, country) = state
            .cached_status
            .lock()
            .map(|status| (status.ssh_route.clone(), status.country_code.clone()))
            .unwrap_or_default();
        speedtest::Target { proxy: Some((host, port)), provider, server, route, country }
    };
    state.speed.lock().map_err(|e| e.to_string())?.start(&kind, target, move |run| {
        if let Ok(mut speed) = app.state::<AppState>().speed.lock() {
            speed.finish(run);
        }
    })
}

#[tauri::command]
fn speedtest_status(state: State<'_, AppState>) -> Result<speedtest::Live, String> {
    Ok(state.speed.lock().map_err(|e| e.to_string())?.status())
}

#[tauri::command]
fn speedtest_cancel(state: State<'_, AppState>) -> Result<(), String> {
    state.speed.lock().map_err(|e| e.to_string())?.cancel();
    Ok(())
}

#[tauri::command]
fn speedtest_history(state: State<'_, AppState>) -> Result<Vec<speedtest::Run>, String> {
    Ok(state.speed.lock().map_err(|e| e.to_string())?.history())
}

#[tauri::command]
fn speedtest_clear(state: State<'_, AppState>) -> Result<Vec<speedtest::Run>, String> {
    let mut speed = state.speed.lock().map_err(|e| e.to_string())?;
    speed.clear();
    Ok(speed.history())
}

#[tauri::command]
fn session_history(state: State<'_, AppState>) -> Result<Vec<stats::SessionRecord>, String> {
    Ok(state.sessions.lock().map_err(|e| e.to_string())?.list())
}

#[tauri::command]
fn clear_session_history(state: State<'_, AppState>) -> Result<Vec<stats::SessionRecord>, String> {
    let mut sessions = state.sessions.lock().map_err(|e| e.to_string())?;
    sessions.clear(now_epoch());
    Ok(sessions.list())
}

fn country_code_to_flag(cc: &str) -> String {
    let cc = cc.trim().to_uppercase();
    if cc.len() != 2 || !cc.chars().all(|ch| ch.is_ascii_uppercase()) {
        return String::new();
    }
    cc.chars()
        .filter_map(|ch| char::from_u32(127397 + ch as u32))
        .collect()
}

fn fetch_ipinfo(token: &str, proxy: Option<&ProxyProfile>) -> Result<Option<IpInfo>, String> {
    let token = token.trim();
    if token.is_empty() {
        return Ok(None);
    }

    let url = format!("https://api.ipinfo.io/lite/me?token={token}");
    let mut command = background_command("curl");
    command.arg("-sS").arg("--max-time").arg("6");
    if let Some(proxy) = proxy {
        command
            .arg("--socks5-hostname")
            .arg(format!("{}:{}", proxy.host, proxy.port));
    }
    command.arg(url);

    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("curl exited with {}", output.status)
        } else {
            stderr
        });
    }

    let value: Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    Ok(Some(IpInfo {
        ip: value
            .get("ip")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        country_code: value
            .get("country_code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        country_name: value
            .get("country")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }))
}

fn status_emoji(state: &str) -> String {
    match state {
        "running" => "🟢",
        "unknown" | "starting" | "reconnecting" | "stopping" => "🟡",
        _ => "🔴",
    }
    .to_string()
}

fn totals_from_traffic(state: &AppState) -> (u64, u64) {
    state
        .traffic
        .lock()
        .ok()
        .and_then(|items| items.last().cloned())
        .map(|point| (point.rx_total, point.tx_total))
        .unwrap_or((0, 0))
}

fn build_status(
    state_name: &str,
    runtime: Option<&TunnelRuntime>,
    config: &AppConfig,
    app_state: &AppState,
) -> TunnelStatus {
    // The connected runtime already identifies the actual server and proxy.
    let effective = runtime.is_none().then(|| failover_plan(config, app_state));
    let config = effective.as_ref().unwrap_or(config);
    let server = runtime
        .map(|runtime| runtime.server.clone())
        .or_else(|| selected_server(config).ok())
        .unwrap_or(ServerProfile {
            id: String::new(),
            name: "No server".to_string(),
            host: String::new(),
            port: 22,
            user: String::new(),
            key_path: String::new(),
            host_key_sha256: None,
            jump_server_id: None,
            compression: false,
            strict_host_key_checking: default_strict_host_key_checking(),
            connect_timeout: default_connect_timeout(),
            server_alive_interval: default_server_alive_interval(),
            server_alive_count_max: default_server_alive_count_max(),
        });
    let proxy = runtime
        .map(|runtime| runtime.proxy.clone())
        .or_else(|| selected_proxy(config).ok())
        .unwrap_or(ProxyProfile {
            id: String::new(),
            name: "No proxy".to_string(),
            host: String::new(),
            port: 0,
        });

    let (rx_total, tx_total) = totals_from_traffic(app_state);
    let mut ip_info = IpInfo::default();
    if state_name == "running" {
        let key = format!("{}:{}", proxy.host, proxy.port);
        if let Ok(cache) = app_state.ip_cache.lock() {
            if let Some((ts, cache_key, info)) = &*cache {
                if cache_key == &key && now_epoch().saturating_sub(*ts) <= 90 {
                    ip_info = info.clone();
                }
            }
        }
    }

    let ssh_route: Vec<String> = server_jumps(config, &server).ok()
        .map(|jumps| jumps.into_iter().chain(std::iter::once(&server)).map(|hop| hop.name.clone()).collect())
        .unwrap_or_default();
    TunnelStatus {
        diagnostics: None,
        state: state_name.to_string(),
        state_emoji: status_emoji(state_name),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        ssh_engine: default_ssh_engine(),
        server_id: server.id,
        server_name: server.name,
        ssh_route,
        ssh_transport: runtime.map(|r| r.handle.ssh_stats()),
        ssh_security: runtime.map(|r| r.handle.ssh_security()),
        priority_udp_security: {
            #[cfg(any(target_os = "macos", windows))]
            { runtime.and_then(|r| r.priority_udp.as_ref()).and_then(|g|g.with_active(|t| t.ssh_security())) }
            #[cfg(not(any(target_os = "macos", windows)))]
            { None }
        },
        transport_health: runtime.map(|r| r.handle.transport_health()),
        priority_udp_health: {
            #[cfg(any(target_os = "macos", windows))]
            { runtime.and_then(|r| r.priority_udp.as_ref()).and_then(|g|g.with_active(|t| t.transport_health())) }
            #[cfg(not(any(target_os = "macos", windows)))]
            { None }
        },
        proxy_id: proxy.id,
        proxy_name: proxy.name,
        proxy_host: proxy.host,
        proxy_port: proxy.port,
        pid: None,
        started_at: runtime.map(|runtime| runtime.started_at),
        ip: ip_info.ip,
        country_flag: country_code_to_flag(&ip_info.country_code),
        country_code: ip_info.country_code,
        country_name: ip_info.country_name,
        rx_total,
        tx_total,
        last_error: runtime
            .map(|runtime| runtime.last_error.clone())
            .unwrap_or_default(),
        checks: Default::default(), failover: Default::default(),
        #[cfg(windows)]
        recovery: None,
        dns: runtime.map(TunnelRuntime::dns_policy),
        #[cfg(any(target_os = "macos", windows))]
        priority_udp_ssh: runtime.and_then(TunnelRuntime::priority_udp_status),
    }
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> Result<AppConfig, String> {
    let config = load_config()?;
    report_config_recovery(&state);
    Ok(config)
}

#[tauri::command]
fn save_server(server: ServerProfile) -> Result<AppConfig, String> {
    validate_server(&server)?;
    mutate_config(|config| {
        if let Some(existing) = config.servers.iter_mut().find(|item| item.id == server.id) {
            *existing = server.clone();
        } else {
            config.servers.push(server.clone());
        }
        for profile in &config.servers {
            server_jumps(config, profile)?;
        }
        if config.selected_server_id.is_empty() {
            config.selected_server_id = server.id;
        }
        Ok(())
    })
}

#[tauri::command]
fn delete_server(id: String) -> Result<AppConfig, String> {
    mutate_config(|config| {
        if config.settings.backup_server_id.as_deref()==Some(&id) {return Err("Сервер используется как резервный. Сначала измените резервный маршрут.".into());}
        if let Some(server) = config.servers.iter().find(|server| server.jump_server_id.as_deref() == Some(id.as_str())) {
            return Err(format!("Сервер используется в цепочке «{}». Сначала измените её.", server.name));
        }
        config.servers.retain(|server| server.id != id);
        if config.selected_server_id == id {
            config.selected_server_id = config
                .servers
                .first()
                .map(|server| server.id.clone())
                .unwrap_or_default();
        }
        Ok(())
    })
}

#[tauri::command]
fn select_server(id: String) -> Result<AppConfig, String> {
    mutate_config(|config| {
        if !config.servers.iter().any(|server| server.id == id) {
            return Err("Server profile not found".to_string());
        }
        config.selected_server_id = id;
        Ok(())
    })
}

#[tauri::command]
fn save_proxy(proxy: ProxyProfile) -> Result<AppConfig, String> {
    validate_proxy(&proxy)?;
    mutate_config(|config| {
        if let Some(existing) = config.proxies.iter_mut().find(|item| item.id == proxy.id) {
            *existing = proxy.clone();
        } else {
            config.proxies.push(proxy.clone());
        }
        if config.selected_proxy_id.is_empty() {
            config.selected_proxy_id = proxy.id;
        }
        Ok(())
    })
}

#[tauri::command]
fn delete_proxy(id: String) -> Result<AppConfig, String> {
    mutate_config(|config| {
        config.proxies.retain(|proxy| proxy.id != id);
        if config.selected_proxy_id == id {
            config.selected_proxy_id = config
                .proxies
                .first()
                .map(|proxy| proxy.id.clone())
                .unwrap_or_default();
        }
        Ok(())
    })
}

#[tauri::command]
fn select_proxy(id: String) -> Result<AppConfig, String> {
    mutate_config(|config| {
        if !config.proxies.iter().any(|proxy| proxy.id == id) {
            return Err("Proxy profile not found".to_string());
        }
        config.selected_proxy_id = id;
        Ok(())
    })
}

#[tauri::command(async)]
fn save_settings(settings: AppSettings, state: State<'_, AppState>) -> Result<AppConfig, String> {
    validate_settings(&settings)?;
    #[cfg(windows)]
    if load_config()?.settings.windows_route_mode != settings.windows_route_mode {
        let mut redirect = state.redirect.lock().map_err(|error| error.to_string())?;
        let status = redirect.status();
        if status.running || status.starting || redirect.protects_system_dns() || redirect.guard_active() {
            return Err("Сначала остановите действующий перехват, затем смените режим".into());
        }
    }
    #[cfg(target_os="macos")]
    {
        let current=load_config()?;
        let mut redirect=state.redirect.lock().map_err(|e|e.to_string())?;
        let status = redirect.status();
        if current.settings.macos_app_guard!=settings.macos_app_guard && (status.running || status.starting || redirect.guard_active()) {
            return Err("Сначала явно остановите защиту приложений macOS, затем измените настройку".into());
        }
    }
    if cfg!(windows) && settings.windows_app_guard && (!settings.windows_system_dns
        || (settings.windows_route_mode == WindowsRouteMode::Selected && settings.redirect_processes.is_empty())) {
        return Err("Для защиты выберите приложения и системный DNS через SSH".into());
    }
    #[cfg(windows)]
    if settings.windows_route_mode == WindowsRouteMode::AllApps && !settings.windows_system_dns {
        return Err("Режим всех приложений требует системный DNS через SSH".into());
    }
    #[cfg(windows)]
    if settings.windows_route_mode == WindowsRouteMode::Tun && (settings.windows_app_guard || settings.windows_system_dns) {
        return Err("Для TUN сначала выключите перехват WinDivert и его защиту DNS".into());
    }
    #[cfg(windows)]
    if settings.windows_system_dns {
        let applying = {
            let mut redirect = state.redirect.lock().map_err(|e| e.to_string())?;
            !redirect.protects_system_dns() && redirect.status().running
        };
        if applying {
            // Validate the active route, not a server selected for a future session.
            let active_plan = state.control.snapshot().plan;
            validate_system_dns_bootstrap(active_plan.as_deref().unwrap_or(&load_config()?))?;
            validate_interception_dns(&settings.dns, state.runtime.lock().map_err(|e| e.to_string())?.as_ref())?;
        }
    }
    let enabled = settings.windows_system_dns;
    let mut release_guard = false;
    // Persist intent first. A failed runtime transition keeps the old guard and
    // reports an error instead of silently announcing that protection is off.
    let config = mutate_config(|config| {
        if settings.backup_server_id.as_ref().is_some_and(|id|!config.servers.iter().any(|s|&s.id==id)){return Err("Резервный сервер не найден".into());}
        release_guard = config.settings.windows_app_guard && !settings.windows_app_guard;
        config.settings = settings;
        Ok(())
    })?;
    #[cfg(windows)]
    if release_guard {state.redirect.lock().map_err(|e|e.to_string())?.disable_guard()?;}
    #[cfg(windows)]
    state.redirect.lock().map_err(|e| e.to_string())?.apply_system_dns_setting(enabled)?;
    #[cfg(not(windows))]
    let _ = (state, enabled, release_guard);
    Ok(config)
}

// Save only application-routing fields: a pending DNS/settings draft must not
// be implicitly applied by a checkbox on another screen.
fn application_settings_patch(current: &AppSettings, patch: serde_json::Value) -> Result<AppSettings, String> {
    let allowed = ["redirect_processes", "priority_udp_processes", "app_udp_routes", "app_added_at",
        "windows_route_mode", "windows_app_guard", "macos_app_guard", "windows_system_dns", "ssh_engine"];
    let patch = patch.as_object().ok_or("Некорректные настройки приложений")?;
    let mut value = serde_json::to_value(current).map_err(|e| e.to_string())?;
    for (key, entry) in patch {
        if !allowed.contains(&key.as_str()) { return Err("Недопустимое поле настроек приложений".into()); }
        value[key] = entry.clone();
    }
    serde_json::from_value(value).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn save_application_settings(patch: serde_json::Value, state: State<'_, AppState>) -> Result<AppConfig, String> {
    let current = load_config()?.settings;
    save_settings(application_settings_patch(&current, patch)?, state)
}

#[tauri::command]
fn default_settings() -> AppSettings {
    AppSettings::default()
}

#[tauri::command(async)]
fn reset_config(state: State<'_, AppState>) -> Result<AppConfig, String> {
    state.control.cancel();
    #[cfg(windows)]
    state.worker_wake.notify();
    let redirect_result = stop_application_redirect(&state);
    {
        let mut runtime_guard = state.runtime.lock().map_err(|error| error.to_string())?;
        if let Some(runtime) = runtime_guard.take() {
            record_session(&state, &runtime, runtime.traffic_channels(), now_epoch());
            runtime.stop(&state.logs);
            finish_session(&state);
        }
    }
    redirect_result?;
    if let Ok(mut traffic) = state.traffic.lock() {
        traffic.clear();
    }
    if let Ok(mut cache) = state.ip_cache.lock() {
        *cache = None;
    }
    let config = default_config();
    log_line(&state.logs, "Config reset to defaults");
    save_config(config)
}

#[tauri::command]
async fn test_server(server: ServerProfile, state: State<'_, AppState>) -> Result<String, String> {
    let name = server.name.clone();
    let logs = Arc::clone(&state.logs);
    // The Rust Core diagnostic owns its own Tokio runtime.
    let result = tauri::async_runtime::spawn_blocking(move || check_server(&server, &logs))
        .await
        .map_err(|error| format!("Проверка SSH прервалась. {error}"))
        .and_then(|result| result);
    if let Err(error) = &result {
        log_line(&state.logs, format!("Проверка сервера «{name}» не прошла: {error}"));
    }
    result
}

#[tauri::command]
async fn check_dns_support(dns: dns_policy::DnsPolicy) -> Result<(), String> {
    dns.validate()?;
    {
        let mut config = load_config()?;
        config.settings.dns = dns;
        let server = selected_server(&config)?;
        validate_server(&server)?;
        let mut options = embedded_route(&config, &server)?;
        // Check the configured exit, independently of optional UDP prioritization.
        options.ssh_tuning.tcp_interactive_bytes = None;
        let server = embedded_server(&server);
        tauri::async_runtime::spawn_blocking(move || {
            embedded_ssh::diagnose_server_with_options(server, options, true).map(|_| ())
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

fn check_server(server: &ServerProfile, logs: &Arc<Mutex<Vec<String>>>) -> Result<String, String> {
    validate_server(server)?;
    let config = load_config()?;
    log_line(
        logs,
        "Проверяем SSH, ключ и совместимость агента встроенным движком…",
    );
    let is_relay = config.servers.iter().any(|profile| profile.jump_server_id.as_deref() == Some(server.id.as_str()));
    let result = embedded_ssh::diagnose_server_with_options(
        embedded_server(server), embedded_route(&config, server)?, !is_relay,
    );
    if let Ok(message) = &result {
        log_line(logs, message);
    }
    result
}

#[tauri::command(async)]
fn start_tunnel(state: State<'_, AppState>) -> Result<String, String> {
    let config = load_config()?;
    let server = selected_server(&config)?;
    let proxy = selected_proxy(&config)?;
    validate_server(&server)?;
    server_jumps(&config, &server)?;
    validate_proxy(&proxy)?;
    validate_settings(&config.settings)?;
    #[cfg(windows)]
    if config.settings.windows_system_dns || system_dns_protected(&state) {
        validate_system_dns_bootstrap(&config)?;
    }

    if config.settings.clear_logs_on_start {
        if let Ok(mut logs) = state.logs.lock() {
            logs.clear();
        }
    }

    if state.closing.load(Ordering::SeqCst) {
        return Err("Application is closing".into());
    }
    if let Some(id) = &config.settings.backup_server_id {
        let backup = config.servers.iter().find(|s| &s.id == id).ok_or("Резервный сервер не найден")?;
        if backup.id == server.id { return Err("Основной и резервный сервер должны различаться".into()); }
        validate_server(backup)?;
        server_jumps(&config, backup)?;
    }
    let enabled = config.settings.backup_server_id.is_some();
    let mut failover = state.failover.lock().unwrap();
    if !state.control.request(Arc::new(config)) {
        return Ok("Tunnel is already running or connecting".into());
    }
    *failover = FailoverSession { policy: secret_tunnel_session_control::failover::Failover::new(enabled), generation: state.control.snapshot().generation, started: Some(Instant::now()), app_ports: failover.app_ports.clone(), ..Default::default() };
    drop(failover);
    *state.ip_cache.lock().unwrap() = None;
    *state.latency.lock().unwrap() = None;
    #[cfg(windows)]
    state.worker_wake.notify();
    Ok("Tunnel startup requested".into())
}

fn start_session_workers(app: tauri::AppHandle) {
    #[cfg(windows)]
    let (session_wake, telemetry_wake) = {
        let state = app.state::<AppState>();
        (WorkerWake::subscribe(&state.worker_wake.session), WorkerWake::subscribe(&state.worker_wake.telemetry))
    };
    let telemetry_app = app.clone();
    thread::spawn(move || {
        let mut last_ip = Instant::now() - Duration::from_secs(60);
        let mut ip_generation = 0;
        let mut ip_revision = 0;
        loop {
            let state = telemetry_app.state::<AppState>();
            if state.closing.load(Ordering::SeqCst) {
                break;
            }
            let snapshot = state.control.snapshot();
            if snapshot.phase == Phase::Running {
                let revision=state.failover.lock().unwrap().policy.switches;
                if ip_generation != snapshot.generation || ip_revision != revision {
                    last_ip = Instant::now() - Duration::from_secs(60);
                    ip_generation = snapshot.generation;
                    ip_revision = revision;
                }
                if let Some(plan) = &snapshot.plan {
                    let plan=failover_plan(plan,&state);
                    if let (Ok(server), Ok(proxy)) = (selected_server(&plan), selected_proxy(&plan))
                    {
                        let embedded_latency = state.runtime.lock().ok().and_then(|slot| {
                            slot.as_ref().filter(|runtime| runtime.generation == snapshot.generation)
                                .map(|runtime| runtime.handle.transport_health().rtt_ms)
                        });
                        let latency = embedded_latency.unwrap_or_else(|| server_jumps(&plan, &server).ok().and_then(|jumps| {
                            let entry = jumps.first().copied().unwrap_or(&server);
                            tcp_latency_ms(&entry.host, entry.port, Duration::from_secs(2))
                        }));
                        if state.control.current(snapshot.generation) {
                            *state.latency.lock().unwrap() = latency;
                        }
                        if last_ip.elapsed() >= Duration::from_secs(60) {
                            last_ip = Instant::now();
                            match fetch_ipinfo(&plan.settings.ipinfo_token, Some(&proxy)) {
                                Ok(Some(info)) if state.control.current(snapshot.generation) && state.failover.lock().unwrap().policy.switches==revision => {
                                    *state.ip_cache.lock().unwrap() = Some((
                                        now_epoch(),
                                        format!("{}:{}", proxy.host, proxy.port),
                                        info,
                                    ));
                                }
                                Err(error) => log_line(&state.logs, format!("IPinfo: {error}")),
                                _ => {}
                            }
                        }
                    }
                }
            }
            // This sampler never owns the runtime or blocks Stop.
            #[cfg(windows)]
            if snapshot.plan.is_none() {
                let _ = telemetry_wake.recv();
            } else {
                let _ = telemetry_wake.recv_timeout(Duration::from_secs(2));
            }
            #[cfg(not(windows))]
            for _ in 0..20 {
                if state.closing.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    });
    thread::spawn(move || {
        let mut last_sample = Instant::now();
        #[cfg(windows)]
        let mut status_due = Instant::now();
        #[cfg(target_os = "macos")]
        let mut mac_recovery = macos_recovery::Monitor::default();
        #[cfg(target_os = "macos")]
        let mut retry_capture = macos_recovery::RetryCapture::default();
        #[cfg(windows)]
        let mut recovery_monitor = windows_recovery::Monitor::default();
        loop {
            let state = app.state::<AppState>();
            if state.closing.load(Ordering::SeqCst) {
                break;
            }
            #[cfg(target_os = "macos")]
            if mac_recovery.due(Instant::now()) {
                if let Ok(mut redirect) = state.redirect.try_lock() {
                    if let Err(error) = redirect.recheck_capture() {
                        log_line(&state.logs, format!("Проверка перехвата macOS: {error}"));
                    }
                    mac_recovery.acknowledged();
                }
            }
            let snapshot = state.control.snapshot();
            let mut failure = None;
            let mut cause = None;
            let mut healthy_generation = None;
            #[cfg(windows)]
            let mut route_retry = false;
            #[cfg(not(windows))]
            let route_retry = false;
            let retired = {
                let mut slot = state.runtime.lock().unwrap();
                #[cfg(windows)]
                {
                    if snapshot.plan.is_some() {
                        let runtime = slot.as_ref().filter(|runtime| runtime.generation == snapshot.generation);
                        let (report, retry) = recovery_monitor.update(
                            snapshot.generation,
                            snapshot.phase,
                            runtime,
                            snapshot.plan.as_ref().is_some_and(|p| p.settings.auto_reconnect),
                        );
                        route_retry = retry;
                        *state.recovery.lock().unwrap() = report.map(|r| (snapshot.generation, r));
                    } else {
                        *state.recovery.lock().unwrap() = None;
                    }
                }
                if let Some(runtime) = slot.as_mut() {
                    if snapshot.plan.is_none() || runtime.generation != snapshot.generation {
                        slot.take()
                    } else {
                        let path_error = if snapshot.plan.as_ref().is_some_and(|p| p.settings.backup_server_id.is_some()) {
                            let mut f=state.failover.lock().unwrap(); let now=f.now();f.policy.healthy(now);drop(f);
                            if Instant::now() >= runtime.next_probe { let _=runtime.check_connection();runtime.next_probe=Instant::now()+Duration::from_secs(30); }
                            match runtime.checks.route_result(&mut runtime.probe_cursor, true) {
                                Some(Ok(()))=>{runtime.probe_failures=0;None},
                                Some(Err(e))=>{runtime.probe_failures+=1;(runtime.probe_failures>=2).then_some(e)}, _=>None,
                            }
                        } else {None};
                        let outcome = if let Some(error) = path_error {
                            cause = Some(error.code);
                            Some(error.message)
                        } else {
                            runtime.handle.try_wait_typed().map(|error| {
                                cause = Some(error.code);
                                error.message
                            })
                        };
                        match outcome {
                            None if route_retry => slot.take(),
                            None => {
                                healthy_generation = Some(runtime.generation);
                                #[cfg(any(target_os = "macos", windows))]
                                runtime.check_priority_udp(&state.logs);
                                if last_sample.elapsed() >= Duration::from_secs(1) {
                                    update_traffic(&state, runtime);
                                    last_sample = Instant::now();
                                }
                                #[cfg(windows)]
                                let refresh = Instant::now() >= status_due;
                                #[cfg(not(windows))]
                                let refresh = true;
                                if let Some(plan) = snapshot.plan.as_ref().filter(|_| refresh) {
                                    *state.cached_status.lock().unwrap() =
                                        build_status("running", Some(runtime), plan, &state);
                                    #[cfg(windows)]
                                    { status_due = Instant::now() + Duration::from_secs(1); }
                                }
                                None
                            }
                            Some(error) => {
                                // Terminal errors always take precedence over a route change.
                                #[cfg(windows)]
                                { route_retry = false; }
                                failure = Some(error);
                                slot.take()
                            }
                        }
                    }
                } else {
                    None
                }
            };
            if let Some(generation) = healthy_generation {
                state.control.healthy(generation, Instant::now());
            }
            #[cfg(target_os = "macos")]
            let retiring = retired.is_some();
            if let Some(runtime) = retired {
                #[cfg(target_os = "macos")]
                retry_capture.retired(runtime.generation);
                if route_retry {
                    // Retry the same plan once, without counting a local route change
                    // against the server or releasing the interception rules.
                    let reason = "Нет ответа SSH после смены маршрута. Переподключаемся.";
                    log_line(&state.logs, reason);
                    state.control.failed(runtime.generation, reason.into(), Some(Duration::ZERO), Instant::now());
                } else if let Some(error) = failure {
                    let retryable = cause.filter(|code| !matches!(code, secret_tunnel_core::session_api::ErrorCode::DnsFailed | secret_tunnel_core::session_api::ErrorCode::RecoveryFailed))
                        .map_or_else(|| secret_tunnel_session_control::retryable(&error), |code| code.retryable());
                    let retry = snapshot.plan.as_ref()
                        .filter(|plan| (plan.settings.auto_reconnect || plan.settings.backup_server_id.is_some()) && retryable)
                        .map(|plan| Duration::from_secs(plan.settings.reconnect_delay_seconds.max(1).into()));
                    log_line(&state.logs, format!("Tunnel failed: {error}"));
                    let chain_timeout = cause == Some(secret_tunnel_core::session_api::ErrorCode::TransportHeartbeatTimeout)
                        && runtime.handle.ssh_security().hops.len() > 1;
                    record_route_failure(&state, runtime.generation, &error, retryable, chain_timeout);
                    state.control.failed_with_code(runtime.generation, error, cause, retry, Instant::now());
                }
                record_session(&state, &runtime, runtime.traffic_channels(), now_epoch());
                runtime.stop(&state.logs);
                finish_session(&state);
                // Keep the installed proxy rules while changing SSH. Removing them
                // here would send the selected processes directly during backoff.
                if !route_retry && snapshot.plan.as_ref().is_none_or(|p| p.settings.backup_server_id.is_none()) {
                    #[cfg(windows)]
                    match state.redirect.lock() {
                        Ok(mut redirect) => redirect.stop_if_unprotected(),
                        Err(error) => log_line(&state.logs, format!("Не удалось обновить перехват: {error}")),
                    }
                    #[cfg(not(any(windows,target_os="macos")))]
                    if let Err(error) = stop_application_redirect(&state) { log_line(&state.logs, error); }
                }
            }
            #[cfg(target_os = "macos")]
            {
                let (generation, phase) = if retiring {
                    let current = state.control.snapshot();
                    (current.generation, current.phase)
                } else {
                    (snapshot.generation, snapshot.phase)
                };
                if retry_capture.should_release(generation, phase) {
                    if let Err(error) = state.redirect.lock().map_err(|e| e.to_string())
                        .and_then(|mut r| r.stop_if_unprotected()) {
                        log_line(&state.logs, error);
                    }
                }
            }
            if let Some(attempt) = state.control.attempt(Instant::now()) {
                let plan = failover_plan(&attempt.plan.unwrap(), &state);
                let generation = attempt.generation;
                *state.cached_status.lock().unwrap() =
                    build_status("starting", None, &plan, &state);
                let result = (|| {
                    let server = selected_server(&plan).map_err(|e|secret_tunnel_core::session_api::ApiError::new(secret_tunnel_core::session_api::ErrorCode::InvalidEndpoint,e))?;
                    let proxy = selected_proxy(&plan).map_err(|e|secret_tunnel_core::session_api::ApiError::new(secret_tunnel_core::session_api::ErrorCode::InvalidEndpoint,e))?;
                    start_embedded_ssh_tunnel(&state, plan.clone(), server, proxy, generation)
                })();
                match result {
                    Ok(runtime) => {
                        let path = if plan.settings.backup_server_id.is_some() {
                            runtime.proxy.host.parse::<std::net::IpAddr>().map_err(|e: std::net::AddrParseError| secret_tunnel_core::session_api::ApiError::new(secret_tunnel_core::session_api::ErrorCode::InvalidEndpoint,e.to_string())).and_then(|ip|
                                connection_checks::verify_route_typed((ip, runtime.proxy.port).into(), true, runtime.dns_policy()))
                        } else { Ok(()) };
                        if let Err(error) = path {
                            runtime.stop(&state.logs);
                            route_failed(&state, generation, &error.message);
                            state.control.failed_with_code(generation, error.message, Some(error.code), Some(Duration::from_secs(plan.settings.reconnect_delay_seconds.into())), Instant::now());
                            continue;
                        }
                        if plan.settings.verify_proxy_on_start && state.control.current(generation) {
                            if let Err(error) = runtime.check_connection() {
                                log_line(&state.logs, format!("Проверка соединения: {error}"));
                            }
                        }
                        let mut runtime = Some(runtime);
                        #[cfg(target_os="macos")]
                        let guard_ports=runtime.as_ref().map(|r| (r.proxy.host.clone(),r.proxy.port,r.app_ports.clone())).unwrap();
                        if !state.control.publish(generation, || {
                            *state.runtime.lock().unwrap() = runtime.take();
                        }) {
                            runtime.unwrap().stop(&state.logs);
                        } else {
                            #[cfg(windows)]
                            {
                                status_due = Instant::now();
                                state.worker_wake.notify();
                            }
                            #[cfg(target_os="macos")]
                            if let Err(error)=state.redirect.lock().map_err(|e|e.to_string())
                                .and_then(|mut r|r.refresh_transport(&guard_ports.0,guard_ports.1,guard_ports.2)) {
                                log_line(&state.logs,format!("Не удалось обновить сохранённый перехват macOS: {error}"));
                            }
                            log_line(
                                &state.logs,
                                "Tunnel ready; interception can be enabled explicitly",
                            );
                        }
                    }
                    Err(error) => {
                        let retry = if (plan.settings.auto_reconnect || plan.settings.backup_server_id.is_some())
                            && error.code.retryable()
                        {
                            Some(Duration::from_secs(
                                plan.settings.reconnect_delay_seconds.max(1).into(),
                            ))
                        } else {
                            None
                        };
                        log_line(&state.logs, format!("Tunnel startup: {error}"));
                        route_failed_cause(&state,generation,&error.message,error.code.retryable());
                        state
                            .control
                            .failed_with_code(generation, error.message, Some(error.code), retry, Instant::now());
                    }
                }
            }
            let current = state.control.snapshot();
            if current.plan.is_none() {
                state.control.stopped();
            }
            #[cfg(windows)]
            if current.plan.is_none() && snapshot.plan.is_none() {
                let _ = session_wake.recv();
            } else {
                let _ = session_wake.recv_timeout(Duration::from_millis(100));
            }
            #[cfg(not(windows))]
            thread::sleep(Duration::from_millis(100));
        }
    });
}

fn start_embedded_ssh_tunnel(
    state: &AppState,
    config: AppConfig,
    server: ServerProfile,
    proxy: ProxyProfile,
    generation: u64,
) -> Result<TunnelRuntime, secret_tunnel_core::session_api::ApiError> {
    if tcp_connects(&proxy.host, proxy.port, Duration::from_millis(200)) {
        return Err(secret_tunnel_core::session_api::ApiError::new(secret_tunnel_core::session_api::ErrorCode::Busy,format!(
            "Local proxy {}:{} is already occupied",
            proxy.host, proxy.port
        )));
    }

    if let Ok(mut traffic) = state.traffic.lock() {
        traffic.clear();
    }

    log_line(
        &state.logs,
        format!(
            "Starting '{}' with Embedded Rust SSH listener -> {}:{} ({})",
            server.name, proxy.host, proxy.port, proxy.name
        ),
    );

    // Per-application traffic counts from zero for each tunnel session.
    embedded_ssh::app_usage::reset();
    #[allow(unused_mut)]
    let mut options = embedded_route(&config, &server).map_err(|e|secret_tunnel_core::session_api::ApiError::new(secret_tunnel_core::session_api::ErrorCode::InvalidEndpoint,e))?;
    let observation_route = options.jumps.iter().map(|j|j.server.name.clone()).chain(std::iter::once(server.name.clone())).collect();
    options.observations = Some(state.observations.begin_session(observation_route, false));
    #[cfg(any(target_os = "macos", windows))]
    let (priority_router, app_rules) = {
        #[allow(unused_mut)]
        let mut rules = app_routes(&config.settings);
        #[allow(unused_mut)]
        let mut ports = state.failover.lock().unwrap().app_ports.clone();
        #[cfg(all(target_os = "macos", feature = "macos-discord-udp-test"))]
        if let Ok(value) = std::env::var("ST_MACOS_DISCORD_UDP_PORT") {
            ports = vec![value.parse::<u16>().ok().filter(|port| *port >= 1024 && *port != proxy.port)
                .ok_or("Укажите отдельный тестовый порт UDP Discord от 1024 до 65535")?];
            rules = vec![AppUdpRoute { patterns: config.settings.redirect_processes.iter()
                .filter(|id|macos_redirect::is_discord_process(id)).cloned().collect(), game:false }];
        }
        let games:Vec<_> = rules.iter().map(|r|r.game).collect();
        let router = (!games.is_empty()).then(|| embedded_ssh::PriorityUdpRouter::new(&games, &ports)).transpose()?;
        options.priority_udp = router.clone();
        (router, rules)
    };
    options.ssh_tuning.tcp_interactive_bytes = None;
    let cancelled = || !state.control.current(generation) || state.closing.load(Ordering::SeqCst);
    let handle = embedded_ssh::start_typed_cancellable(
        embedded_server(&server),
        embedded_ssh::EmbeddedProxy {
            host: proxy.host.clone(),
            port: proxy.port,
        },
        Arc::clone(&state.logs),
        options.clone(),
        &cancelled,
    )?;
    #[cfg(any(target_os = "macos", windows))]
    let priority_udp = priority_router.map(|router|router.start(&embedded_server(&server),state.logs.clone(),&options,&cancelled));
    #[cfg(any(target_os = "macos", windows))]
    let app_ports = {
        let ports = priority_udp.as_ref().map(|g|g.ports.clone()).unwrap_or_default();
        let mut f = state.failover.lock().unwrap();
        if f.generation == generation { f.app_ports = ports.clone(); }
        drop(f);
        ports.into_iter().zip(app_rules.into_iter().map(|r|r.patterns)).collect::<Vec<_>>()
    };

    Ok(TunnelRuntime {
        generation,
        handle,
        server,
        proxy,
        started_at: now_epoch(),
        last_error: String::new(),
        last_traffic: None,
        checks: Default::default(), probe_cursor: 0, probe_failures: 0, next_probe: Instant::now()+Duration::from_secs(30),
        #[cfg(any(target_os = "macos", windows))]
        priority_udp,
        #[cfg(any(target_os = "macos", windows))]
        priority_udp_error: None,
        #[cfg(any(target_os = "macos", windows))]
        app_ports,
    })
}

#[tauri::command(async)]
fn stop_tunnel(state: State<'_, AppState>) -> Result<String, String> {
    request_tunnel_stop(&state);
    Ok("Tunnel stop requested".into())
}

fn request_tunnel_stop(state: &AppState) {
    // Disconnect controls SSH only. Keep the DNS filter and its redirector so
    // reconnect can use the same SOCKS endpoint without a direct-DNS interval.
    // Only the explicit interception/DNS controls release that protection.
    state.observations.end_session();
    state.control.cancel();
    #[cfg(windows)]
    state.worker_wake.notify();
}

#[tauri::command(async)]
fn restart_tunnel(state: State<'_, AppState>) -> Result<String, String> {
    state.control.cancel();
    #[cfg(windows)]
    state.worker_wake.notify();
    start_tunnel(state)
}

#[tauri::command]
fn tunnel_status(state: State<'_, AppState>) -> Result<TunnelStatus, String> {
    let snapshot = state.control.snapshot();
    let mut status = state
        .cached_status
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    status.state = snapshot.phase.label().into();
    status.state_emoji = status_emoji(&status.state);
    {
        use secret_tunnel_core::session_api::{Phase as CorePhase, Snapshot};
        let runtime = state.runtime.lock().map_err(|e| e.to_string())?;
        let live = runtime.as_ref().filter(|r| snapshot.phase == Phase::Running && r.generation == snapshot.generation);
        status.checks = live.map(|r| r.checks.snapshot()).unwrap_or_default();
        let phase = match snapshot.phase {
            Phase::Running if live.is_some() => CorePhase::Connected,
            Phase::Running | Phase::Starting => CorePhase::Connecting,
            Phase::Reconnecting => CorePhase::Reconnecting,
            Phase::Stopping => CorePhase::Stopping,
            Phase::Stopped => CorePhase::Stopped,
            Phase::Failed => CorePhase::Failed,
        };
        let sample = Snapshot {
            phase, generation: snapshot.generation, error: snapshot.error_code,
            rx: status.rx_total, tx: status.tx_total,
            probes: status.checks.probes(),
            active_dns: live.map(TunnelRuntime::dns_policy),
            ..Default::default()
        };
        status.diagnostics = Some(secret_tunnel_core::diagnostics::project(&sample,None));
    }
    #[cfg(windows)]
    {
        status.recovery = state.recovery.lock().map_err(|e| e.to_string())?
            .filter(|(generation, _)| snapshot.plan.is_some() && *generation == snapshot.generation)
            .map(|(_, report)| report);
    }
    {
        let f=state.failover.lock().unwrap();
        if f.generation==snapshot.generation {
            let target=snapshot.plan.as_ref().and_then(|p| {
                let id=if f.policy.backup {p.settings.backup_server_id.as_deref().unwrap_or(&p.selected_server_id)} else {&p.selected_server_id};
                p.servers.iter().find(|s|s.id==id).map(|s|s.name.clone())
            }).unwrap_or_else(||status.server_name.clone());
            status.failover=FailoverStatus {enabled:f.policy.enabled,backup:f.policy.backup,switches:f.policy.switches,retry_in_ms:snapshot.retry_in_ms,target_name:target};
        }
    }
    if snapshot.phase != Phase::Running {
        { status.transport_health = None; status.priority_udp_health = None; status.ssh_security = None; status.priority_udp_security = None; }
        status.pid = None;
        status.started_at = None;
        status.ip.clear();
        status.country_flag.clear();
        status.country_code.clear();
        status.country_name.clear();
    }
    if !snapshot.error.is_empty() {
        status.last_error = snapshot.error;
    }
    Ok(status)
}

#[tauri::command]
fn check_connection(state: State<'_, AppState>) -> Result<(), String> {
    let snapshot = state.control.snapshot();
    let runtime = state.runtime.lock().map_err(|e| e.to_string())?;
    let runtime = runtime.as_ref()
        .filter(|runtime| snapshot.phase == Phase::Running && runtime.generation == snapshot.generation)
        .ok_or("Сначала подключите SSH")?;
    runtime.check_connection()?;
    Ok(())
}

#[tauri::command]
fn traffic_history(state: State<'_, AppState>) -> Result<Vec<TrafficPoint>, String> {
    state
        .traffic
        .lock()
        .map(|items| items.clone())
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn connection_observations(state: State<'_, AppState>, action: String, reveal: Option<bool>) -> Result<connection_observations::Snapshot, String> {
    state.observations.configure(&action)?;
    Ok(state.observations.snapshot(reveal.unwrap_or(false)))
}

#[tauri::command]
fn get_logs(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state
        .logs
        .lock()
        .map(|items| items.clone())
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn clear_logs(state: State<'_, AppState>) -> Result<(), String> {
    state
        .logs
        .lock()
        .map(|mut items| items.clear())
        .map_err(|error| error.to_string())
}

#[tauri::command(async)]
fn redirect_status(state: State<'_, AppState>) -> Result<app_redirect::RedirectStatus, String> {
    let config = load_config()?;
    #[cfg(windows)]
    state.redirect.lock().map_err(|e|e.to_string())?.expect_guard(config.settings.windows_app_guard);
    let mut status = state.redirect.lock().map_err(|e| e.to_string())?.status();
    if status.system_dns_protected && state.control.snapshot().phase != Phase::Running {
        status.system_dns_blocking = true;
    }
    let executable = if config.settings.redirect_cli_path.trim().is_empty() {
        default_redirect_cli()
    } else {
        config.settings.redirect_cli_path
    };
    #[cfg(target_os = "macos")]
    {
        status.component_available = macos_redirect::component_available(Path::new(&executable));
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(windows)]
        { status.tun_available = crate::windows_tun::component().is_some(); }
        status.component_available = cfg!(windows)
            && Path::new(&executable).is_file()
            && Path::new(&executable)
                .parent()
                .map(|directory| {
                    [
                        "ProxyBridgeCore.dll",
                        "WinDivert.dll",
                        "WinDivert64.sys",
                        "source-revision.txt",
                    ]
                    .iter()
                    .all(|file| directory.join(file).is_file())
                })
                .unwrap_or(false);
    }
    Ok(status)
}

#[tauri::command]
fn discord_redirect_processes() -> Vec<String> {
    app_redirect::discord_processes()
}

#[tauri::command]
fn check_domain_rule(pattern: String, domain: String) -> Result<bool, String> {
    let regex = secret_tunnel_routing::compile(&pattern)?;
    if domain.trim().is_empty() {
        return Ok(false);
    }
    Ok(regex.is_match(&secret_tunnel_routing::normalize(&domain)?))
}

#[tauri::command(async)]
fn scan_installed_applications() -> Result<Vec<installed_apps::InstalledApp>, String> {
    application_catalog()
}

#[tauri::command(async)]
fn resolve_application_paths(paths: Vec<String>) -> Result<Vec<InstalledApp>, String> {
    if paths.len() > 64 {
        return Err("Выберите не более 64 приложений за один раз".into());
    }
    #[cfg(target_os = "macos")]
    return paths
        .iter()
        .map(|path| macos_apps::describe(Path::new(path)))
        .collect();
    #[cfg(not(target_os = "macos"))]
    Err("Чтение .app доступно только на macOS".into())
}

/// The running tunnel's local proxy, for reaching GitHub when it is blocked directly.
fn tunnel_proxy(state: &State<'_, AppState>) -> Option<(String, u16)> {
    let mut runtime = state.runtime.lock().ok()?;
    let runtime = runtime.as_mut()?;
    if runtime.handle.try_wait().is_some() {
        return None;
    }
    Some((runtime.proxy.host.clone(), runtime.proxy.port))
}

#[tauri::command(async)]
fn check_update(state: State<'_, AppState>) -> Result<updater::Release, String> {
    ensure_app_update_allowed()?;
    let proxy = tunnel_proxy(&state);
    let release = updater::latest(proxy.as_ref().map(|(h, p)| (h.as_str(), *p)))?;
    if release.newer {
        log_line(&state.logs, format!("Доступна версия {} (установлена {})", release.version, release.current));
    }
    Ok(release)
}

#[tauri::command(async)]
fn start_update_download(version: String, state: State<'_, AppState>) -> Result<(), String> {
    ensure_app_update_allowed()?;
    let proxy = tunnel_proxy(&state);
    let release = updater::release_for(&version, proxy.as_ref().map(|(h, p)| (h.as_str(), *p)))?;
    if !release.newer {
        return Err(format!("Для установленной версии {} требуется более новый релиз", release.current));
    }
    if !release.installable {
        return Err(format!("Установите обновление вручную со страницы {}", release.page));
    }
    log_line(&state.logs, format!("Скачиваем обновление {}…", release.version));
    updater::start_download(release, proxy)
}

#[tauri::command]
fn update_status() -> updater::Download {
    updater::status()
}

/// Installs the downloaded update: a helper waits for the app to quit,
/// replaces it and starts the new version.
#[tauri::command(async)]
fn install_update(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    ensure_app_update_allowed()?;
    #[cfg(windows)]
    secret_tunnel_windows_guard::prepare_app_update()?;
    updater::install()?;
    log_line(&state.logs, "Устанавливаем обновление и перезапускаем приложение");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        app.exit(0);
    });
    Ok(())
}

fn server_by_id(config: &AppConfig, id: &str) -> Result<ServerProfile, String> {
    config.servers.iter().find(|server| server.id == id).cloned().ok_or_else(|| "Сервер не найден".to_string())
}

#[tauri::command]
fn terminal_viewer_url()->&'static str {
    if cfg!(windows){"http://terminal.localhost/index.html"}else{"terminal://localhost/index.html"}
}
/// The host resolves saved credentials only for Open; renderer commands carry a capability only.
#[tauri::command]
async fn terminal_api(server_id:Option<String>,request:String)->String {
    secret_tunnel_core::terminal::dispatch(&request,|id,size|{
        use secret_tunnel_core::session_api::{ApiError,ErrorCode};
        {
            let config=load_config().map_err(|error|ApiError::new(ErrorCode::InvalidEndpoint,error))?;
            let server=server_by_id(&config,server_id.as_deref().ok_or(ErrorCode::InvalidEndpoint)?).map_err(ApiError::endpoint)?;
            let options=embedded_route(&config,&server).map_err(ApiError::endpoint)?;
            ssh_terminal::start_desktop_typed(id,embedded_server(&server),options,size)
        }
    })
}
/// A separate PTY connection using the explicitly selected saved SSH route.
#[tauri::command]
async fn terminal_open(server_id:String,id:String,size:serde_json::Value)->Result<serde_json::Value,String>{
    {
        let config=load_config()?;let server=server_by_id(&config,&server_id)?;
        let size=serde_json::from_value(size).map_err(|_|"Размер терминала вне допустимого диапазона.")?;
        let frame=ssh_terminal::start_desktop(id,embedded_server(&server),embedded_route(&config,&server)?,size)?;
        return serde_json::to_value(frame).map_err(|_|"Не удалось запустить терминал.".into());
    }
}
#[tauri::command]
fn terminal_io(request:serde_json::Value)->Result<serde_json::Value,String>{
    {
        let request=serde_json::from_value(request).map_err(|_|"Некорректный запрос терминала.")?;
        return serde_json::to_value(ssh_terminal::action(request)?).map_err(|_|"Не удалось прочитать терминал.".into());
    }
}

/// A separate read-only snapshot of the explicitly selected saved SSH route.
#[tauri::command]
async fn server_health(server_id: String, include_updates: Option<bool>, request_id: Option<String>) -> Result<serde_json::Value, String> {
    {
        let config = load_config()?;
        let server = server_by_id(&config, &server_id)?;
        let target = embedded_server(&server);
        let options = embedded_route(&config, &server)?;
        let updates = include_updates.unwrap_or(false);
        let snapshot = match request_id {
            Some(id) => secret_tunnel_core::server_api::inspect(id, target, options, updates,
                embedded_ssh::HostTrust::DesktopKnownHosts).await.map_err(|e|e.message)?,
            None => server_monitor::inspect_desktop(target, options, updates).await?,
        };
        return serde_json::to_value(snapshot).map_err(|_| "Не удалось прочитать состояние сервера.".into());
    }
}

#[tauri::command]
fn cancel_server_health(request_id:String)->bool {
    secret_tunnel_core::server_api::cancel(&request_id).unwrap_or(false)
}

/// The agent version on a server, read over SSH.
#[tauri::command]
async fn agent_version(server_id: String, state: State<'_, AppState>) -> Result<String, String> {
    {
        let config = load_config()?;
        let server = server_by_id(&config, &server_id)?;
        let (report, _) = agent_update::execute(embedded_server(&server), embedded_route(&config, &server)?,
            embedded_ssh::HostTrust::DesktopKnownHosts, None, |_|{}).await.map_err(|e|e.message)?;
        let version = report.installed.unwrap_or_default();
        log_line(&state.logs, format!("Агент на «{}»: {}", server.name, version));
        return Ok(version);
    }
}

/// Installs the desktop release's matching agent on a server: downloaded and checked
/// here, sent over SSH, installed by its own script with self-test and backup.
#[tauri::command]
async fn update_agent(server_id: String, state: State<'_, AppState>) -> Result<String, String> {
    {
        let config = load_config()?;
        let server = server_by_id(&config, &server_id)?;
        let route = embedded_route(&config, &server)?;
        let proxy = tunnel_proxy(&state);
        let logs = Arc::clone(&state.logs);
        let server_name = server.name.clone();
        let (version, archive) = tauri::async_runtime::spawn_blocking(move || {
            let proxy = proxy.as_ref().map(|(h, p)| (h.as_str(), *p));
            let release = updater::release_for(env!("CARGO_PKG_VERSION"), proxy)?;
            let asset = release.agent.as_ref().ok_or("В релизе нет агента для Linux x86_64")?;
            log_line(&logs, format!("Скачиваем агент {} для «{server_name}»…", release.version));
            let file = updater::fetch_verified(&release, asset, proxy, |_| {})?;
            let archive = file.read()?;
            Ok::<_, String>((release.version, archive))
        }).await.map_err(|e| e.to_string())??;
        log_line(&state.logs, format!("Подпись и контрольная сумма проверены. Устанавливаем агент на «{}»…", server.name));
        let (report, _stdout) = agent_update::execute(embedded_server(&server), route,
            embedded_ssh::HostTrust::DesktopKnownHosts, Some((&version,archive)), |_|{}).await.map_err(|e|e.message)?;
        let installed = report.installed.ok_or("Сервер не подтвердил версию установленного агента.")?;
        log_line(&state.logs, format!("Агент {installed} установлен на «{}». Новые подключения используют его", server.name));
        #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
        log_line(&state.logs, desktop_files::setup::installation_notice(&_stdout).to_owned());
        return Ok(installed);
    }
}

/// Opens a web link from the help or «О программе» in the default browser.
/// Only https links: the help comes from the network.
#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    let valid = url.starts_with("https://") && url.len() < 2048 && !url.chars().any(|c| c.is_whitespace() || c == '"' || c.is_control());
    if !valid {
        return Err("Открываются только ссылки https".into());
    }
    #[cfg(windows)]
    let mut command = std::process::Command::new("explorer.exe");
    #[cfg(not(windows))]
    let mut command = background_command("open");
    command.arg(&url).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// An existing program or bundle the picker shows; anything else is refused.
fn picked_path(path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    if !path.is_absolute() || !path.exists() {
        return Err("Файл программы не найден — возможно, её удалили или переместили".into());
    }
    Ok(path)
}

/// «Показать в проводнике» / «Показать в Finder» from the picker's menu.
#[tauri::command(async)]
fn reveal_path(path: String) -> Result<(), String> {
    let path = picked_path(&path)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer wants the path glued to /select, in its own quotes.
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        background_command("open").arg("-R").arg(&path).spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Недоступно на этой системе".into())
}

/// «Запустить» from the picker's menu. On Windows the program starts through
/// Explorer, so it runs as the user, not with this app's administrator rights.
#[tauri::command(async)]
fn launch_application(path: String) -> Result<(), String> {
    let path = picked_path(&path)?;
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe").arg(&path).spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        background_command("open").arg(&path).spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Недоступно на этой системе".into())
}

/// PNG data URLs of application icons by path, for the application picker.
#[tauri::command(async)]
fn application_icons(paths: Vec<String>) -> Result<std::collections::HashMap<String, String>, String> {
    if paths.len() > 400 {
        return Err("Слишком много приложений за один запрос".into());
    }
    #[cfg(target_os = "macos")]
    return Ok(macos_apps::icons(&paths));
    #[cfg(windows)]
    return Ok(windows_icons::icons(&paths));
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = paths;
        Ok(Default::default())
    }
}

fn stop_application_redirect(state: &AppState) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return state.redirect.lock().map_err(|e| e.to_string())?.stop();
    #[cfg(not(target_os = "macos"))]
    {
        state.redirect.lock().map_err(|e| e.to_string())?.stop_checked()
    }
}

/// Programs the selected applications started that were given a rule while running.
#[tauri::command]
fn redirect_followed(state: State<'_, AppState>) -> Result<Vec<serde_json::Value>, String> {
    #[cfg(target_os = "macos")]
    {
        let followed = state.redirect.lock().map_err(|e| e.to_string())?.followed();
        return Ok(followed.into_iter().filter_map(|f| serde_json::to_value(f).ok()).collect());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = state;
        Ok(Vec::new())
    }
}

/// Programs of the selected applications that went around the tunnel.
#[tauri::command]
fn redirect_leaks(state: State<'_, AppState>) -> Result<Vec<serde_json::Value>, String> {
    #[cfg(target_os = "macos")]
    {
        let leaks = state.redirect.lock().map_err(|e| e.to_string())?.leaks();
        return Ok(leaks.into_iter().filter_map(|leak| serde_json::to_value(leak).ok()).collect());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = state;
        Ok(Vec::new())
    }
}

#[cfg(target_os = "macos")]
fn follow_macos_apps(app: tauri::AppHandle, generation: u64) {
    let state = app.state::<AppState>();
    let Ok(wake) = state.redirect.lock().map(|r| r.waker()) else { return };
    loop {
        // Look every second, or right away when a connection went
        // direct: the program that made it is usually still running.
        let event = {
            let (flag, signal) = &*wake;
            let Ok(guard) = flag.lock() else { break };
            let Ok((mut guard, _)) = signal.wait_timeout_while(guard, std::time::Duration::from_secs(1), |woken| !*woken) else { break };
            std::mem::take(&mut *guard)
        };
        let Ok(mut redirect) = state.redirect.lock() else { break };
        if redirect.follow(generation, event).is_none() {
            break;
        }
        drop(redirect);
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[tauri::command(async)]
fn start_redirect(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let config = load_config()?;
    #[cfg(windows)]
    if config.settings.windows_route_mode == WindowsRouteMode::Tun {
        {
            if config.settings.windows_system_dns || config.settings.windows_app_guard {
                return Err("Для TUN сначала выключите перехват WinDivert и его защиту DNS".into());
            }
            let plan = state.control.snapshot().plan.ok_or("Сначала запустите SSH-туннель")?;
            if plan.settings.backup_server_id.is_some() {
                return Err("Для TUN выключите резервный маршрут и переподключите SSH".into());
            }
            let exit = selected_server(&plan)?;
            let jumps = server_jumps(&plan, &exit)?;
            let first = jumps.first().copied().unwrap_or(&exit);
            let first_ip = first.host.parse::<std::net::IpAddr>()
                .map_err(|_| "Для TUN укажите IP-адрес первого узла SSH и переподключитесь")?;
            let dns = std::net::IpAddr::V4(config.settings.dns.resolver);
            let (proxy, peer) = {
                let slot = state.runtime.lock().map_err(|error| error.to_string())?;
                let runtime = slot.as_ref().ok_or("Сначала запустите SSH-туннель")?;
                validate_interception_dns(&config.settings.dns, Some(runtime))?;
                let handle = &runtime.handle;
                let peer = handle.first_peer().ok_or("Первый узел SSH ещё недоступен")?;
                if peer.ip() != first_ip || peer.port() != first.port {
                    return Err("Проверьте первый узел SSH и адрес DNS для TUN".into());
                }
                let proxy = std::net::SocketAddr::new(runtime.proxy.host.parse::<std::net::IpAddr>()
                    .map_err(|error| error.to_string())?, runtime.proxy.port);
                (proxy, peer)
            };
            state.redirect.lock().map_err(|error| error.to_string())?
                .start_tun(proxy, peer, dns)?;
            log_line(&state.logs, "Виртуальный адаптер TUN включён");
            return Ok("TUN включён".into());
        }
    }
    let proxy = {
        let mut runtime = state.runtime.lock().map_err(|e| e.to_string())?;
        let runtime = runtime.as_mut().ok_or("Сначала запустите SSH-туннель")?;
        #[cfg(windows)]
        validate_interception_dns(&config.settings.dns, Some(runtime))?;
        if let Some(error) = runtime.handle.try_wait() {
            return Err(format!("SSH-туннель уже завершился: {error}"));
        }
        #[cfg(any(target_os = "macos", windows))]
        let routes = runtime.app_ports.clone();
        #[cfg(not(any(target_os = "macos", windows)))]
        let routes = Vec::<(u16,Vec<String>)>::new();
        (runtime.proxy.clone(), true, routes)
    };
    let (proxy, udp, _routes) = proxy;
    #[cfg(target_os = "macos")]
    {
        // Rules come from the applications as installed now, so programs
        // added by an update and bundled tools signed under their own
        // identifier (ChatGPT's `codex`) are intercepted too.
        let apps = macos_apps::selected(&config.settings.redirect_processes);
        let mut ids = config.settings.redirect_processes.clone();
        let mut seen: std::collections::HashSet<String> = ids.iter().map(|id| id.to_ascii_lowercase()).collect();
        for pattern in apps.iter().flat_map(|app| app.patterns.iter()) {
            if seen.insert(pattern.to_ascii_lowercase()) {
                ids.push(pattern.clone());
            }
        }
        let mut routes = _routes;
        for (_, patterns) in &mut routes {
            let helpers = apps.iter().filter(|app| patterns.iter().any(|id| app.patterns.iter().any(|p|p.eq_ignore_ascii_case(id))))
                .flat_map(|app|app.patterns.iter().cloned()).collect::<Vec<_>>();
            patterns.extend(helpers);
            patterns.sort();
            patterns.dedup();
        }
        let selection = macos_redirect::Selection {
            bundles: apps.iter().map(|app| (app.name.clone(), PathBuf::from(&app.executable))).collect(),
            covered: seen,
        };
        // Checks the rules and refuses domain rules, which macOS lacks.
        macos_redirect::profile_with_app_routes(
            &ids, &config.settings.domain_rules, &proxy.host, proxy.port, udp,
            &routes,
        )?;
        let executable = if config.settings.redirect_cli_path.trim().is_empty() {
            default_redirect_cli()
        } else {
            config.settings.redirect_cli_path.clone()
        };
        let rules = ids.len();
        let plan = macos_redirect::Plan {
            ids,
            host: proxy.host.clone(),
            port: proxy.port,
            udp,
            app_routes: routes,
            follow: config.settings.follow_child_processes,
            preserve_on_exit: config.settings.macos_app_guard,
            observations: Some(state.observations.clone()),
        };
        let generation = state.redirect.lock().map_err(|e| e.to_string())?.start(
            Path::new(&executable),
            plan,
            Arc::clone(&state.logs),
            selection,
        )?;
        log_line(
            &state.logs,
            format!("Запрошен запуск перехвата macOS: {} приложений, {} правил; ожидаем подтверждение расширения", apps.len(), rules),
        );
        std::thread::spawn(move || follow_macos_apps(app, generation));
        Ok("Запускаем расширение ProxyBridge. При первом запуске разрешите расширение и сетевую конфигурацию в настройках macOS".into())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = udp;
        let own_exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let own_exe = own_exe
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Не удалось определить имя клиента")?;
        if config.settings.windows_system_dns {
            let active_plan = state.control.snapshot().plan;
            validate_system_dns_bootstrap(active_plan.as_deref().unwrap_or(&config))?;
        }
        #[cfg(windows)]
        let processes = app_redirect::include_discord_updaters(
            &config.settings.redirect_processes,
            std::env::var_os("LOCALAPPDATA").as_deref().map(Path::new),
        );
        #[cfg(not(windows))]
        let processes = &config.settings.redirect_processes;
        let mut value = app_redirect::domain_profile_with_app_routes(
            &processes,
            &config.settings.domain_rules,
            &proxy.host,
            proxy.port,
            own_exe,
            &_routes,
        )?;
        value["SecretTunnelSystemDns"] = serde_json::json!(config.settings.windows_system_dns);
        #[cfg(windows)]
        if config.settings.windows_route_mode == WindowsRouteMode::AllApps {
            if !config.settings.windows_system_dns {
                return Err("Режим всех приложений требует системный DNS через SSH".into());
            }
            app_redirect::route_all_apps(&mut value)?;
        }
        #[cfg(windows)]
        if config.settings.follow_child_processes && !processes.is_empty()
            && (config.settings.windows_route_mode == WindowsRouteMode::Selected || value["ProxyConfigs"].as_array().is_some_and(|proxies| proxies.len() > 1)) {
            value["SecretTunnelFollowChildren"] = serde_json::Value::Bool(true);
        }
        #[cfg(windows)]
        if config.settings.windows_app_guard {
            if windows_dns_test_build() && !cfg!(feature="windows-guard-test") {
                return Err("Эта тестовая сборка не содержит изолированную службу защиты".into());
            }
            let builtin=default_redirect_cli();
            let component=Path::new(&builtin).canonicalize().map_err(|e|e.to_string())?;
            if !config.settings.redirect_cli_path.trim().is_empty() && Path::new(&config.settings.redirect_cli_path).canonicalize().map_err(|e|e.to_string())?!=component {
                return Err("Защита приложений использует только встроенный проверенный компонент".into());
            }
            let value=app_redirect::guard_profile(value)?;
            state.redirect.lock().map_err(|e|e.to_string())?.start_guard(&component,&value,WINDOWS_GUARD_MANIFEST)?;
            log_line(&state.logs,"Защита выбранных приложений включена; служба сохранит правила после выхода из программы");
            return Ok("Защита приложений включена".into());
        }
        let profile_path = app_config_dir("secret-tunnel")?.join("applications.pbprofile");
        let executable = if config.settings.redirect_cli_path.trim().is_empty() {
            default_redirect_cli()
        } else {
            config.settings.redirect_cli_path.clone()
        };
        state.redirect.lock().map_err(|e| e.to_string())?.start(
            Path::new(&executable),
            &profile_path,
            &value,
            Arc::clone(&state.logs),
            config.settings.hide_sensitive,
            Some(state.observations.clone()),
        )?;
        log_line(&state.logs, "Перехват выбранных приложений включён");
        Ok(
            "Перехват включён. Перезапустите выбранные программы, чтобы создать новые соединения"
                .into(),
        )
    }
}

#[tauri::command(async)]
fn restart_redirect(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    #[cfg(windows)]
    {
        let dns = load_config()?.settings.dns;
        validate_interception_dns(&dns, state.runtime.lock().map_err(|e| e.to_string())?.as_ref())?;
        state.redirect.lock().map_err(|e| e.to_string())?.stop_for_reload();
    }
    #[cfg(target_os="macos")]
    state.redirect.lock().map_err(|e|e.to_string())?.stop_for_reload()?;
    #[cfg(not(any(windows,target_os="macos")))]
    stop_application_redirect(&state)?;
    start_redirect(app, state)
}

#[cfg(windows)]
fn validate_interception_dns(dns: &dns_policy::DnsPolicy, runtime: Option<&TunnelRuntime>) -> Result<(), String> {
    if dns.tls.is_none() && dns.domains != dns_policy::DomainDns::Selected {
        return Ok(());
    }
    // The running session negotiated the capabilities for its immutable DNS policy.
    if runtime.is_some_and(|session| session.dns_policy() == *dns) {
        return Ok(());
    }
    Err("Сначала переподключите SSH с сохранёнными настройками DNS, затем включите перехват.".into())
}

#[tauri::command(async)]
fn stop_redirect(state: State<'_, AppState>) -> Result<String, String> {
    stop_application_redirect(&state)?;
    log_line(
        &state.logs,
        "Перехват приложений выключен; новые соединения идут напрямую",
    );
    Ok("Перехват выключен".into())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(all(debug_assertions, feature = "dbd-qa"))]
    if let Some(path) = std::env::var_os("ST_DBD_QA_CSV") {
        secret_tunnel_mux::dbd_qa::start(std::path::Path::new(&path)).expect("create fresh QA CSV");
    }
    #[cfg(feature = "qa-webdriver")]
    if let Err(error) = qa_webdriver::config_root() {
        eprintln!("Refusing to start non-isolated QA app: {error}");
        std::process::exit(2);
    }
    embedded_ssh::identity::set_saved_phrase_loader(key_store::load);
    let context = tauri::generate_context!();
    #[cfg(feature = "qa-webdriver")]
    let context = {
        // Also isolate manual cargo builds that omit the QA config overlay.
        let mut context = context;
        context.config_mut().identifier = "dev.secrettunnel.desktop.qa".into();
        context.config_mut().product_name = Some("Secret Tunnel QA".into());
        for window in &mut context.config_mut().app.windows {
            window.incognito = true;
            window.title = "Secret Tunnel QA".into();
        }
        context
    };
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = {
        use tauri_plugin_window_state::{Builder, StateFlags};
        // Closing to the tray must not make the next launch invisible.
        builder.plugin(Builder::default()
            .with_filter(|label| label == "main")
            .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
            .build())
    };
    #[cfg(feature = "qa-webdriver")]
    let builder = builder.plugin(tauri_plugin_wdio_webdriver::init());
    builder.register_uri_scheme_protocol("terminal",|context,request| {
            let path=request.uri().path().trim_start_matches('/');
            if !matches!(path,"index.html"|"terminal.js"|"terminal.css") {
                return tauri::http::Response::builder().status(404).body(Vec::new()).unwrap();
            }
            let asset=if path=="index.html" {
                Some(("text/html; charset=utf-8".to_owned(),terminal_viewer::html()))
            }else{
                context.app_handle().asset_resolver().get(format!("terminal/{path}"))
                    .map(|asset|(asset.mime_type,asset.bytes))
            };
            match asset {
                Some((mime,body))=>tauri::http::Response::builder()
                    .header("Content-Type",mime)
                    .header("Access-Control-Allow-Origin","*")
                    .header("Content-Security-Policy",terminal_viewer::policy())
                    .header("X-Content-Type-Options","nosniff").body(body).unwrap(),
                None=>tauri::http::Response::builder().status(404).body(Vec::new()).unwrap(),
            }
        })
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .setup(|app| {
            if let Ok(dir) = app_config_dir("secret-tunnel") {
                *app.state::<AppState>().sessions.lock().unwrap() = stats::SessionStore::load(dir.join("sessions.json"));
                *app.state::<AppState>().speed.lock().unwrap() = speedtest::SpeedTests::load(dir.join("speedtests.json"));
            }
            let initial = load_config().unwrap_or_else(|_| default_config());
            report_config_recovery(&app.state::<AppState>());
            *app.state::<AppState>().cached_status.lock().unwrap() =
                build_status("stopped", None, &initial, &app.state::<AppState>());
            #[cfg(all(target_os="macos", not(feature = "qa-webdriver")))]
            {
                let state=app.state::<AppState>();
                let executable=if initial.settings.redirect_cli_path.is_empty(){default_redirect_cli()}else{initial.settings.redirect_cli_path.clone()};
                let restored = state.redirect.lock().map_err(|e| e.to_string()).and_then(|mut r| {
                    let active = r.recover_guard(Path::new(&executable), state.logs.clone(), Some(state.observations.clone()))?;
                    Ok(if active && initial.settings.follow_child_processes {
                        r.restored_selection(&initial.settings.redirect_processes)
                    } else { None })
                });
                match restored {
                    Ok(Some((generation, ids))) => {
                        let handle = app.handle().clone();
                        std::thread::spawn(move || {
                            let bundles = macos_apps::selected(&ids).into_iter()
                                .map(|app| (app.name, PathBuf::from(app.executable))).collect();
                            let resumed = handle.state::<AppState>().redirect.lock()
                                .is_ok_and(|mut r| r.resume_following(generation, bundles));
                            if resumed { follow_macos_apps(handle, generation); }
                        });
                    }
                    Ok(None) => {}
                    Err(error) => log_line(&state.logs, format!("Восстановление защиты macOS: {error}")),
                }
            }
            start_session_workers(app.handle().clone());
            if let Err(error) = tray::create(app.handle()) {
                log_line(&app.state::<AppState>().logs, format!("Значок в трее недоступен: {error}"));
            }
            let should_start = load_config()
                .map(|config| config.settings.start_tunnel_on_launch)
                .unwrap_or(false);
            if should_start {
                let app_handle = app.handle().clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_secs(1));
                    let state = app_handle.state::<AppState>();
                    match start_tunnel(state) {
                        Ok(message) => log_line(&app_handle.state::<AppState>().logs, message),
                        Err(error) => log_line(
                            &app_handle.state::<AppState>().logs,
                            format!("Autostart failed: {error}"),
                        ),
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // The window hides; the tunnel keeps running in the tray.
                let to_tray = load_config().map(|config| config.settings.close_to_tray).unwrap_or(true);
                if to_tray && window.app_handle().tray_by_id("main").is_some() {
                    api.prevent_close();
                    let _ = window.hide();
                    return;
                }
                shutdown(&window.app_handle().state::<AppState>());
            }
        })
        .invoke_handler(tauri::generate_handler![
            setup_wizard::wizard_probe,
            desktop_files_available,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::share_status,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::setup::files_setup,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::setup::files_capacity,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::traffic::files_traffic,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::share::share_service,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::share::links::share_links,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::files_key,
            #[cfg(all(feature = "desktop-files", any(windows, target_os = "macos")))]
            desktop_files::ssh_drive::drive_bind_ssh,
            #[cfg(all(feature="desktop-files",any(windows,target_os="macos")))]
            desktop_files::batch::drive_batch,
            #[cfg(all(feature="desktop-files",any(windows,target_os="macos")))]
            desktop_files::batch::drive_batch_progress,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::files_key_backup,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::download_jobs,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::drive_page,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::drive_edit,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::upload::drive_upload,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::upload::drive_upload_state,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::upload::drive_pause,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::drive_save,
            #[cfg(all(feature = "desktop-files", any(target_os = "macos", windows)))]
            desktop_files::drive_remove,
            profile_transfer::device_access,
            profile_transfer::transfer_export,
            profile_transfer::transfer_preview,
            profile_transfer::transfer_import,
            profile_transfer::transfer_read_file,
            profile_transfer::transfer_write_file,
            setup_wizard::wizard_access,
            setup_wizard::wizard_finish,
            key_unlock::ssh_key_state,
            key_unlock::ssh_key_unlock,
            key_unlock::ssh_key_forget,
            key_unlock::ssh_key_remove_saved,
            get_config,
            hosting_request,
            redirect_status,
            discord_redirect_processes,
            check_domain_rule,
            scan_installed_applications,
            resolve_application_paths,
            application_icons,
            reveal_path,
            launch_application,
            open_external,
            check_update,
            start_update_download,
            update_status,
            install_update,
            agent_version,
            server_health,
            cancel_server_health,
            terminal_viewer_url,
            terminal_api,
            terminal_open,
            terminal_io,
            update_agent,
            session_history,
            clear_session_history,
            speedtest_start,
            speedtest_status,
            speedtest_cancel,
            speedtest_history,
            speedtest_clear,
            redirect_leaks,
            redirect_followed,
            start_redirect,
            restart_redirect,
            stop_redirect,
            save_server,
            delete_server,
            select_server,
            save_proxy,
            delete_proxy,
            select_proxy,
            save_settings,
            save_application_settings,
            tray::set_ui_language,
            default_settings,
            reset_config,
            test_server,
            check_dns_support,
            start_tunnel,
            stop_tunnel,
            restart_tunnel,
            tunnel_status,
            check_connection,
            traffic_history,
            get_logs,
            connection_observations,
            clear_logs
        ])
        .build(context)
        .expect("error while building Secret Tunnel application")
        .run(|app, event| {
            // Quitting from the menu or with Cmd+Q closes no window first.
            if matches!(event, tauri::RunEvent::Exit) {
                ssh_terminal::close_all();
                shutdown(&app.state::<AppState>());
            }
            // macOS: clicking the Dock icon brings a hidden window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { has_visible_windows: false, .. } = event {
                tray::show_window(app);
            }
        });
}

/// Stop interception and the tunnel and close the running session. Safe to
/// call more than once.
fn shutdown(state: &AppState) {
    state.closing.store(true, Ordering::SeqCst);
    state.control.cancel();
    #[cfg(windows)]
    state.worker_wake.notify();
    // A running speed test stops its curl transfers within a quarter second.
    if let Ok(speed) = state.speed.lock() {
        speed.cancel();
    }
    for _ in 0..12 {
        if !state.speed.lock().map(|speed| speed.status().running).unwrap_or(false) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if let Ok(mut redirect) = state.redirect.lock() {
        #[cfg(target_os = "macos")]
        if let Err(error) = redirect.preserve_for_exit() {
            log_line(&state.logs, error);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = redirect.stop();
    }
    let runtime = match state.runtime.lock() {
        Ok(mut runtime_guard) => runtime_guard.take(),
        Err(_) => None,
    };
    if let Some(runtime) = runtime {
        record_session(state, &runtime, runtime.traffic_channels(), now_epoch());
        runtime.stop(&state.logs);
    }
    finish_session(state);
}

#[cfg(test)]
mod recovery_storage_tests {
    #[test]
    fn application_patch_preserves_dns_and_rejects_unrelated_or_invalid_fields() {
        let current = super::AppSettings::default();
        let next = super::application_settings_patch(&current, serde_json::json!({"redirect_processes":["demo.exe"]})).unwrap();
        assert_eq!(next.redirect_processes, vec!["demo.exe"]);
        assert_eq!(serde_json::to_value(&next.dns).unwrap(), serde_json::to_value(&current.dns).unwrap());
        assert_eq!(next.reconnect_delay_seconds, current.reconnect_delay_seconds);
        assert!(super::application_settings_patch(&current, serde_json::json!({"dns":{}})).is_err());
        assert!(super::application_settings_patch(&current, serde_json::json!({"redirect_processes":true})).is_err());
    }

    #[test]
    fn discord_updaters_are_scoped_to_the_selected_installation() {
        use super::app_redirect::include_discord_updaters;

        let local = tempfile::tempdir().unwrap();
        let stable = local.path().join("Discord");
        let canary = local.path().join("DiscordCanary");
        for root in [&stable, &canary] {
            std::fs::create_dir(root).unwrap();
            std::fs::write(root.join("Update.exe"), []).unwrap();
        }
        let main = stable.join("app-1.0.900").join("Discord.exe");
        let updater = stable.join("Update.exe").to_string_lossy().into_owned();
        let manual = main.to_string_lossy().into_owned();
        assert_eq!(
            include_discord_updaters(&[manual.clone()], Some(local.path())),
            [manual, updater.clone()],
        );
        assert_eq!(
            include_discord_updaters(&["Discord.EXE".into(), updater.clone()], Some(local.path())),
            ["Discord.EXE".into(), updater],
        );
        let unrelated = r"C:\\Other\\Discord.exe".to_string();
        assert_eq!(
            include_discord_updaters(&[unrelated.clone()], Some(local.path())),
            [unrelated],
        );
        assert_eq!(
            include_discord_updaters(&["DiscordPTB.exe".into()], Some(local.path())),
            ["DiscordPTB.exe"],
        );
    }

    #[cfg(windows)]
    #[test]
    fn legacy_redirect_path_requires_a_compatible_bundled_replacement() {
        use super::{fs, migrate_legacy_redirect_cli};

        assert!(super::AppSettings::default().redirect_cli_path.is_empty());
        let root = tempfile::tempdir().unwrap();
        let config_dir = root.path().join("config");
        let legacy = config_dir.join("tools/proxybridge-domains/ProxyBridge_CLI.exe");
        let mut configured = legacy.to_string_lossy().into_owned();
        let bundle = root.path().join("install/tools/proxybridge");
        fs::create_dir_all(&bundle).unwrap();
        for file in [
            "ProxyBridge_CLI.exe",
            "ProxyBridgeCore.dll",
            "WinDivert.dll",
            "WinDivert64.sys",
        ] {
            fs::write(bundle.join(file), []).unwrap();
        }
        let cli = bundle.join("ProxyBridge_CLI.exe");
        let revision = bundle.join("source-revision.txt");
        let base = "cb897b017a88a142ec803c3af138b0ad75c2ae12\r\nSecret Tunnel patch: stdin stop + parent EOF cleanup.\r\n";
        fs::write(&revision, base).unwrap();

        migrate_legacy_redirect_cli(&mut configured, &config_dir, None);
        migrate_legacy_redirect_cli(&mut configured, &config_dir, Some(&cli));
        assert_eq!(configured, legacy.to_string_lossy());

        fs::write(
            &revision,
            format!("{base}{}\r\n", super::windows_dns_guard::COMPONENT_MARKER),
        )
        .unwrap();
        let mut custom = root
            .path()
            .join("custom/ProxyBridge_CLI.exe")
            .to_string_lossy()
            .into_owned();
        let original_custom = custom.clone();
        migrate_legacy_redirect_cli(&mut custom, &config_dir, Some(&cli));
        assert_eq!(custom, original_custom);

        migrate_legacy_redirect_cli(&mut configured, &config_dir, Some(&cli));
        assert!(configured.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_session_notifications_coalesce_and_survive_stop_before_wait() {
        let state = super::AppState::default();
        let session = super::WorkerWake::subscribe(&state.worker_wake.session);
        let telemetry = super::WorkerWake::subscribe(&state.worker_wake.telemetry);
        let plan = std::sync::Arc::new(super::default_config());
        assert!(state.control.request(plan.clone()));
        assert!(std::sync::Arc::ptr_eq(&plan, &state.control.snapshot().plan.unwrap()));
        state.worker_wake.notify();
        super::request_tunnel_stop(&state);
        for rx in [&session, &telemetry] {
            assert_eq!(rx.try_recv(), Ok(()));
            assert_eq!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
        }
        assert!(state.control.snapshot().plan.is_none());
        state.worker_wake.notify();
        assert_eq!(session.try_recv(), Ok(()));
        assert_eq!(telemetry.try_recv(), Ok(()));
    }

    #[test]
    fn manual_disconnect_cancels_ssh_without_releasing_dns_protection() {
        let state = super::AppState::default();
        #[cfg(windows)]
        let closed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        #[cfg(windows)]
        {
            *state.redirect.lock().unwrap() = super::app_redirect::RedirectState::with_test_dns_guard(closed.clone());
        }
        for _ in 0..3 {
            assert!(state.control.request(std::sync::Arc::new(super::default_config())));
            super::request_tunnel_stop(&state);
            assert!(state.control.snapshot().plan.is_none());
            assert_eq!(state.control.snapshot().phase, super::Phase::Stopping);
            #[cfg(windows)]
            {
                let mut redirect = state.redirect.lock().unwrap();
                // This is the runtime retirement path used after Stop.
                redirect.stop_if_unprotected();
                assert!(redirect.protects_system_dns());
                assert_eq!(closed.load(std::sync::atomic::Ordering::SeqCst), 0);
            }
            state.control.stopped();
        }
        #[cfg(windows)]
        {
            // Avoid querying or controlling any real service during this test.
            state.redirect.lock().unwrap().stop();
            assert_eq!(closed.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn windows_dns_test_config_isolation() {
        assert_eq!(super::config_app_name("another-app"), "another-app");
        if cfg!(feature = "qa-webdriver") {
            assert!(!super::AppSettings::default().check_updates);
            assert!(super::ensure_app_update_allowed().is_err());
        } else if super::windows_dns_test_build() {
            assert_eq!(super::config_app_name("secret-tunnel"), "secret-tunnel-windows-dns-test");
            assert!(!super::AppSettings::default().check_updates);
            assert!(super::ensure_app_update_allowed().is_err());
            assert!(super::config_path().unwrap().ends_with("secret-tunnel-windows-dns-test/config.json"));
        } else if super::privacy_test_build() {
            assert_eq!(super::config_app_name("secret-tunnel"), "secret-tunnel-privacy-test");
            assert!(!super::AppSettings::default().check_updates);
            assert!(super::ensure_app_update_allowed().is_err());
            assert!(super::config_path().unwrap().ends_with("secret-tunnel-privacy-test/config.json"));
        } else if super::macos_guard_test_build() {
            assert_eq!(super::config_app_name("secret-tunnel"), "secret-tunnel-macos-guard-test");
            assert!(!super::AppSettings::default().check_updates);
            assert!(super::ensure_app_update_allowed().is_err());
            assert!(super::config_path().unwrap().ends_with("secret-tunnel-macos-guard-test/config.json"));
        } else if super::files_test_build() {
            assert_eq!(super::config_app_name("secret-tunnel"), "secret-tunnel-files-test");
            assert!(!super::AppSettings::default().check_updates);
            assert!(super::ensure_app_update_allowed().is_err());
            assert!(super::config_path().unwrap().ends_with("secret-tunnel-files-test/config.json"));
        } else {
            assert_eq!(super::config_app_name("secret-tunnel"), "secret-tunnel");
            assert!(super::AppSettings::default().check_updates);
            assert!(super::ensure_app_update_allowed().is_ok());
        }
    }
    use super::*;

    #[test]
    fn old_settings_do_not_enable_global_dns_and_bootstrap_never_needs_local_dns() {
        let mut old = serde_json::to_value(AppSettings::default()).unwrap();
        old.as_object_mut().unwrap().remove("windows_system_dns");
        old.as_object_mut().unwrap().remove("windows_app_guard");
        old.as_object_mut().unwrap().remove("macos_app_guard");
        let old=serde_json::from_value::<AppSettings>(old).unwrap();
        assert!(!old.windows_system_dns && !old.windows_app_guard && !old.macos_app_guard);
        let mut config = default_config();
        assert!(validate_system_dns_bootstrap(&config).is_err());
        config.servers[0].host = "203.0.113.10".into();
        assert!(validate_system_dns_bootstrap(&config).is_ok());
        config.servers[0].port = 53;
        assert!(validate_system_dns_bootstrap(&config).is_err());
        config.servers[0].port = 2222;
        let mut exit = config.servers[0].clone();
        exit.id = "exit".into(); exit.host = "exit.example.test".into(); exit.jump_server_id = Some("example".into());
        config.servers.push(exit); config.selected_server_id = "exit".into();
        assert!(validate_system_dns_bootstrap(&config).is_ok());
        let mut backup = config.servers[0].clone(); backup.id = "backup".into(); backup.host = "backup.example.test".into();
        config.servers.push(backup); config.settings.backup_server_id = Some("backup".into());
        assert!(validate_system_dns_bootstrap(&config).is_err());
        config.servers.last_mut().unwrap().host = "2001:db8::1".into();
        assert!(validate_system_dns_bootstrap(&config).is_ok());
    }

    #[test]
    fn settings_without_dns_keep_the_old_resolver_and_custom_values_round_trip() {
        let mut old=serde_json::to_value(AppSettings::default()).unwrap();
        old.as_object_mut().unwrap().remove("dns");
        let loaded:AppSettings=serde_json::from_value(old).unwrap();
        assert_eq!(loaded.dns,dns_policy::DnsPolicy::default());
        let mut custom=loaded;custom.dns.resolver="10.20.30.53".parse().unwrap();
        let saved=serde_json::to_value(&custom).unwrap();
        assert_eq!(serde_json::from_value::<AppSettings>(saved).unwrap().dns,custom.dns);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn independent_routes_require_selected_apps_and_group_helpers() {
        let mut settings = AppSettings::default();
        settings.redirect_processes = vec!["Dorion.exe".into(),"helper".into(),"DeadByDaylight.exe".into(),"Steam.exe".into()];
        settings.app_udp_routes = vec![
            AppUdpRoute{patterns:vec!["dorion.exe".into(),"helper".into()],game:false},
            AppUdpRoute{patterns:vec!["DeadByDaylight.exe".into()],game:true},
            AppUdpRoute{patterns:vec!["removed.exe".into()],game:true},
        ];
        let routes = app_routes(&settings);
        assert_eq!(routes.len(),2);
        assert_eq!(routes[0].patterns.len(),2);
        assert!(routes[1].game);
        settings.redirect_processes.clear();
        assert!(app_routes(&settings).is_empty());
    }

    #[test]
    fn legacy_engine_is_normalized_without_changing_trust_or_routes() {
        let config = default_config();
        let original = serde_json::to_value(&config).unwrap();
        let mut old = original.clone();
        old["settings"]["ssh_engine"] = "system".into();
        let loaded: AppConfig = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(loaded).unwrap(), original);
        old["settings"].as_object_mut().unwrap().remove("ssh_engine");
        let loaded: AppConfig = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(loaded.settings.ssh_engine, "embedded");
        old["settings"]["ssh_engine"] = "invalid".into();
        assert!(serde_json::from_value::<AppConfig>(old).is_err());
    }
    #[test]
    fn corrupt_primary_restores_backup_and_does_not_overwrite_it_with_corruption() {
        let root = std::env::temp_dir().join(format!(
            "st-recovery-{}-{}",
            std::process::id(),
            now_epoch()
        ));
        let path = root.join("config.json");
        let mut config = AppConfig {
            selected_server_id: String::new(),
            selected_proxy_id: String::new(),
            servers: vec![],
            proxies: vec![],
            settings: AppSettings::default(),
        };
        write_config_at(&path, &config).unwrap();
        config.selected_server_id = "new-version".into();
        write_config_at(&path, &config).unwrap();
        for broken in ["{broken", "{}", "null", "{\"proxies\":[]}"] {
            fs::write(&path, broken).unwrap();
            let recovered = read_config_at(&path).unwrap();
            assert!(recovered.selected_server_id.is_empty());
            write_config_at(&path, &config).unwrap();
        }
        assert_eq!(
            read_config_at(&path).unwrap().selected_server_id,
            "new-version"
        );
        assert!(
            parse_config(&fs::read_to_string(path.with_extension("json.bak")).unwrap())
                .unwrap()
                .selected_server_id
                .is_empty()
        );
        fs::write(
            &path,
            r#"{"servers":[],"proxy":{"host":"127.0.0.1","port":1081}}"#,
        )
        .unwrap();
        write_config_at(&path, &config).unwrap();
        assert_eq!(
            parse_config(&fs::read_to_string(path.with_extension("json.bak")).unwrap())
                .unwrap()
                .proxies[0]
                .port,
            1081
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(feature="desktop-files")]
use secret_tunnel_core::drive_catalog;
#[cfg(feature="desktop-files")]
use secret_tunnel_core::drive_key_crypto;

#[cfg(feature="desktop-files")]
use secret_tunnel_core::drive as mobile_drive;

#[cfg(test)]
mod shared_core_boundary_tests {
    #[test]
    fn desktop_uses_the_library_engine_and_usage_registry() {
        use std::any::TypeId;
        assert_eq!(TypeId::of::<crate::embedded_ssh::EmbeddedOptions>(),
            TypeId::of::<secret_tunnel_core::embedded_ssh::EmbeddedOptions>());
        assert_eq!(TypeId::of::<crate::embedded_ssh::app_usage::Counter>(),
            TypeId::of::<secret_tunnel_core::embedded_ssh::app_usage::Counter>());
        assert!(std::ptr::fn_addr_eq(crate::embedded_ssh::recent_payload as fn(std::time::Duration)->bool,
            secret_tunnel_core::embedded_ssh::recent_payload as fn(std::time::Duration)->bool));
    }
}
