//! Wrap the random Drive identity, never the SSH file or its passphrase.
//! Only the final hop participates. One immutable envelope per SSH account.
use super::*;
use ring::{
    aead, hkdf,
    rand::{SecureRandom, SystemRandom},
};
use russh::keys::ssh_key::PrivateKey;
use std::path::Path;

const SCRIPT: &[u8] = include_bytes!("../../../scripts/drive-key.py");
const DOMAIN: &[u8] = b"secret-tunnel/drive/ssh-wrap/v1";
const BAD: &str = "Ключ SSH не открывает этот Drive. Проверьте ключ конечного сервера, адрес, порт и пользователя.";
const INVALID: &str = "Не удалось прочитать защищённый ключ Drive. Проверьте права на ~/.config/secret-tunnel/drive-key-v1.json и целостность файла.";
const UNSUPPORTED: &str =
    "Для доступа к Drive по SSH нужен файловый ключ Ed25519, ECDSA или RSA от 2048 бит.";
const CONFLICT: &str = "Доступ по SSH уже настроен. Обновите список. Существующий ключ не заменён.";
const CHANGED: &str =
    "Защищённый ключ Drive на сервере изменился или удалён. Проверьте сервер и резервную копию.";
const BUSY: &str = "Завершите отправку или отмените её перед подключением ключа SSH.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u8,
    salt: [u8; 32],
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
}

fn wrapping_key(
    private: &PrivateKey,
    salt: &[u8; 32],
    scope: &str,
) -> Result<aead::LessSafeKey, String> {
    let extract = hkdf::Salt::new(hkdf::HKDF_SHA256, salt);
    let data = private.key_data();
    let secret = if let Some(pair) = data.ed25519() {
        extract.extract(&*Zeroizing::new(pair.private.to_bytes()))
    } else if let Some(pair) = data.ecdsa() {
        extract.extract(pair.private_key_bytes())
    } else if let Some(pair) = data.rsa().filter(|k| k.key_size() >= 2048) {
        extract.extract(pair.private().d().as_bytes())
    } else {
        return Err(UNSUPPORTED.into());
    };
    let public = private.public_key().to_bytes().map_err(|_| BAD)?;
    let info = [DOMAIN, scope.as_bytes(), public.as_slice()];
    let key = secret.expand(&info, &aead::AES_256_GCM).map_err(|_| BAD)?;
    Ok(aead::LessSafeKey::new(key.into()))
}

fn seal(ssh: &PrivateKey, scope: &str, owner: &pq::Identity) -> Result<Vec<u8>, String> {
    let rng = SystemRandom::new();
    let mut salt = [0; 32];
    let mut nonce = [0; 12];
    rng.fill(&mut salt).map_err(|_| INVALID)?;
    rng.fill(&mut nonce).map_err(|_| INVALID)?;
    let key = wrapping_key(ssh, &salt, scope)?;
    let mut bytes = Zeroizing::new(owner.to_string().expose_secret().as_bytes().to_vec());
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::from(DOMAIN),
        &mut *bytes,
    )
    .map_err(|_| INVALID)?;
    serde_json::to_vec(&Envelope {
        version: 1,
        salt,
        nonce,
        ciphertext: bytes.to_vec(),
    })
    .map_err(|_| INVALID.into())
}

fn open(ssh: &PrivateKey, scope: &str, blob: &[u8]) -> Result<pq::Identity, String> {
    if blob.len() > 2048 {
        return Err(INVALID.into());
    }
    let envelope: Envelope = serde_json::from_slice(blob).map_err(|_| INVALID)?;
    if envelope.version != 1 || envelope.ciphertext.len() > 256 {
        return Err(INVALID.into());
    }
    let key = wrapping_key(ssh, &envelope.salt, scope)?;
    let mut bytes = Zeroizing::new(envelope.ciphertext);
    let plain = key
        .open_in_place(
            aead::Nonce::assume_unique_for_key(envelope.nonce),
            aead::Aad::from(DOMAIN),
            &mut bytes,
        )
        .map_err(|_| BAD)?;
    std::str::from_utf8(plain)
        .map_err(|_| BAD)?
        .parse()
        .map_err(|_| BAD.into())
}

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
