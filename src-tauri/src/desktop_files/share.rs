//! The private control plane is SSH-only. The desktop independently verifies
//! the public certificate and per-installation endpoint before creating links.
use super::{
    credentials,
    setup::{server_package, Proxy, VERSION},
    status_on, Target,
};
use crate::{agent_update, embedded_ssh, tunnel_proxy, AppState};
use secret_tunnel_files::share_control::Status;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::net::Ipv4Addr;
use std::process::Stdio;
use std::time::Duration;

mod journal;
pub(crate) mod links;

#[cfg(test)]
fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

const INSTALLER: &[u8] = include_bytes!("../../../scripts/setup-share.py");
const INVALID: &str = "Сервер не подтвердил состояние Secret Share.";
const CONSENT: &str = "Проверьте сервер и подтвердите условия выпуска сертификата.";
const CHANGED: &str = "Настройки сервера изменились. Проверьте его повторно.";
const ADMIN: &str = "Для установки Share нужен обычный пользователь SSH с sudo без пароля.";
pub(super) const OFFLINE: &str =
    "Проверка HTTPS или службы Share не пройдена. Поделиться файлом пока нельзя.";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Inspect,
    Install {
        expected: String,
        accept_terms: bool,
    },
    Remove {
        expected: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Available,
    Active,
    Removed,
    Stopped,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Deployment {
    phase: Phase,
    webroot: bool,
    instance: String,
    version: String,
    admin: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Reply {
    Failure { error: String },
    Ok(Deployment),
}

#[derive(Serialize)]
pub(crate) struct View {
    phase: Phase,
    admin: bool,
    webroot: bool,
    version: String,
    expected: String,
    https: bool,
    worker: bool,
    ready: bool,
    update: bool,
}

#[derive(Clone, Copy)]
enum Operation {
    Inspect,
    Install,
    Remove,
}

fn issue(code: &str) -> &'static str {
    match code {
        "platform" => "Для Share нужен Linux x86_64 с systemd и Python 3.10 или новее.",
        "ip" => "Для Share нужен публичный IPv4, назначенный этому серверу. Укажите его в профиле SSH.",
        "owner" => "Для Share войдите под обычным пользователем SSH, который управляет установкой.",
        "sudo" => ADMIN,
        "port" => "Порт 8443 занят. Другая служба не изменена.",
        "challenge" | "webroot" => "Порт 80 занят. Проверьте доступ к /.well-known/acme-challenge/ из /var/www/html.",
        "certificate" => "Не удалось получить сертификат. Проверьте доступность TCP 80 из интернета и журнал st-share-cert.",
        "systemd" | "startup" => "Служба Share не запустилась. Проверьте systemd и журнал службы.",
        "missing" => "В подписанном пакете этой версии ещё нет модуля Share. Требуется новая версия приложения.",
        "version" | "integrity" | "archive" => "Проверка пакета Share не пройдена.",
        "busy" => "На сервере уже идёт настройка Share.",
        "space" => "Для установки Share освободите не менее 96 МиБ в /opt.",
        "conflict" => "Обнаружена другая конфигурация Share. Установщик не будет её заменять.",
        "rollback" => "Восстановление службы не завершено. Проверьте состояние Share на сервере.",
        "changed" => CHANGED,
        _ => INVALID,
    }
}

fn endpoint(target: &Target) -> Result<Ipv4Addr, String> {
    let host = &target.0.host;
    let ip = host.parse::<Ipv4Addr>().map_err(|_| issue("ip"))?;
    let [a, b, c, _] = ip.octets();
    if ip.to_string() != *host
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..128).contains(&b))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 192 && b == 0 && c == 0)
    {
        return Err(issue("ip").into());
    }
    Ok(ip)
}

fn parse(output: &str) -> Result<Deployment, String> {
    if output.len() > 1024 {
        return Err(INVALID.into());
    }
    match serde_json::from_str::<Reply>(output).map_err(|_| INVALID)? {
        Reply::Failure { error } => Err(issue(&error).into()),
        Reply::Ok(report) => {
            if (report.phase == Phase::Available && !report.instance.is_empty())
                || (report.phase != Phase::Available
                    && (report.instance.len() != 32
                        || !report.instance.bytes().all(|c| c.is_ascii_hexdigit())))
                || (report.phase == Phase::Active) != !report.version.is_empty()
                || (!report.version.is_empty() && !agent_update::valid_version(&report.version))
            {
                return Err(INVALID.into());
            }
            Ok(report)
        }
    }
}

fn fingerprint(target: &Target, report: &Deployment) -> String {
    let mut sha = Sha256::new();
    for field in [
        &target.0.host,
        &target.0.user,
        &report.instance,
        &report.version,
    ] {
        sha.update(field.as_bytes());
        sha.update([0]);
    }
    sha.update(target.0.port.to_be_bytes());
    sha.update([report.phase as u8, report.webroot as u8]);
    format!("{:x}", sha.finalize())
}

