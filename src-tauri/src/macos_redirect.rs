//! ProxyBridge macOS CLI adapter (profile contract checked against 4.1.2,
//! cb897b017a88a142ec803c3af138b0ad75c2ae12). No Windows profile translation.
use crate::app_redirect::{DomainStats, RedirectStatus};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

#[path = "macos_capture.rs"]
mod capture;

const CHECK_EXTENSION: &str = "--check-extension";
const VERIFYING: &str = "Guardian: verifying capture";
const UNCONFIRMED: &str = "Guardian: capture unconfirmed";
pub const EXECUTABLE: &str = "/Applications/ProxyBridge.app/Contents/MacOS/ProxyBridge";
const GUARDIAN_ARG: &str = "--macos-redirect-guardian";
const RECOVERING: &str = "Guardian: restarting ProxyBridge";
const READY: &str = "Redirecting traffic. Press Ctrl+C to stop.";
/// Guardian command: hand the running rules over to the next CLI.
const HANDOFF: &str = "handoff";
const STOP: &str = "stop";
const KEEP_RULES_ARG: &str = "--keep-rules";
const PROXY_ID: &str = "secret-tunnel-socks";
const PRIORITY_UDP_PROXY_ID: &str = "secret-tunnel-discord-udp";
const BYPASS: &[&str] = &[
    "dev.secrettunnel.desktop",
    "com.interceptsuite.ProxyBridge",
    "com.interceptsuite.ProxyBridge.extension",
    "secret-tunnel",
    "ProxyBridge",
];

fn component(executable: &Path) -> Result<PathBuf, String> {
    let executable = executable
        .canonicalize()
        .map_err(|_| "Установите ProxyBridge 4.1.2 или новее в /Applications".to_string())?;
    let app = executable
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or("Некорректный путь ProxyBridge")?;
    if !app.starts_with("/Applications") || app.join("Contents/MacOS/ProxyBridge") != executable {
        return Err("Выберите /Applications/ProxyBridge.app/Contents/MacOS/ProxyBridge".into());
    }
    let info = plist::Value::from_file(app.join("Contents/Info.plist"))
        .map_err(|_| "Не найден Info.plist установленного ProxyBridge".to_string())?;
    let info = info
        .as_dictionary()
        .ok_or("Некорректный Info.plist ProxyBridge")?;
    let version: Vec<u32> = info
        .get("CFBundleShortVersionString")
        .and_then(plist::Value::as_string)
        .unwrap_or_default()
        .split('.')
        .take(3)
        .filter_map(|part| part.parse().ok())
        .collect();
    if info
        .get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        != Some("com.interceptsuite.ProxyBridge")
        || version.len() != 3
        || (version[0], version[1], version[2]) < (4, 1, 2)
    {
        return Err("Требуется ProxyBridge 4.1.2 или новее с поддержкой CLI".into());
    }
    Ok(executable)
}

pub fn component_available(executable: &Path) -> bool {
    component(executable).is_ok()
}

pub fn validate_ids(ids: &[String]) -> Result<(), String> {
    if ids.len() > 1024 {
        return Err("Максимум 1024 bundle ID".into());
    }
    for id in ids {
        if id.len() > 255
            || id.is_empty()
            || id.split('.').any(str::is_empty)
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return Err(format!(
                "Укажите точный bundle ID или идентификатор подписи macOS без масок: {id}"
            ));
        }
        if BYPASS.iter().any(|own| id.eq_ignore_ascii_case(own)) {
            return Err("Нельзя перехватывать собственный транспорт или движок".into());
        }
    }
    Ok(())
}

pub fn profile(
    ids: &[String],
    domains: &[secret_tunnel_routing::DomainRule],
    host: &str,
    port: u16,
    udp: bool,
) -> Result<Value, String> {
    profile_with_priority_udp(ids, domains, host, port, udp, None)
}

pub(crate) fn profile_with_priority_udp(
    ids: &[String],
    domains: &[secret_tunnel_routing::DomainRule],
    host: &str,
    port: u16,
    udp: bool,
    priority_udp: Option<(u16, &[String])>,
) -> Result<Value, String> {
    let routes = priority_udp.map(|(p, ids)|vec![(p,ids.to_vec())]).unwrap_or_default();
    profile_with_app_routes(ids, domains, host, port, udp, &routes)
}

pub(crate) fn profile_with_app_routes(
    ids: &[String], domains: &[secret_tunnel_routing::DomainRule], host: &str,
    port: u16, udp: bool, routes: &[(u16,Vec<String>)],
) -> Result<Value,String> {
    validate_ids(ids)?;
    if ids.is_empty() {
        return Err("Выберите хотя бы одно приложение".into());
    }
    if domains.iter().any(|rule| rule.enabled) {
        return Err("Доменные regex-правила пока доступны только в Windows. Отключите их перед запуском перехвата macOS".into());
    }
    if !host
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
        || port == 0
    {
        return Err("Перехват требует локальный SOCKS на loopback-адресе".into());
    }
    let mut ports = HashSet::from([port]);
    for (_, patterns) in routes { validate_ids(patterns)?; }
    let proxy_id = |index:usize| if index==0 { PRIORITY_UDP_PROXY_ID.to_owned() } else { format!("secret-tunnel-udp-{index}") };
    if routes.len()>8 || routes.iter().any(|(secondary, _)| !udp || *secondary == 0 || !ports.insert(*secondary)) {
        return Err("Для второго SSH нужен отдельный локальный SOCKS".into());
    }
    let rule = |process: &str, protocol: &str, action: &str| {
        json!({
            "processNames": process, "targetHosts": "*", "targetPorts": "*",
            "protocol": protocol, "action": action, "enabled": true,
        })
    };
    let mut rules = vec![rule(&BYPASS.join(";"), "BOTH", "DIRECT")];
    let mut seen = std::collections::HashSet::new();
    for id in ids.iter().filter(|id| seen.insert(id.to_ascii_lowercase())) {
        if let Some(index) = routes.iter().position(|(_, ids)| ids.iter().any(|marked| marked.eq_ignore_ascii_case(id))) {
            rules.push(rule(id, "UDP", &proxy_id(index)));
            rules.push(rule(id, "TCP", PROXY_ID));
        } else {
            rules.push(rule(id, if udp { "BOTH" } else { "TCP" }, PROXY_ID));
        }
        // Keep unsupported datagrams blocked even for a TCP-only rule.
        if !udp {
            rules.push(rule(id, "UDP", "BLOCK"));
        }
    }
    rules.push(rule("*", "BOTH", "DIRECT"));
    let proxy = |id: &str, name: &str, port: u16| json!({"id": id, "name": name, "type": "socks5",
        "host": host, "port": port, "sendDomain": false});
    let mut proxies = vec![proxy(PROXY_ID, "SSH SOCKS", port)];
    for (i,(port,_)) in routes.iter().enumerate() {
        proxies.push(proxy(&proxy_id(i), "UDP", *port));
    }
    Ok(json!({"name": "Secret Tunnel", "dnsEnabled": false,
        "proxyConfigs": proxies, "proxyRules": rules}))
}

#[cfg(feature = "macos-discord-udp-test")]
pub(crate) fn is_discord_process(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    matches!(id.as_str(), "discord" | "com.hnc.discord" | "com.hnc.discord.helper")
        || id.starts_with("com.hnc.discord.helper.")
        || id == "discord helper"
        || id.starts_with("discord helper (")
}

#[cfg(feature = "macos-discord-udp-test")]
pub(crate) fn discord_trace_enabled() -> bool {
    std::env::var_os("ST_MACOS_DISCORD_TRACE").is_some()
}

#[derive(Default)]
struct Progress {
    ready: bool,
    controlled: bool,
    recovering: bool,
    message: String,
    error: String,
}

impl Progress {
    fn lifecycle(&mut self, line: &str) {
        if line == VERIFYING || line == UNCONFIRMED {
            // The CLI can acknowledge Stop even when there is no usable route.
            self.controlled = true;
            self.ready = false;
            self.recovering = true;
            self.message = if line == VERIFYING { "Проверяем перехват ProxyBridge" }
                else { "Перехват ProxyBridge не подтверждён" }.into();
        } else if line == RECOVERING {
            self.controlled = false;
            self.ready = false;
            self.recovering = true;
            self.message = "Восстанавливаем перехват ProxyBridge".into();
        } else if line == READY {
            self.controlled = true;
            self.ready = true;
            self.recovering = false;
            self.message = "Системное расширение перенаправляет новые соединения выбранных приложений".into();
        } else if !self.ready {
            self.message = line.to_owned();
        }
    }
}

/// The selected applications and every identifier the running rules cover.
#[derive(Clone, Default)]
pub struct Selection {
    /// Application name and bundle path.
    pub bundles: Vec<(String, PathBuf)>,
    /// Lower-case identifiers and process names in the rules.
    pub covered: HashSet<String>,
}

/// What the rules are built from.
#[derive(Clone)]
pub struct Plan {
    pub ids: Vec<String>,
    pub host: String,
    pub port: u16,
    pub udp: bool,
    pub app_routes: Vec<(u16,Vec<String>)>,
    /// Add programs the selected applications start, while running.
    pub follow: bool,
    /// Keep extension rules when the owning GUI disappears. System DNS is separate.
    pub preserve_on_exit: bool,
    pub observations: Option<Arc<crate::connection_observations::Journal>>,
}

