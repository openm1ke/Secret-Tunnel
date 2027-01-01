//! Isolated userspace WFP engine lifecycle and routing telemetry.
use secret_tunnel_routing::{DomainAction, DomainRule};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct RedirectState {
    #[cfg(windows)]
    tun: Option<crate::windows_tun::Session>,
    service_mode: bool,
    child: Option<Child>,
    dns_guard: Option<crate::windows_dns_guard::DnsGuard>,
    launch: Option<RedirectLaunch>,
    error: String,
    stats: Arc<Mutex<DomainStats>>,
}
#[derive(Clone)]
struct RedirectLaunch {
    executable: PathBuf,
    profile_path: PathBuf,
    value: Value,
    logs: Arc<Mutex<Vec<String>>>,
    hide_sensitive: bool,
    observations: Option<Arc<crate::connection_observations::Journal>>,
}
#[derive(Serialize)]
pub struct RedirectStatus {
    pub application_guard: Option<Value>,
    pub running: bool,
    pub starting: bool,
    pub platform: String,
    pub requires_administrator: bool,
    pub supports_domains: bool,
    pub setup_message: String,
    pub pid: Option<u32>,
    pub administrator: bool,
    pub last_error: String,
    pub error_code: Option<secret_tunnel_core::session_api::ErrorCode>,
    pub component_available: bool,
    pub tun_available: bool,
    pub domain_stats: DomainStats,
    pub system_dns_protected: bool,
    pub system_dns_blocking: bool,
}
#[derive(Clone, Default, Serialize)]
pub struct RuleStats {
    pub id: String,
    pub observed: u64,
    pub tunnel: u64,
    pub direct: u64,
}
#[derive(Clone, Default, Serialize)]
pub struct DomainStats {
    pub rules: Vec<RuleStats>,
    pub unknown: u64,
    pub events: u64,
    pub dropped_output_lines: u64,
    #[serde(skip)]
    patterns: Vec<(DomainRule, DomainPredicate)>,
}
// Keep compilation off the log reader's hot path without exposing Regex in JSON.
type DomainPredicate = Arc<dyn Fn(&str) -> bool + Send + Sync>;
impl DomainStats {
    fn from_profile(value: &Value) -> Self {
        let domains: Vec<DomainRule> =
            serde_json::from_value(value["SecretTunnelDomains"].clone()).unwrap_or_default();
        Self {
            rules: domains
                .iter()
                .map(|r| RuleStats {
                    id: r.id.clone(),
                    ..Default::default()
                })
                .collect(),
            patterns: domains
                .into_iter()
                .filter_map(|r| {
                    let re = secret_tunnel_routing::compile(&r.pattern).ok()?;
                    let predicate: DomainPredicate = Arc::new(move |d| re.is_match(d));
                    Some((r, predicate))
                })
                .collect(),
            ..Default::default()
        }
    }
    fn event(&mut self, line: &str) -> bool {
        if let Some((prefix, _)) = line.split_once(" output line(s) dropped") {
            if let Some(count) = prefix.strip_prefix('[').and_then(|n| n.parse::<u64>().ok()) {
                self.dropped_output_lines = self.dropped_output_lines.saturating_add(count);
            }
            return true;
        }
        let Some((_, body)) = line.split_once("[ST_ROUTE] ") else {
            return false;
        };
        let parts: Vec<_> = body.split_whitespace().collect();
        if parts.len() != 3 {
            return true;
        }
        let Ok(rule_id) = parts[0].parse::<usize>() else {
            return true;
        };
        self.events += 1;
        if parts[2] == "-" {
            self.unknown += 1;
            return true;
        }
        let hex = parts[2];
        if hex.len() > 510 || hex.len() % 2 != 0 || !hex.is_ascii() {
            return true;
        }
        let bytes: Option<Vec<u8>> = hex
            .as_bytes()
            .chunks_exact(2)
            .map(|b| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok())
            .collect();
        let Some(domain) = bytes
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|d| secret_tunnel_routing::normalize(&d).ok())
        else {
            return true;
        };
        for (i, ((rule, matches), stats)) in
            self.patterns.iter().zip(self.rules.iter_mut()).enumerate()
        {
            if matches(&domain) {
                stats.observed += 1;
                if rule.enabled && rule_id == i + 2 {
                    if parts[1] == "tunnel" {
                        stats.tunnel += 1;
                    } else if parts[1] == "direct" {
                        stats.direct += 1;
                    }
                }
            }
        }
        true
    }
}
pub fn administrator() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        extern "system" {
            fn IsUserAnAdmin() -> i32;
        }
        unsafe { IsUserAnAdmin() != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}
