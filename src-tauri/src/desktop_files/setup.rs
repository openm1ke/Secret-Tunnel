//! User-scoped provisioning over the same authenticated route as Drive.
use super::{credentials, Target};
use crate::{agent_update, embedded_ssh, tunnel_proxy, updater, AppState};
use serde::Deserialize;
use std::time::Duration;

pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");
pub(super) type Proxy = Option<(String, u16)>;

pub(super) async fn server_package(proxy: Proxy) -> Result<Vec<u8>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let proxy = proxy.as_ref().map(|(h, p)| (h.as_str(), *p));
        let release = updater::release_for(VERSION, proxy)?;
        let asset = release
            .agent
            .as_ref()
            .ok_or("В релизе нет агента для Linux x86_64")?;
        updater::fetch_verified(&release, asset, proxy, |_| {})?.read()
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Deserialize)]
struct Report {
    drive: bool,
    download: bool,
    worker: bool,
    detail: String,
}

impl Report {
    fn directory_error(&self) -> Option<&'static str> {
        match self.detail.as_str() {
            "writable_home" => Some("Другим пользователям разрешена запись в домашнюю папку на сервере. Попросите администратора проверить права и повторите настройку Drive."),
            "writable_config" => Some("Другим пользователям разрешена запись в ~/.config или ~/.config/secret-tunnel на сервере. Проверьте права на эти папки и повторите настройку Drive."),
            "writable_local" => Some("Другим пользователям разрешена запись в ~/.local или вложенную папку агента на сервере. Проверьте права и повторите настройку Drive."),
            _ => None,
        }
    }

    fn verify(&self) -> Result<bool, String> {
        if let Some(message) = self.directory_error() {
            return Err(message.into());
        }
        if self.detail == "disabled" {
            return Err("Администратор отключил настройку файлов на сервере.".into());
        }
        if !self.drive {
            return Err("Не удалось открыть Drive. Проверьте права, свободное место и file-store.json на сервере.".into());
        }
        Ok(self.download && self.worker && self.detail == "ready")
    }

    fn needs_package(&self) -> bool {
        self.detail == "incompatible"
    }
}

pub(crate) fn installation_notice(stdout: &str) -> &'static str {
    let report = stdout
        .lines()
        .find_map(|line| serde_json::from_str::<Report>(line).ok());
    if let Some(message) = report.as_ref().and_then(Report::directory_error) {
        return message;
    }
    match report {
        Some(r) if r.detail == "disabled" => "Администратор отключил настройку файлов на сервере.",
        Some(r) if r.verify() == Ok(true) => "Drive и Download готовы.",
        Some(r) if r.drive => "Хранилище Drive готово. Для загрузок по ссылке проверьте пользовательскую службу systemd на сервере.",
        _ => "Чтобы завершить настройку хранилища, откройте «Файлы» → Drive.",
    }
}

async fn exec(
    target: &Target,
    command: &str,
    data: Vec<u8>,
    seconds: u64,
) -> Result<String, String> {
    let (exit, result, _) = embedded_ssh::run_on_server(
        target.0.clone(),
        target.1.clone(),
        command,
        data,
        Duration::from_secs(seconds),
    )
    .await?;
    if exit != 0 {
        return Err("Не удалось настроить файлы. Нужен сервер Linux x86_64 с Python 3 и доступом на запись в домашнюю папку.".into());
    }
    Ok(result)
}

async fn provision(target: Target, proxy: Proxy) -> Result<bool, String> {
    let output = exec(&target, agent_update::AGENT_VERSION_COMMAND, vec![], 15).await?;
    let installed = agent_update::agent_version_from_output(&output)?;
    if installed.is_some_and(|version| updater::is_newer(version, VERSION)) {
        return Err("Версия агента новее приложения. Обновите Secret Tunnel.".into());
    }
    // Same version can be a custom build without files. Do not replace
    // the binary for a storage policy error or a stopped user service.
    if installed == Some(VERSION) {
        let report = bootstrap(&target, "setup").await?;
        if !report.needs_package() {
            return report.verify();
        }
    }
    let package = server_package(proxy).await?;
    install(&target, package).await?;
    bootstrap(&target, "inspect").await?.verify()
}

async fn install(target: &Target, package: Vec<u8>) -> Result<(), String> {
    let output = exec(
        target,
        &agent_update::agent_install_command(VERSION),
        package,
        100,
    )
    .await?;
    if agent_update::agent_version_from_output(&output)? != Some(VERSION) {
        return Err("Сервер не подтвердил версию агента.".into());
    }
    Ok(())
}

async fn bootstrap(target: &Target, mode: &str) -> Result<Report, String> {
    let command = match mode {
        "setup" => "python3 -I - setup",
        _ => "python3 -I - inspect",
    };
    let output = exec(
        target,
        command,
        agent_update::FILES_BOOTSTRAP.as_bytes().to_vec(),
        40,
    )
    .await?;
    serde_json::from_str(&output).map_err(|_| "Сервер не подтвердил настройку файлов.".into())
}

#[tauri::command]
pub(crate) async fn files_setup(
    server_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    provision(credentials(&server_id)?, tunnel_proxy(&state)).await
}

