//! Versioned management calls. Configuration and verified download paths are
//! supplied only by trusted hosts, separately from serializable commands.
use crate::{
    agent_update::{self, AgentStage},
    embedded_ssh as ssh, server_monitor,
    session_api::{ApiError, ErrorCode, VERSION},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use tokio::sync::oneshot;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    version: u16,
    action: Command,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Inspect { id: String, include_updates: bool },
    Cancel { id: String },
    Check { id: Option<String> },
    Download { version: String },
    Install { version: String },
    Diagnostics {},
}
type Pending = HashMap<String, oneshot::Sender<()>>;
static ACTIVE: LazyLock<Mutex<Pending>> = LazyLock::new(Default::default);
fn validate_id(id: &str) -> Result<(), ApiError> {
    if id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(ErrorCode::InvalidRequest.into())
    }
}
struct Registration(String);
impl Drop for Registration {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}
pub fn cancel(id: &str) -> Result<bool, ApiError> {
    validate_id(id)?;
    let mut pending = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    // Retain a closed sender until the cancelled owner releases its registration.
    let Some(sender) = pending.get_mut(id) else {
        return Ok(false);
    };
    let (closed, _) = oneshot::channel();
    Ok(std::mem::replace(sender, closed).send(()).is_ok())
}
async fn cancellable<T>(
    id: String,
    work: impl std::future::Future<Output = Result<T, ApiError>>,
) -> Result<T, ApiError> {
    validate_id(&id)?;
    let (send, recv) = oneshot::channel();
    {
        let mut pending = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if pending.contains_key(&id) {
            return Err(ErrorCode::Conflict.into());
        }
        if pending.len() >= 8 {
            return Err(ErrorCode::Busy.into());
        }
        pending.insert(id.clone(), send);
    }
    let _guard = Registration(id);
    tokio::select! {biased;
        _=recv=>Err(ErrorCode::Cancelled.into()),
        result=work=>result
    }
}
pub async fn inspect(
    id: String,
    server: ssh::EmbeddedServer,
    options: ssh::EmbeddedOptions,
    updates: bool,
    trust: ssh::HostTrust,
) -> Result<server_monitor::Snapshot, ApiError> {
    cancellable(
        id,
        server_monitor::inspect_with_trust(server, options, updates, trust),
    )
    .await
}
fn target(config: &str) -> Result<(ssh::EmbeddedServer, ssh::EmbeddedOptions), ApiError> {
    if config.len() > 1024 * 1024 {
        return Err(ErrorCode::InvalidEndpoint.into());
    }
    let endpoint: crate::drive::Endpoint =
        serde_json::from_str(config).map_err(|_| ErrorCode::InvalidEndpoint)?;
    endpoint
        .target()
        .map_err(|_| ErrorCode::InvalidEndpoint.into())
}
fn encode(value: impl Serialize) -> Result<serde_json::Value, ApiError> {
    serde_json::to_value(value).map_err(|_| ErrorCode::Internal.into())
}
pub fn failure(mut error: ApiError, stage: Option<AgentStage>) -> String {
    let msg = match error.code {
        ErrorCode::InvalidRequest => "Некорректный запрос сервера.",
        ErrorCode::UnsupportedVersion => "Обновите приложение.",
        ErrorCode::Busy => "Дождитесь завершения текущей проверки.",
        ErrorCode::Cancelled => "Проверка отменена.",
        ErrorCode::Conflict => "Проверка уже запущена.",
        ErrorCode::Internal => "Не удалось обработать ответ ядра.",
        _ => &error.message,
    };
    error.message = msg.to_owned();
    serde_json::json!({"version":VERSION,"status":"error","value":error,"stage":stage}).to_string()
}
pub fn dispatch(config: &str, raw: &str, archive: &str) -> String {
    let mut stage = None;
    let mut run = || {
        if raw.len() > 4096 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let call: Call = serde_json::from_str(raw).map_err(|_| ErrorCode::InvalidRequest)?;
        if call.version != VERSION {
            return Err(ErrorCode::UnsupportedVersion.into());
        }
        let rt = || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| ErrorCode::Internal)
        };
        match call.action {
            Command::Cancel { id } => encode(serde_json::json!({"cancelled":cancel(&id)?})),
            Command::Download { version } => encode(agent_update::download(&version)?),
            Command::Diagnostics {} => encode(crate::diagnostics::current()),
            Command::Inspect {
                id,
                include_updates,
            } => {
                validate_id(&id)?;
                let (server, options) = target(config)?;
                encode(rt()?.block_on(inspect(
                    id,
                    server,
                    options,
                    include_updates,
                    ssh::HostTrust::Pinned,
                ))?)
            }
            action => {
                let (server, options) = target(config)?;
                let verified = match &action {
                    Command::Install { version }
                        if agent_update::valid_version(version) && !archive.is_empty() =>
                    {
                        stage = Some(AgentStage::Verify);
                        let bytes = crate::release_trust::read_verified_agent(
                            std::path::Path::new(archive),
                            version,
                        )
                        .map_err(|_| ApiError {
                            code: ErrorCode::Integrity,
                            message: "Не удалось проверить подпись или контрольную сумму агента."
                                .into(),
                        })?;
                        Some((version.as_str(), bytes))
                    }
                    Command::Check { .. } if archive.is_empty() => None,
                    _ => return Err(ErrorCode::InvalidRequest.into()),
                };
                let job =
                    agent_update::execute(server, options, ssh::HostTrust::Pinned, verified, |s| {
                        stage = Some(s)
                    });
                let (report, _) = match &action {
                    Command::Check { id: Some(id) } => {
                        rt()?.block_on(cancellable(id.clone(), job))?
                    }
                    _ => rt()?.block_on(job)?,
                };
                encode(report)
            }
        }
    };
    match run() {
        Ok(value) => serde_json::json!({"version":VERSION,"status":"ok","value":value}).to_string(),
        Err(e) => failure(e, stage),
    }
}
/// Original JNI/C entry points remain available for older hosts.
pub fn legacy_agent(config: &str, version: &str, archive: &str, install_only: bool) -> String {
    use serde_json::json;
    let action = if archive.is_empty() && !install_only {
        json!({"op":"check"})
    } else {
        json!({"op":"install","version":version})
    };
    let raw = dispatch(
        config,
        &json!({"version":VERSION,"action":action}).to_string(),
        archive,
    );
    let response: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
    if response["status"] != "ok" {
        return json!({"error":response["value"]["message"]}).to_string();
    }
    if install_only {
        json!({"ok":true}).to_string()
    } else {
        json!({"version":response["value"]["installed"]}).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_commands_before_credentials() {
        for (request, code) in [
            (
                r#"{"version":2,"action":{"op":"check"}}"#,
                "unsupported_version",
            ),
            (
                r#"{"version":1,"action":{"op":"check","path":"secret"}}"#,
                "invalid_request",
            ),
            (
                r#"{"version":1,"action":{"op":"inspect","id":"bad","include_updates":false}}"#,
                "invalid_request",
            ),
            (
                r#"{"version":1,"action":{"op":"check"}}"#,
                "invalid_endpoint",
            ),
        ] {
            let reply = dispatch("private", request, "");
            assert!(
                reply.contains(code) && !reply.contains("private"),
                "{reply}"
            );
        }
    }
    #[tokio::test]
    async fn cancellation_is_scoped_and_releases_id() {
        let id = "a".repeat(32);
        let work = cancellable::<()>(id.clone(), std::future::pending());
        tokio::pin!(work);
        tokio::select! {biased;_= &mut work=>panic!(),_=tokio::task::yield_now()=>{}}
        assert_eq!(
            cancellable(id.clone(), async { Ok(()) })
                .await
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
        assert!(cancel(&id).unwrap());
        assert_eq!(work.await.unwrap_err().code, ErrorCode::Cancelled);
        assert!(!cancel(&id).unwrap());
        cancellable(id, async { Ok(()) }).await.unwrap();
    }
}
