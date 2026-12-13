//! Native picker and drop adapter to the same durable queue used on phones.
use super::*;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Files {
        folder: Option<ObjectId>,
    },
    Folder {
        folder: Option<ObjectId>,
    },
    Paths {
        paths: Vec<PathBuf>,
        folder: Option<ObjectId>,
    },
    Status,
    Run,
    Discard,
}
pub(super) fn root() -> Result<PathBuf, String> {
    Ok(crate::app_config_dir("secret-tunnel")?.join("drive-batch-v1"))
}
pub(super) fn present(target: &Target) -> Result<bool, String> {
    let dir = root()?.join(key_scope(&target.0));
    Ok(dir.join("batch.age").exists() || dir.join("pending.json").exists())
}
fn encode((server, options): &Target) -> Value {
    let jumps: Vec<_> = options
        .jumps
        .iter()
        .map(|j| {
            json!({
                "name":j.server.name,"host":j.server.host,"port":j.server.port,"user":j.server.user,
                "key_path":j.server.key_path,"host_key_sha256":j.host_key_sha256
            })
        })
        .collect();
    json!({"name":server.name,"host":server.host,"port":server.port,"user":server.user,"key_path":server.key_path,"host_key_sha256":options.host_key_sha256,"ssh_jumps":jumps})
}
#[tauri::command]
pub(crate) async fn drive_batch(
    app: AppHandle,
    server_id: String,
    action: Action,
) -> Result<Value, String> {
    super::traffic::init()?;
    crate::mobile_drive::pacing_override(super::traffic::pace);
    let target = credentials(&server_id)?;
    if !matches!(action, Action::Status) && upload::drive_upload_state(server_id).await?.is_some() {
        return Err("Сначала продолжите или отмените прежнюю отправку.".into());
    }
    let access = ssh_drive::access(&target).await?;
    let owner = access.key()?;
    let config = encode(&target).to_string();
    let root = root()?.to_string_lossy().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let request = match action {
            Action::Files { folder } | Action::Folder { folder } => {
                let folders = matches!(action, Action::Folder { .. });
                let picker = app.dialog().file().set_title(if folders {
                    "Выбрать папку для Drive"
                } else {
                    "Выбрать файлы для Drive"
                });
                let selected = if folders {
                    picker.blocking_pick_folders()
                } else {
                    picker.blocking_pick_files()
                };
                let Some(selected) = selected else {
                    return Ok(Value::Null);
                };
                let paths = selected
                    .into_iter()
                    .map(|p| {
                        p.into_path()
                            .map_err(|_| "Не удалось прочитать выбранный файл.")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                json!({"op":"enqueue","sources":paths,"folder":folder})
            }
            Action::Paths { paths, folder } => {
                json!({"op":"enqueue","sources":paths,"folder":folder})
            }
            Action::Status => json!({"op":"page"}),
            Action::Run => json!({"op":"run_queue"}),
            Action::Discard => json!({"op":"discard"}),
        };
        let request_string = request.to_string();
        let value: Value = serde_json::from_str(&crate::mobile_drive::execute_with_identity(
            &config,
            &request_string,
            &root,
            Some(owner.clone()),
        ))
        .map_err(|_| "Не удалось прочитать очередь.")?;
        if let Some(error) = value["error"].as_str() {
            return Err(error.to_owned());
        }
        if request["op"] == "discard" {
            let value: Value = serde_json::from_str(&crate::mobile_drive::execute_with_identity(
                &config,
                r#"{"op":"discard_queue"}"#,
                &root,
                Some(owner),
            ))
            .map_err(|_| "Не удалось прочитать очередь.")?;
            if let Some(error) = value["error"].as_str() {
                return Err(error.to_owned());
            }
        }
        Ok(if request["op"] == "page" {
            value["queue"].clone()
        } else {
            value
        })
    })
    .await
    .map_err(|_| "Не удалось прочитать очередь.")?
}
#[tauri::command]
pub(crate) fn drive_batch_progress(cancel: bool) -> Value {
    if cancel {
        crate::mobile_drive::cancel();
    }
    serde_json::from_str(&crate::mobile_drive::progress()).unwrap_or(json!({"busy":false}))
}
