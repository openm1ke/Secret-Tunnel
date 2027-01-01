//! Windows guard protocol and policy validation. No SSH keys cross this IPC.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const MAX_MESSAGE: usize = 262_144;
pub const PROTOCOL: u32 = 1;
#[cfg(any(test, all(windows, feature = "qa")))]
mod socks_probe;

#[derive(Default)]
#[cfg(any(windows, test))]
pub(crate) struct Heartbeat {
    pending: Option<std::time::Duration>,
    next: std::time::Duration,
}
#[cfg(any(windows, test))]
impl Heartbeat {
    pub(crate) fn poll(&mut self, now: std::time::Duration, reply: bool) -> Result<bool, ()> {
        use std::time::Duration;
        if self
            .pending
            .is_some_and(|sent| now.saturating_sub(sent) >= Duration::from_secs(8))
        {
            return Err(());
        }
        if reply && self.pending.is_some() {
            self.pending = None;
            self.next = now + Duration::from_secs(2);
        }
        if self.pending.is_none() && now >= self.next {
            self.pending = Some(now);
            return Ok(true);
        }
        Ok(false)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Status {
    pub protocol: u32,
    pub active: bool,
    #[serde(default)]
    pub dns_only: bool,
    pub ready: bool,
    pub pid: Option<u32>,
    #[serde(default)]
    pub worker_started_at_ms: Option<u64>,
    #[serde(default)]
    pub worker_ready_at_ms: Option<u64>,
    pub restarts: u64,
    pub policy_sha256: String,
    pub error: String,
}

impl Status {
    /// The DNS lease can already block traffic while NETWORK is being retried.
    pub fn holds_filters(&self) -> bool {
        self.active || self.dns_only
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status {},
    Start { profile: Value },
    Stop {},
}

#[derive(Serialize, Deserialize)]
pub struct Response {
    pub status: Status,
    pub error: Option<String>,
}

pub fn validate_policy(value: &Value) -> Result<(), String> {
    let object = value.as_object().ok_or("Ожидался профиль перехвата")?;
    if serde_json::to_vec(value).map_err(|e| e.to_string())?.len() > MAX_MESSAGE - 512 {
        return Err("Профиль защиты слишком большой".into());
    }
    for key in object.keys() {
        if ![
            "Version",
            "IsTrafficLoggingEnabled",
            "LocalhostViaProxy",
            "ProxyConfigs",
            "ProxyRules",
            "SecretTunnelDomains",
            "SecretTunnelSystemDns",
            "SecretTunnelFollowChildren",
            "SecretTunnelAllApps",
        ]
        .contains(&key.as_str())
        {
            return Err(format!("Неизвестное поле профиля защиты: {key}"));
        }
    }
    if object.get("SecretTunnelFollowChildren").is_some_and(|setting| !setting.is_boolean()) {
        return Err("Некорректная настройка перехвата дочерних процессов".into());
    }
    if object.get("SecretTunnelAllApps").is_some_and(|setting| !setting.is_boolean()) {
        return Err("Некорректный режим перехвата всех приложений".into());
    }
    if value["SecretTunnelSystemDns"] != true || value["LocalhostViaProxy"] != false {
        return Err(
            "Защита приложений требует системный DNS через SSH и локальный loopback".into(),
        );
    }
    let proxies = value["ProxyConfigs"]
        .as_array()
        .ok_or("Нет локального SOCKS")?;
    if proxies.is_empty() || proxies.len() > 9 {
        return Err("Допустимы основной SOCKS и до восьми SOCKS приложений".into());
    }
    let mut ids = Vec::new();
    for proxy in proxies {
        let id = proxy["Id"].as_u64().ok_or("Нет ID SOCKS")?;
        if !(1..=9).contains(&id)
            || ids.contains(&id)
            || proxy["Type"] != "SOCKS5"
            || proxy["Host"] != "127.0.0.1"
        {
            return Err("Служба защиты использует только SOCKS5 на 127.0.0.1".into());
        }
        let port = proxy["Port"]
            .as_str()
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p > 0);
        if port.is_none()
            || proxy["Username"].as_str().unwrap_or("") != ""
            || proxy["Password"].as_str().unwrap_or("") != ""
        {
            return Err("Некорректный локальный SOCKS".into());
        }
        ids.push(id);
    }
    if !ids.contains(&1) {
        return Err("Нет основного SOCKS".into());
    }
    let rules = value["ProxyRules"].as_array().ok_or("Нет правил защиты")?;
    if rules.is_empty() || rules.len() > 256 {
        return Err("Допустимы 1–256 правил защиты".into());
    }
    let mut selected = false;
    for rule in rules {
        for key in ["ProcessName", "TargetHosts", "TargetPorts", "TargetDomains"] {
            let text = rule[key].as_str().ok_or("Неверное правило защиты")?;
            if text.len()
                > if key == "TargetPorts" {
                    250
                } else if key == "TargetHosts" {
                    500
                } else {
                    8190
                }
                || text.contains('\0')
                || text.contains(['\n', '\r'])
            {
                return Err(
                    "Правило защиты слишком длинное или содержит управляющие символы".into(),
                );
            }
        }
        if !["PROXY", "DIRECT", "BLOCK"].contains(&rule["Action"].as_str().unwrap_or(""))
            || !["TCP", "UDP", "BOTH"].contains(&rule["Protocol"].as_str().unwrap_or(""))
            || rule["LocalhostViaProxy"] != false
        {
            return Err("Неподдерживаемое правило защиты".into());
        }
        if rule["Action"] == "PROXY" {
            if !ids.contains(&rule["ProxyConfigId"].as_u64().unwrap_or(0)) {
                return Err("Не найден SOCKS правила защиты".into());
            }
            selected |= rule["ProcessName"] != "*" && rule["IsEnabled"] == true;
        }
    }
    let all = value["SecretTunnelAllApps"] == true;
    if all && !rules.last().is_some_and(|last| {
        last["ProcessName"] == "*" && last["TargetHosts"] == "*" && last["TargetPorts"] == "*"
            && last["TargetDomains"] == "*" && last["Protocol"] == "BOTH" && last["Action"] == "PROXY"
            && last["IsEnabled"] == true && last["ProxyConfigId"] == 1
    }) {
        return Err("Нет общего правила TCP и UDP через основной SOCKS".into());
    }
    if !selected && !all {
        return Err("Выберите хотя бы одно приложение для защиты".into());
    }
    Ok(())
}

pub fn policy_sha256(value: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("JSON Value serializes"))
    )
}