/// No keys, server addresses or passwords: only the local interception contract.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedGuard {
    schema: u8,
    ids: Vec<String>,
    host: String,
    port: u16,
    udp: bool,
    priority_udp_port: Option<u16>,
    priority_udp_processes: Vec<String>,
    #[serde(default)]
    app_routes: Vec<(u16, Vec<String>)>,
}
impl SavedGuard {
    fn routes(&self) -> Vec<(u16, Vec<String>)> {
        if self.app_routes.is_empty() {
            self.priority_udp_port.map(|port|vec![(port,self.priority_udp_processes.clone())]).unwrap_or_default()
        } else { self.app_routes.clone() }
    }
    fn profile(&self) -> Result<Value, String> {
        if self.schema != 1 { return Err("Неизвестный формат сохранённой защиты macOS".into()); }
        validate_ids(&self.priority_udp_processes)?;
        profile_with_app_routes(&self.ids, &[], &self.host, self.port, self.udp, &self.routes())
    }
    fn plan(self) -> Plan {
        Plan { app_routes:self.routes(), ids:self.ids, host:self.host, port:self.port, udp:self.udp,
            follow:false, preserve_on_exit:true, observations:None }
    }
}
fn guard_path() -> Result<PathBuf, String> {
    Ok(super::app_config_dir("secret-tunnel")?.join("macos-interception-guard.json"))
}
fn read_guard(path: &Path) -> Result<Option<SavedGuard>, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = match std::fs::OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Не удалось прочитать сохранённую защиту macOS".into()),
    };
    const LIMIT: u64 = 1024 * 1024;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.nlink() != 1 || metadata.mode() & 0o077 != 0 || metadata.len() > LIMIT {
        return Err("Некорректный файл сохранённой защиты macOS".into());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Некорректный файл сохранённой защиты macOS".into());
    }
    let value: SavedGuard = serde_json::from_slice(&bytes)
        .map_err(|_| "Повреждён файл сохранённой защиты macOS")?;
    value.profile()?;
    Ok(Some(value))
}
struct GuardLock(std::fs::File);
impl GuardLock {
    fn acquire(path: &Path) -> Result<Self, String> {
        use std::os::{fd::AsRawFd, unix::fs::{OpenOptionsExt, MetadataExt}};
        std::fs::create_dir_all(path.parent().ok_or("Не найден каталог защиты")?).map_err(|e|e.to_string())?;
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true)
            .mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path.with_extension("lock"))
            .map_err(|_| "Не удалось открыть блокировку защиты macOS")?;
        let metadata=file.metadata().map_err(|e|e.to_string())?;
        if !metadata.is_file() || metadata.uid()!=unsafe{libc::geteuid()} || metadata.nlink()!=1
            || metadata.mode()&0o077!=0 || unsafe{libc::flock(file.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB)}!=0 {
            return Err("Защитой macOS уже управляет другой процесс или файл блокировки недоступен".into());
        }
        Ok(Self(file))
    }
}
impl Drop for GuardLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe { libc::flock(self.0.as_raw_fd(),libc::LOCK_UN); }
    }
}

/// A program started by a selected application whose connections went direct.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Leak {
    pub app: String,
    pub process: String,
    pub path: String,
    /// The rule that would intercept it: its signing identifier, else its name.
    pub rule: String,
    pub flows: u64,
}

/// A program of a selected application that was given a rule while running.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Followed {
    pub app: String,
    pub process: String,
    pub rule: String,
}

/// Shells and small utilities an application runs to do its work. They make
/// no connections of their own, and a rule naming them would send every
/// shell on the Mac through the tunnel.
const NOT_FOLLOWED: &[&str] = &[
    "zsh", "bash", "sh", "dash", "fish", "tcsh", "csh", "ksh", "login", "env", "sudo", "su", "nohup",
    "xargs", "sleep", "cat", "ls", "grep", "sed", "awk", "ps", "kill", "tee", "head", "tail", "sort",
    "uniq", "wc", "tr", "cut", "find", "mkdir", "rm", "cp", "mv", "chmod", "which", "dirname",
    "basename", "date", "uname", "sw_vers", "defaults", "open", "osascript", "launchctl", "codesign",
    "security", "plutil", "mdfind", "pgrep", "pkill", "lsof", "sysctl", "id", "whoami", "stat",
    "getconf", "locale", "arch", "ioreg", "hostname", "tput", "stty", "xattr", "ditto", "tar", "unzip",
];

#[derive(Default)]
pub struct RedirectState {
    child: Option<Child>,
    progress: Arc<Mutex<Progress>>,
    started: Option<Instant>,
    error: String,
    selection: Selection,
    scans: ScanGate,
    /// Connections the engine let go direct, by process name.
    direct: Arc<Mutex<HashMap<String, u64>>>,
    /// Running programs of the selected applications: process name → app.
    related: Arc<Mutex<HashMap<String, String>>>,
    executable: Option<PathBuf>,
    logs: Option<Arc<Mutex<Vec<String>>>>,
    plan: Option<Plan>,
    followed: Vec<Followed>,
    /// Signing identifiers already read, by executable path.
    identities: HashMap<PathBuf, Option<String>>,
    /// Changes whenever interception starts or stops; ends a follow loop.
    generation: u64,
    /// Programs followed since the app started, applied again on the next
    /// start so short-lived tools are covered from their first connection.
    learned: Vec<Followed>,
    /// Set when a connection went direct: the follow loop looks right away.
    wake: Arc<(Mutex<bool>, std::sync::Condvar)>,
    watch: Option<Arc<Watch>>,
    guard: bool,
    guard_lock: Option<GuardLock>,
}

/// The executable of a running process.
fn executable_path(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length = unsafe { libc::proc_pidpath(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 {
        return None;
    }
    buffer.truncate(length as usize);
    Some(PathBuf::from(String::from_utf8(buffer).ok()?))
}

/// A running program that belongs to a selected application: inside its
/// bundle, or started by one of its processes.
#[derive(Clone)]
struct Member {
    pid: u32,
    app: String,
    name: String,
    path: PathBuf,
}

#[derive(Default)]
struct ScanGate {
    // Cache only negative decisions. Never create a rule from cached identity.
    unrelated: HashSet<u32>,
    last_full: Option<Instant>,
}

impl ScanGate {
    fn scan(&mut self, bundles: &[(String, PathBuf)], ids: Vec<u32>, now: Instant, event: bool) -> Vec<Member> {
        // Reconcile exec/reparenting without PID churn. A kernel event or a
        // direct flow always gets a fresh lookup, including transient helpers.
        if event || self.last_full.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(5)) {
            self.unrelated.clear();
            self.last_full = Some(now);
        }
        let mut next = HashSet::with_capacity(ids.len());
        let mut live = HashMap::new();
        let mut found = Vec::new();
        let owner = |path: &Path| bundles.iter().find(|(_, bundle)| path.starts_with(bundle));
        for pid in ids {
            if self.unrelated.contains(&pid) {
                next.insert(pid);
                continue;
            }
            // Even a previously unrelated process may now parent a new app.
            // Resolve ancestry live, sharing lookups only within this pass.
            let mut current = pid;
            let mut matched = None;
            for _ in 0..=32 {
                let Some((parent, path)) = live.entry(current).or_insert_with(|| process_info(current)) else { break };
                if let Some((app, _)) = owner(path) {
                    matched = Some(app.clone());
                    break;
                }
                if *parent == 0 { break; }
                current = *parent;
            }
            let Some(app) = matched else {
                // A failed lookup during startup is not an identity decision.
                if matches!(live.get(&pid), Some(Some(_))) { next.insert(pid); }
                continue;
            };
            let Some(Some((_, path))) = live.get(&pid) else { continue };
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
            found.push(Member { pid, app, name, path: path.clone() });
        }
        self.unrelated = next;
        found
    }
}

fn process_ids() -> Vec<u32> {
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Vec::new();
    }
    let mut pids = vec![0 as libc::pid_t; count as usize + 64];
    let size = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(count.max(0) as usize);
    pids.into_iter().filter(|pid| *pid > 0).map(|pid| pid as u32).collect()
}

fn process_info(pid: u32) -> Option<(u32, PathBuf)> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDTBSDINFO, 0,
        (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
    if read != size { return None; }
    Some((info.pbi_ppid, executable_path(pid)?))
}

fn members(bundles: &[(String, PathBuf)]) -> Vec<Member> {
    ScanGate::default().scan(bundles, process_ids(), Instant::now(), true)
}

/// Kernel events report programs the selected applications start. Their paths
/// must still be readable when handled; observed members survive process exit
/// so a later follow pass can add a rule for the next run.
#[derive(Default)]
struct Watch {
    /// Processes of the selected applications to watch, with their app.
    roots: Mutex<HashMap<u32, String>>,
    /// Programs started since the follow loop last looked.
    spawned: Mutex<Vec<Member>>,
    alive: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    ready: std::sync::atomic::AtomicBool,
}

fn child_pids(pid: u32) -> Vec<u32> {
    let mut pids = vec![0 as libc::pid_t; 256];
    let size = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let count = unsafe { libc::proc_listchildpids(pid as libc::pid_t, pids.as_mut_ptr().cast(), size) };
    pids.truncate(count.max(0) as usize);
    pids.into_iter().filter(|&p| p > 0).map(|p| p as u32).collect()
}