// All dynamic arguments are typed constants, decimal numbers and hex. Only
// the short loader is on argv. sudo never executes a file from a user folder.
async fn remote(
    target: &Target,
    ip: Ipv4Addr,
    op: Operation,
    script: &[u8],
    package: Vec<u8>,
    expected: Option<&Deployment>,
) -> Result<Deployment, String> {
    let (sudo, action, limit) = match op {
        Operation::Inspect => ("", "inspect", 16),
        Operation::Install => ("sudo -n ", "install", 300),
        Operation::Remove => ("sudo -n ", "remove", 100),
    };
    let guard = expected.map_or_else(
        || "-".to_owned(),
        |d| format!("{}-{}-{}", d.instance, d.version, d.webroot as u8),
    );
    let loader = format!(
        "import sys,hashlib;p=sys.stdin.buffer.read({});hashlib.sha256(p).hexdigest()==\"{:x}\" or sys.exit(1);exec(compile(p,\"st-share\",\"exec\"))",
        script.len(), Sha256::digest(script)
    );
    let command = format!(
        "{sudo}/usr/bin/python3 -I -c '{loader}' {action} {ip} {VERSION} {:x} {guard}",
        Sha256::digest(&package)
    );
    let mut data = Vec::with_capacity(script.len() + package.len());
    data.extend_from_slice(script);
    data.extend_from_slice(&package);
    drop(package);
    let (code, out, err) = embedded_ssh::run_on_server(
        target.0.clone(),
        target.1.clone(),
        &command,
        data,
        Duration::from_secs(limit),
    )
    .await?;
    if code != 0 {
        return Err(if err.contains("sudo") {
            ADMIN
        } else if code == 127 {
            issue("platform")
        } else {
            INVALID
        }
        .into());
    }
    parse(&out)
}

fn verify_endpoint(ip: Ipv4Addr, marker: &str) -> bool {
    let mut curl = crate::background_command("curl");
    curl.arg("-q");
    check_response(curl, ip, marker)
}

fn check_response(mut curl: std::process::Command, ip: Ipv4Addr, marker: &str) -> bool {
    curl.args([
        "--silent",
        "--fail",
        "--noproxy",
        "*",
        "--proto",
        "=https",
        "--connect-timeout",
        "5",
        "--max-time",
        "10",
        "--max-filesize",
        "256",
        "--write-out",
        "\n%{http_code}",
    ]);
    curl.arg(format!("https://{ip}:8443/.well-known/secret-tunnel-share"));
    curl.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for name in [
        "CURL_CA_BUNDLE",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "SSLKEYLOGFILE",
    ] {
        curl.env_remove(name);
    }
    let Ok(mut child) = curl.spawn() else {
        return false;
    };
    let mut body = Vec::new();
    let ok = child
        .stdout
        .take()
        .is_some_and(|s| s.take(257).read_to_end(&mut body).is_ok());
    if !ok || body.len() > 256 {
        let _ = child.kill();
    }
    let success = child.wait().is_ok_and(|s| s.success());
    ok && success && body == format!("{marker}\n200").as_bytes()
}

async fn health(target: &Target, ip: Ipv4Addr, report: &Deployment) -> (bool, Option<Status>) {
    if report.phase != Phase::Active {
        return (false, None);
    }
    let marker = format!("STSHARE1 {} {}", report.version, report.instance);
    let check = tauri::async_runtime::spawn_blocking(move || verify_endpoint(ip, &marker));
    let status = status_on(target.clone()).await.ok().filter(|s| matches!(s,
        Status::Online { worker_version, lab_links:true, upload:Some(_), .. } if worker_version == &report.version));
    (check.await.unwrap_or(false), status)
}

async fn deploy(target: Target, action: Action, proxy: Proxy) -> Result<View, String> {
    let ip = endpoint(&target)?;
    let mut report = remote(&target, ip, Operation::Inspect, INSTALLER, vec![], None).await?;
    if !matches!(action, Action::Inspect) {
        if !report.admin {
            return Err(ADMIN.into());
        }
        let guard = fingerprint(&target, &report);
        let (op, package) = match action {
            Action::Install {
                accept_terms: false,
                ..
            } => return Err(CONSENT.into()),
            Action::Install { expected, .. } if guard == expected => {
                if crate::updater::is_newer(&report.version, VERSION) {
                    return Err(issue("version").into());
                }
                (Operation::Install, server_package(proxy).await?)
            }
            Action::Remove { expected }
                if guard == expected && matches!(report.phase, Phase::Active | Phase::Stopped) =>
            {
                (Operation::Remove, vec![])
            }
            _ => return Err(CHANGED.into()),
        };
        report = remote(&target, ip, op, INSTALLER, package, Some(&report)).await?;
    }
    let expected = fingerprint(&target, &report);
    let (https, status) = health(&target, ip, &report).await;
    let worker = status.is_some();
    let update = report.phase == Phase::Active && report.version != VERSION;
    Ok(View {
        phase: report.phase,
        admin: report.admin,
        webroot: report.webroot,
        expected,
        version: report.version,
        https,
        worker,
        ready: https && worker && !update,
        update,
    })
}

#[tauri::command]
pub(crate) async fn share_service(
    server_id: String,
    action: Action,
    state: tauri::State<'_, AppState>,
) -> Result<View, String> {
    deploy(credentials(&server_id)?, action, tunnel_proxy(&state)).await
}

#[cfg(test)]
mod tests;