#[cfg(windows)]
mod native;
#[cfg(all(windows, feature = "qa"))]
pub mod qa;
#[cfg(windows)]
pub use native::{
    configured, install, installed_directory, installer_needs_admin, prepare_app_update, probe,
    release, request, run_service, uninstall,
};

/// Available without the GUI/WebView and without QA-only install/probe commands.
#[cfg(windows)]
pub fn control_cli(args: &[String]) -> Option<Result<Option<Status>, String>> {
    let command = args.first()?.as_str();
    if !matches!(command, "--windows-guard-stop" | "--windows-guard-status") {
        return None;
    }
    Some(if args.len() != 1 {
        Err("Команда защиты не принимает дополнительных аргументов".into())
    } else if command == "--windows-guard-stop" {
        release().map(|_| None)
    } else {
        probe()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_status_without_worker_timestamps_is_still_readable() {
        let status: Status = serde_json::from_value(serde_json::json!({
            "protocol":1,"active":true,"ready":true,"pid":42,
            "restarts":0,"policy_sha256":"fixture","error":""
        })).unwrap();
        assert!(status.ready);
        assert!(status.holds_filters());
        assert!(!status.dns_only);
        assert_eq!(status.worker_started_at_ms, None);
        assert_eq!(status.worker_ready_at_ms, None);
    }

    #[test]
    fn dns_only_requires_explicit_release_before_service_replacement() {
        let partial = Status {
            dns_only: true,
            ..Default::default()
        };
        assert!(partial.holds_filters());
        assert!(!Status::default().holds_filters());
    }

    #[test]
    fn heartbeat_deadline_catches_a_live_but_unresponsive_worker() {
        use std::time::Duration as D;
        let mut heartbeat = Heartbeat::default();
        assert_eq!(heartbeat.poll(D::ZERO, false), Ok(true));
        assert_eq!(heartbeat.poll(D::from_millis(7999), false), Ok(false));
        assert_eq!(heartbeat.poll(D::from_secs(8), false), Err(()));
        assert_eq!(heartbeat.poll(D::from_secs(9), true), Err(()));
    }
    #[test]
    fn heartbeat_reply_arms_next_probe_without_accumulating_pipe_writes() {
        use std::time::Duration as D;
        let mut heartbeat = Heartbeat::default();
        assert_eq!(heartbeat.poll(D::ZERO, true), Ok(true));
        assert_eq!(heartbeat.poll(D::from_secs(1), true), Ok(false));
        assert_eq!(heartbeat.poll(D::from_secs(2), false), Ok(false));
        assert_eq!(heartbeat.poll(D::from_secs(3), false), Ok(true));
    }
    fn policy() -> Value {
        serde_json::json!({"SecretTunnelSystemDns":true,"LocalhostViaProxy":false,
        "ProxyConfigs":[{"Id":1,"Host":"127.0.0.1","Type":"SOCKS5","Port":"1080"}],
        "ProxyRules":[{"ProcessName":"client.exe","TargetHosts":"*","TargetPorts":"*","TargetDomains":"*","Protocol":"BOTH","Action":"PROXY","ProxyConfigId":1,"IsEnabled":true,"LocalhostViaProxy":false}]})
    }
    #[test]
    fn only_local_transport_is_accepted() {
        let mut p = policy();
        assert!(validate_policy(&p).is_ok());
        p["ProxyConfigs"][0]["Host"] = "203.0.113.1".into();
        assert!(validate_policy(&p).is_err());
    }
    #[test]
    fn bounded_app_proxies_are_loopback_only() {
        let mut p = policy();
        for id in 2..=10 {
            let mut extra = p["ProxyConfigs"][0].clone();
            extra["Id"] = id.into();
            extra["Port"] = (1080+id).to_string().into();
            p["ProxyConfigs"].as_array_mut().unwrap().push(extra);
            assert_eq!(validate_policy(&p).is_ok(),id<=9);
        }
        p["ProxyConfigs"].as_array_mut().unwrap().pop();
        p["ProxyConfigs"][2]["Host"] = "203.0.113.1".into();
        assert!(validate_policy(&p).is_err());
    }
    #[test]
    fn no_command_path_or_secret_protocol_is_exposed() {
        assert!(serde_json::from_str::<Request>(r#"{"op":"exec","command":"anything"}"#).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"op":"stop","pid":4}"#).is_err());
        let mut p = policy();
        p["Executable"] = "evil.exe".into();
        assert!(validate_policy(&p).is_err());
    }
    #[test]
    fn process_family_policy_is_an_optional_boolean() {
        let mut p = policy();
        p["SecretTunnelFollowChildren"] = true.into();
        assert!(validate_policy(&p).is_ok());
        p["SecretTunnelFollowChildren"] = "true".into();
        assert!(validate_policy(&p).is_err());
    }
    #[test]
    fn global_policy_requires_the_default_route_to_the_main_socks() {
        let mut p = policy();
        p["ProxyRules"][0]["ProcessName"] = "*".into();
        assert!(validate_policy(&p).is_err());
        p["SecretTunnelAllApps"] = true.into();
        assert!(validate_policy(&p).is_ok());
        p["ProxyRules"][0]["Action"] = "DIRECT".into();
        assert!(validate_policy(&p).is_err());
    }
    #[test]
    fn dns_and_application_selection_are_required() {
        let mut p = policy();
        p["SecretTunnelSystemDns"] = false.into();
        assert!(validate_policy(&p).is_err());
        p = policy();
        p["ProxyRules"][0]["ProcessName"] = "*".into();
        assert!(validate_policy(&p).is_err());
    }
    #[test]
    fn limits_and_invalid_proxy_references_are_rejected() {
        let mut p = policy();
        p["ProxyRules"][0]["ProxyConfigId"] = 99.into();
        assert!(validate_policy(&p).is_err());
        p = policy();
        p["ProxyRules"][0]["ProcessName"] = "a".repeat(8191).into();
        assert!(validate_policy(&p).is_err());
    }
}
