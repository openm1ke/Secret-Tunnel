//! Shared commands for checking and updating the agent over a pinned SSH route.

pub fn valid_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && part.parse::<u64>().is_ok()
        })
}

// 0.3.51 includes the protocols but shipped before automatic provisioning.
pub const FILES_BOOTSTRAP: &str = include_str!("../../scripts/setup-file-services.py");

/// Installs the verified archive arriving on stdin in an isolated workspace.
pub fn agent_install_command(version: &str) -> String {
    assert!(valid_version(version));
    format!(
        r#"set -eu
umask 077
d=$(mktemp -d)
trap 'rm -rf -- "$d"' EXIT
trap 'exit 130' HUP INT TERM
cd "$d"
cat > agent.tar.gz
case "$(uname -s):$(uname -m)" in Linux:x86_64|Linux:amd64) ;; *) echo 'This server archive requires Linux x86_64.' >&2; exit 1;; esac
tar xzf agent.tar.gz
[ "$(./secret-tunnel-agent-linux-x86_64 --version)" = 'secret-tunnel-agent {version}' ] || {{ echo 'Agent archive has an unexpected version.' >&2; exit 1; }}
ST_AGENT_INSTALL_DIR="$HOME/.local/bin" sh install-server-agent.sh >install.log 2>&1 || {{ tail -n 20 install.log >&2; exit 1; }}
if [ -f setup-file-services.py ]; then
sed -n '/^{{"drive":/p' install.log
elif [ "${{ST_AGENT_SETUP_FILES:-1}}" = 1 ]; then
python3 -I - setup <<'ST_FILES_SETUP' || echo 'File services need attention.' >&2
{FILES_BOOTSTRAP}
ST_FILES_SETUP
fi
"$HOME/.local/bin/secret-tunnel-agent" --version"#
    )
}

pub const AGENT_VERSION_COMMAND: &str = r#"agent="$HOME/.local/bin/secret-tunnel-agent"
if [ -e "$agent" ]; then "$agent" --version; else echo 'secret-tunnel-agent нет'; fi"#;

pub fn agent_version_from_output(output: &str) -> Result<Option<&str>, String> {
    output
        .lines()
        .find_map(|line| {
            let value = line.trim().strip_prefix("secret-tunnel-agent ")?;
            if value == "нет" {
                Some(Ok(None))
            } else {
                valid_version(value).then_some(Ok(Some(value)))
            }
        })
        .unwrap_or_else(|| Err("Агент вернул неизвестную версию".into()))
}

