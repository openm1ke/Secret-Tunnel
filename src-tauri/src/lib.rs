#[cfg(all(feature = "qa-webdriver", not(debug_assertions)))]
compile_error!("qa-webdriver is debug-only and must never be enabled in a release");
#[cfg(any(test, feature = "qa-webdriver"))]
mod qa_webdriver;

use secret_tunnel_session_control::{PolicyController as Controller, Phase};
use secret_tunnel_core::desktop_recovery::DesktopRetry;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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

#[cfg(feature = "embedded-ssh")]
use secret_tunnel_core::embedded_ssh;
#[cfg(feature = "embedded-ssh")]
use secret_tunnel_core::server_monitor;
#[cfg(feature = "embedded-ssh")]
use secret_tunnel_core::ssh_terminal;
use secret_tunnel_core::connection_checks;
#[cfg(any(windows, test))]
mod startup_trace;
use secret_tunnel_core::dns_policy;
mod windows_dns_guard;
#[cfg(windows)]
mod windows_recovery;
#[cfg(all(windows, feature = "embedded-ssh"))]
mod windows_tun;
pub use secret_tunnel_core::connection_observations;
mod speedtest;
mod updater;
#[cfg(any(windows, test))]
mod windows_update;
#[cfg_attr(not(feature = "embedded-ssh"), allow(dead_code))]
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
mod traffic_relay;

mod setup_wizard;
mod terminal_viewer;
mod key_unlock;
#[cfg(feature="embedded-ssh")]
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
    #[serde(default = "default_ssh_engine")]
    ssh_engine: String,
    #[serde(default)]
    ssh_tuning: Option<Value>,
    #[serde(default)]
    priority_udp_ssh: bool,
    #[serde(default)]
    priority_udp_processes: Vec<String>,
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
    #[cfg(feature = "embedded-ssh")]
    ssh_transport: Option<embedded_ssh::SshSnapshot>,
    #[cfg(feature = "embedded-ssh")]
    ssh_security: Option<embedded_ssh::ssh_security::Snapshot>,
    #[cfg(feature = "embedded-ssh")]
    priority_udp_security: Option<embedded_ssh::ssh_security::Snapshot>,
    #[cfg(feature = "embedded-ssh")]
    transport_health: Option<embedded_ssh::transport_health::TransportHealth>,
    #[cfg(feature = "embedded-ssh")]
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

#[derive(Clone, Debug, Default)]
struct TrafficSample {
    ts: u64,
    rx_total: u64,
    tx_total: u64,
}

#[derive(Clone, Debug, Default)]
struct IpInfo {
    ip: String,
    country_code: String,
    country_name: String,
}

enum TunnelHandle {
    System(Child, traffic_relay::TrafficRelay),
    #[cfg(feature = "embedded-ssh")]
    Embedded(embedded_ssh::EmbeddedTunnelHandle),
}

struct TunnelRuntime {
    generation: u64,
    handle: TunnelHandle,
    server: ServerProfile,
    proxy: ProxyProfile,
    started_at: u64,
    last_error: String,
    last_traffic: Option<TrafficSample>,
    checks: Arc<connection_checks::Checks>,
    probe_cursor: u64,
    probe_failures: u32,
    next_probe: Instant,
    #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
    priority_udp: Option<embedded_ssh::EmbeddedTunnelHandle>,
    #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
    priority_udp_error: Option<String>,
}

impl TunnelRuntime {
    fn dns_policy(&self) -> dns_policy::DnsPolicy {
        match &self.handle {
            #[cfg(feature = "embedded-ssh")]
            TunnelHandle::Embedded(handle) => handle.dns_policy(),
            _ => Default::default(),
        }
    }
    fn check_connection(&self) -> Result<bool, String> {
        let ip = self.proxy.host.parse::<std::net::IpAddr>().map_err(|e| e.to_string())?;
        self.checks
            .start_with_dns((ip, self.proxy.port).into(), self.ssh_engine() == "embedded", self.dns_policy())
            .map_err(|e| e.to_string())
    }

    fn ssh_engine(&self) -> String {
        match &self.handle {
            TunnelHandle::System(..) => "system".to_string(),
            #[cfg(feature = "embedded-ssh")]
            TunnelHandle::Embedded(_) => "embedded".to_string(),
        }
    }

    fn pid(&self) -> Option<u32> {
        match &self.handle {
            TunnelHandle::System(child, _) => Some(child.id()),
            #[cfg(feature = "embedded-ssh")]
            TunnelHandle::Embedded(_) => None,
        }
    }

    fn try_wait(&mut self) -> Result<Option<String>, String> {
        match &mut self.handle {
            TunnelHandle::System(child, _) => child
                .try_wait()
                .map(|status| status.map(|status| format!("ssh exited with {status}")))
                .map_err(|error| error.to_string()),
            #[cfg(feature = "embedded-ssh")]
            TunnelHandle::Embedded(handle) => Ok(handle.try_wait()),
        }
    }

    #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
    fn check_priority_udp(&mut self, logs: &Arc<Mutex<Vec<String>>>) {
        if self.priority_udp_error.is_none() {
            if let Some(error) = self.priority_udp.as_ref().and_then(|handle| handle.try_wait()) {
                // Keep the handle for shutdown. Its endpoint is already closed
                // and new UDP associations use the main SSH via the same SOCKS.
                log_line(logs, format!("Второй SSH завершился. Новые UDP-соединения отмеченных приложений через основной SSH: {error}"));
                self.priority_udp_error = Some(error);
            }
        }
    }

