//! Wrap the random Drive identity, never the SSH file or its passphrase.
//! Only the final hop participates. One immutable envelope per SSH account.
use super::*;
use crate::drive_key_crypto::{seal,open,BAD,INVALID};
use std::path::Path;

const SCRIPT: &[u8] = include_bytes!("../../../scripts/drive-key.py");
const CONFLICT: &str = "Доступ по SSH уже настроен. Обновите список. Существующий ключ не заменён.";
const CHANGED: &str =
    "Защищённый ключ Drive на сервере изменился или удалён. Проверьте сервер и резервную копию.";
const BUSY: &str = "Завершите отправку или отмените её перед подключением ключа SSH.";

async fn remote(target: &Target, blob: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let cmd = format!("python3 -I -c 'import sys; exec(compile(sys.stdin.buffer.read({}),\"drive-key\",\"exec\"))'",SCRIPT.len());
    let (exit, result, _) = embedded_ssh::run_on_server(
        target.0.clone(),
        target.1.clone(),
        &cmd,
        [SCRIPT, blob].concat(),
        Duration::from_secs(12),
    )
    .await?;
    if exit != 0 || result.len() > 2048 || result.is_empty() {
        return Err(INVALID.into());
    }
    if result == "none" && blob.is_empty() {
        return Ok(None);
    }
    if !blob.is_empty() && blob != result.as_bytes() {
        return Err(CONFLICT.into());
    }
    Ok(Some(result.into_bytes()))
}

// A pin prevents silent fallback to a different device key after deletion
// of the server copy. Never store a decrypted identity from another machine.
fn pin_path(scope: &str) -> Result<std::path::PathBuf, String> {
    Ok(crate::app_config_dir("secret-tunnel")?
        .join("drive-key-pins-v1")
        .join(scope))
}

fn pin_file(path: &Path, blob: Option<&[u8]>) -> Result<(), String> {
    let expected = blob.map(|b| Sha256::digest(b));
    if let Some(digest) = expected.as_ref().filter(|_| !path.exists()) {
        let parent = path.parent().ok_or(INVALID)?;
        std::fs::create_dir_all(parent).map_err(|_| INVALID)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|_| INVALID)?;
        tmp.write_all(digest).map_err(|_| INVALID)?;
        tmp.as_file().sync_all().map_err(|_| INVALID)?;
        match tmp.persist_noclobber(path) {
            Ok(_) => return Ok(()),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(INVALID.into()),
        }
    }
    match (File::open(path), expected) {
        (Err(err), None) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        (Ok(file), Some(digest)) => {
            let mut actual = vec![];
            file.take(33)
                .read_to_end(&mut actual)
                .map_err(|_| INVALID)?;
            if actual[..] != digest[..] {
                return Err(CHANGED.into());
            }
            Ok(())
        }
        _ => Err(CHANGED.into()),
    }
}

pub(super) enum Access {
    Local(String),
    Bound(pq::Identity),
}

impl Access {
    pub(super) fn read(&self) -> Result<Option<pq::Identity>, String> {
        match self {
            Self::Local(scope) => active_key(scope),
            Self::Bound(identity) => Ok(Some(identity.clone())),
        }
    }
    pub(super) fn key(&self) -> Result<pq::Identity, String> {
        self.read()?.ok_or_else(|| KEY_MISSING.into())
    }
}

pub(super) async fn access(target: &Target) -> Result<Access, String> {
    let scope = key_scope(&target.0);
    let value = remote(target, &[]).await?;
    let path = target.0.key_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let pin = pin_path(&scope)?;
        let Some(blob) = value else {
            pin_file(&pin, None)?;
            return Ok(Access::Local(scope));
        };
        let ssh = embedded_ssh::identity::load(Path::new(&path))?;
        let identity = open(&ssh, &scope, &blob)?;
        pin_file(&pin, Some(&blob))?;
        Ok(Access::Bound(identity))
    })
    .await
    .map_err(|_| INVALID)?
}

#[tauri::command]
pub(crate) async fn drive_bind_ssh(
    server_id: String,
    expected: Option<String>,
) -> Result<KeyInfo, String> {
    let target = credentials(&server_id)?;
    let Access::Local(scope) = access(&target).await? else {
        return Err(CONFLICT.into());
    };
    if upload::drive_upload_state(server_id).await?.is_some() {
        return Err(BUSY.into());
    }
    let path = target.0.key_path.clone();
    let binding_scope = scope.clone();
    let (blob, description) = file_command_on(target.clone(), move |client| {
        let info = client.info().map_err(transfer_error)?;
        if !info.drive || !info.folders {
            return Err("FILES_SETUP_REQUIRED".into());
        }
        let local = active_key(&binding_scope)?;
        if local.as_ref().map(|k| describe(k, false).fingerprint) != expected {
            return Err(layout::STALE.into());
        }
        let owner = if info.usage.reserved_bytes == 0
            && client.layout().map_err(transfer_error)?.is_empty()
        {
            // A new server gets an independent random key, even if an old device key exists.
            pq::Identity::generate()
        } else {
            let original = local.ok_or(KEY_MISSING)?;
            if !verify_restore(client, &original)? {
                return Err(NO_PROOF.into());
            }
            original
        };
        let private = embedded_ssh::identity::load(Path::new(&path))?;
        let blob = seal(&private, &binding_scope, &owner)?;
        let verified = open(&private, &binding_scope, &blob)?;
        if verified.to_public().to_string() != owner.to_public().to_string() {
            return Err(BAD.into());
        }
        let mut description = describe(&owner, true);
        description.ssh = true;
        Ok((blob, description))
    })
    .await?;
    remote(&target, &blob).await?;
    pin_file(&pin_path(&scope)?, Some(&blob))?;
    Ok(description)
}

#[cfg(test)]
mod tests;
