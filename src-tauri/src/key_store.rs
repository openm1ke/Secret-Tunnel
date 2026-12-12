//! Opt-in OS credentials. The index contains only hashes, never phrases or keys.
use std::{collections::BTreeSet, io::Read, path::PathBuf, sync::Mutex};
use zeroize::Zeroizing;
static LOCK: Mutex<()> = Mutex::new(());
const MAX_ENTRIES: usize = 32;
const MAX_PHRASE: usize = 2048;
fn id_valid(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn path() -> Result<PathBuf, String> {
    Ok(crate::app_config_dir("secret-tunnel")?.join("remembered-ssh-keys.json"))
}
fn index() -> Result<BTreeSet<String>, String> {
    let path = path()?;
    if !path.exists() {
        return Ok(BTreeSet::new());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(8193).read_to_end(&mut bytes))
        .map_err(|_| "Не удалось прочитать список сохранённых фраз.")?;
    if bytes.len() > 8192 {
        return Err("Повреждён список сохранённых фраз.".into());
    }
    let ids: BTreeSet<String> =
        serde_json::from_slice(&bytes).map_err(|_| "Повреждён список сохранённых фраз.")?;
    if ids.len() > MAX_ENTRIES || ids.iter().any(|id| !id_valid(id)) {
        return Err("Повреждён список сохранённых фраз.".into());
    }
    Ok(ids)
}
fn write_index(ids: &BTreeSet<String>) -> Result<(), String> {
    let path = path()?;
    std::fs::create_dir_all(path.parent().unwrap())
        .map_err(|_| "Не удалось сохранить список фраз.")?;
    secret_tunnel_session_control::storage::replace(
        &path,
        &serde_json::to_vec(ids).map_err(|_| "Не удалось сохранить список фраз.")?,
    )
    .map_err(|_| "Не удалось сохранить список фраз.".into())
}
#[cfg(any(target_os = "macos", windows))]
pub(crate) fn native_entry(service: &str, id: &str) -> Result<keyring_core::Entry, String> {
    use std::sync::{Arc, OnceLock};
    // Select only the shipped OS backend, with no Linux/file fallback or global
    // default-store mutation. The generic wrapper also enabled unused D-Bus deps.
    static STORE: OnceLock<Result<Arc<keyring_core::CredentialStore>, String>> = OnceLock::new();
    let store = STORE
        .get_or_init(|| {
            #[cfg(target_os = "macos")]
            let store = apple_native_keyring_store::keychain::Store::new();
            #[cfg(windows)]
            let store = windows_native_keyring_store::Store::new();
            store
                .map(|store| store as Arc<keyring_core::CredentialStore>)
                .map_err(|_| "Системное хранилище паролей недоступно.".to_owned())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    keyring_core::Entry::new_in_store(store, service, id)
        .map_err(|_| "Системное хранилище паролей недоступно.".to_owned())
}
#[cfg(any(target_os = "macos", windows))]
fn entry(id: &str) -> Result<keyring_core::Entry, String> {
    if !id_valid(id) {
        return Err("Некорректный идентификатор ключа.".into());
    }
    // Test builds cannot read or overwrite credentials of the installed app.
    let namespace = crate::config_app_name("secret-tunnel");
    let service = format!("dev.secrettunnel.{namespace}.ssh-passphrase.v1");
    native_entry(&service, id).map_err(|_| "Системное хранилище паролей недоступно.".to_owned())
}
pub fn supported() -> bool {
    cfg!(any(target_os = "macos", windows))
}
pub fn remembered(id: &str) -> Result<bool, String> {
    let _guard = LOCK.lock().map_err(|_| "Хранилище занято.")?;
    Ok(index()?.contains(id))
}
pub fn save(id: &str, phrase: &str) -> Result<(), String> {
    if phrase.is_empty() || phrase.len() > MAX_PHRASE {
        return Err(
            "Сохранение поддерживает фразы до 2048 байт. Ключ уже разблокирован в памяти.".into(),
        );
    }
    let _guard = LOCK.lock().map_err(|_| "Хранилище занято.")?;
    let mut ids = index()?;
    if !ids.contains(id) && ids.len() >= MAX_ENTRIES {
        return Err("Достигнут лимит сохранённых фраз.".into());
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        let entry = entry(id)?;
        entry
            .set_password(phrase)
            .map_err(|_| "Не удалось сохранить фразу в системном хранилище.")?;
        let previous = ids.contains(id);
        ids.insert(id.into());
        if let Err(error) = write_index(&ids) {
            if !previous {
                let _ = entry.delete_credential();
            }
            return Err(error);
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (id, ids);
        Err("Сохранение фраз в этой ОС не поддерживается.".into())
    }
}
pub fn remove(id: &str) -> Result<(), String> {
    let _guard = LOCK.lock().map_err(|_| "Хранилище занято.")?;
    let mut ids = index()?;
    #[cfg(any(target_os = "macos", windows))]
    {
        match entry(id)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => {}
            Err(_) => return Err("Не удалось удалить сохранённую фразу.".into()),
        }
    }
    ids.remove(id);
    write_index(&ids)
}
pub fn load(digest: [u8; 32]) -> Result<Option<Zeroizing<String>>, String> {
    let id = crate::embedded_ssh::identity::source_id(digest);
    // No OS lookup for keys the user never opted to remember.
    if !remembered(&id)? {
        return Ok(None);
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        match entry(&id)?.get_password() {
            Ok(value)=>Ok(Some(Zeroizing::new(value))),
            Err(_)=>Err("SSH_KEY_LOCKED: Сохранённая фраза недоступна. Введите её заново или удалите сохранение.".into())
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Ok(None)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_ids_are_exact_file_hashes_not_paths() {
        assert!(id_valid(&"a".repeat(64)));
        assert!(!id_valid("../../key"));
        assert!(!id_valid(&"z".repeat(64)));
    }
    #[test]
    #[ignore = "writes a temporary credential in the OS store; run intentionally"]
    fn native_store_roundtrip_uses_only_a_random_test_entry() {
        #[cfg(any(target_os = "macos", windows))]
        {
            let id = crate::embedded_ssh::identity::source_id(rand::random());
            let entry = native_entry("dev.secrettunnel.qa.temporary-credential", &id).unwrap();
            let phrase = Zeroizing::new(format!("test-{}", rand::random::<u64>()));
            entry.set_password(&phrase).unwrap();
            let result = entry.get_password().map(Zeroizing::new);
            let removed = entry.delete_credential();
            assert!(result
                .as_ref()
                .is_ok_and(|value| value.as_str() == phrase.as_str()));
            assert!(removed.is_ok());
            assert!(matches!(
                entry.get_password(),
                Err(keyring_core::Error::NoEntry)
            ));
        }
    }

    #[test]
    #[ignore = "creates a disposable OS credential and a child process; run this exact test alone"]
    fn remembered_phrase_reopens_an_encrypted_key_in_a_fresh_process() {
        use crate::embedded_ssh::identity;
        if let Ok(path) = std::env::var("ST_KEY_STORE_QA_CHILD") {
            let path = std::path::Path::new(&path);
            assert!(!identity::inspect(path).unwrap().unlocked);
            identity::set_saved_phrase_loader(load);
            assert!(identity::load(path).is_ok());
            assert!(identity::inspect(path).unwrap().unlocked);
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        std::env::set_var("SECRET_TUNNEL_TEST_CONFIG_DIR", directory.path());
        let path = directory.path().join("encrypted.key");
        use russh::keys::ssh_key;
        let key: ssh_key::PrivateKey =
            ssh_key::private::Ed25519Keypair::from_seed(&rand::random()).into();
        let encrypted = key
            .encrypt_with(
                ssh_key::Cipher::Aes256Ctr,
                ssh_key::Kdf::Bcrypt {
                    rounds: 1,
                    salt: rand::random::<[u8; 16]>().to_vec(),
                },
                42,
                "os-fixture-only",
            )
            .unwrap();
        std::fs::write(
            &path,
            encrypted
                .to_openssh(ssh_key::LineEnding::LF)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let state = identity::unlock(&path, "os-fixture-only").unwrap();
        save(&state.key_id, "os-fixture-only").unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "key_store::tests::remembered_phrase_reopens_an_encrypted_key_in_a_fresh_process",
                "--ignored",
            ])
            .env("ST_KEY_STORE_QA_CHILD", &path)
            .output();
        let removed = remove(&state.key_id);
        let forgotten = identity::forget(&state.fingerprint);
        assert!(removed.is_ok());
        assert!(forgotten.is_ok());
        let child = child.unwrap();
        assert!(
            child.status.success(),
            "Child did not restore the OS credential: {}",
            String::from_utf8_lossy(&child.stderr)
        );
        std::env::remove_var("SECRET_TUNNEL_TEST_CONFIG_DIR");
    }
}