    fn traffic_totals(&self) -> Result<Option<(u64, u64)>, String> {
        match &self.handle {
            TunnelHandle::System(_, relay) => Ok(Some(relay.totals())),
            #[cfg(feature = "embedded-ssh")]
            TunnelHandle::Embedded(handle) => {
                #[cfg(all(target_os = "macos", feature = "macos-discord-udp-test"))]
                if self.priority_udp.is_some() || macos_redirect::discord_trace_enabled() {
                    self.log_discord_sample("main", self.proxy.port, handle);
                    if let Some((port, udp)) = handle.priority_udp_port().zip(self.priority_udp.as_ref()) {
                        self.log_discord_sample("discord-udp", port, udp);
                    }
                }
                #[cfg(any(target_os = "macos", windows))]
                if let Some(udp) = &self.priority_udp {
                    let (rx, tx) = handle.traffic_totals();
                    let (udp_rx, udp_tx) = udp.traffic_totals();
                    return Ok(Some((rx.saturating_add(udp_rx), tx.saturating_add(udp_tx))));
                }
                Ok(Some(handle.traffic_totals()))
            }
        }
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
        #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
        if let Some(handle) = self.priority_udp {
            handle.stop();
        }
        match self.handle {
            TunnelHandle::System(mut child, relay) => {
                drop(relay);
                log_line(
                    logs,
                    format!("Stopping tunnel '{}', pid={}", self.server.name, child.id()),
                );
                let _ = child.kill();
                let _ = child.wait();
            }
            #[cfg(feature = "embedded-ssh")]
            TunnelHandle::Embedded(handle) => {
                log_line(
                    logs,
                    format!("Stopping embedded tunnel '{}'", self.server.name),
                );
                handle.stop();
            }
        }
        log_line(logs, "Tunnel stopped");
    }