fn watch_processes(watch: Arc<Watch>, wake: Arc<(Mutex<bool>, std::sync::Condvar)>) {
    use std::sync::atomic::Ordering;
    let queue = unsafe { libc::kqueue() };
    if queue < 0 {
        return;
    }
    let register = |pid: u32| {
        let event = libc::kevent {
            ident: pid as usize,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_FORK | libc::NOTE_EXEC | libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        unsafe { libc::kevent(queue, &event, 1, std::ptr::null_mut(), 0, std::ptr::null()) == 0 }
    };
    let note = |pid: u32, app: &str| {
        let Some(path) = executable_path(pid) else { return };
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { return };
        if NOT_FOLLOWED.contains(&name.as_str()) {
            return;
        }
        if let Ok(mut spawned) = watch.spawned.lock() {
            if spawned.len() < 256 {
                spawned.push(Member { pid, app: app.to_owned(), name, path });
            }
        }
        let (flag, signal) = &*wake;
        if let Ok(mut flag) = flag.lock() {
            *flag = true;
            signal.notify_one();
        }
    };
    let mut watched: HashMap<u32, String> = HashMap::new();
    let mut events: Vec<libc::kevent> = vec![unsafe { std::mem::zeroed() }; 64];
    while watch.alive.load(Ordering::Relaxed) {
        let roots = watch.roots.lock().map(|r| r.clone()).unwrap_or_default();
        for (pid, app) in roots {
            if !watched.contains_key(&pid) && register(pid) {
                watched.insert(pid, app);
            }
        }
        #[cfg(test)]
        watch.ready.store(!watched.is_empty(), Ordering::Release);
        let timeout = libc::timespec { tv_sec: 1, tv_nsec: 0 };
        let count = unsafe { libc::kevent(queue, std::ptr::null(), 0, events.as_mut_ptr(), events.len() as libc::c_int, &timeout) };
        for event in events.iter().take(count.max(0) as usize) {
            let pid = event.ident as u32;
            let Some(app) = watched.get(&pid).cloned() else { continue };
            if event.fflags & libc::NOTE_EXEC != 0 {
                note(pid, &app);
            }
            if event.fflags & libc::NOTE_FORK != 0 {
                for child in child_pids(pid) {
                    if !watched.contains_key(&child) && register(child) {
                        watched.insert(child, app.clone());
                        // The child may have run its program already.
                        note(child, &app);
                    }
                }
            }
            if event.fflags & libc::NOTE_EXIT != 0 {
                watched.remove(&pid);
            }
        }
        if watched.len() > 8192 {
            watched.clear();
        }
    }
    unsafe { libc::close(queue) };
}

#[derive(Debug, PartialEq)]
enum Route {
    Tunnel,
    Direct,
    Block,
}

/// A connection line of the engine:
/// `[12:00:00] TCP node -> 1.2.3.4:443 via SOCKS5 127.0.0.1:1080`.
#[derive(Debug, PartialEq)]
struct FlowLine<'a> {
    protocol: &'a str,
    process: &'a str,
    destination: &'a str,
    port: &'a str,
    route: Route,
}

fn flow_line(line: &str) -> Option<FlowLine<'_>> {
    let (left, right) = line.split_once(" -> ")?;
    let left = left.trim_start();
    let left = if left.starts_with('[') { left.split_once("] ")?.1 } else { left };
    let (protocol, process) = left.split_once(' ')?;
    if !matches!(protocol, "TCP" | "UDP") {
        return None;
    }
    let (target, via) = right.split_once(" via ")?;
    let (destination, port) = target.rsplit_once(':')?;
    let route = match via {
        "Direct" => Route::Direct,
        "BLOCK" => Route::Block,
        proxy if proxy.starts_with("SOCKS") => Route::Tunnel,
        _ => return None,
    };
    let destination = destination.trim_start_matches('[').trim_end_matches(']');
    Some(FlowLine { protocol, process: process.trim(), destination, port, route })
}

/// The process of an engine line that went direct.
#[cfg(test)]
fn direct_process(line: &str) -> Option<&str> {
    flow_line(line).filter(|flow| flow.route == Route::Direct).map(|flow| flow.process)
}

/// Keep plain logs literal. Name hints and their provenance live in the structured journal.
fn describe_flow(flow: &FlowLine<'_>, app: Option<&str>) -> String {
    let verb = match flow.route {
        Route::Tunnel => "через туннель",
        Route::Direct => "напрямую",
        Route::Block => "заблокировано",
    };
    let who = match app {
        Some(app) if !flow.process.eq_ignore_ascii_case(app) && !flow.process.starts_with(app) => format!("{} ({app})", flow.process),
        _ => flow.process.to_owned(),
    };
    let target = if flow.destination == "unknown" { "неизвестный адрес".to_owned() } else { flow.destination.to_owned() };
    let port = if flow.port == "unknown" { String::new() } else { format!(":{}", flow.port) };
    format!("Соединение {verb}: {who} → {target}{port} {}", flow.protocol)
}

impl RedirectState {
    pub fn guard_active(&self) -> bool { self.guard }

    fn save_guard(&mut self) -> Result<(), String> {
        if !self.guard { return Ok(()); }
        let path=guard_path()?;
        if self.guard_lock.is_none() { self.guard_lock=Some(GuardLock::acquire(&path)?); }
        let plan=self.plan.as_ref().ok_or("Перехват не настроен")?;
        let mut ids=plan.ids.clone();
        ids.extend(self.followed.iter().map(|f|f.rule.clone()));
        let record=SavedGuard { schema:1, ids, host:plan.host.clone(),port:plan.port,udp:plan.udp,
            priority_udp_port:None,priority_udp_processes:vec![],app_routes:plan.app_routes.clone() };
        record.profile()?;
        secret_tunnel_session_control::storage::replace(&path,&serde_json::to_vec(&record).map_err(|e|e.to_string())?)
            .map_err(|e|format!("Не удалось сохранить защиту macOS: {e}"))
    }

    /// Reestablish control before starting SSH; a file alone is never readiness.
    pub fn recover_guard(&mut self, executable:&Path, logs:Arc<Mutex<Vec<String>>>,
        observations:Option<Arc<crate::connection_observations::Journal>>) -> Result<bool,String> {
        if self.child.is_some() { return Ok(self.guard); }
        let path=guard_path()?;
        let Some(record)=read_guard(&path)? else {return Ok(false)};
        if self.guard_lock.is_none() {self.guard_lock=Some(GuardLock::acquire(&path)?);}
        self.guard=true;
        let mut plan = record.plan();
        plan.observations = observations;
        self.start(executable,plan,logs,Selection::default())?;
        Ok(true)
    }

    /// Replace stale local ports without clearing extension rules between sessions.
    pub fn refresh_transport(&mut self,host:&str,port:u16,routes:Vec<(u16,Vec<String>)>) -> Result<(),String> {
        if !self.guard && self.child.is_none() { return Ok(()); }
        let plan=self.plan.as_mut().ok_or("Не найден сохранённый план перехвата")?;
        if self.child.is_some() && plan.host == host && plan.port == port && plan.app_routes == routes {
            return self.recheck_capture().map_err(|e| e.to_string());
        }
        plan.host=host.into();plan.port=port;plan.app_routes=routes;
        if self.child.is_none() {
            let value=self.profile()?;
            self.save_guard()?;
            self.progress=Arc::new(Mutex::new(Progress::default()));
            self.child=Some(self.spawn(&value)?);self.started=Some(Instant::now());
            Ok(())
        } else {self.reload()}
    }

    pub fn recheck_capture(&mut self) -> std::io::Result<()> {
        if let Some(input) = self.child.as_mut().and_then(|child| child.stdin.as_mut()) {
            input.write_all(b"verify\n")?;
        }
        Ok(())
    }

    pub fn stop_if_unprotected(&mut self) -> Result<(),String> {
        if self.guard {Ok(())} else {self.stop()}
    }

    pub fn preserve_for_exit(&mut self) -> Result<(),String> {
        if !self.guard {return self.stop()}
        self.end_watch();
        if let Some(mut child)=self.child.take() {
            // Protected EOF requests the same handoff if writing the command fails.
            if let Some(stdin) = child.stdin.as_mut() {
                let _ = writeln!(stdin, "{HANDOFF}");
            }
            drop(child.stdin.take());
            let deadline=Instant::now()+Duration::from_secs(3);
            loop {
                match child.try_wait() {
                    Ok(Some(exit)) if exit.success() => break,
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                    _ => return Err("Не подтверждено сохранение правил macOS после выхода".into()),
                }
            }
        }
        self.guard_lock=None;
        Ok(())
    }

    pub fn stop_for_reload(&mut self) -> Result<(),String> {
        if !self.guard {return self.stop()}
        // Retain exclusive ownership across a reconfiguration in the same GUI.
        let lock=self.guard_lock.take();
        let result=self.preserve_for_exit();
        self.guard_lock=lock;
        result
    }