#[tauri::command]
pub(crate) async fn files_capacity(
    server_id: String,
    adaptive: bool,
    bytes: u64,
    objects: u32,
) -> Result<(), String> {
    let mode = if adaptive { "automatic" } else { "fixed" };
    let output = exec(
        &credentials(&server_id)?,
        &format!("python3 -I - {mode} {bytes} {objects}"),
        agent_update::FILES_BOOTSTRAP.as_bytes().to_vec(),
        20,
    )
    .await?;
    if output.trim() != "true" {
        return Err("Не удалось подтвердить лимит Drive. Обновите список и проверьте права на настройки сервера.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_access_has_actionable_diagnostics_without_replacing_the_agent() {
        for (detail, location) in [
            ("writable_home", "домашнюю папку"),
            ("writable_config", "~/.config"),
            ("writable_local", "~/.local"),
        ] {
            let raw = serde_json::json!({"drive":false,"download":false,"worker":false,"detail":detail}).to_string();
            let r: Report = serde_json::from_str(&raw).unwrap();
            assert!(!r.needs_package());
            let err = r.verify().unwrap_err();
            assert!(err.contains(location));
            assert_eq!(installation_notice(&raw), err);
        }
    }

    #[test]
    fn provision_reports_partial_success_without_claiming_a_worker() {
        let mut r = Report {
            drive: true,
            download: true,
            worker: false,
            detail: "worker".into(),
        };
        assert_eq!(r.verify(), Ok(false));
        r.worker = true;
        r.detail = "ready".into();
        assert_eq!(r.verify(), Ok(true));
        r.drive = false;
        assert!(r.verify().is_err());
    }

    #[test]
    fn repair_does_not_replace_disabled_or_misconfigured_agents() {
        let mut r = Report {
            drive: false,
            download: false,
            worker: false,
            detail: "incompatible".into(),
        };
        assert!(r.needs_package());
        for detail in ["disabled", "agent", "drive", "worker", "external"] {
            r.detail = detail.into();
            assert!(!r.needs_package());
        }
    }

    #[test]
    fn installation_progress_requires_a_real_report() {
        let output = "{\"drive\":true,\"download\":true,\"worker\":true,\"detail\":\"ready\"}\nsecret-tunnel-agent 1.2.3\n";
        assert_eq!(
            agent_update::agent_version_from_output(output).unwrap(),
            Some("1.2.3")
        );
        assert_eq!(installation_notice(output), "Drive и Download готовы.");
        assert_ne!(
            installation_notice(&output.replace("true", "false")),
            installation_notice(output)
        );
        assert_ne!(
            installation_notice("secret-tunnel-agent 1.2.3"),
            installation_notice(output)
        );
    }

    #[tokio::test]
    #[ignore = "provisions and toggles quotas on a disposable empty SSH fixture with a candidate agent"]
    async fn capacity_over_embedded_ssh() {
        let (_, server) = crate::desktop_files::tests::configure_fixture();
        let target = credentials(&server).unwrap();
        assert!(provision(target, None).await.unwrap());
        let read = || crate::desktop_files::drive_page(server.clone());
        let page = read().await.unwrap();
        let quota = page.capacity.unwrap();
        assert!(quota.adaptive && quota.available_bytes > 0);
        assert_eq!(quota.objects, 0);
        let change =
            |adaptive, bytes| files_capacity(server.clone(), adaptive, bytes, quota.max_objects);
        assert!(change(false, quota.fixed_bytes + 1).await.is_err());
        assert!(read().await.unwrap().capacity.unwrap().adaptive);
        change(false, quota.fixed_bytes).await.unwrap();
        assert!(provision(credentials(&server).unwrap(), None)
            .await
            .unwrap());
        let fixed = read().await.unwrap();
        assert!(!fixed.capacity.unwrap().adaptive);
        assert_eq!(fixed.limit_bytes, quota.fixed_bytes);
        change(true, quota.fixed_bytes).await.unwrap();
        assert!(read().await.unwrap().capacity.unwrap().adaptive);
    }

    #[tokio::test]
    #[ignore = "installs a verified release on an explicitly selected SSH test target"]
    async fn signed_setup_over_embedded_ssh() {
        let (fixture, server) = crate::desktop_files::tests::configure_fixture();
        let package = secret_tunnel_release_trust::read_verified_agent(
            &fixture.join(format!("SecretTunnel-{VERSION}-server-linux-x86_64.tar.gz")),
            VERSION,
        )
        .unwrap();
        let target = credentials(&server).unwrap();
        let before = exec(&target, agent_update::AGENT_VERSION_COMMAND, vec![], 15)
            .await
            .unwrap();
        let expected = std::env::var("ST_TEST_EXPECT_AGENT").unwrap();
        assert!(
            agent_update::agent_version_from_output(&before)
                .unwrap()
                .unwrap_or("absent")
                == expected
        );
        install(&target, package).await.unwrap();
        let report = bootstrap(&target, "inspect").await.unwrap();
        assert!(report.verify().unwrap(), "worker: {}", report.detail);
        assert!(provision(target, None).await.unwrap());
    }
}