    #[cfg(any(target_os = "macos", windows))]
    fn priority_udp_status(&self) -> Option<PriorityUdpStatus> {
        #[cfg(feature = "embedded-ssh")]
        if self.priority_udp.is_some() || self.priority_udp_error.is_some() {
            return Some(PriorityUdpStatus {
                separate: self.priority_udp.is_some() && self.priority_udp_error.is_none(),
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
    priority_port: Option<u16>,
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
    let mut f = state.failover.lock().unwrap();
    if f.generation != generation { return; }
    let now = f.now();
    if f.policy.failed(retryable, now) {
        f.reason = error.chars().take(500).collect();
        *state.ip_cache.lock().unwrap()=None;
        log_line(&state.logs, if f.policy.backup { "Резервный маршрут: переключаемся после повторного сбоя" } else { "Резервный маршрут недоступен: повторим основной после паузы" });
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
    if cfg!(feature = "embedded-ssh") {
        "embedded"
    } else {
        "system"
    }
    .to_string()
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
    control: Controller<AppConfig, DesktopRetry, secret_tunnel_core::session_api::ErrorCode>,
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
    if config.settings.ssh_engine != "embedded" {
        return Err("Для защиты системного DNS выберите встроенный SSH".into());
    }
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

#[cfg(feature = "embedded-ssh")]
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

#[cfg(feature = "embedded-ssh")]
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

#[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
fn priority_udp_requested(settings: &AppSettings, tuning: &embedded_ssh::SshTuning) -> bool {
    settings.priority_udp_ssh
        && tuning.tcp_interactive_bytes == Some(64 * 1024)
        && settings.priority_udp_processes.iter().any(|priority| {
            settings.redirect_processes.iter().any(|id| id.eq_ignore_ascii_case(priority))
        })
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
    #[cfg(feature = "embedded-ssh")]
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
    match settings.ssh_engine.as_str() {
        "system" | "embedded" => {}
        _ => return Err("SSH engine must be system or embedded".to_string()),
    }
    if settings.backup_server_id.is_some() && settings.ssh_engine!="embedded" {
        return Err("Для резервного маршрута выберите встроенный SSH".into());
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

fn attach_log_reader(
    label: &'static str,
    reader: impl std::io::Read + Send + 'static,
    logs: Arc<Mutex<Vec<String>>>,
) -> std::sync::mpsc::Receiver<String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut diagnostic = String::new();
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                // Retain a terminal SSH diagnostic even if later lines are generic.
                if diagnostic.is_empty() || !secret_tunnel_session_control::retryable(&line) {
                    diagnostic = line.chars().take(4096).collect();
                }
                log_line(&logs, format!("{label}: {line}"));
            }
        }
        let _ = sender.send(diagnostic);
    });
    receiver
}

fn update_traffic(state: &AppState, runtime: &mut TunnelRuntime) {
    let now = now_epoch();
    match runtime.traffic_totals() {
        Ok(Some((rx_total, tx_total))) => {
            if let Some(previous) = &runtime.last_traffic {
                let elapsed = now.saturating_sub(previous.ts).max(1);
                let rx_bps = rx_total.saturating_sub(previous.rx_total) / elapsed;
                let tx_bps = tx_total.saturating_sub(previous.tx_total) / elapsed;
                let latency_ms = state.latency.lock().ok().and_then(|value| *value);
                if let Ok(mut traffic) = state.traffic.lock() {
                    traffic.push(TrafficPoint {
                        ts: now,
                        rx_bps,
                        tx_bps,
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
            runtime.last_traffic = Some(TrafficSample {
                ts: now,
                rx_total,
                tx_total,
            });
            record_session(state, runtime, rx_total, tx_total, now);
        }
        Ok(None) => {}
        Err(error) => {
            if runtime.last_error != error {
                runtime.last_error = error.clone();
                log_line(&state.logs, format!("Traffic sampler: {error}"));
            }
        }
    }
}

/// Keep the running session's totals and per-application traffic in history.
fn record_session(state: &AppState, runtime: &TunnelRuntime, rx: u64, tx: u64, now: u64) {
    #[cfg(feature = "embedded-ssh")]
    let apps = embedded_ssh::app_usage::snapshot()
        .into_iter()
        .map(|(name, rx, tx, flows)| stats::AppUsage { name, rx, tx, flows })
        .collect();
    #[cfg(not(feature = "embedded-ssh"))]
    let apps = Vec::new();
    let (route, country) = state
        .cached_status
        .lock()
        .map(|status| (status.ssh_route.clone(), status.country_code.clone()))
        .unwrap_or_default();
    let id = format!("{}-{}", runtime.started_at, runtime.generation);
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.observe(
            stats::Observation { id: &id, started_at: runtime.started_at, server: &runtime.server.name, route: &route, country: &country, rx, tx, apps },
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
            if let Some(error) = runtime.try_wait()? {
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
    let effective = failover_plan(config, app_state);
    let config = &effective;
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
        ssh_engine: runtime
            .map(TunnelRuntime::ssh_engine)
            .unwrap_or_else(|| if requires_embedded_ssh(&server) { "embedded".into() } else { config.settings.ssh_engine.clone() }),
        server_id: server.id,
        server_name: server.name,
        ssh_route,
        #[cfg(feature = "embedded-ssh")]
        ssh_transport: runtime.and_then(|runtime| match &runtime.handle {
            TunnelHandle::Embedded(tunnel) => Some(tunnel.ssh_stats()),
            _ => None,
        }),
        #[cfg(feature = "embedded-ssh")]
        ssh_security: runtime.and_then(|runtime| match &runtime.handle { TunnelHandle::Embedded(tunnel) => Some(tunnel.ssh_security()), _ => None }),
        #[cfg(feature = "embedded-ssh")]
        priority_udp_security: {
            #[cfg(any(target_os = "macos", windows))]
            { runtime.filter(|r| r.priority_udp_error.is_none()).and_then(|r| r.priority_udp.as_ref()).map(|t| t.ssh_security()) }
            #[cfg(not(any(target_os = "macos", windows)))]
            { None }
        },
        #[cfg(feature = "embedded-ssh")]
        transport_health: runtime.and_then(|runtime| match &runtime.handle {
            TunnelHandle::Embedded(tunnel) => Some(tunnel.transport_health()),
            _ => None,
        }),
        #[cfg(feature = "embedded-ssh")]
        priority_udp_health: {
            #[cfg(any(target_os = "macos", windows))]
            { runtime.filter(|r| r.priority_udp_error.is_none()).and_then(|r| r.priority_udp.as_ref()).map(|t| t.transport_health()) }
            #[cfg(not(any(target_os = "macos", windows)))]
            { None }
        },
        proxy_id: proxy.id,
        proxy_name: proxy.name,
        proxy_host: proxy.host,
        proxy_port: proxy.port,
        pid: runtime.and_then(|runtime| runtime.pid()),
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
        dns: runtime.filter(|r| r.ssh_engine()=="embedded").map(TunnelRuntime::dns_policy),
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
    if cfg!(windows) && settings.windows_app_guard && (!settings.windows_system_dns || settings.ssh_engine != "embedded"
        || (settings.windows_route_mode == WindowsRouteMode::Selected && settings.redirect_processes.is_empty())) {
        return Err("Для защиты выберите приложения, встроенный SSH и системный DNS через SSH".into());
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
        if settings.ssh_engine != "embedded" {
            return Err("Для защиты системного DNS выберите Embedded Rust SSH".into());
        }
        let applying = {
            let mut redirect = state.redirect.lock().map_err(|e| e.to_string())?;
            !redirect.protects_system_dns() && redirect.status().running
        };
        if applying {
            // Validate the active route, not a server selected for a future session.
            let active_plan = state.control.snapshot().plan;
            validate_system_dns_bootstrap(active_plan.as_ref().unwrap_or(&load_config()?))?;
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
    let allowed = ["redirect_processes", "priority_udp_processes", "app_added_at",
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
    let redirect_result = stop_application_redirect(&state);
    {
        let mut runtime_guard = state.runtime.lock().map_err(|error| error.to_string())?;
        if let Some(runtime) = runtime_guard.take() {
            runtime.stop(&state.logs);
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
    // The embedded diagnostic owns its own Tokio runtime, and OpenSSH blocks on a child.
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
    #[cfg(feature = "embedded-ssh")]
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
    #[cfg(not(feature = "embedded-ssh"))]
    Err("Встроенный SSH недоступен в этой сборке".into())
}

fn check_server(server: &ServerProfile, logs: &Arc<Mutex<Vec<String>>>) -> Result<String, String> {
    validate_server(server)?;
    let config = load_config()?;
    if requires_embedded_ssh(server) || config.settings.ssh_engine == "embedded" {
        #[cfg(feature = "embedded-ssh")]
        {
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
            return result;
        }
        #[cfg(not(feature = "embedded-ssh"))]
        return Err("Встроенный SSH недоступен в этой сборке".into());
    }
    let key_path = expand_home(&server.key_path);
    let destination = format!("{}@{}", server.user, server.host);
    log_line(logs, "Testing SSH key authentication...");
    // A file also works when ProxyCommand or another child inherits stderr.
    let mut stderr = tempfile::tempfile().map_err(|error| error.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(u64::from(server.connect_timeout) + 5);
    let child = background_command("ssh")
        .arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ControlMaster=no")
        .arg("-o")
        .arg("ControlPath=none")
        .arg("-o")
        .arg("PasswordAuthentication=no")
        .arg("-o")
        .arg("IdentitiesOnly=yes")
        .arg("-o")
        .arg(format!("ConnectTimeout={}", server.connect_timeout))
        .arg("-o")
        .arg(format!(
            "StrictHostKeyChecking={}",
            server.strict_host_key_checking
        ))
        .arg("-p")
        .arg(server.port.to_string())
        .arg("-i")
        .arg(key_path)
        .arg("--")
        .arg(destination)
        .arg("exit")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr.try_clone().map_err(|error| error.to_string())?)
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut child = SshChildGuard(Some(child));
    let exit_status = loop {
        if let Some(status) = child.0.as_mut().unwrap().try_wait().map_err(|error| error.to_string())? {
            child.0.take();
            break status;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!("OpenSSH не завершил проверку за {} с.", server.connect_timeout + 5));
        }
        thread::sleep(remaining.min(Duration::from_millis(50)));
    };

    if exit_status.success() {
        log_line(logs, "SSH key authentication OK");
        Ok("TCP and SSH key authentication OK".to_string())
    } else {
        stderr.rewind().map_err(|error| error.to_string())?;
        let mut output = Vec::new();
        stderr.take(16 * 1024).read_to_end(&mut output).map_err(|error| error.to_string())?;
        let stderr = String::from_utf8_lossy(&output);
        let stderr = stderr.trim();
        let message = if stderr.is_empty() {
            format!("OpenSSH завершил проверку с ошибкой ({exit_status}).")
        } else {
            stderr.to_string()
        };
        Err(message)
    }
}

fn requires_embedded_ssh(server: &ServerProfile) -> bool {
    // OpenSSH's known_hosts does not enforce the fingerprint carried by a profile.
    server.jump_server_id.is_some() || server.host_key_sha256.is_some()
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
    if !state.control.request(config) {
        return Ok("Tunnel is already running or connecting".into());
    }
    *failover = FailoverSession { policy: secret_tunnel_session_control::failover::Failover::new(enabled), generation: state.control.snapshot().generation, started: Some(Instant::now()), priority_port: failover.priority_port, ..Default::default() };
    drop(failover);
    *state.ip_cache.lock().unwrap() = None;
    *state.latency.lock().unwrap() = None;
    Ok("Tunnel startup requested".into())
}

// OpenSSH must not outlive a failed or cancelled start or check.
struct SshChildGuard(Option<Child>);
impl Drop for SshChildGuard {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn start_session_workers(app: tauri::AppHandle) {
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
                if let Some(plan) = snapshot.plan {
                    let plan=failover_plan(&plan,&state);
                    if let (Ok(server), Ok(proxy)) = (selected_server(&plan), selected_proxy(&plan))
                    {
                        #[cfg(feature = "embedded-ssh")]
                        let embedded_latency = state.runtime.lock().ok().and_then(|slot| {
                            slot.as_ref().filter(|runtime| runtime.generation == snapshot.generation)
                                .and_then(|runtime| match &runtime.handle {
                                    TunnelHandle::Embedded(tunnel) => {
                                        Some(tunnel.transport_health().rtt_ms)
                                    },
                                    _ => None,
                                })
                        });
                        #[cfg(not(feature = "embedded-ssh"))]
                        let embedded_latency: Option<Option<u64>> = None;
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
        let mut recovery_monitor = windows_recovery::Monitor::default();
        loop {
            let state = app.state::<AppState>();
            if state.closing.load(Ordering::SeqCst) {
                break;
            }
            let snapshot = state.control.snapshot();
            let mut failure = None;
            let mut cause = None;
            let mut healthy_generation = None;
            let retired = {
                let mut slot = state.runtime.lock().unwrap();
                #[cfg(windows)]
                {
                    if snapshot.plan.is_some() {
                        let runtime = slot.as_ref().filter(|runtime| runtime.generation == snapshot.generation);
                        let recovery = recovery_monitor
                            .update(snapshot.generation, snapshot.phase, runtime)
                            .map(|report| (snapshot.generation, report));
                        *state.recovery.lock().unwrap() = recovery;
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
                            let supports_udp=runtime.ssh_engine()=="embedded";
                            match runtime.checks.route_result(&mut runtime.probe_cursor, supports_udp) {
                                Some(Ok(()))=>{runtime.probe_failures=0;None},
                                Some(Err(e))=>{runtime.probe_failures+=1;(runtime.probe_failures>=2).then_some(e)}, _=>None,
                            }
                        } else {None};
                        let outcome = if let Some(error) = path_error {
                            cause = Some(error.code);
                            Ok(Some(error.message))
                        } else {
                            match &runtime.handle {
                                #[cfg(feature = "embedded-ssh")]
                                TunnelHandle::Embedded(handle) => Ok(handle.try_wait_typed().map(|error| {
                                    cause = Some(error.code);
                                    error.message
                                })),
                                TunnelHandle::System(..) => runtime.try_wait(),
                            }
                        };
                        match outcome {
                            Ok(None) => {
                                healthy_generation = Some(runtime.generation);
                                #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
                                runtime.check_priority_udp(&state.logs);
                                if last_sample.elapsed() >= Duration::from_secs(1) {
                                    update_traffic(&state, runtime);
                                    last_sample = Instant::now();
                                }
                                if let Some(plan) = &snapshot.plan {
                                    *state.cached_status.lock().unwrap() =
                                        build_status("running", Some(runtime), plan, &state);
                                }
                                None
                            }
                            result => {
                                failure = Some(match result {
                                    Ok(Some(error)) => error,
                                    Err(error) => error,
                                    _ => unreachable!(),
                                });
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
            if let Some(runtime) = retired {
                if let Some(error) = failure {
                    let retryable = cause.filter(|code| !matches!(code, secret_tunnel_core::session_api::ErrorCode::DnsFailed | secret_tunnel_core::session_api::ErrorCode::RecoveryFailed))
                        .map_or_else(|| secret_tunnel_session_control::retryable(&error), |code| code.retryable());
                    let retry = snapshot.plan.as_ref()
                        .filter(|plan| (plan.settings.auto_reconnect || plan.settings.backup_server_id.is_some()) && retryable)
                        .map(|plan| Duration::from_secs(plan.settings.reconnect_delay_seconds.max(1).into()));
                    log_line(&state.logs, format!("Tunnel failed: {error}"));
                    route_failed_cause(&state, runtime.generation, &error, retryable);
                    state.control.failed_with_code(runtime.generation, error, cause, retry, Instant::now());
                }
                runtime.stop(&state.logs);
                finish_session(&state);
                // Keep the installed proxy rules while changing SSH. Removing them
                // here would send the selected processes directly during backoff.
                if snapshot.plan.as_ref().is_none_or(|p| p.settings.backup_server_id.is_none()) {
                    #[cfg(windows)]
                    match state.redirect.lock() {
                        Ok(mut redirect) => redirect.stop_if_unprotected(),
                        Err(error) => log_line(&state.logs, format!("Не удалось обновить перехват: {error}")),
                    }
                    #[cfg(target_os="macos")]
                    if let Err(error)=state.redirect.lock().map_err(|e|e.to_string()).and_then(|mut r|r.stop_if_unprotected()) {log_line(&state.logs,error);}
                    #[cfg(not(any(windows,target_os="macos")))]
                    if let Err(error) = stop_application_redirect(&state) { log_line(&state.logs, error); }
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
                    let engine = if requires_embedded_ssh(&server) { "embedded" } else { plan.settings.ssh_engine.as_str() };
                    match engine {
                        "system" => {
                            start_system_ssh_tunnel(&state, server, proxy, generation).map_err(|error| secret_tunnel_core::session_api::ApiError::new(if secret_tunnel_session_control::retryable(&error) {secret_tunnel_core::session_api::ErrorCode::SshUnavailable}else{secret_tunnel_core::session_api::ErrorCode::PermissionDenied},error))
                        }
                        "embedded" => start_embedded_ssh_tunnel(
                            &state,
                            plan.clone(),
                            server,
                            proxy,
                            generation,
                        ),
                        _ => Err("Unknown SSH engine".into()),
                    }
                })();
                match result {
                    Ok(runtime) => {
                        let path = if plan.settings.backup_server_id.is_some() {
                            runtime.proxy.host.parse::<std::net::IpAddr>().map_err(|e: std::net::AddrParseError| secret_tunnel_core::session_api::ApiError::new(secret_tunnel_core::session_api::ErrorCode::InvalidEndpoint,e.to_string())).and_then(|ip|
                                connection_checks::verify_route_typed((ip, runtime.proxy.port).into(), runtime.ssh_engine() == "embedded", runtime.dns_policy()))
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
                        #[cfg(all(target_os="macos",feature="embedded-ssh"))]
                        let guard_ports=runtime.as_ref().map(|r| (r.proxy.host.clone(),r.proxy.port,match &r.handle {
                            TunnelHandle::Embedded(h)=>h.priority_udp_port(), _=>None,
                        })).unwrap();
                        if !state.control.publish(generation, || {
                            *state.runtime.lock().unwrap() = runtime.take();
                        }) {
                            runtime.unwrap().stop(&state.logs);
                        } else {
                            #[cfg(all(target_os="macos",feature="embedded-ssh"))]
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
            if state.control.snapshot().plan.is_none() {
                state.control.stopped();
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
}

#[cfg(not(feature = "embedded-ssh"))]
fn start_embedded_ssh_tunnel(
    state: &AppState,
    _config: AppConfig,
    _server: ServerProfile,
    _proxy: ProxyProfile,
    _generation: u64,
) -> Result<TunnelRuntime, secret_tunnel_core::session_api::ApiError> {
    let message = "Embedded Rust SSH engine is disabled in this build. Build with Cargo feature 'embedded-ssh' or switch SSH engine to System OpenSSH.".to_string();
    log_line(&state.logs, &message);
    Err(secret_tunnel_core::session_api::ApiError::new(secret_tunnel_core::session_api::ErrorCode::InvalidRequest,message))
}

#[cfg(feature = "embedded-ssh")]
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
    let priority_router = {
        let enabled = priority_udp_requested(&config.settings, &options.ssh_tuning);
        #[allow(unused_mut)]
        let mut test_port = None;
        #[cfg(all(target_os = "macos", feature = "macos-discord-udp-test"))]
        if let Ok(value) = std::env::var("ST_MACOS_DISCORD_UDP_PORT") {
            test_port = Some(value.parse::<u16>().ok().filter(|port| *port >= 1024 && *port != proxy.port)
                .ok_or("Укажите отдельный тестовый порт UDP Discord от 1024 до 65535")?);
        }
        if config.settings.backup_server_id.is_some() && test_port.is_none() {
            test_port = state.failover.lock().unwrap().priority_port;
        }
        let router = (enabled || test_port.is_some())
            .then(|| embedded_ssh::PriorityUdpRouter::with_port(test_port.unwrap_or_default()));
        options.priority_udp = router.clone();
        router
    };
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
    { let mut f=state.failover.lock().unwrap(); if f.generation==generation {f.priority_port=handle.priority_udp_port();} }
    #[cfg(any(target_os = "macos", windows))]
    let (priority_udp, priority_udp_error) = match priority_router {
        Some(router) if handle.priority_udp_port().is_some() => {
            match embedded_ssh::start_priority_udp_transport(
                embedded_server(&server), Arc::clone(&state.logs), options, &cancelled,
            ) {
                Ok(udp) => {
                    router.attach(&udp);
                    log_line(&state.logs, "Отдельный SSH для UDP подключён");
                    (Some(udp), None)
                }
                Err(error) => {
                    log_line(&state.logs, format!("Второй SSH недоступен. UDP отмеченных приложений через основной SSH: {error}"));
                    (None, Some(error))
                }
            }
        }
        Some(_) => (None, Some("Локальный SOCKS для второго SSH недоступен".into())),
        None => (None, None),
    };

    Ok(TunnelRuntime {
        generation,
        handle: TunnelHandle::Embedded(handle),
        server,
        proxy,
        started_at: now_epoch(),
        last_error: String::new(),
        last_traffic: None,
        checks: Default::default(), probe_cursor: 0, probe_failures: 0, next_probe: Instant::now()+Duration::from_secs(30),
        #[cfg(any(target_os = "macos", windows))]
        priority_udp,
        #[cfg(any(target_os = "macos", windows))]
        priority_udp_error,
    })
}

fn start_system_ssh_tunnel(
    state: &AppState,
    server: ServerProfile,
    proxy: ProxyProfile,
    generation: u64,
) -> Result<TunnelRuntime, String> {
    state.observations.begin_session(vec![server.name.clone()], false);
    if tcp_connects(&proxy.host, proxy.port, Duration::from_millis(200)) {
        return Err(format!(
            "Local proxy {}:{} is already occupied",
            proxy.host, proxy.port
        ));
    }

    if let Ok(mut traffic) = state.traffic.lock() {
        traffic.clear();
    }
    let key_path = expand_home(&server.key_path);
    // OpenSSH listens privately; the public relay owns the configured SOCKS port.
    let reservation = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let upstream = reservation.local_addr().map_err(|e| e.to_string())?;
    let listener =
        TcpListener::bind((proxy.host.as_str(), proxy.port)).map_err(|e| e.to_string())?;
    let relay =
        traffic_relay::TrafficRelay::start(listener, upstream).map_err(|e| e.to_string())?;
    let proxy_addr = upstream.to_string();
    let destination = format!("{}@{}", server.user, server.host);

    log_line(
        &state.logs,
        format!(
            "Starting '{}' with System OpenSSH on SSH port {} -> {} ({})",
            server.name, server.port, proxy_addr, proxy.name
        ),
    );

    let mut command = background_command("ssh");
    command
        .arg("-NT")
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg("-o")
        .arg(format!(
            "ServerAliveInterval={}",
            server.server_alive_interval
        ))
        .arg("-o")
        .arg(format!(
            "ServerAliveCountMax={}",
            server.server_alive_count_max
        ))
        .arg("-o")
        .arg(format!("ConnectTimeout={}", server.connect_timeout))
        .arg("-o")
        .arg("TCPKeepAlive=yes")
        .arg("-o")
        .arg("IdentitiesOnly=yes")
        .arg("-o")
        .arg("PasswordAuthentication=no")
        .arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg(format!(
            "StrictHostKeyChecking={}",
            server.strict_host_key_checking
        ));
    if server.compression {
        command.arg("-C");
    }
    drop(reservation);
    let mut child = command
        .arg("-p")
        .arg(server.port.to_string())
        .arg("-D")
        .arg(&proxy_addr)
        .arg("-i")
        .arg(&key_path)
        .arg("--")
        .arg(destination)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;

    if let Some(stdout) = child.stdout.take() {
        attach_log_reader("ssh stdout", stdout, Arc::clone(&state.logs));
    }
    let stderr = child
        .stderr
        .take()
        .map(|reader| attach_log_reader("ssh stderr", reader, Arc::clone(&state.logs)));

    let mut startup = SshChildGuard(Some(child));
    let child = startup.0.as_mut().unwrap();
    let pid = child.id();
    for _ in 0..120 {
        if !state.control.current(generation) || state.closing.load(Ordering::SeqCst) {
            return Err("Tunnel startup cancelled".into());
        }
        thread::sleep(Duration::from_millis(50));
        if let Some(exit_status) = child.try_wait().map_err(|error| error.to_string())? {
            let diagnostic = stderr
                .as_ref()
                .and_then(|reader| reader.recv_timeout(Duration::from_millis(100)).ok())
                .unwrap_or_default();
            let message = format!("ssh exited during startup with {exit_status}: {diagnostic}");
            log_line(&state.logs, &message);
            return Err(message);
        }
        if tcp_connects("127.0.0.1", upstream.port(), Duration::from_millis(200)) {
            log_line(&state.logs, format!("Tunnel is running, ssh pid={pid}"));
            return Ok(TunnelRuntime {
                generation,
                handle: TunnelHandle::System(startup.0.take().unwrap(), relay),
                server,
                proxy,
                started_at: now_epoch(),
                last_error: String::new(),
                last_traffic: None,
                checks: Default::default(), probe_cursor: 0, probe_failures: 0, next_probe: Instant::now()+Duration::from_secs(30),
                #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
                priority_udp: None,
                #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
                priority_udp_error: None,
            });
        }
    }

    let _ = child.kill();
    let _ = child.wait();
    let message = "Timed out waiting for local SOCKS listener".to_string();
    log_line(&state.logs, &message);
    Err(message)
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
}

#[tauri::command(async)]
fn restart_tunnel(state: State<'_, AppState>) -> Result<String, String> {
    state.control.cancel();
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
            active_dns: live.filter(|r| r.ssh_engine()=="embedded").map(TunnelRuntime::dns_policy),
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
        #[cfg(feature = "embedded-ssh")]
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
    #[cfg(windows)]
    state.redirect.lock().map_err(|e|e.to_string())?.expect_guard(load_config()?.settings.windows_app_guard);
    let mut status = state.redirect.lock().map_err(|e| e.to_string())?.status();
    if status.system_dns_protected && state.control.snapshot().phase != Phase::Running {
        status.system_dns_blocking = true;
    }
    let config = load_config()?;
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
        #[cfg(all(windows, feature = "embedded-ssh"))]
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
    if runtime.try_wait().ok().flatten().is_some() {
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

#[cfg(feature = "embedded-ssh")]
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
        #[cfg(feature="embedded-ssh")]
        {
            let config=load_config().map_err(|error|ApiError::new(ErrorCode::InvalidEndpoint,error))?;
            let server=server_by_id(&config,server_id.as_deref().ok_or(ErrorCode::InvalidEndpoint)?).map_err(ApiError::endpoint)?;
            let options=embedded_route(&config,&server).map_err(ApiError::endpoint)?;
            ssh_terminal::start_desktop_typed(id,embedded_server(&server),options,size)
        }
        #[cfg(not(feature="embedded-ssh"))]
        {let _=(server_id.as_ref(),id,size);Err(ApiError::new(ErrorCode::InvalidRequest,"Встроенный SSH недоступен в этой сборке"))}
    })
}
/// A separate PTY connection using the explicitly selected saved SSH route.
#[tauri::command]
async fn terminal_open(server_id:String,id:String,size:serde_json::Value)->Result<serde_json::Value,String>{
    #[cfg(feature="embedded-ssh")]
    {
        let config=load_config()?;let server=server_by_id(&config,&server_id)?;
        let size=serde_json::from_value(size).map_err(|_|"Размер терминала вне допустимого диапазона.")?;
        let frame=ssh_terminal::start_desktop(id,embedded_server(&server),embedded_route(&config,&server)?,size)?;
        return serde_json::to_value(frame).map_err(|_|"Не удалось запустить терминал.".into());
    }
    #[cfg(not(feature="embedded-ssh"))]
    {let _=(server_id,id,size);Err("Встроенный SSH недоступен в этой сборке".into())}
}
#[tauri::command]
fn terminal_io(request:serde_json::Value)->Result<serde_json::Value,String>{
    #[cfg(feature="embedded-ssh")]
    {
        let request=serde_json::from_value(request).map_err(|_|"Некорректный запрос терминала.")?;
        return serde_json::to_value(ssh_terminal::action(request)?).map_err(|_|"Не удалось прочитать терминал.".into());
    }
    #[cfg(not(feature="embedded-ssh"))]
    {let _=request;Err("Встроенный SSH недоступен в этой сборке".into())}
}

/// A separate read-only snapshot of the explicitly selected saved SSH route.
#[tauri::command]
async fn server_health(server_id: String, include_updates: Option<bool>, request_id: Option<String>) -> Result<serde_json::Value, String> {
    #[cfg(feature = "embedded-ssh")]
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
    #[cfg(not(feature = "embedded-ssh"))]
    {let _ = (server_id,include_updates,request_id); Err("Встроенный SSH недоступен в этой сборке".into())}
}

#[tauri::command]
fn cancel_server_health(request_id:String)->bool {
    secret_tunnel_core::server_api::cancel(&request_id).unwrap_or(false)
}

/// The agent version on a server, read over SSH.
#[tauri::command]
async fn agent_version(server_id: String, state: State<'_, AppState>) -> Result<String, String> {
    #[cfg(feature = "embedded-ssh")]
    {
        let config = load_config()?;
        let server = server_by_id(&config, &server_id)?;
        let (report, _) = agent_update::execute(embedded_server(&server), embedded_route(&config, &server)?,
            embedded_ssh::HostTrust::DesktopKnownHosts, None, |_|{}).await.map_err(|e|e.message)?;
        let version = report.installed.unwrap_or_default();
        log_line(&state.logs, format!("Агент на «{}»: {}", server.name, version));
        return Ok(version);
    }
    #[cfg(not(feature = "embedded-ssh"))]
    {
        let _ = (server_id, state);
        Err("Встроенный SSH недоступен в этой сборке".into())
    }
}

/// Installs the desktop release's matching agent on a server: downloaded and checked
/// here, sent over SSH, installed by its own script with self-test and backup.
#[tauri::command]
async fn update_agent(server_id: String, state: State<'_, AppState>) -> Result<String, String> {
    #[cfg(feature = "embedded-ssh")]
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
    #[cfg(not(feature = "embedded-ssh"))]
    {
        let _ = (server_id, state);
        Err("Встроенный SSH недоступен в этой сборке".into())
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

#[tauri::command(async)]
fn start_redirect(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let config = load_config()?;
    #[cfg(windows)]
    if config.settings.windows_route_mode == WindowsRouteMode::Tun {
        #[cfg(not(feature = "embedded-ssh"))]
        return Err("Для TUN нужен встроенный SSH".into());
        #[cfg(feature = "embedded-ssh")]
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
                let TunnelHandle::Embedded(handle) = &runtime.handle else {
                    return Err("Для TUN нужен встроенный SSH".into());
                };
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
        if let Some(error) = runtime.try_wait()? {
            return Err(format!("SSH-туннель уже завершился: {error}"));
        }
        if !cfg!(target_os = "macos") && runtime.ssh_engine() != "embedded" {
            return Err("Для TCP и UDP выберите Embedded Rust SSH и перезапустите туннель".into());
        }
        #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
        let priority_udp_port = match &runtime.handle {
            TunnelHandle::Embedded(handle) => handle.priority_udp_port(),
            _ => None,
        };
        #[cfg(not(all(any(target_os = "macos", windows), feature = "embedded-ssh")))]
        let priority_udp_port = None::<u16>;
        (runtime.proxy.clone(), runtime.ssh_engine() == "embedded", priority_udp_port)
    };
    let (proxy, udp, _priority_udp_port) = proxy;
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
        let mut priority = config.settings.priority_udp_processes.clone();
        #[cfg(feature = "macos-discord-udp-test")]
        if std::env::var_os("ST_MACOS_DISCORD_UDP_PORT").is_some() {
            priority.extend(ids.iter().filter(|id| macos_redirect::is_discord_process(id)).cloned());
        }
        // Rescan the contents of marked bundles too, so an updated helper keeps its route.
        priority.extend(macos_apps::selected(&config.settings.priority_udp_processes)
            .into_iter().flat_map(|app| app.patterns));
        let selection = macos_redirect::Selection {
            bundles: apps.iter().map(|app| (app.name.clone(), PathBuf::from(&app.executable))).collect(),
            covered: seen,
        };
        // Checks the rules and refuses domain rules, which macOS lacks.
        macos_redirect::profile_with_priority_udp(
            &ids, &config.settings.domain_rules, &proxy.host, proxy.port, udp,
            _priority_udp_port.map(|port| (port, priority.as_slice())),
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
            priority_udp_port: _priority_udp_port,
            priority_udp_processes: priority,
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
        // Follow the applications: programs they start get a rule within a
        // couple of seconds, without dropping connections.
        let wake = state.redirect.lock().map_err(|e| e.to_string())?.waker();
        std::thread::spawn(move || loop {
            // Look every second, or right away when a connection went
            // direct: the program that made it is usually still running.
            {
                let (flag, signal) = &*wake;
                let Ok(guard) = flag.lock() else { break };
                let Ok((mut guard, _)) = signal.wait_timeout_while(guard, std::time::Duration::from_secs(1), |woken| !*woken) else { break };
                *guard = false;
            }
            let state = app.state::<AppState>();
            let Ok(mut redirect) = state.redirect.lock() else { break };
            if redirect.follow(generation).is_none() {
                break;
            }
            drop(redirect);
            std::thread::sleep(std::time::Duration::from_millis(250));
        });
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
            validate_system_dns_bootstrap(active_plan.as_ref().unwrap_or(&config))?;
        }
        #[cfg(windows)]
        let processes = app_redirect::include_discord_updaters(
            &config.settings.redirect_processes,
            std::env::var_os("LOCALAPPDATA").as_deref().map(Path::new),
        );
        #[cfg(not(windows))]
        let processes = &config.settings.redirect_processes;
        let mut value = app_redirect::domain_profile_with_priority_udp(
            &processes,
            &config.settings.domain_rules,
            &proxy.host,
            proxy.port,
            own_exe,
            _priority_udp_port.map(|port| (port, config.settings.priority_udp_processes.as_slice())),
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
    if runtime.is_some_and(|session| session.ssh_engine() == "embedded" && session.dns_policy() == *dns) {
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
    #[cfg(feature = "qa-webdriver")]
    if let Err(error) = qa_webdriver::config_root() {
        eprintln!("Refusing to start non-isolated QA app: {error}");
        std::process::exit(2);
    }
    #[cfg(feature="embedded-ssh")]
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
                if let Err(error)=state.redirect.lock().map_err(|e|e.to_string())
                    .and_then(|mut r|r.recover_guard(Path::new(&executable),state.logs.clone(),Some(state.observations.clone()))) {
                    log_line(&state.logs,format!("Восстановление защиты macOS: {error}"));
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
                #[cfg(feature="embedded-ssh")]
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
            assert!(state.control.request(super::default_config()));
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
        config.settings.ssh_engine = "system".into();
        assert!(validate_system_dns_bootstrap(&config).is_err());
        config.settings.ssh_engine = "embedded".into();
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

    #[cfg(all(any(target_os = "macos", windows), feature = "embedded-ssh"))]
    #[test]
    fn second_ssh_requires_opt_in_voice_and_a_selected_priority_rule() {
        let mut settings = AppSettings::default();
        settings.redirect_processes = vec!["Dorion.exe".into()];
        settings.priority_udp_processes = vec!["dorion.exe".into()];
        let mut tuning = embedded_ssh::SshTuning::default();
        tuning.tcp_interactive_bytes = Some(64 * 1024);
        assert!(!priority_udp_requested(&settings, &tuning));
        settings.priority_udp_ssh = true;
        assert!(priority_udp_requested(&settings, &tuning));
        tuning.tcp_interactive_bytes = Some(96 * 1024);
        assert!(!priority_udp_requested(&settings, &tuning));
        tuning.tcp_interactive_bytes = None;
        assert!(!priority_udp_requested(&settings, &tuning));
        tuning.tcp_interactive_bytes = Some(64 * 1024);
        settings.redirect_processes = vec!["org.example.other".into()];
        assert!(!priority_udp_requested(&settings, &tuning));
    }

    #[test]
    fn openssh_startup_preserves_terminal_auth_errors_for_retry_policy() {
        let logs = Arc::new(Mutex::new(Vec::new()));
        let output = std::io::Cursor::new(
            b"user@fixture: Permission denied (publickey).\nConnection closed\n".to_vec(),
        );
        let diagnostic = attach_log_reader("fixture", output, logs.clone())
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert!(!secret_tunnel_session_control::retryable(&diagnostic));
        assert!(diagnostic.contains("Permission denied"));
        assert_eq!(logs.lock().unwrap().len(), 2);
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

#[cfg(all(test,feature="embedded-ssh"))]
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