pub fn profile(
    processes: &[String],
    host: &str,
    port: u16,
    own_exe: &str,
) -> Result<Value, String> {
    if !host
        .parse::<std::net::IpAddr>()
        .map(|i| i.is_loopback())
        .unwrap_or(false)
        || port == 0
    {
        return Err("Перехват требует локальный SOCKS на loopback-адресе".into());
    }
    if processes.len() > 1024 {
        return Err("Максимум 1024 процесса".into());
    }
    let mut names = Vec::new();
    for process in processes {
        let name = process.trim().replace('/', "\\").to_lowercase();
        let b = name.as_bytes();
        let absolute = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
        let base = name.rsplit('\\').next().unwrap_or("");
        let valid_name = base.ends_with(".exe")
            && base
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '));
        let valid_path = if absolute {
            !name.chars().any(|c| {
                c.is_control() || matches!(c, '*' | '?' | ';' | ',' | '"' | '<' | '>' | '|')
            }) && !name[3..].contains(':')
                && !name[3..]
                    .split('\\')
                    .any(|p| p.is_empty() || matches!(p, "." | ".."))
        } else {
            !name.contains('\\') && !name.contains(':')
        };
        if name.len() > 250 || !valid_name || !valid_path {
            return Err(format!(
                "Укажите имя exe или полный локальный путь без масок: {process}"
            ));
        }
        if base == own_exe.to_lowercase()
            || base.starts_with("secrettunnel")
            || base.starts_with("secret-tunnel")
            || matches!(
                base,
                "proxybridge_cli.exe" | "proxybridge.exe" | "proxybridgesvc.exe"
            )
        {
            return Err("Нельзя перехватывать собственный транспорт или движок".into());
        }
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let rule = |name: &str, process: &str, action: &str| json!({"Name":name,"ProcessName":process,"TargetHosts":"*","TargetPorts":"*","TargetDomains":"*","Protocol":"BOTH","Action":action,"IsEnabled":true,"ProxyConfigId":1,"LocalhostViaProxy":false});
    let mut rules = vec![rule(
        "Transport bypass",
        &format!("{own_exe};ProxyBridge_CLI.exe;ProxyBridgeSvc.exe"),
        "DIRECT",
    )];
    let mut chunk = String::new();
    for name in names {
        if !chunk.is_empty() && chunk.len() + name.len() + 1 > 4096 {
            rules.push(rule("Selected applications", &chunk, "PROXY"));
            chunk.clear();
        }
        if !chunk.is_empty() {
            chunk.push(';');
        }
        chunk.push_str(&name);
    }
    if !chunk.is_empty() {
        rules.push(rule("Selected applications", &chunk, "PROXY"));
    }
    rules.push(rule("Other applications", "*", "DIRECT"));
    Ok(
        json!({"Version":"1.0","IsTrafficLoggingEnabled":true,"LocalhostViaProxy":false,"ProxyConfigs":[{"Id":1,"Name":"Secret Tunnel","Type":"SOCKS5","Host":host,"Port":port.to_string(),"Username":"","Password":"","SendDomainToProxy":true}],"ProxyRules":rules}),
    )
}
/// Selected applications take precedence over domain DIRECT exceptions in guard
/// mode. Keep the transport exemption first and dedicated app rules before shared ones.
pub fn guard_profile(mut value:Value)->Result<Value,String> {
    if value["SecretTunnelSystemDns"]!=true{return Err("Защита приложений требует системный DNS через SSH".into());}
    let all = value["SecretTunnelAllApps"] == true;
    let rules=value["ProxyRules"].as_array_mut().ok_or("Нет правил перехвата")?;
    let mut selected=Vec::new();let mut other=Vec::new();
    for rule in rules.drain(..) {
        if rule["Action"]=="PROXY" && rule["ProcessName"]!="*" {selected.push(rule)} else {other.push(rule)}
    }
    if selected.is_empty() && !all{return Err("Выберите приложения для защиты".into());}
    let transport=other.first().cloned().ok_or("Нет исключения транспорта")?;
    let mut ordered=vec![transport];ordered.extend(selected);ordered.extend(other.into_iter().skip(1));*rules=ordered;
    Ok(value)
}

pub fn route_all_apps(value: &mut Value) -> Result<(), String> {
    let rules = value["ProxyRules"].as_array_mut().ok_or("Нет правил перехвата")?;
    let transport = rules.first_mut().ok_or("Нет исключения транспорта")?;
    let names = transport["ProcessName"].as_str().ok_or("Нет имени транспорта")?;
    // The global mode uses embedded SSH. Other SSH clients are ordinary apps.
    transport["ProcessName"] = json!(names.split(';').filter(|name| *name != "ssh.exe").collect::<Vec<_>>().join(";"));
    let fallback = rules.last_mut().ok_or("Нет правила по умолчанию")?;
    if fallback["ProcessName"] != "*" || fallback["Action"] != "DIRECT" {
        return Err("Неверное правило перехвата по умолчанию".into());
    }
    fallback["Name"] = json!("All applications");
    fallback["Action"] = json!("PROXY");
    value["SecretTunnelAllApps"] = json!(true);
    Ok(())
}

pub fn domain_profile(
    processes: &[String],
    domains: &[DomainRule],
    host: &str,
    port: u16,
    own: &str,
) -> Result<Value, String> {
    domain_profile_with_priority_udp(processes, domains, host, port, own, None)
}

pub fn domain_profile_with_priority_udp(
    processes: &[String],
    domains: &[DomainRule],
    host: &str,
    port: u16,
    own: &str,
    priority_udp: Option<(u16, &[String])>,
) -> Result<Value, String> {
    let routes = priority_udp.map(|(p, ids)|vec![(p,ids.to_vec())]).unwrap_or_default();
    domain_profile_with_app_routes(processes,domains,host,port,own,&routes)
}

pub fn domain_profile_with_app_routes(
    processes: &[String], domains: &[DomainRule], host:&str, port:u16, own:&str, routes:&[(u16,Vec<String>)],
) -> Result<Value,String> {
    secret_tunnel_routing::validate(domains)?;
    let mut value = profile(processes, host, port, own)?;
    let rules = value["ProxyRules"].as_array_mut().unwrap();
    for (i, d) in domains.iter().enumerate() {
        rules.insert(i+1,json!({"Name":format!("Domain {}",d.id),"ProcessName":"*","TargetHosts":"*","TargetPorts":"*","TargetDomains":secret_tunnel_routing::encoded(&d.pattern),"Protocol":"BOTH","Action":if d.action==DomainAction::Tunnel {"PROXY"} else {"DIRECT"},"IsEnabled":d.enabled,"ProxyConfigId":1,"LocalhostViaProxy":false}));
    }
    let mut ports = std::collections::HashSet::from([port]);
    let original = rules.clone();
    for (index,(secondary, marked)) in routes.iter().enumerate() {
        let proxy_id = index + 2;
        if index >= 8 || *secondary == 0 || !ports.insert(*secondary) {
            return Err("Для второго SSH нужен отдельный локальный SOCKS".into());
        }
        let normalize = |name: &str| name.trim().replace('/', "\\").to_lowercase();
        let marked: std::collections::HashSet<_> = marked.iter().map(|name| normalize(name)).collect();
        // Only validated application names may select a dedicated SOCKS.
        // Both protocols take precedence over wildcard domain and main rules.
        let mut priority_rules = Vec::new();
        for rule in original.iter().skip(domains.len() + 1).filter(|r| r["Action"] == "PROXY") {
            let names = rule["ProcessName"].as_str().unwrap_or_default().split(';')
                .filter(|name| marked.contains(*name)).collect::<Vec<_>>().join(";");
            if names.is_empty() { continue; }
            let mut app_rule = rule.clone();
            app_rule["Name"] = json!("Dedicated app SSH");
            app_rule["ProcessName"] = json!(names);
            app_rule["ProxyConfigId"] = json!(proxy_id);
            priority_rules.push(app_rule);
        }
        if !priority_rules.is_empty() {
            value["ProxyRules"].as_array_mut().unwrap().splice(1..1, priority_rules);
            let proxies = value["ProxyConfigs"].as_array_mut().unwrap();
            let mut second = proxies[0].clone();
            second["Id"] = json!(proxy_id);
            second["Name"] = json!(format!("App SSH {proxy_id}"));
            second["Port"] = json!(secondary.to_string());
            proxies.push(second);
        }
    }
    value["SecretTunnelDomains"] = serde_json::to_value(domains).map_err(|e| e.to_string())?;
    Ok(value)
}
const DISCORD_CHANNELS: [(&str, &str); 3] = [
    ("Discord", "Discord.exe"),
    ("DiscordCanary", "DiscordCanary.exe"),
    ("DiscordPTB", "DiscordPTB.exe"),
];

#[cfg(any(windows, test))]
pub(crate) fn include_discord_updaters(
    processes: &[String],
    local_app_data: Option<&Path>,
) -> Vec<String> {
    let mut expanded = processes.to_vec();
    let Some(local_app_data) = local_app_data else { return expanded };
    let normalized = |value: &str| value.trim().replace('\\', "/").to_lowercase();
    for (directory, image) in DISCORD_CHANNELS {
        let root = local_app_data.join(directory);
        let updater = root.join("Update.exe");
        let Some(path) = updater.to_str().filter(|_| updater.is_file()) else { continue };
        let prefix = format!("{}/", normalized(&root.to_string_lossy()));
        let image = image.to_ascii_lowercase();
        let selected = processes.iter().any(|entry| {
            let entry = normalized(entry);
            if entry == image {
                return true;
            }
            let Some(relative) = entry.strip_prefix(&prefix) else { return false };
            relative == image || relative.split_once('/').is_some_and(|(version, executable)| {
                version.starts_with("app-") && executable == image
            })
        });
        if selected && !expanded.iter().any(|entry| normalized(entry) == normalized(path)) {
            expanded.push(path.to_owned());
        }
    }
    expanded
}

pub fn discord_processes() -> Vec<String> {
    let mut processes = vec!["Discord.exe".into()];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let root = Path::new(&local);
        for (directory, image) in DISCORD_CHANNELS.into_iter().skip(1) {
            if root.join(directory).is_dir() {
                processes.push(image.into());
            }
        }
        #[cfg(any(windows, test))]
        return include_discord_updaters(&processes, Some(root));
    }
    processes
}
impl RedirectState {
    #[cfg(test)]
    pub(crate) fn with_test_dns_guard(closed: Arc<std::sync::atomic::AtomicUsize>) -> Self {
        let mut state = Self::default();
        state.dns_guard = Some(crate::windows_dns_guard::DnsGuard::for_test(closed));
        state
    }

