//! Fixed read-only collector over the same pinned SSH route as the tunnel.
use crate::embedded_ssh::{self as ssh, EmbeddedOptions, EmbeddedServer};
use crate::session_api::{ApiError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
const SCRIPT: &[u8] = include_bytes!("../../scripts/server-monitor.py");
const INVALID: &str = "Сервер вернул некорректный снимок состояния.";
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub scope: String,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub total_inodes: Option<u64>,
    pub free_inodes: Option<u64>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Updates {
    pub status: String,
    pub available: Option<u64>,
    pub security: Option<u64>,
    pub cache_at: Option<u64>,
    #[serde(default)]
    pub checked_at: Option<u64>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema: u8,
    pub sampled_at: u64,
    pub collection_ms: u64,
    #[serde(default)]
    pub request_ms: u64,
    pub os: Option<String>,
    pub uptime_seconds: Option<u64>,
    pub cpu_percent: Option<f64>,
    pub cpu_count: Option<u64>,
    pub load1: Option<f64>,
    pub memory_total: Option<u64>,
    pub memory_available: Option<u64>,
    pub swap_total: Option<u64>,
    pub swap_free: Option<u64>,
    pub rx_bytes_per_second: Option<f64>,
    pub tx_bytes_per_second: Option<f64>,
    pub disks: Vec<Disk>,
    pub ssh: String,
    pub fail2ban: String,
    pub sshd_jail: String,
    pub banned: Option<u64>,
    pub agent_version: Option<String>,
    pub updates: Updates,
}
fn parse(raw: &str) -> Result<Snapshot, String> {
    if raw.len() > 32768 {
        return Err(INVALID.into());
    }
    let value: Snapshot = serde_json::from_str(raw).map_err(|_| INVALID)?;
    let status = |s: &str| {
        [
            "unavailable",
            "not_installed",
            "active",
            "inactive",
            "failed",
            "activating",
            "deactivating",
        ]
        .contains(&s)
    };
    if value.schema != 1
        || value.disks.len() > 2
        || value
            .os
            .as_ref()
            .is_some_and(|s| s.chars().count() > 120 || s.chars().any(char::is_control))
        || value
            .cpu_percent
            .is_some_and(|n| !n.is_finite() || !(0.0..=100.0).contains(&n))
        || [
            value.load1,
            value.rx_bytes_per_second,
            value.tx_bytes_per_second,
        ]
        .iter()
        .flatten()
        .any(|n| !n.is_finite() || *n < 0.0)
        || ![&value.ssh, &value.fail2ban, &value.sshd_jail]
            .iter()
            .all(|s| status(s))
        || !["unavailable", "cached", "not_requested"].contains(&value.updates.status.as_str())
        || value.agent_version.as_ref().is_some_and(|s| {
            s.len() > 64
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
        })
        || value.disks.iter().any(|d| {
            !["root", "home"].contains(&d.scope.as_str())
                || d.free_bytes
                    .zip(d.total_bytes)
                    .is_some_and(|(free, total)| free > total)
                || d.free_inodes
                    .zip(d.total_inodes)
                    .is_some_and(|(free, total)| free > total)
        })
        || value
            .memory_available
            .zip(value.memory_total)
            .is_some_and(|(free, total)| free > total)
        || value
            .swap_free
            .zip(value.swap_total)
            .is_some_and(|(free, total)| free > total)
    {
        return Err(INVALID.into());
    }
    Ok(value)
}
pub async fn inspect(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    include_updates: bool,
) -> Result<Snapshot, String> {
    inspect_with_trust(server, options, include_updates, ssh::HostTrust::Pinned)
        .await
        .map_err(|e| e.message)
}
pub async fn inspect_desktop(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    include_updates: bool,
) -> Result<Snapshot, String> {
    inspect_with_trust(
        server,
        options,
        include_updates,
        ssh::HostTrust::DesktopKnownHosts,
    )
    .await
    .map_err(|e| e.message)
}
pub async fn inspect_with_trust(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    include_updates: bool,
    policy: ssh::HostTrust,
) -> Result<Snapshot, ApiError> {
    static REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _permit = REQUESTS.try_acquire().map_err(|_| ApiError {
        code: ErrorCode::Busy,
        message: "Монитор занят. Дождитесь завершения текущей проверки.".into(),
    })?;
    let (server, options) =
        ssh::verified_route(server, options, policy).map_err(|message| ApiError {
            code: ErrorCode::InvalidEndpoint,
            message,
        })?;
    let started = Instant::now();
    let input = [
        if include_updates {
            b"CHECK_UPDATES=True\n".as_slice()
        } else {
            b"CHECK_UPDATES=False\n".as_slice()
        },
        SCRIPT,
    ]
    .concat();
    let command=format!("python3 -I -c 'import sys; exec(compile(sys.stdin.buffer.read({}),\"server-monitor\",\"exec\"))'",input.len());
    let result = ssh::run_on_server_typed(
        server,
        options,
        &command,
        input,
        Duration::from_secs(if include_updates { 24 } else { 12 }),
    )
    .await;
    let (code, raw, _) = result?;
    if code != 0 {
        return Err(ApiError {
            code: ErrorCode::OperationFailed,
            message:
                "Монитор недоступен. На сервере нужен Python 3 и доступ к системным счётчикам."
                    .into(),
        });
    }
    let mut snapshot = parse(&raw).map_err(|message| ApiError {
        code: ErrorCode::Integrity,
        message,
    })?;
    snapshot.request_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    Ok(snapshot)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_is_not_reported_as_healthy() {
        let v = serde_json::json!({"schema":1,"sampled_at":42,"collection_ms":10,"os":null,"uptime_seconds":null,"cpu_percent":null,"cpu_count":null,"load1":null,"memory_total":null,"memory_available":null,"swap_total":null,"swap_free":null,"rx_bytes_per_second":null,"tx_bytes_per_second":null,"disks":[],"ssh":"unavailable","fail2ban":"unavailable","sshd_jail":"unavailable","banned":null,"agent_version":null,"updates":{"available":null,"security":null,"cache_at":null,"status":"unavailable"}});
        assert_eq!(parse(&v.to_string()).unwrap().ssh, "unavailable");
        let mut bad = v.clone();
        bad["cpu_percent"] = 101.into();
        assert!(parse(&bad.to_string()).is_err());
        let mut bad = v.clone();
        bad["ssh"] = "healthy".into();
        assert!(parse(&bad.to_string()).is_err());
        let mut bad = v;
        bad["schema"] = 2.into();
        assert!(parse(&bad.to_string()).is_err());
        assert!(parse(&" ".repeat(32769)).is_err());
    }
}