use crate::{
    embedded_ssh as ssh,
    session_api::{ApiError, ErrorCode},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentStage {
    Check,
    Download,
    Verify,
    Install,
    Confirm,
    Complete,
}

#[derive(Serialize, Debug)]
pub struct AgentDownload {
    pub stage: AgentStage,
    pub asset: String,
    pub max_bytes: u64,
}

pub fn download(version: &str) -> Result<AgentDownload, ApiError> {
    if !valid_version(version) {
        return Err(ErrorCode::InvalidRequest.into());
    }
    Ok(AgentDownload {
        stage: AgentStage::Download,
        asset: format!("SecretTunnel-{version}-server-linux-x86_64.tar.gz"),
        max_bytes: 32 * 1024 * 1024,
    })
}

#[derive(Serialize, Debug)]
pub struct AgentReport {
    pub stage: AgentStage,
    pub installed: Option<String>,
}

// Paired tunnel keys permit the exact discovery command, not shell scripts.
// Reading a version must also work before the agent supports our data protocol.
fn discovered_version(status: u32, out: &str, err: &str) -> Result<Option<AgentReport>, ApiError> {
    #[derive(Deserialize)]
    struct Version {
        agent_version: String,
    }
    let installed = match status {
        0 => Some(
            serde_json::from_str::<Version>(out)
                .ok()
                .filter(|v| valid_version(&v.agent_version))
                .ok_or_else(|| ApiError {
                    code: ErrorCode::Integrity,
                    message: "Агент вернул неизвестную версию".into(),
                })?
                .agent_version,
        ),
        200 => None,
        201 | 126 | 127 => return Err(ApiError {
            code: ErrorCode::AgentIncompatible,
            message: "Не удалось запустить агент. Проверьте права выполнения и архитектуру сервера.".into(),
        }),
        _ if err.contains("Device access denied") => return Err(ApiError {
            code: ErrorCode::PermissionDenied,
            message: "Сервер не разрешил проверить агент с этим ключом. Выберите профиль с доступом к туннелю.".into(),
        }),
        // Older agents may only support --version.
        _ => return Ok(None),
    };
    Ok(Some(AgentReport {
        stage: AgentStage::Complete,
        installed,
    }))
}

fn confirm(
    status: u32,
    stdout: &str,
    stderr: &str,
    expected: Option<&str>,
) -> Result<AgentReport, ApiError> {
    if status != 0 {
        return Err(if stderr.contains("archive requires Linux x86_64") {
            ApiError {
                code: ErrorCode::AgentIncompatible,
                message: "Для этого сервера нет готового агента. Требуется Linux x86_64.".into(),
            }
        } else {
            ApiError {
                code: ErrorCode::OperationFailed,
                message: format!("Операция с агентом завершилась с кодом {status}."),
            }
        });
    }
    let installed = agent_version_from_output(stdout).map_err(|message| ApiError {
        code: ErrorCode::Integrity,
        message,
    })?;
    if expected.is_some() && installed != expected {
        return Err(ApiError {
            code: ErrorCode::Integrity,
            message: "Сервер не подтвердил версию установленного агента.".into(),
        });
    }
    Ok(AgentReport {
        stage: AgentStage::Complete,
        installed: installed.map(str::to_owned),
    })
}

/// The host downloads the signed release. Only verified bytes may reach this boundary.
/// Keep provisioning output local to the desktop adapter, never in the wire report.
pub async fn execute(
    server: ssh::EmbeddedServer,
    options: ssh::EmbeddedOptions,
    trust: ssh::HostTrust,
    verified: Option<(&str, Vec<u8>)>,
    progress: impl FnMut(AgentStage),
) -> Result<(AgentReport, String), ApiError> {
    execute_with_limit(server, options, trust, verified, progress, 90).await
}

pub async fn execute_with_limit(
    server: ssh::EmbeddedServer,
    options: ssh::EmbeddedOptions,
    trust: ssh::HostTrust,
    verified: Option<(&str, Vec<u8>)>,
    mut progress: impl FnMut(AgentStage),
    install_seconds: u64,
) -> Result<(AgentReport, String), ApiError> {
    let (server, options) =
        ssh::verified_route(server, options, trust).map_err(|message| ApiError {
            code: ErrorCode::InvalidEndpoint,
            message,
        })?;
    let (command, input, seconds, expected) = match verified {
        Some((version, bytes)) if valid_version(version) && !bytes.is_empty() => {
            progress(AgentStage::Install);
            (
                agent_install_command(version),
                bytes,
                install_seconds.clamp(1, 100),
                Some(version),
            )
        }
        Some(_) => return Err(ErrorCode::InvalidRequest.into()),
        None => {
            progress(AgentStage::Check);
            let (status, out, err) = ssh::run_on_server_typed(
                server.clone(),
                options.clone(),
                secret_tunnel_mux::agent::QUERY_COMMAND,
                Vec::new(),
                std::time::Duration::from_secs(15),
            )
            .await?;
            if let Some(report) = discovered_version(status, &out, &err)? {
                progress(AgentStage::Confirm);
                progress(report.stage);
                return Ok((report, out));
            }
            (AGENT_VERSION_COMMAND.into(), Vec::new(), 15, None)
        }
    };
    let (status, out, err) = ssh::run_on_server_typed(
        server,
        options,
        &command,
        input,
        std::time::Duration::from_secs(seconds),
    )
    .await?;
    if status == 0 {
        progress(AgentStage::Confirm);
    }
    let report = confirm(status, &out, &err, expected)?;
    progress(report.stage);
    Ok((report, out))
}
#[cfg(test)]
mod report_tests {
    use super::*;
    #[test]
    fn read_version_with_scoped_access() {
        let out = r#"{"agent_version":"0.4.33","protocols":[2]}"#;
        let report = discovered_version(0, out, "").unwrap().unwrap();
        assert_eq!(report.installed.as_deref(), Some("0.4.33"));
        assert_eq!(report.stage, AgentStage::Complete);
        assert!(discovered_version(200, "", "")
            .unwrap()
            .unwrap()
            .installed
            .is_none());
        assert_eq!(
            discovered_version(201, "", "").unwrap_err().code,
            ErrorCode::AgentIncompatible
        );
        assert!(discovered_version(1, "", "Usage: secret-tunnel-agent")
            .unwrap()
            .is_none());
        for malformed in ["", "{}", r#"{"agent_version":"private"}"#] {
            let error = discovered_version(0, malformed, "").unwrap_err();
            assert_eq!(error.code, ErrorCode::Integrity);
            assert!(!error.message.contains("private"));
        }
        let denied = discovered_version(1, out, "Device access denied: private").unwrap_err();
        assert_eq!(denied.code, ErrorCode::PermissionDenied);
        assert!(!denied.message.contains("private"));
    }

    #[test]
    fn verify_confirmation_and_redaction() {
        let output = "secret-tunnel-agent 1.2.3";
        assert_eq!(
            confirm(0, output, "", Some("1.2.3"))
                .unwrap()
                .installed
                .as_deref(),
            Some("1.2.3")
        );
        assert_eq!(
            confirm(0, output, "", Some("1.2.4")).unwrap_err().code,
            ErrorCode::Integrity
        );
        assert!(confirm(0, "secret-tunnel-agent нет", "", None)
            .unwrap()
            .installed
            .is_none());
        assert!(!confirm(1, output, "private", None)
            .unwrap_err()
            .message
            .contains("private"));
    }
}