    pub fn status(&mut self) -> RedirectStatus {
        #[cfg(windows)]
        if self.tun.as_ref().is_some_and(|tun| tun.is_finished()) {
            let result = self.tun.take().expect("finished TUN session").finish();
            self.error = result.err().unwrap_or_else(|| "Перехват TUN завершился".into());
        }
        #[cfg(windows)]
        match secret_tunnel_windows_guard::probe() {
            Ok(Some(guard)) if guard.holds_filters() => {
                self.service_mode=true;
                return RedirectStatus{running:guard.ready,starting:!guard.ready,platform:"windows".into(),requires_administrator:true,
                    supports_domains:true,setup_message:if guard.dns_only {guard.error.clone()} else {"Защита работает в системной службе".into()},pid:guard.pid,
                    administrator:administrator(),last_error:guard.error.clone(),error_code:(!guard.ready && !guard.error.is_empty()).then_some(secret_tunnel_core::session_api::ErrorCode::OsCaptureFailed),component_available:true,tun_available:false,
                    domain_stats:DomainStats::default(),system_dns_protected:true,system_dns_blocking:!guard.ready,
                    application_guard:serde_json::to_value(guard).ok()};
            }
            Err(error) if self.service_mode => return RedirectStatus{running:false,starting:false,platform:"windows".into(),requires_administrator:true,
                supports_domains:true,setup_message:"Состояние службы защиты не подтверждено".into(),pid:None,
                administrator:administrator(),last_error:error.clone(),error_code:Some(secret_tunnel_core::session_api::ErrorCode::OsCaptureFailed),component_available:true,tun_available:false,domain_stats:DomainStats::default(),
                system_dns_protected:false,system_dns_blocking:false,application_guard:Some(json!({"active":false,"ready":false,"error":error}))},
            Ok(_) => self.service_mode=false,
            _=>{},
        }
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    self.error = format!("Движок перехвата завершился: {exit}");
                    self.child = None;
                }
                Err(e) => self.error = e.to_string(),
                _ => {}
            }
        }
        let tun = self.tun_running();
        RedirectStatus {
            application_guard:None,
            running: self.child.is_some() || tun,
            starting: false,
            platform: std::env::consts::OS.into(),
            requires_administrator: cfg!(windows),
            supports_domains: cfg!(windows) && !tun,
            setup_message: if tun { "Виртуальный адаптер TUN включён".into() } else { String::new() },
            pid: self.child.as_ref().map(Child::id),
            administrator: administrator(),
            last_error: self.error.clone(),
            error_code: (!self.error.is_empty()).then_some(secret_tunnel_core::session_api::ErrorCode::OsCaptureFailed),
            component_available: false,
            tun_available: false,
            domain_stats: self.stats.lock().map(|s| s.clone()).unwrap_or_default(),
            system_dns_protected: self.dns_guard.is_some(),
            system_dns_blocking: self.dns_guard.is_some() && self.child.is_none(),
        }
    }
    pub fn start(
        &mut self,
        executable: &Path,
        profile_path: &Path,
        value: &Value,
        logs: Arc<Mutex<Vec<String>>>,
        hide_sensitive: bool,
        observations: Option<Arc<crate::connection_observations::Journal>>,
    ) -> Result<(), String> {
        self.start_impl(executable, profile_path, value, logs, hide_sensitive, observations, false)
    }

    fn start_impl(
        &mut self,
        executable: &Path,
        profile_path: &Path,
        value: &Value,
        logs: Arc<Mutex<Vec<String>>>,
        hide_sensitive: bool,
        observations: Option<Arc<crate::connection_observations::Journal>>,
        explicit_dns_disable: bool,
    ) -> Result<(), String> {
        if self.status().running {
            return Err("Перехват уже запущен; остановите его перед изменением правил".into());
        }
        let system_dns = value["SecretTunnelSystemDns"].as_bool().unwrap_or(false);
        if self.dns_guard.is_some() && !system_dns && !explicit_dns_disable {
            return Err("Сначала остановите перехват, чтобы выключить защиту системного DNS".into());
        }
        let executable = Self::validate_component(executable, value)?;
        let directory = executable.parent().ok_or("Нет каталога движка")?;
        self.stats = Arc::new(Mutex::new(DomainStats::from_profile(value)));
        std::fs::write(
            profile_path,
            serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        self.launch = Some(RedirectLaunch {
            executable: executable.clone(), profile_path: profile_path.to_owned(), value: value.clone(),
            logs: logs.clone(), hide_sensitive, observations: observations.clone(),
        });
        if system_dns && self.dns_guard.is_none() {
            self.dns_guard = Some(crate::windows_dns_guard::DnsGuard::open(directory)?);
            super::log_line(&logs, "Защита системного DNS включена: прямой TCP/UDP порт 53 заблокирован");
        }
        let mut child =
            super::background_command(executable.to_str().ok_or("Некорректный путь движка")?)
                .args([
                    "--profile",
                    profile_path.to_str().ok_or("Некорректный путь профиля")?,
                    "--verbose",
                    "3",
                ])
                .current_dir(directory)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
        let (ready, result) = mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            let logs = logs.clone();
            let stats = self.stats.clone();
            let rules = value["ProxyRules"].as_array().cloned().unwrap_or_default();
            let main_port = value["ProxyConfigs"][0]["Port"].as_str().and_then(|p| p.parse().ok());
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    crate::embedded_ssh::app_usage::note_shared_route(&line, main_port);
                    if line.contains("ProxyBridge is running.") {
                        let _ = ready.send(());
                    }
                    if let Some(journal) = &observations { let scope=journal.current_scope(); scope.interceptor(&line); scope.rule_line(&line, &rules); }
                    if stats.lock().map(|mut s| s.event(&line)).unwrap_or(false) {
                        continue;
                    }
                    let message = if hide_sensitive {
                        if line.contains("ProxyBridge is running.") {
                            "Перехват приложений запущен".to_string()
                        } else if line.starts_with("[CONN]") {
                            format!(
                                "{} → адрес скрыт",
                                line.split(" -> ").next().unwrap_or("[CONN]")
                            )
                        } else {
                            continue;
                        }
                    } else {
                        line
                    };
                    super::log_line(&logs, format!("Redirect: {message}"));
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            super::attach_log_reader("Redirect error", stderr, logs);
        }
        self.child = Some(child);
        self.error.clear();
        if result.recv_timeout(Duration::from_secs(12)).is_err() {
            // A failed CLI must not remove the independently owned DNS filter.
            self.stop_child();
            self.error =
                "Движок не подтвердил запуск. Проверьте Runtime logs и комплект драйвера".into();
            return Err(self.error.clone());
        }
        Ok(())
    }

    fn validate_component(executable: &Path, value: &Value) -> Result<PathBuf, String> {
        if !cfg!(windows) {
            return Err("Перехват пока поддерживается только в Windows".into());
        }
        if !administrator() {
            return Err("Запустите Secret Tunnel от имени администратора".into());
        }
        Self::validate_component_files(executable, value)
    }

    pub(crate) fn validate_component_files(
        executable: &Path,
        value: &Value,
    ) -> Result<PathBuf, String> {
        let executable = executable
            .canonicalize()
            .map_err(|_| "Не найден ProxyBridge_CLI.exe".to_string())?;
        if executable.file_name().and_then(|n| n.to_str()) != Some("ProxyBridge_CLI.exe") {
            return Err("Ожидался ProxyBridge_CLI.exe".into());
        }
        let directory = executable.parent().ok_or("Нет каталога движка")?;
        for file in [
            "ProxyBridgeCore.dll",
            "WinDivert.dll",
            "WinDivert64.sys",
            "source-revision.txt",
        ] {
            if !directory.join(file).is_file() {
                return Err(format!("В комплекте отсутствует {file}"));
            }
        }
        let revision = std::fs::read_to_string(directory.join("source-revision.txt"))
            .map_err(|e| e.to_string())?;
        if !revision.contains("cb897b017a88a142ec803c3af138b0ad75c2ae12")
            || !revision.contains("Secret Tunnel patch: stdin stop + parent EOF cleanup.")
        {
            return Err(
                "Требуется адаптированный CLI с остановкой при закрытии Secret Tunnel".into(),
            );
        }
        if value["SecretTunnelDomains"]
            .as_array()
            .is_some_and(|r| !r.is_empty())
            && !revision.contains("domain-regex-v1")
        {
            return Err("Для доменов нужен комплект domain-regex-v1. Выберите новый компонент в разделе Приложения → Дополнительно".into());
        }
        if value["ProxyConfigs"].as_array().is_some_and(|proxies| proxies.len() > 1)
            && !revision.contains("webview-owner-v1")
        {
            return Err("Для второго SSH обновите компонент перехвата в разделе «Приложения» → «Дополнительно».".into());
        }
        if value["SecretTunnelFollowChildren"] == true
            && !revision.lines().any(|line| line.trim() == "windows-process-family-v1")
        {
            return Err("Для перехвата дочерних процессов выберите встроенный компонент перехвата или выключите эту настройку.".into());
        }
        if value["SecretTunnelAllApps"] == true
            && !revision.lines().any(|line| line.trim() == "windows-all-apps-v1")
        {
            return Err("Для режима всех приложений выберите обновлённый встроенный компонент перехвата.".into());
        }
        if value["SecretTunnelSystemDns"].as_bool().unwrap_or(false)
            && !revision.lines().any(|line| line.trim() == crate::windows_dns_guard::COMPONENT_MARKER) {
            return Err("Компонент не поддерживает защиту системного DNS. В разделе «Приложения» → «Дополнительно» очистите поле «Компонент перехвата», чтобы использовать встроенный комплект.".into());
        }
        Ok(executable)
    }

    /// Apply only DNS to the running profile; unrelated saved drafts must not
    /// silently change this session's application rules or SOCKS destination.
    pub fn apply_system_dns_setting(&mut self, enabled: bool) -> Result<bool, String> {
        if self.guard_active() {
            return if enabled {Ok(false)} else {Err("Сначала явно отключите защиту приложений".into())};
        }
        let running = self.status().running;
        if enabled == self.protects_system_dns() { return Ok(false); }
        if !running {
            // Enabling waits for interception; an explicit disable can always
            // release protection left behind by a dead CLI or failed startup.
            if !enabled {
                self.dns_guard.take();
                return Ok(true);
            }
            return Ok(false);
        }
        let mut launch = self.launch.clone().ok_or("Не найден профиль работающего перехвата")?;
        launch.value["SecretTunnelSystemDns"] = json!(enabled);
        let has_routes = launch.value["ProxyRules"].as_array().is_some_and(|rules| rules.iter().any(|rule| {
            rule["IsEnabled"].as_bool().unwrap_or(true)
                && matches!(rule["Action"].as_str(), Some("PROXY" | "BLOCK"))
        })) || launch.value["SecretTunnelDomains"].as_array().is_some_and(|rules| !rules.is_empty());
        if !enabled && !has_routes {
            self.stop();
            self.launch = Some(launch);
            return Ok(true);
        }
        // Validate and prepare before touching the old worker. Its rules stay
        // effective if the component or profile can no longer be loaded.
        let executable = Self::validate_component(&launch.executable, &launch.value)?;
        std::fs::write(&launch.profile_path, serde_json::to_vec_pretty(&launch.value).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if enabled && self.dns_guard.is_none() {
            self.dns_guard = Some(crate::windows_dns_guard::DnsGuard::open(executable.parent().ok_or("Нет каталога движка")?)?);
        }
        self.stop_child();
        let result = self.start_impl(&executable, &launch.profile_path, &launch.value, launch.logs.clone(),
            launch.hide_sensitive, launch.observations.clone(), !enabled);
        if let Err(error) = result {
            self.error = format!("Не удалось применить настройку DNS; действующая защита сохранена: {error}");
            return Err(self.error.clone());
        }
        if !enabled { self.dns_guard.take(); }
        super::log_line(&launch.logs, if enabled {"Защита системного DNS применена"} else {"Защита системного DNS выключена"});
        Ok(true)
    }
    pub fn stop(&mut self) {
        #[cfg(windows)]
        self.tun.take();
        if self.service_mode { return; } // GUI exit is not explicit policy release.
        self.stop_child();
        self.dns_guard.take();
    }
    pub fn protects_system_dns(&self) -> bool {
        self.dns_guard.is_some() || self.service_mode
    }
    pub fn stop_for_reload(&mut self) {
        #[cfg(windows)]
        self.tun.take();
        if self.service_mode { return; }
        self.stop_child();
    }
    pub fn guard_active(&self)->bool { self.service_mode }
    pub fn expect_guard(&mut self,expected:bool) {self.service_mode|=expected;}
    pub fn stop_checked(&mut self)->Result<(),String> {
        if self.tun_running() {
            self.stop();
            return Ok(());
        }
        self.disable_guard()?;
        self.stop();Ok(())
    }
    pub fn disable_guard(&mut self)->Result<(),String> {
        #[cfg(windows)]
        if self.service_mode || secret_tunnel_windows_guard::configured() || secret_tunnel_windows_guard::probe().ok().flatten().is_some_and(|s|s.holds_filters()) {
            secret_tunnel_windows_guard::release()?;
            self.service_mode=false;
        }
        Ok(())
    }
    #[cfg(windows)]
    pub fn start_guard(&mut self,executable:&Path,value:&Value,manifest:&str)->Result<(),String> {
        if self.child.is_some(){return Err("Сначала остановите обычный перехват".into());}
        secret_tunnel_windows_guard::validate_policy(value)?;
        let exe=Self::validate_component(executable,value)?;
        let root=exe.parent().ok_or("Нет каталога компонента")?;
        if !std::fs::read_to_string(root.join("source-revision.txt")).map_err(|e|e.to_string())?.lines().any(|l|l=="windows-strict-guard-v1") {
            return Err("Обновите встроенный компонент защиты Windows".into());
        }
        secret_tunnel_windows_guard::install(root,manifest)?;
        self.service_mode=true;
        secret_tunnel_windows_guard::request(&secret_tunnel_windows_guard::Request::Start{profile:value.clone()})?;
        self.dns_guard.take();self.error.clear();Ok(())
    }
    pub fn stop_if_unprotected(&mut self) {
        if self.dns_guard.is_none() && !self.tun_running() { self.stop(); }
    }
    fn tun_running(&self) -> bool {
        #[cfg(windows)]
        return self.tun.is_some();
        #[cfg(not(windows))]
        false
    }
    #[cfg(windows)]
    pub fn start_tun(&mut self, proxy: std::net::SocketAddr, peer: std::net::SocketAddr, dns: std::net::IpAddr) -> Result<(), String> {
        let status = self.status();
        if !status.administrator || status.running || status.starting || self.protects_system_dns() || self.service_mode {
            return Err("Для TUN нужны права администратора и остановленный перехват WinDivert".into());
        }
        self.tun = Some(crate::windows_tun::Session::start(proxy, peer, dns)?);
        self.stats = Arc::default();
        self.error.clear();
        Ok(())
    }
    fn stop_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            if let Some(mut input) = child.stdin.take() {
                let _ = input.write_all(b"stop\n");
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    _ if Instant::now() >= deadline => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                    _ => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        }
    }
}
impl Drop for RedirectState {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arbitrary_marked_executables_use_their_own_proxy_for_both_protocols() {
        let mut apps: Vec<_> = (0..8).map(|i| format!("C:\\Apps\\Example {i}.exe")).collect();
        let routes: Vec<_> = apps.iter().enumerate()
            .map(|(i, name)| (1081 + i as u16, vec![name.clone()])).collect();
        apps.push("ordinary.exe".into());
        let profile = domain_profile_with_app_routes(&apps, &[], "127.0.0.1", 1080, "client.exe", &routes).unwrap();
        let rules = profile["ProxyRules"].as_array().unwrap();
        for (i, app) in apps.iter().enumerate() {
            let first = rules.iter().find(|r| r["ProcessName"].as_str().unwrap()
                .split(';').any(|name| name.eq_ignore_ascii_case(app))).unwrap();
            let id = first["ProxyConfigId"].as_u64().unwrap() as usize;
            assert_eq!(first["Protocol"], "BOTH");
            assert_eq!(first["Action"], "PROXY");
            assert_eq!(id, if i < routes.len() { i + 2 } else { 1 });
            let port = routes.get(i).map_or(1080, |route| route.0);
            assert_eq!(profile["ProxyConfigs"][id - 1]["Port"], port.to_string());
        }
    }