    pub fn status(&mut self) -> RedirectStatus {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    self.child = None;
                    self.generation += 1;
                    self.end_watch();
                    let detail = self
                        .progress
                        .lock()
                        .map(|p| p.error.clone())
                        .unwrap_or_default();
                    self.error = if detail.is_empty() {
                        format!("Перехват macOS завершился: {exit}")
                    } else {
                        detail
                    };
                }
                Err(e) => self.error = e.to_string(),
                _ => {}
            }
        }
        if self.child.is_some()
            && self
                .started
                .is_some_and(|start| start.elapsed() > Duration::from_secs(330))
            && !self.progress.lock().map(|p| p.ready || p.recovering).unwrap_or(false)
        {
            let _ = self.preserve_for_exit();
            self.error = "Истекло время ожидания разрешения macOS. Проверьте Системные настройки → Конфиденциальность и безопасность".into();
        }
        let progress = self.progress.lock().unwrap_or_else(|p| p.into_inner());
        RedirectStatus {
            application_guard:self.guard.then(||json!({"active":true,"ready":self.child.is_some()&&progress.ready,
                "error":self.error,"kind":"macos_interception"})),
            running: self.child.is_some() && progress.ready,
            starting: self.child.is_some() && !progress.ready,
            pid: self.child.as_ref().map(Child::id),
            administrator: false,
            last_error: self.error.clone(),
            error_code: (!self.error.is_empty()).then_some(secret_tunnel_core::session_api::ErrorCode::OsCaptureFailed),
            component_available: false,
            tun_available: false,
            platform: "macos".into(),
            requires_administrator: false,
            supports_domains: false,
            setup_message: progress.message.clone(),
            domain_stats: DomainStats::default(),
            system_dns_protected: false,
            system_dns_blocking: false,
        }
    }

    /// Start interception. Programs the applications are already running are
    /// included from the start.
    pub fn start(
        &mut self,
        executable: &Path,
        plan: Plan,
        logs: Arc<Mutex<Vec<String>>>,
        selection: Selection,
    ) -> Result<u64, String> {
        if self.child.is_some() {
            return Err("Перехват уже запущен или ожидает разрешения macOS".into());
        }
        self.executable = Some(component(executable)?);
        self.scans = ScanGate::default();
        self.selection = selection;
        self.direct = Arc::default();
        self.followed.clear();
        self.logs = Some(logs);
        let follow = plan.follow;
        self.guard=plan.preserve_on_exit;
        self.plan = Some(plan);
        self.end_watch();
        if follow {
            self.begin_watch(Vec::new());
            // Programs followed earlier in this session, for applications
            // still selected, then the ones running now.
            let names: HashSet<&String> = self.selection.bundles.iter().map(|(name, _)| name).collect();
            let learned: Vec<Followed> = self.learned.iter().filter(|f| names.contains(&f.app)).cloned().collect();
            self.adopt(learned);
            let found = self.unfollowed(members(&self.selection.bundles));
            self.adopt(found);
        } else {
            self.refresh_related(members(&self.selection.bundles));
        }
        let value = self.profile()?;
        self.save_guard()?;
        self.progress = Arc::new(Mutex::new(Progress {
            message: "Ожидаем запуск расширения. При первом запуске разрешите ProxyBridge в настройках macOS".into(),
            ..Default::default()
        }));
        let child = self.spawn(&value)?;
        self.started = Some(Instant::now());
        self.child = Some(child);
        self.error.clear();
        self.generation += 1;
        Ok(self.generation)
    }

    fn profile(&self) -> Result<Value, String> {
        let plan = self.plan.as_ref().ok_or("Перехват не настроен")?;
        let mut ids = plan.ids.clone();
        ids.extend(self.followed.iter().map(|f| f.rule.clone()));
        profile_with_app_routes(
            &ids, &[], &plan.host, plan.port, plan.udp, &plan.app_routes,
        )
    }

    /// Start a guardian with a profile and read what it reports.
    fn spawn(&self, value: &Value) -> Result<Child, String> {
        let executable = self.executable.as_ref().ok_or("Не найден ProxyBridge")?;
        // The guardian watches our pipe. Protected EOF retains the rules;
        // only an explicit Stop may clear them after a GUI crash.
        let mut child = super::background_command(
            std::env::current_exe()
                .map_err(|e| e.to_string())?
                .to_str()
                .ok_or("Некорректный путь клиента")?,
        )
        .arg(GUARDIAN_ARG)
        .arg(executable)
        .args(if self.guard { &[KEEP_RULES_ARG][..] } else { &[][..] })
        .arg(CHECK_EXTENSION)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
        let mut payload = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        payload.push(b'\n');
        if let Err(e) = child
            .stdin
            .as_mut()
            .ok_or("Не открыт канал профиля")?
            .write_all(&payload)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e.to_string());
        }
        let logs = self.logs.clone().unwrap_or_default();
        if let Some(stdout) = child.stdout.take() {
            #[cfg(feature = "macos-discord-udp-test")]
            let trace_discord = discord_trace_enabled()
                || self.plan.as_ref().is_some_and(|p| !p.app_routes.is_empty());
            let progress = self.progress.clone();
            let logs = logs.clone();
            let direct = self.direct.clone();
            let related = self.related.clone();
            let wake = self.wake.clone();
            let observations = self.plan.as_ref().and_then(|p|p.observations.clone());
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if line.contains(" -> 192.0.2.1:") && flow_line(&line)
                        .is_some_and(|flow| matches!(flow.process, "secret-tunnel" | "dev.secrettunnel.desktop")) {
                        continue;
                    }
                    crate::embedded_ssh::app_usage::note_route(&line);
                    if let Some(flow) = flow_line(&line) {
                        #[cfg(feature = "macos-discord-udp-test")]
                        if trace_discord && is_discord_process(flow.process) {
                            eprintln!("DISCORD_ROUTE {line}");
                        }
                        let app = related.lock().ok().and_then(|r| r.get(flow.process).cloned());
                        if flow.route == Route::Direct {
                            let (flag, signal) = &*wake;
                            if let Ok(mut flag) = flag.lock() {
                                *flag = true;
                                signal.notify_one();
                            }
                            if let Ok(mut direct) = direct.lock() {
                                if direct.len() < 2048 || direct.contains_key(flow.process) {
                                    *direct.entry(flow.process.to_owned()).or_default() += 1;
                                }
                            }
                            // Other programs going direct is the normal case.
                            if app.is_none() {
                                continue;
                            }
                        }
                        if let Some(journal) = &observations { journal.current_scope().interceptor(&line); }
                        super::log_line(&logs, describe_flow(&flow, app.as_deref()));
                        continue;
                    }
                    let lifecycle = matches!(line.as_str(), RECOVERING | VERIFYING | UNCONFIRMED) || line.starts_with("Extension:")
                        || line.starts_with("Network configuration:")
                        || line == READY
                        || line == "Rules cleared, tunnel stopped.";
                    if lifecycle {
                        if let Ok(mut p) = progress.lock() {
                            p.lifecycle(&line);
                        }
                    }
                    super::log_line(&logs, format!("Redirect macOS: {line}"));
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let progress = self.progress.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if line.starts_with("ERROR:") {
                        if let Ok(mut p) = progress.lock() {
                            p.error = line.chars().take(1200).collect();
                        }
                    }
                    super::log_line(&logs, format!("Redirect macOS: {line}"));
                }
            });
        }
        Ok(child)
    }

    /// Apply the current rules without dropping connections: the running
    /// CLI is killed without cleanup, so the extension keeps its tunnel and
    /// rules, and a new CLI replaces only the rules (about a second).
    fn reload(&mut self) -> Result<(), String> {
        let value = self.profile()?;
        self.save_guard()?;
        let Some(mut old) = self.child.take() else {
            return Err("Перехват не запущен".into());
        };
        if let Some(stdin) = old.stdin.as_mut() {
            let _ = stdin.write_all(format!("{HANDOFF}\n").as_bytes());
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while !matches!(old.try_wait(), Ok(Some(_))) {
            if Instant::now() >= deadline {
                let _ = old.kill();
                let _ = old.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // The rules are still active; the new CLI only replaces them.
        self.progress = Arc::new(Mutex::new(Progress {
            ready: false,
            message: "Обновляем правила macOS; предыдущие правила остаются в расширении".into(),
            ..Default::default()
        }));
        let child = self.spawn(&value)?;
        self.child = Some(child);
        self.started=Some(Instant::now());
        Ok(())
    }

    /// Programs of the selected applications that no rule covers yet.
    fn unfollowed(&mut self, mut members: Vec<Member>) -> Vec<Followed> {
        if let Some(watch) = &self.watch {
            if let Ok(mut roots) = watch.roots.lock() {
                roots.clear();
                roots.extend(members.iter().map(|m| (m.pid, m.app.clone())));
            }
            // Programs that started, and perhaps already exited, since the last look.
            if let Ok(mut spawned) = watch.spawned.lock() {
                members.append(&mut spawned);
            }
        }
        if let Ok(mut related) = self.related.lock() {
            related.clear();
            related.extend(members.iter().map(|m| (m.name.clone(), m.app.clone())));
        }
        let mut found: Vec<Followed> = Vec::new();
        for member in members {
            if NOT_FOLLOWED.contains(&member.name.as_str()) || self.selection.covered.contains(&member.name.to_ascii_lowercase()) {
                continue;
            }
            let identity = self
                .identities
                .entry(member.path.clone())
                .or_insert_with(|| crate::macos_apps::signing_identifier(&member.path))
                .clone();
            if identity.as_deref().is_some_and(|id| self.selection.covered.contains(&id.to_ascii_lowercase())) {
                continue;
            }
            let rule = identity
                .filter(|id| validate_ids(std::slice::from_ref(id)).is_ok())
                .or_else(|| Some(member.name.clone()).filter(|n| validate_ids(std::slice::from_ref(n)).is_ok()));
            let Some(rule) = rule else { continue };
            if !found.iter().any(|f| f.rule == rule) {
                found.push(Followed { app: member.app, process: member.name, rule });
            }
        }
        found
    }

    fn refresh_related(&mut self, members: Vec<Member>) {
        if let Ok(mut related) = self.related.lock() {
            related.clear();
            related.extend(members.into_iter().map(|m| (m.name, m.app)));
        }
    }

    /// A rule matches a program by signing identifier or by file name, so
    /// only the rule itself is covered: another program with the same file
    /// name but a different signature is not.
    fn adopt(&mut self, found: Vec<Followed>) {
        for followed in found {
            if !self.selection.covered.insert(followed.rule.to_ascii_lowercase()) {
                continue;
            }
            if !self.learned.contains(&followed) {
                self.learned.push(followed.clone());
            }
            self.followed.push(followed);
        }
    }

    fn begin_watch(&mut self, roots: Vec<Member>) {
        let watch = Arc::new(Watch::default());
        if let Ok(mut watched) = watch.roots.lock() {
            watched.extend(roots.into_iter().map(|m| (m.pid, m.app)));
        }
        watch.alive.store(true, std::sync::atomic::Ordering::Relaxed);
        let (thread_watch, wake) = (watch.clone(), self.wake.clone());
        std::thread::spawn(move || watch_processes(thread_watch, wake));
        self.watch = Some(watch);
    }

    // Restore the exact persisted rules first. Bundle discovery can then run
    // outside the redirect lock without delaying protection or the UI.
    pub fn restored_selection(&self, selected: &[String]) -> Option<(u64, Vec<String>)> {
        let plan = self.plan.as_ref()?;
        if !self.guard || self.child.is_none() || plan.follow { return None; }
        let ids: Vec<_> = selected.iter()
            .filter(|id| plan.ids.iter().any(|saved| saved.eq_ignore_ascii_case(id)))
            .cloned().collect();
        (!ids.is_empty()).then_some((self.generation, ids))
    }

    pub fn resume_following(&mut self, generation: u64, bundles: Vec<(String, PathBuf)>) -> bool {
        if generation != self.generation || !self.guard || self.child.is_none()
            || self.watch.is_some() || bundles.is_empty() { return false; }
        let Some(plan) = self.plan.as_mut() else { return false };
        if plan.follow { return false; }
        plan.follow = true;
        self.selection = Selection {
            bundles,
            covered: plan.ids.iter().map(|id| id.to_ascii_lowercase()).collect(),
        };
        // Observe forks even while the recovered CLI is awaiting readiness.
        self.begin_watch(members(&self.selection.bundles));
        true
    }

    fn end_watch(&mut self) {
        if let Some(watch) = self.watch.take() {
            watch.alive.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Lets the follow loop sleep until a connection goes direct.
    pub fn waker(&self) -> Arc<(Mutex<bool>, std::sync::Condvar)> {
        self.wake.clone()
    }

    /// One pass of following the applications: give new programs a rule
    /// and apply it without dropping connections. Returns what was added.
    pub fn follow(&mut self, generation: u64, event: bool) -> Option<Vec<Followed>> {
        if generation != self.generation || self.child.is_none() {
            return None;
        }
        let controlled = self.progress.lock().map(|p| p.controlled).unwrap_or(false);
        if !controlled || self.selection.bundles.is_empty() {
            return Some(Vec::new());
        }
        let ids = process_ids();
        if ids.is_empty() {
            return Some(Vec::new());
        }
        let live = self.scans.scan(&self.selection.bundles, ids, Instant::now(), event);
        if !self.plan.as_ref().is_some_and(|plan| plan.follow) {
            self.refresh_related(live);
            return Some(Vec::new());
        }
        let found = self.unfollowed(live);
        if found.is_empty() {
            return Some(Vec::new());
        }
        self.adopt(found.clone());
        if let Err(error) = self.reload() {
            self.error = format!("Не удалось обновить правила перехвата: {error}");
            if let Some(logs) = &self.logs {
                super::log_line(logs, format!("Перехват: ошибка обновления правил: {error}"));
            }
            return None;
        }
        if let Some(logs) = &self.logs {
            let names: Vec<String> = found.iter().map(|f| format!("{} ({})", f.process, f.app)).collect();
            super::log_line(logs, format!("Перехват: без перезапуска добавлены {}", names.join(", ")));
        }
        Some(found)
    }

    pub fn followed(&self) -> Vec<Followed> {
        if self.child.is_none() {
            return Vec::new();
        }
        self.followed.clone()
    }

    /// Programs of the selected applications, or started by them, whose
    /// connections went direct because no rule names them. macOS reports a
    /// flow under the program's own signing identifier, not its parent's, so
    /// tools an application launches (node, uv, python, MCP servers) are not
    /// covered by the application's rule unless they are followed.
    pub fn leaks(&self) -> Vec<Leak> {
        if self.child.is_none() || self.selection.bundles.is_empty() {
            return Vec::new();
        }
        let direct = self.direct.lock().map(|d| d.clone()).unwrap_or_default();
        if direct.is_empty() {
            return Vec::new();
        }
        let mut leaks: HashMap<String, Leak> = HashMap::new();
        for member in members(&self.selection.bundles) {
            let Some(&flows) = direct.get(&member.name) else { continue };
            let rule = crate::macos_apps::signing_identifier(&member.path)
                .filter(|id| validate_ids(std::slice::from_ref(id)).is_ok())
                .or_else(|| Some(member.name.clone()).filter(|n| validate_ids(std::slice::from_ref(n)).is_ok()));
            let Some(rule) = rule else { continue };
            if self.selection.covered.contains(&rule.to_ascii_lowercase()) || self.selection.covered.contains(&member.name.to_ascii_lowercase()) {
                continue;
            }
            leaks.entry(rule.clone()).or_insert(Leak {
                app: member.app,
                process: member.name,
                path: member.path.to_string_lossy().into_owned(),
                rule,
                flows,
            });
        }
        let mut leaks: Vec<_> = leaks.into_values().collect();
        leaks.sort_by(|a, b| b.flows.cmp(&a.flows).then_with(|| a.rule.cmp(&b.rule)));
        leaks
    }

    pub fn stop(&mut self) -> Result<(), String> {
        // A new GUI can explicitly release rules left by a crashed predecessor.
        if self.child.is_none() && guard_path()?.exists() {
            let executable=super::load_config()?.settings.redirect_cli_path;
            let observations = self.plan.as_ref().and_then(|plan| plan.observations.clone());
            self.recover_guard(Path::new(if executable.is_empty(){EXECUTABLE}else{&executable}),self.logs.clone().unwrap_or_default(),observations)?;
        }
        if self.guard && self.child.is_some() {
            let deadline=Instant::now()+Duration::from_secs(15);
            while !self.progress.lock().map(|p|p.controlled).unwrap_or(false) {
                if self.child.as_mut().is_some_and(|c|matches!(c.try_wait(),Ok(Some(_)))) || Instant::now()>=deadline {
                    return Err("Не удалось подтвердить управление расширением. Защита macOS не снята; повторите остановку".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let Some(mut child) = self.child.take() else {
            if self.guard {return Err("Сначала восстановите управление защитой macOS, затем остановите её".into())}
            return Ok(());
        };
        self.generation += 1;
        self.end_watch();
        // EOF deliberately preserves protected rules. Only explicit Stop clears them.
        if self.guard {
            child.stdin.as_mut().ok_or("Не открыт канал остановки защиты macOS")?
                .write_all(format!("{STOP}\n").as_bytes()).map_err(|e|e.to_string())?;
        }
        drop(child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            match child.try_wait() {
                Ok(Some(exit)) if exit.success() => {
                    if self.guard {
                        match std::fs::remove_file(guard_path()?) {
                            Ok(()) => {},
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
                            Err(error) => return Err(format!("Не удалось удалить запись защиты macOS: {error}")),
                        }
                        self.guard=false;self.guard_lock=None;
                    }
                    self.error.clear();
                    return Ok(());
                }
                Ok(Some(exit)) => {
                    self.error = format!("Остановка перехвата macOS завершилась с ошибкой ({exit}). Проверьте ProxyBridge в системных настройках сети");
                    return Err(self.error.clone());
                }
                _ if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    self.error = "Не удалось подтвердить остановку расширения. Проверьте ProxyBridge в системных настройках сети".into();
                    return Err(self.error.clone());
                }
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}
impl Drop for RedirectState {
    fn drop(&mut self) {
        let _ = self.preserve_for_exit();
    }
}

/// Called before Tauri creates any windows. The parent supplies one compact JSON
/// line, then keeps stdin open for the lifetime of the routing session.
pub fn guardian_if_requested() -> bool {
    let args: Vec<_> = std::env::args_os().collect();
    if matches!(args.get(1).and_then(|s|s.to_str()),Some("--macos-guard-status"|"--macos-guard-stop")) {
        let result=(||->Result<Value,String>{
            let saved=read_guard(&guard_path()?)?.is_some();
            if args[1]=="--macos-guard-status" {
                return Ok(json!({"requested":saved,"ready":false,"note":"Файл сохраняет намерение; готовность расширения подтверждает только работающий контроллер"}));
            }
            if saved {
                let mut state=RedirectState::default();
                state.stop()?;
            }
            Ok(json!({"requested":false,"stopped":true}))
        })();
        match result {
            Ok(status)=>{println!("{status}");std::process::exit(0)},
            Err(error)=>{eprintln!("ERROR: {error}");std::process::exit(1)},
        }
    }
    if args.get(1).and_then(|s| s.to_str()) != Some(GUARDIAN_ARG) {
        return false;
    }
    let result = (|| -> Result<i32, String> {
        let executable = args.get(2).ok_or("Не указан ProxyBridge")?;
        let keep_rules=args.get(3).and_then(|s|s.to_str())==Some(KEEP_RULES_ARG);
        let mut input = BufReader::new(std::io::stdin());
        let mut payload = String::new();
        input
            .by_ref()
            .take(4 * 1024 * 1024)
            .read_line(&mut payload)
            .map_err(|e| e.to_string())?;
        if !payload.ends_with('\n') {
            return Err("Профиль отсутствует или слишком большой".into());
        }
        let mut profile: Value = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
        let probe = if args.iter().skip(3).any(|arg| arg == CHECK_EXTENSION) {
            let probe = capture::Probe::install(&mut profile)?;
            payload = serde_json::to_string(&profile).map_err(|e| e.to_string())? + "\n";
            Some(Arc::new(probe))
        } else { None };
        let (tx, rx) = mpsc::channel();
        let closed = tx.clone();
        std::thread::spawn(move || {
            loop {
                let mut line = String::new();
                let handoff = match input.read_line(&mut line) {
                    Ok(n) if n > 0 && line.trim() == "verify" => {
                        if closed.send(GuardianEvent::Recheck).is_err() { break; }
                        continue;
                    }
                    Ok(n) if n > 0 && line.trim() == STOP => false,
                    Ok(n) if n > 0 && line.trim() == HANDOFF => true,
                    _ => keep_rules,
                };
                let _ = closed.send(GuardianEvent::Control { handoff });
                break;
            }
        });
        supervise_cli(executable.to_str().ok_or("Некорректный путь ProxyBridge")?, payload.as_bytes(), tx, rx, probe)
    })();
    match result {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("ERROR: {e}");
            std::process::exit(1);
        }
    }
}

enum GuardianEvent {
    Control { handoff: bool },
    Changed(u32),
    WatchFailed(u32),
    Verify(u32),
    Recheck,
    Checked(u32, u64, Option<bool>),
}

fn watch_cli(pid: u32, tx: mpsc::Sender<GuardianEvent>) -> bool {
    // A stopped process can also wake waitid. The owner must use try_wait
    // before treating this notification as an exit or blocking on a pipe.
    std::thread::Builder::new().name("proxy-exit".into()).spawn(move || {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::uninit();
        loop {
            let rc = unsafe {
                libc::waitid(libc::P_PID, pid, info.as_mut_ptr(),
                    libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT)
            };
            if rc == 0 {
                let _ = tx.send(GuardianEvent::Changed(pid));
                break;
            }
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                let _ = tx.send(GuardianEvent::WatchFailed(pid));
                break;
            }
        }
    }).is_ok()
}

fn cli_stopped(pid: u32) -> bool {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as libc::c_int;
    let read = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDTBSDINFO, 0,
        (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
    read == size && info.pbi_status == libc::SSTOP
}

fn supervise_cli(executable: &str, payload: &[u8], tx: mpsc::Sender<GuardianEvent>,
                 rx: mpsc::Receiver<GuardianEvent>, probe: Option<Arc<capture::Probe>>) -> Result<i32, String> {
    use GuardianEvent::*;
    use std::os::unix::process::ExitStatusExt;
    let mut attempts = std::collections::VecDeque::new();
    let mut health = capture::Health::default();
    loop {
        let mut cli =
            super::background_command(executable)
                .args(["--cli", "--profile", "-", "--verbose", "3"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
        let sent = cli
            .stdin
            .take()
            .ok_or("Не открыт канал ProxyBridge")?
            .write_all(payload);
        if let Err(e) = sent {
            let _ = terminate_cli(&mut cli);
            return Err(e.to_string());
        }
        let observed = Arc::new(Mutex::new((false, false)));
        let output_state = observed.clone();
        let output = cli.stdout.take().ok_or("Не открыт stdout ProxyBridge")?;
        let notify = tx.clone();
        let pid = cli.id();
        let verify = probe.is_some();
        let output_reader = std::thread::spawn(move || {
            let mut writer = std::io::stdout();
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(mut state) = output_state.lock() {
                    if line == READY {
                        state.0 = true;
                    }
                    if line == "Rules cleared, tunnel stopped." {
                        state.1 = true;
                    }
                }
                // A dead GUI closes stdout too. Continue draining until CLI
                // cleanup completes instead of exiting on a broken parent pipe.
                if verify && line == READY {
                    let _ = writeln!(writer, "{VERIFYING}");
                    let _ = notify.send(Verify(pid));
                    continue;
                }
                let _ = writeln!(writer, "{line}");
                let _ = writer.flush();
            }
        });
        let mut polling = !watch_cli(cli.id(), tx.clone());
        let mut stopped_at = None;
        let mut ready_by = (!attempts.is_empty()).then(|| Instant::now() + Duration::from_secs(12));
        let mut check_at = None;
        let mut confirmed = false;
        let mut revision = 0u64;
        let mut checking = false;
        let mut unexpected = false;
        let outcome = loop {
            let now = Instant::now();
            let timeout = [stopped_at, ready_by, check_at.filter(|_| stopped_at.is_none()), polling.then(|| now + Duration::from_millis(50))]
                .into_iter().flatten().min();
            let event = match timeout {
                Some(deadline) => rx.recv_timeout(deadline.saturating_duration_since(now)).ok(),
                None => rx.recv().ok(),
            };
            match event {
                Some(Control { handoff: true }) => {
                    let _ = cli.kill();
                    let _ = cli.wait();
                    let _ = output_reader.join();
                    return Ok(0);
                }
                Some(Control { handoff: false }) => {
                    if cli_stopped(cli.id()) {
                        unsafe { libc::kill(cli.id() as i32, libc::SIGCONT); }
                    }
                    break terminate_cli(&mut cli);
                }
                Some(WatchFailed(id)) if id == pid => polling = true,
                Some(Changed(id)) if id == pid => stopped_at = Some(Instant::now() + Duration::from_secs(2)),
                Some(Verify(id)) if id == pid => check_at = Some(Instant::now()),
                Some(Recheck) if probe.is_some() && observed.lock().is_ok_and(|s| s.0) => {
                    // Ignore late results from before the wake, even with the same CLI.
                    revision = revision.wrapping_add(1);
                    health.observe(None);
                    confirmed = false;
                    let _ = writeln!(std::io::stdout(), "{VERIFYING}");
                    if !checking { check_at = Some(Instant::now()); }
                }
                Some(Checked(id, rev, result)) if id == pid => {
                    checking = false;
                    if rev != revision {
                        check_at = Some(Instant::now());
                        continue;
                    }
                    let repair = health.observe(result);
                    if result == Some(true) {
                        if !confirmed { let _ = writeln!(std::io::stdout(), "{READY}"); }
                        confirmed = true;
                    } else {
                        let _ = writeln!(std::io::stdout(), "{UNCONFIRMED}");
                        confirmed = false;
                    }
                    if repair {
                        let _ = cli.kill();
                        cli.wait().map_err(|e| e.to_string())?;
                        unexpected = true;
                        break Ok(1);
                    }
                    check_at = Some(Instant::now() + health.delay(result));
                }
                _ => {}
            }
            if let Some(exit) = cli.try_wait().map_err(|e| e.to_string())? {
                unexpected = exit.signal().is_some();
                break Ok(exit.code().unwrap_or(1));
            }
            let now = Instant::now();
            if check_at.is_some_and(|deadline| deadline <= now) && stopped_at.is_none() {
                check_at = None;
                if let Some(probe) = probe.clone() {
                    let result_tx = tx.clone();
                    if std::thread::Builder::new().name("capture-check".into()).spawn(move || {
                        let _ = result_tx.send(Checked(pid, revision, probe.check()));
                    }).is_err() {
                        check_at = Some(now + Duration::from_secs(10));
                    } else {
                        checking = true;
                    }
                }
            }
            if ready_by.is_some_and(|deadline| deadline <= now) {
                if !observed.lock().map_err(|e| e.to_string())?.0 {
                    let _ = cli.kill();
                    let _ = cli.wait();
                    break Err("ProxyBridge не подтвердил восстановление перехвата".into());
                }
                ready_by = None;
            }
            if polling && stopped_at.is_none() && cli_stopped(cli.id()) {
                stopped_at = Some(now + Duration::from_secs(2));
            }
            if stopped_at.is_some_and(|deadline| deadline <= now) {
                if cli_stopped(cli.id()) {
                    // Same handoff as rule reload. Only the owned CLI is killed.
                    cli.kill().map_err(|e| e.to_string())?;
                    cli.wait().map_err(|e| e.to_string())?;
                    unexpected = true;
                    break Ok(1);
                }
                stopped_at = None;
                if !polling { polling = !watch_cli(cli.id(), tx.clone()); }
            }
        };
        let _ = output_reader.join();
        let (ready, cleared) = *observed.lock().map_err(|e| e.to_string())?;
        if unexpected && ready && !cleared {
            let now = Instant::now();
            attempts.retain(|at| now.duration_since(*at) < Duration::from_secs(60));
            if attempts.len() >= 2 {
                return Err("Повторные сбои ProxyBridge. Проверьте перехват в настройках macOS".into());
            }
            attempts.push_back(now);
            let _ = writeln!(std::io::stdout(), "{RECOVERING}");
            continue;
        }
        // The CLI can exit zero even when its fallback missed the cleanup ACK.
        if outcome.as_ref().is_ok_and(|code| *code == 0) && ready && !cleared {
            return Err("ProxyBridge завершился без подтверждения очистки правил. Проверьте системные настройки сети".into());
        }
        return outcome;
    }
}

fn terminate_cli(cli: &mut Child) -> Result<i32, String> {
    if let Some(exit) = cli.try_wait().map_err(|e| e.to_string())? {
        return Ok(exit.code().unwrap_or(1));
    }
    // Child::kill is SIGKILL on Unix and would skip extension cleanup.
    if unsafe { libc::kill(cli.id() as i32, libc::SIGTERM) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if let Some(exit) = cli.try_wait().map_err(|e| e.to_string())? {
            return Ok(exit.code().unwrap_or(1));
        }
        if Instant::now() >= deadline {
            let _ = cli.kill();
            let _ = cli.wait();
            return Err(
                "ProxyBridge не подтвердил очистку правил. Проверьте системные настройки сети"
                    .into(),
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_scan_never_delays_new_processes_events_or_reconciliation() {
        let start = Instant::now();
        let mut scans = ScanGate::default();
        let pid = std::process::id();
        let bundle = [("Test".to_owned(), executable_path(pid).unwrap())];
        assert!(scans.scan(&[], vec![pid], start, false).is_empty());
        assert!(scans.unrelated.contains(&pid));
        assert_eq!(scans.scan(&bundle, vec![pid], start, true).len(), 1);
        assert!(!scans.unrelated.contains(&pid));
        assert_eq!(scans.scan(&bundle, vec![pid], start, false).len(), 1);
        scans.scan(&[], vec![pid], start, true);
        assert_eq!(scans.scan(&bundle, vec![pid], start + Duration::from_secs(5), false).len(), 1);
        scans.scan(&[], vec![pid], start, true);
        scans.scan(&[], vec![], start, false);
        assert_eq!(scans.scan(&bundle, vec![pid], start, false).len(), 1);
    }

    #[test]
    fn new_child_resolves_its_live_parent_on_an_incremental_pass() {
        let start = Instant::now();
        let pid = std::process::id();
        let mut scans = ScanGate::default();
        let bundles = [("Test".to_owned(), executable_path(pid).unwrap())];
        scans.scan(&bundles, vec![pid], start, false);
        let mut child = std::process::Command::new("/bin/sleep").arg("4").spawn().unwrap();
        let found = scans.scan(&bundles, vec![pid, child.id()], start + Duration::from_secs(1), false);
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!(scans.last_full, Some(start));
        assert!(found.iter().any(|m| m.pid == child.id() && m.app == "Test"));
    }

    #[test]
    fn ordinary_reconnect_checks_the_same_controller_without_replacing_rules() {
        let mut state = RedirectState::default();
        let mut plan = saved_guard().plan();
        plan.preserve_on_exit = false;
        state.plan = Some(plan);
        state.child = Some(std::process::Command::new("/bin/cat")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
        let pid = state.child.as_ref().unwrap().id();
        state.refresh_transport("127.0.0.1", 1080, saved_guard().routes()).unwrap();
        let child = state.child.take().unwrap();
        assert_eq!(child.id(), pid);
        assert_eq!(child.wait_with_output().unwrap().stdout, b"verify\n");
        state.refresh_transport("127.0.0.1", 1080, saved_guard().routes()).unwrap();
        assert!(state.child.is_none());
    }

    #[test]
    fn offline_capture_can_still_be_explicitly_stopped() {
        let mut progress = Progress::default();
        assert!(!progress.controlled);
        for line in [VERIFYING, UNCONFIRMED] {
            progress.lifecycle(line);
            assert!(progress.controlled && !progress.ready);
        }
        progress.lifecycle(RECOVERING);
        assert!(!progress.controlled && !progress.ready);
        progress.lifecycle(READY);
        assert!(progress.controlled && progress.ready);
    }

    #[test]
    fn replacement_needs_its_own_ready_confirmation() {
        let mut progress = Progress::default();
        progress.lifecycle(READY);
        assert!(progress.ready);
        progress.lifecycle(RECOVERING);
        progress.lifecycle("Extension: starting");
        assert!(!progress.ready && progress.recovering);
        progress.lifecycle(READY);
        assert!(progress.ready && !progress.recovering);
    }

    #[test]
    fn separate_media_and_game_keep_background_on_main() {
        let ids = ["org.chat","org.chat.helper","org.game","org.steam"].map(String::from);
        let routes = vec![(1081,ids[..2].to_vec()),(1082,ids[2..3].to_vec())];
        let value = profile_with_app_routes(&ids,&[],"127.0.0.1",1080,true,&routes).unwrap();
        let proxies = &value["proxyConfigs"];
        let rules = &value["proxyRules"];
        assert_eq!(proxies.as_array().unwrap().len(),3);
        assert_eq!(rules[1]["action"],proxies[1]["id"]);
        assert_eq!(rules[3]["action"],proxies[1]["id"]);
        assert_eq!(rules[5]["action"],proxies[2]["id"]);
        assert_eq!(rules[7]["action"],proxies[0]["id"]);
        assert_eq!(rules[7]["protocol"],"BOTH");
        assert!(profile_with_app_routes(&ids,&[],"127.0.0.1",1080,true,&[routes[0].clone(),routes[0].clone()]).is_err());
    }

    fn saved_guard() -> SavedGuard {
        SavedGuard { schema:1,ids:vec!["org.example.Chat".into()],host:"127.0.0.1".into(),port:1080,
            udp:true,app_routes:vec![],priority_udp_port:Some(1081),priority_udp_processes:vec!["org.example.Chat".into()] }
    }
    #[test]
    fn saved_guard_reconstructs_only_local_proxies_and_exact_rules() {
        let value=saved_guard();
        let profile=value.profile().unwrap();
        assert_eq!(profile["proxyRules"][1]["protocol"],"UDP");
        assert_eq!(profile["proxyConfigs"][1]["port"],1081);
        assert_eq!(profile["dnsEnabled"],false,"upstream DNS proxy is not DNS-over-SSH");
        let encoded=serde_json::to_string(&value).unwrap();
        assert!(!encoded.contains("private_key") && !encoded.contains("password"));
        let mut bad=value.clone();bad.host="203.0.113.10".into();assert!(bad.profile().is_err());
        let mut bad=value.clone();bad.ids=vec!["*".into()];assert!(bad.profile().is_err());
        let mut bad=value.clone();bad.schema=2;assert!(bad.profile().is_err());
        let mut bad=value;bad.priority_udp_port=Some(1080);assert!(bad.profile().is_err());
    }
    #[test]
    fn restored_selection_resumes_only_saved_apps_and_rejects_stale_scans() {
        let mut state = RedirectState::default();
        state.guard = true;
        state.plan = Some(saved_guard().plan());
        let child = std::process::Command::new("/bin/sleep").arg("5").spawn().unwrap();
        state.child = Some(child);
        let (generation, ids) = state.restored_selection(&["org.example.chat".into(), "other".into()]).unwrap();
        assert_eq!(ids, ["org.example.chat"]);
        let bundles = vec![("Chat".into(), std::env::current_exe().unwrap())];
        assert!(!state.resume_following(generation+1, bundles.clone()));
        assert!(state.resume_following(generation, bundles.clone()));
        assert!(!state.resume_following(generation, bundles));
        assert!(state.selection.covered.contains("org.example.chat"));
        assert!(state.plan.as_ref().unwrap().follow);
        assert_eq!(state.watch.as_ref().unwrap().roots.lock().unwrap()
            .get(&std::process::id()).map(String::as_str), Some("Chat"));
        state.end_watch();
        let mut child = state.child.take().unwrap();
        let _ = child.kill();
        child.wait().unwrap();
    }

    #[test]
    fn guard_lock_and_file_do_not_trust_symlinks_or_loose_permissions() {
        use std::os::unix::fs::{symlink,PermissionsExt};
        let directory=tempfile::tempdir().unwrap();let path=directory.path().join("guard.json");
        let lock=GuardLock::acquire(&path).unwrap();
        assert!(GuardLock::acquire(&path).is_err());
        drop(lock);let lock=GuardLock::acquire(&path).unwrap();drop(lock);
        secret_tunnel_session_control::storage::replace(&path,&serde_json::to_vec(&saved_guard()).unwrap()).unwrap();
        assert!(read_guard(&path).unwrap().is_some());
        std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_guard(&path).is_err());
        let alias=directory.path().join("alias.json");symlink(&path,&alias).unwrap();
        assert!(read_guard(&alias).is_err());
        std::fs::remove_file(path.with_extension("lock")).unwrap();
        symlink(&path,path.with_extension("lock")).unwrap();
        assert!(GuardLock::acquire(&path).is_err());
    }
    #[test]
    fn system_clients_are_ordinary_selected_apps() {
        let config = profile(&["com.apple.ssh".into()], &[], "127.0.0.1", 1080, true).unwrap();
        let rules = config["proxyRules"].as_array().unwrap();
        assert!(!rules[0]["processNames"].as_str().unwrap().contains("com.apple.ssh"));
        assert_eq!(rules[1]["processNames"], "com.apple.ssh");
        assert_eq!(rules[1]["action"], PROXY_ID);
    }

    #[test]
    fn exact_rules_bypass_transport_and_block_unsupported_udp() {
        let p = profile(&["org.example.App".into()], &[], "127.0.0.1", 1080, false).unwrap();
        let r = p["proxyRules"].as_array().unwrap();
        assert!(!r[0]["processNames"]
            .as_str()
            .unwrap()
            .contains("com.apple.ssh"));
        assert_eq!(r[1]["action"], PROXY_ID);
        assert_eq!(r[1]["protocol"], "TCP");
        assert_eq!(r[2]["action"], "BLOCK");
        assert_eq!(r[2]["protocol"], "UDP");
        assert_eq!(r.last().unwrap()["action"], "DIRECT");
        assert_eq!(p["dnsEnabled"], false);
        let embedded = profile(&["org.example.App".into()], &[], "::1", 1080, true).unwrap();
        assert_eq!(embedded["proxyRules"][1]["protocol"], "BOTH");
        assert_eq!(embedded["proxyRules"].as_array().unwrap().len(), 3);
    }
    #[test]
    fn only_marked_udp_uses_the_second_proxy() {
        let ids = ["com.hnc.Discord", "com.hnc.Discord.helper.Renderer", "org.example.App"].map(str::to_owned);
        let p = profile_with_priority_udp(&ids, &[], "127.0.0.1", 1080, true, Some((1081, &ids[..2]))).unwrap();
        let rules = p["proxyRules"].as_array().unwrap();
        for pair in rules[1..5].chunks_exact(2) {
            assert_eq!(pair[0]["processNames"], pair[1]["processNames"]);
            assert_eq!(pair[0]["protocol"], "UDP");
            assert_eq!(pair[0]["action"], PRIORITY_UDP_PROXY_ID);
            assert_eq!(pair[1]["protocol"], "TCP");
            assert_eq!(pair[1]["action"], PROXY_ID);
        }
        assert_eq!(rules[5]["protocol"], "BOTH");
        assert_eq!(rules[5]["action"], PROXY_ID);
        assert_eq!(p["proxyConfigs"][1]["port"], 1081);
        assert!(profile_with_priority_udp(&ids, &[], "127.0.0.1", 1080, false, Some((1081, &ids[..2]))).is_err());
        assert!(profile_with_priority_udp(&ids, &[], "127.0.0.1", 1080, true, Some((1080, &ids[..2]))).is_err());
    }
    #[test]
    fn rejects_broad_rules_transport_and_public_socks() {
        // Standalone signed tools need not have a reverse-DNS bundle ID.
        assert!(validate_ids(&["ShipIt".into(), "chrome_crashpad_handler".into()]).is_ok());
        for id in [
            "*",
            "com.example.*",
            "com.a;com.b",
            "Discord.exe/path",
            "com..app",
            "dev.secrettunnel.desktop",
        ] {
            assert!(validate_ids(&[id.into()]).is_err(), "{id}");
        }
        assert!(profile(&["org.example.App".into()], &[], "0.0.0.0", 1080, true).is_err());
        assert!(profile(&[], &[], "127.0.0.1", 1080, true).is_err());
        let domain = secret_tunnel_routing::DomainRule {
            id: "test".into(),
            pattern: "example".into(),
            enabled: true,
            action: secret_tunnel_routing::DomainAction::Tunnel,
        };
        assert!(profile(
            &["org.example.App".into()],
            &[domain],
            "127.0.0.1",
            1080,
            true
        )
        .is_err());
    }
    #[test]
    fn processes_are_read_from_the_kernel_with_their_parents() {
        assert!(process_ids().contains(&std::process::id()));
        let (parent, path) = process_info(std::process::id()).expect("this test process");
        assert_eq!(Some(path.clone()), std::env::current_exe().ok());
        assert_eq!(parent, std::os::unix::process::parent_id());
    }

    #[test]
    fn process_watch_fixture() {
        if std::env::var_os("ST_MACOS_PROCESS_WATCH_FIXTURE").is_none() {
            return;
        }
        use std::io::Read;
        std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
    }

    #[test]
    fn observed_programs_remain_reported_after_they_exit() {
        let watch = Arc::new(Watch::default());
        watch.alive.store(true, std::sync::atomic::Ordering::Relaxed);
        watch.roots.lock().unwrap().insert(std::process::id(), "Test".into());
        let wake: Arc<(Mutex<bool>, std::sync::Condvar)> = Arc::default();
        let thread = { let (w, k) = (watch.clone(), wake.clone()); std::thread::spawn(move || watch_processes(w, k)) };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !watch.ready.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !watch.ready.load(std::sync::atomic::Ordering::Acquire) {
            watch.alive.store(false, std::sync::atomic::Ordering::Relaxed);
            thread.join().unwrap();
            panic!("Process watcher did not register its root");
        }
        // Keep the path readable until observed, then check retention after exit.
        // An immediately reaped `true` races libproc on a busy CI runner.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "macos_redirect::tests::process_watch_fixture", "--nocapture"])
            .env("ST_MACOS_PROCESS_WATCH_FIXTURE", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let seen = loop {
            let seen = watch.spawned.lock().unwrap().iter().any(|m| m.pid == child.id() && m.app == "Test");
            if seen || Instant::now() > deadline {
                break seen;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        drop(child.stdin.take());
        let status = child.wait().unwrap();
        watch.alive.store(false, std::sync::atomic::Ordering::Relaxed);
        thread.join().unwrap();
        assert!(seen, "{:?}", watch.spawned.lock().unwrap().iter().map(|m| m.name.clone()).collect::<Vec<_>>());
        assert!(status.success());
        assert!(watch.spawned.lock().unwrap().iter().any(|m| m.pid == child.id() && m.app == "Test"));
        assert!(*wake.0.lock().unwrap());
    }

    #[test]
    fn a_rule_covers_its_identifier_not_every_program_with_that_name() {
        let mut state = RedirectState::default();
        state.adopt(vec![Followed { app: "Claude".into(), process: "python".into(), rule: "python-0123abcd".into() }]);
        assert!(state.selection.covered.contains("python-0123abcd"));
        // Homebrew's Python has another signature and still needs its own rule.
        assert!(!state.selection.covered.contains("python"));
        // Adopting the same rule twice keeps one entry.
        state.adopt(vec![Followed { app: "Claude".into(), process: "python".into(), rule: "python-0123abcd".into() }]);
        assert_eq!(state.followed.len(), 1);
        assert_eq!(state.learned.len(), 1);
    }

    #[test]
    fn the_executable_of_a_running_process_is_found() {
        assert_eq!(executable_path(std::process::id()), std::env::current_exe().ok());
    }

    #[test]
    fn direct_lines_name_their_process() {
        assert_eq!(direct_process("[12:00:01] TCP node -> 1.2.3.4:443 via Direct"), Some("node"));
        assert_eq!(direct_process("[12:00:01] UDP Codex (Renderer) -> 1.2.3.4:53 via Direct"), Some("Codex (Renderer)"));
        assert_eq!(direct_process("[12:00:01] TCP node -> 1.2.3.4:443 via SOCKS5 127.0.0.1:1080"), None);
        assert_eq!(direct_process("Redirecting traffic. Press Ctrl+C to stop."), None);
    }

    #[test]
    fn a_program_started_by_a_selected_app_that_went_direct_is_a_leak() {
        // This test process stands in for a tool the selected app started.
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_str().unwrap().to_owned();
        let mut state = RedirectState::default();
        // Not running: nothing to report.
        assert!(state.leaks().is_empty());
        state.child = Some(std::process::Command::new("/bin/sleep").arg("5").spawn().unwrap());
        state.direct.lock().unwrap().insert(name.clone(), 3);
        // The test binary lives under target/; treat that directory as the app.
        let bundle = me.parent().unwrap().to_path_buf();
        state.selection = Selection { bundles: vec![("Test".into(), bundle)], covered: HashSet::new() };
        let leaks = state.leaks();
        let _ = state.child.take().map(|mut c| { let _ = c.kill(); c.wait() });
        assert!(leaks.iter().any(|leak| leak.process == name && leak.flows == 3 && leak.app == "Test"), "{leaks:?}");
    }

    #[test]
    fn connection_lines_are_parsed_and_described() {
        let flow = flow_line("[14:15:49] TCP Discord Helper (Renderer) -> 162.159.135.232:443 via SOCKS5 127.0.0.1:1080").unwrap();
        assert_eq!(flow, FlowLine { protocol: "TCP", process: "Discord Helper (Renderer)", destination: "162.159.135.232", port: "443", route: Route::Tunnel });
        assert_eq!(describe_flow(&flow, Some("Discord")), "Соединение через туннель: Discord Helper (Renderer) → 162.159.135.232:443 TCP");
        let flow = flow_line("[14:15:49] UDP node -> [2606:4700::1]:53 via Direct").unwrap();
        assert_eq!((flow.destination, &flow.route), ("2606:4700::1", &Route::Direct));
        assert_eq!(describe_flow(&flow, Some("ChatGPT")), "Соединение напрямую: node (ChatGPT) → 2606:4700::1:53 UDP");
        let flow = flow_line("[14:15:49] UDP x -> unknown:unknown via BLOCK").unwrap();
        assert_eq!(describe_flow(&flow, None), "Соединение заблокировано: x → неизвестный адрес UDP");
        assert!(flow_line("Profile \"Secret Tunnel\": 1 proxies, 3 rules applied").is_none());
    }

    #[test]
    fn programs_of_a_selected_app_without_a_rule_are_followed() {
        // This test binary stands in for a tool the selected app started.
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_str().unwrap().to_owned();
        let mut state = RedirectState::default();
        state.selection = Selection { bundles: vec![("Test".into(), me.parent().unwrap().to_path_buf())], covered: HashSet::new() };
        let found = state.unfollowed(members(&state.selection.bundles));
        let mine = found.iter().find(|f| f.process == name).expect("the running test binary");
        assert_eq!(mine.app, "Test");
        assert_eq!(state.related.lock().unwrap().get(&name).map(String::as_str), Some("Test"));
        // Once adopted it is covered and not found again.
        state.adopt(found);
        assert!(state.unfollowed(members(&state.selection.bundles)).iter().all(|f| f.process != name));
    }

    #[test]
    fn graceful_stop_sends_sigterm_instead_of_sigkill() {
        let mut cli = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "trap 'exit 0' TERM; echo ready; while :; do sleep 0.1; done",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(cli.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(terminate_cli(&mut cli).unwrap(), 0);
    }
}