    #[test]
    fn game_and_voice_have_distinct_tcp_and_udp_ports() {
        let apps = ["Discord.exe","DeadByDaylight-Win64-Shipping.exe","Steam.exe"].map(String::from);
        let profile = domain_profile_with_app_routes(&apps,&[],"127.0.0.1",1080,"client.exe",
            &[(1081,apps[..1].to_vec()),(1082,apps[1..2].to_vec())]).unwrap();
        for (i,name) in apps[..2].iter().enumerate() {
            let rule = profile["ProxyRules"].as_array().unwrap().iter().find(|r|r["ProcessName"]==name.to_lowercase()).unwrap();
            assert_eq!(rule["Protocol"],"BOTH");
            assert_eq!(rule["ProxyConfigId"],i+2);
            assert_eq!(profile["ProxyConfigs"][i+1]["Port"],(1081+i).to_string());
        }
        assert!(!profile["ProxyRules"].as_array().unwrap().iter().any(|r|r["ProxyConfigId"]!=1 && r["ProcessName"].as_str().unwrap().contains("steam.exe")));
    }

    #[test]
    fn guard_keeps_selected_apps_ahead_of_direct_domains_and_preserves_voice_priority() {
        let domains=[DomainRule{id:"direct".into(),pattern:"example.test".into(),enabled:true,action:DomainAction::Direct}];
        let mut profile=domain_profile_with_priority_udp(&["Dorion.exe".into()],&domains,"127.0.0.1",1080,"client.exe",Some((1081,&["Dorion.exe".into()]))).unwrap();
        assert!(guard_profile(profile.clone()).is_err());
        profile["SecretTunnelSystemDns"]=true.into();
        let guard=guard_profile(profile).unwrap();let rules=guard["ProxyRules"].as_array().unwrap();
        assert_eq!(rules[0]["Action"],"DIRECT"); // Own SSH transport.
        assert_eq!(rules[1]["Protocol"],"BOTH");assert_eq!(rules[1]["ProxyConfigId"],2);
        assert_eq!(rules[2]["ProcessName"],"dorion.exe");assert_eq!(rules[2]["Action"],"PROXY");
        assert_eq!(rules[3]["Name"],"Domain direct");
    }
    fn idle_child() -> Child {
        std::process::Command::new("rustc").args(["-", "--emit=metadata", "-o", "-"])
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    }
    fn launch_for_test(routes: bool) -> RedirectLaunch {
        RedirectLaunch {executable:PathBuf::from("missing/ProxyBridge_CLI.exe"),profile_path:PathBuf::new(),
            value:json!({"SecretTunnelSystemDns":true,"ProxyRules":[{"Action":if routes {"PROXY"} else {"DIRECT"},"IsEnabled":true}]}),
            logs:Arc::new(Mutex::new(Vec::new())),hide_sensitive:true,observations:None}
    }
    #[test]
    fn saving_dns_off_stops_dns_only_interception_and_releases_the_guard() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let closed=Arc::new(AtomicUsize::new(0));
        let mut state=RedirectState::default();
        state.child=Some(idle_child());
        state.launch=Some(launch_for_test(false));
        state.dns_guard=Some(crate::windows_dns_guard::DnsGuard::for_test(closed.clone()));
        assert!(state.apply_system_dns_setting(false).unwrap());
        let status=state.status();
        assert!(!status.running && !status.system_dns_protected);
        assert_eq!(closed.load(Ordering::SeqCst),1);
    }
    #[test]
    fn failed_dns_change_keeps_old_application_worker_and_guard() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let closed=Arc::new(AtomicUsize::new(0));
        let mut state=RedirectState::default();
        state.child=Some(idle_child());
        let pid=state.child.as_ref().unwrap().id();
        state.launch=Some(launch_for_test(true));
        state.dns_guard=Some(crate::windows_dns_guard::DnsGuard::for_test(closed.clone()));
        assert!(state.apply_system_dns_setting(false).is_err());
        let status=state.status();
        assert!(status.running && status.system_dns_protected);
        assert_eq!(status.pid,Some(pid));
        assert_eq!(closed.load(Ordering::SeqCst),0);
    }
    #[test]
    fn enabling_without_interception_is_deferred_and_dead_cli_can_be_unprotected() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut state=RedirectState::default();
        assert!(!state.apply_system_dns_setting(true).unwrap());
        assert!(!state.protects_system_dns());
        let closed=Arc::new(AtomicUsize::new(0));
        state.dns_guard=Some(crate::windows_dns_guard::DnsGuard::for_test(closed.clone()));
        assert!(state.apply_system_dns_setting(false).unwrap());
        assert_eq!(closed.load(Ordering::SeqCst),1);
    }
    #[test]
    fn automatic_retirement_does_not_remove_a_newly_enabled_guard() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let closed=Arc::new(AtomicUsize::new(0));
        let mut state=RedirectState::default();
        state.child=Some(idle_child());
        state.dns_guard=Some(crate::windows_dns_guard::DnsGuard::for_test(closed.clone()));
        state.stop_if_unprotected();
        assert!(state.status().running && state.protects_system_dns());
        assert_eq!(closed.load(Ordering::SeqCst),0);
    }
    #[test]
    fn parent_dns_guard_survives_cli_exit_and_is_released_only_by_explicit_stop() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let closed = Arc::new(AtomicUsize::new(0));
        let mut state = RedirectState::default();
        state.dns_guard = Some(crate::windows_dns_guard::DnsGuard::for_test(closed.clone()));
        let mut child = std::process::Command::new("rustc").arg("--version")
            .stdout(Stdio::null()).spawn().unwrap();
        child.wait().unwrap();
        state.child = Some(child);
        let status = state.status();
        assert!(!status.running);
        assert!(status.system_dns_protected && status.system_dns_blocking);
        state.stop_for_reload();
        assert_eq!(closed.load(Ordering::SeqCst), 0);
        assert!(state.protects_system_dns());
        state.stop();
        assert!(!state.status().system_dns_protected);
        assert_eq!(closed.load(Ordering::SeqCst), 1);
        drop(state);
        assert_eq!(closed.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn all_apps_works_without_a_selection_and_preserves_explicit_rules() {
        let domains = [DomainRule {
            id: "local".into(),
            pattern: r"^example\.test$".into(),
            action: DomainAction::Direct,
            enabled: true,
        }];
        let mut value = domain_profile(&[], &domains, "127.0.0.1", 1080, "client.exe").unwrap();
        route_all_apps(&mut value).unwrap();
        value["SecretTunnelSystemDns"] = json!(true);
        let guarded = guard_profile(value).unwrap();
        let rules = guarded["ProxyRules"].as_array().unwrap();
        assert_eq!(rules[0]["Action"], "DIRECT");
        assert!(!rules[0]["ProcessName"].as_str().unwrap().split(';').any(|name| name == "ssh.exe"));
        assert_eq!(rules[1]["Action"], "DIRECT");
        assert_eq!(rules[2]["ProcessName"], "*");
        assert_eq!(rules[2]["Action"], "PROXY");
        assert_eq!(rules[2]["Protocol"], "BOTH");
    }

    #[test]
    fn system_clients_are_ordinary_selected_apps() {
        let config = profile(&["ssh.exe".into()], "127.0.0.1", 1080, "client.exe").unwrap();
        let rules = config["ProxyRules"].as_array().unwrap();
        assert!(!rules[0]["ProcessName"].as_str().unwrap().contains("ssh.exe"));
        assert_eq!(rules[1]["ProcessName"], "ssh.exe");
        assert_eq!(rules[1]["Action"], "PROXY");
    }

    #[test]
    fn scoped_processes_and_transport() {
        for name in [
            "*.exe",
            "Discord.exe;*",
            "C:Discord.exe",
            r"C:\Tools\..\Discord.exe",
            r"\\server\share\App.exe",
        ] {
            assert!(profile(&[name.into()], "127.0.0.1", 1080, "client.exe").is_err());
        }
        let p = profile(
            &[
                "Discord.exe".into(),
                "Discord.exe".into(),
                r"C:\Users\Test User\Discord\Update.exe".into(),
            ],
            "127.0.0.1",
            1080,
            "SecretTunnel.exe",
        )
        .unwrap();
        assert_eq!(p["ProxyRules"][0]["Action"], "DIRECT");
        assert_eq!(
            p["ProxyRules"][1]["ProcessName"],
            r"discord.exe;c:\users\test user\discord\update.exe"
        );
        assert!(profile(&[], "0.0.0.0", 1080, "client.exe").is_err());
    }
    #[test]
    fn domain_order_disabled_and_counters() {
        let rules = vec![
            DomainRule {
                id: "exception".into(),
                pattern: r"(?:.*\.)?example\.com".into(),
                enabled: true,
                action: DomainAction::Direct,
            },
            DomainRule {
                id: "all".into(),
                pattern: ".*".into(),
                enabled: false,
                action: DomainAction::Tunnel,
            },
        ];
        let p = domain_profile(
            &["Firefox.exe".into()],
            &rules,
            "127.0.0.1",
            1080,
            "client.exe",
        )
        .unwrap();
        assert_eq!(p["ProxyRules"][1]["Action"], "DIRECT");
        assert_eq!(p["ProxyRules"][2]["IsEnabled"], false);
        assert_eq!(p["ProxyRules"][3]["ProcessName"], "firefox.exe");
        let mut stats = DomainStats::from_profile(&p);
        stats.event("[LOG]  [ST_ROUTE] 2 direct 6578616d706c652e636f6d");
        stats.event("[LOG]  [ST_ROUTE] 4 tunnel -");
        assert_eq!(stats.rules[0].direct, 1);
        assert_eq!(stats.rules[1].observed, 1);
        assert_eq!(stats.rules[1].tunnel, 0);
        assert_eq!(stats.unknown, 1);
        assert!(domain_profile(&[], &rules, "127.0.0.1", 1080, "client.exe").is_ok());
    }
    #[test]
    fn marked_windows_app_uses_its_own_route_before_domain_rules() {
        let apps = ["Dorion.exe", "Firefox.exe"].map(str::to_owned);
        let marked = ["dorion.EXE", "unselected.exe"].map(str::to_owned);
        let domains = [DomainRule {
            id: "exception".into(), pattern: "example.com".into(),
            enabled: true, action: DomainAction::Direct,
        }];
        let p = domain_profile_with_priority_udp(&apps, &domains, "127.0.0.1", 1080, "client.exe", Some((1081, &marked))).unwrap();
        assert_eq!(p["ProxyRules"][0]["Name"], "Transport bypass");
        assert_eq!(p["ProxyRules"][1]["ProcessName"], "dorion.exe");
        assert_eq!(p["ProxyRules"][1]["Protocol"], "BOTH");
        assert_eq!(p["ProxyRules"][1]["ProxyConfigId"], 2);
        assert_eq!(p["ProxyRules"][2]["Action"], "DIRECT");
        assert_eq!(p["ProxyRules"][3]["ProcessName"], "dorion.exe;firefox.exe");
        assert_eq!(p["ProxyRules"][3]["Protocol"], "BOTH");
        assert_eq!(p["ProxyRules"][3]["ProxyConfigId"], 1);
        assert_eq!(p["ProxyConfigs"][1]["Port"], "1081");
    }

    #[test]
    fn long_lists_are_chunked() {
        let names: Vec<_> = (0..100)
            .map(|i| format!(r"C:\{}\App{i}.exe", "Directory".repeat(20)))
            .collect();
        let p = profile(&names, "127.0.0.1", 1080, "client.exe").unwrap();
        let selected: Vec<_> = p["ProxyRules"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["Action"] == "PROXY")
            .collect();
        assert!(selected.len() > 1);
        assert!(selected
            .iter()
            .all(|r| r["ProcessName"].as_str().unwrap().len() <= 4096));
        assert_eq!(
            selected
                .iter()
                .map(|r| r["ProcessName"].as_str().unwrap().split(';').count())
                .sum::<usize>(),
            100
        );
    }
}
