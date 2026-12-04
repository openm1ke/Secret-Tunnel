//! Process-local unlocks. Neither passphrases nor decrypted key files are saved.
use russh::keys::{
    decode_secret_key,
    ssh_key::{self, PrivateKey},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::Path,
    sync::{Mutex, OnceLock},
};
use zeroize::Zeroizing;

const MAX_FILE: u64 = 1024 * 1024;
const MAX_UNLOCKED: usize = 32;
const MAX_PASSPHRASE: usize = 16 * 1024;
const MAX_BCRYPT_ROUNDS: u32 = 256;
const INVALID: &str = "Не удалось прочитать приватный ключ SSH.";
const LOCKED: &str = "SSH_KEY_LOCKED: Разблокируйте приватный ключ SSH в настройках сервера.";
const WRONG: &str = "Не удалось расшифровать ключ. Проверьте парольную фразу и файл ключа.";

#[derive(Serialize)]
pub struct KeyState {
    pub encrypted: bool,
    pub unlocked: bool,
    pub fingerprint: String,
    pub key_id: String,
}

#[derive(Default)]
struct Vault {
    generation: u64,
    keys: HashMap<[u8; 32], PrivateKey>,
}
impl Vault {
    fn admit(&mut self, digest: [u8; 32], key: PrivateKey) -> Result<(), String> {
        if !self.keys.contains_key(&digest) && self.keys.len() >= MAX_UNLOCKED {
            return Err(
                "Достигнут лимит разблокированных ключей. Забудьте ненужные разблокировки.".into(),
            );
        }
        self.keys.insert(digest, key);
        Ok(())
    }
    fn forget(&mut self, fingerprint: &str) {
        self.generation = self.generation.wrapping_add(1);
        self.keys.retain(|_, key| {
            key.public_key()
                .fingerprint(ssh_key::HashAlg::Sha256)
                .to_string()
                != fingerprint
        });
    }
}
static VAULT: OnceLock<Mutex<Vault>> = OnceLock::new();
// KDF work is outside the cache lock, so it cannot stall active reconnects.
static UNLOCK: Mutex<()> = Mutex::new(());
// Test runtimes share the process-wide, deliberately single-admission KDF gate.
#[cfg(test)]
pub(crate) static TEST_UNLOCK: Mutex<()> = Mutex::new(());
fn vault() -> &'static Mutex<Vault> {
    VAULT.get_or_init(Default::default)
}
fn busy() -> String {
    "Другая разблокировка ключа ещё выполняется.".into()
}

struct Source {
    text: Zeroizing<String>,
    digest: [u8; 32],
}
fn read(path: &Path) -> Result<Source, String> {
    let file = File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "Файл приватного ключа SSH не найден.".to_owned()
        } else {
            "Нет доступа к файлу приватного ключа SSH.".to_owned()
        }
    })?;
    let mut text = Zeroizing::new(String::new());
    file.take(MAX_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|_| INVALID.to_owned())?;
    if text.len() as u64 > MAX_FILE {
        return Err("Файл приватного ключа SSH слишком большой.".into());
    }
    let digest = Sha256::digest(text.as_bytes()).into();
    Ok(Source { text, digest })
}
fn parse(source: &Source) -> Result<PrivateKey, String> {
    parse_text(&source.text)
}
fn parse_text(text: &str) -> Result<PrivateKey, String> {
    if text
        .trim_start()
        .starts_with("-----BEGIN OPENSSH PRIVATE KEY-----")
    {
        PrivateKey::from_openssh(text.trim()).map_err(|_| INVALID.into())
    } else {
        // Existing unencrypted PEM/PPK keys retain the engine's decoder.
        decode_secret_key(text, None).map_err(|_| INVALID.into())
    }
}

pub struct TransferKey {
    pub encoded: Zeroizing<String>,
    pub encrypted: bool,
}

/// A transfer is a copy of the file, never an export of the unlocked cache.
pub fn prepare_transfer(text: &str) -> Result<TransferKey, String> {
    const LIMIT: usize = 16 * 1024;
    if text.len() > LIMIT {
        return Err("SSH-ключ слишком велик для переноса: допустимо до 16 КиБ.".into());
    }
    let key = parse_text(text)?;
    let encrypted = key.is_encrypted();
    let encoded = if encrypted {
        check_kdf(key.kdf())?;
        // Preserve the ciphertext, KDF parameters, comments and exact line endings.
        Zeroizing::new(text.to_owned())
    } else {
        key.to_openssh(ssh_key::LineEnding::LF)
            .map_err(|_| INVALID.to_owned())?
    };
    if encoded.len() > LIMIT {
        return Err("SSH-ключ слишком велик для переноса: допустимо до 16 КиБ.".into());
    }
    Ok(TransferKey { encoded, encrypted })
}

pub fn prepare_transfer_file(path: &Path) -> Result<TransferKey, String> {
    prepare_transfer(&read(path)?.text)
}
pub fn source_id(digest: [u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

type SavedLoader = fn([u8; 32]) -> Result<Option<Zeroizing<String>>, String>;
static SAVED_LOADER: OnceLock<SavedLoader> = OnceLock::new();
pub fn set_saved_phrase_loader(loader: SavedLoader) {
    let _ = SAVED_LOADER.set(loader);
}

fn state(key: &PrivateKey, unlocked: bool, digest: [u8; 32]) -> KeyState {
    KeyState {
        key_id: source_id(digest),
        encrypted: key.is_encrypted(),
        unlocked,
        fingerprint: key
            .public_key()
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string(),
    }
}

pub fn inspect(path: &Path) -> Result<KeyState, String> {
    let source = read(path)?;
    let key = parse(&source)?;
    let unlocked = !key.is_encrypted()
        || vault()
            .lock()
            .map_err(|_| busy())?
            .keys
            .contains_key(&source.digest);
    Ok(state(&key, unlocked, source.digest))
}

pub fn unlock(path: &Path, passphrase: &str) -> Result<KeyState, String> {
    if passphrase.is_empty() || passphrase.len() > MAX_PASSPHRASE {
        return Err("Введите парольную фразу длиной до 16384 байт.".into());
    }
    let source = read(path)?;
    let key = parse(&source)?;
    unlock_source(&source, &key, passphrase, None)?;
    Ok(state(&key, true, source.digest))
}
fn unlock_source(
    source: &Source,
    key: &PrivateKey,
    passphrase: &str,
    generation: Option<u64>,
) -> Result<(), String> {
    if !key.is_encrypted() {
        return Ok(());
    }
    if passphrase.is_empty() || passphrase.len() > MAX_PASSPHRASE {
        return Err(WRONG.into());
    }
    let _operation = UNLOCK.try_lock().map_err(|_| busy())?;
    let generation = generation.unwrap_or(vault().lock().map_err(|_| busy())?.generation);
    check_kdf(key.kdf())?;
    let decoded = key.decrypt(passphrase).map_err(|_| WRONG.to_owned())?;
    let mut vault = vault().lock().map_err(|_| busy())?;
    if vault.generation != generation {
        return Err("Разблокировка отменена. Повторите ввод фразы.".into());
    }
    vault.admit(source.digest, decoded)
}

fn check_kdf(kdf: &ssh_key::Kdf) -> Result<(), String> {
    match kdf {
        ssh_key::Kdf::Bcrypt { rounds, salt }
            if (1..=MAX_BCRYPT_ROUNDS).contains(rounds) && (1..=64).contains(&salt.len()) =>
        {
            Ok(())
        }
        _ => Err("Параметры шифрования ключа превышают поддерживаемые ограничения.".into()),
    }
}

pub fn forget(fingerprint: &str) -> Result<(), String> {
    vault().lock().map_err(|_| busy())?.forget(fingerprint);
    Ok(())
}
pub fn load(path: &Path) -> Result<PrivateKey, String> {
    load_with_saved(path, SAVED_LOADER.get().copied())
}
fn load_with_saved(path: &Path, loader: Option<SavedLoader>) -> Result<PrivateKey, String> {
    let unavailable = |error: String| format!("SSH_KEY_UNAVAILABLE: {error}");
    let source = read(path).map_err(unavailable)?;
    let key = parse(&source).map_err(unavailable)?;
    if !key.is_encrypted() {
        return Ok(key);
    }
    if let Some(cached) = vault()
        .lock()
        .map_err(|_| busy())?
        .keys
        .get(&source.digest)
        .cloned()
    {
        return Ok(cached);
    }
    let generation = vault().lock().map_err(|_| busy())?.generation;
    if let Some(loader) = loader {
        if let Some(phrase) = loader(source.digest)? {
            // Reuse the already-read source: replacement during the OS prompt cannot
            // bind a saved phrase to different bytes under the same file path.
            unlock_source(&source, &key, &phrase, Some(generation))?;
            return vault()
                .lock()
                .map_err(|_| busy())?
                .keys
                .get(&source.digest)
                .cloned()
                .ok_or_else(|| LOCKED.into());
        }
    }
    Err(LOCKED.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_preserves_encryption_even_when_the_cache_is_unlocked() {
        let _test = TEST_UNLOCK.lock().unwrap();
        let key: PrivateKey = ssh_key::private::Ed25519Keypair::from_seed(&[143; 32]).into();
        let encrypted = key
            .encrypt_with(
                ssh_key::Cipher::Aes256Ctr,
                ssh_key::Kdf::Bcrypt {
                    rounds: 1,
                    salt: vec![42; 16],
                },
                123,
                "transfer fixture 🔐",
            )
            .unwrap()
            .to_openssh(ssh_key::LineEnding::CRLF)
            .unwrap();
        let source = prepare_transfer(&encrypted).unwrap();
        assert!(source.encrypted);
        assert_eq!(source.encoded.as_bytes(), encrypted.as_bytes());
        let path = std::env::temp_dir().join(format!("st-transfer-{}.key", rand::random::<u128>()));
        let fingerprint = key
            .public_key()
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string();
        struct Cleanup(std::path::PathBuf, String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
                let _ = forget(&self.1);
            }
        }
        let _cleanup = Cleanup(path.clone(), fingerprint);
        std::fs::write(&path, encrypted.as_bytes()).unwrap();
        assert!(!inspect(&path).unwrap().unlocked);
        unlock(&path, "transfer fixture 🔐").unwrap();
        let exported = prepare_transfer_file(&path).unwrap();
        assert!(exported.encrypted);
        assert_eq!(exported.encoded.as_bytes(), encrypted.as_bytes());
        assert!(PrivateKey::from_openssh(exported.encoded.as_bytes())
            .unwrap()
            .is_encrypted());
        assert_eq!(std::fs::read(&path).unwrap(), encrypted.as_bytes());
        let plain = key.to_openssh(ssh_key::LineEnding::LF).unwrap();
        assert!(!prepare_transfer(&plain).unwrap().encrypted);
        assert!(prepare_transfer("not a private key").is_err());
        assert!(prepare_transfer(&"x".repeat(16 * 1024 + 1)).is_err());
    }

    #[test]
    fn encrypted_file_requires_exact_phrase_and_changed_bytes_invalidate_unlock() {
        let _test = TEST_UNLOCK.lock().unwrap();
        // Public fixture seed; never a user's key or password.
        let key: PrivateKey = ssh_key::private::Ed25519Keypair::from_seed(&[82; 32]).into();
        let path = std::env::temp_dir().join(format!(
            "st-identity-{}-{}.key",
            std::process::id(),
            rand::random::<u128>()
        ));
        struct Cleanup(std::path::PathBuf, String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
                let _ = forget(&self.1);
            }
        }
        let _cleanup = Cleanup(
            path.clone(),
            key.public_key()
                .fingerprint(ssh_key::HashAlg::Sha256)
                .to_string(),
        );
        let encrypted = |phrase: &str, salt| {
            key.encrypt_with(
                ssh_key::Cipher::Aes256Ctr,
                ssh_key::Kdf::Bcrypt {
                    rounds: 1,
                    salt: vec![salt; 16],
                },
                123,
                phrase,
            )
            .unwrap()
            .to_openssh(ssh_key::LineEnding::LF)
            .unwrap()
        };
        let phrase = "  фраза 🔑  ";
        let original = encrypted(phrase, 10);
        std::fs::write(&path, original.as_bytes()).unwrap();
        assert!(inspect(&path).unwrap().encrypted);
        assert!(!inspect(&path).unwrap().unlocked);
        assert!(load(&path).unwrap_err().starts_with("SSH_KEY_LOCKED"));
        let error = unlock(&path, "secret-wrong-phrase").err().unwrap();
        assert_eq!(error, WRONG);
        assert!(!error.contains("secret-wrong-phrase"));
        assert!(!inspect(&path).unwrap().unlocked);
        let unlocked = unlock(&path, phrase).unwrap();
        assert!(unlocked.unlocked);
        assert_eq!(load(&path).unwrap().public_key(), key.public_key());
        assert_eq!(std::fs::read(&path).unwrap(), original.as_bytes());
        let json = serde_json::to_string(&unlocked).unwrap();
        assert!(!json.contains(phrase));
        assert!(!json.contains("PRIVATE KEY"));

        std::fs::write(&path, encrypted("another fixture phrase", 11).as_bytes()).unwrap();
        assert!(!inspect(&path).unwrap().unlocked);
        assert!(load(&path).is_err());
        assert!(unlock(&path, phrase).is_err());
        unlock(&path, "another fixture phrase").unwrap();
        forget(&unlocked.fingerprint).unwrap();
        assert!(load(&path).is_err());
        std::fs::write(
            &path,
            key.to_openssh(ssh_key::LineEnding::LF).unwrap().as_bytes(),
        )
        .unwrap();
        assert!(!inspect(&path).unwrap().encrypted);
        assert_eq!(load(&path).unwrap().public_key(), key.public_key());
    }

    #[test]
    fn kdf_work_and_cache_admission_are_bounded() {
        assert!(check_kdf(&ssh_key::Kdf::Bcrypt {
            rounds: MAX_BCRYPT_ROUNDS + 1,
            salt: vec![1; 16]
        })
        .is_err());
        assert!(check_kdf(&ssh_key::Kdf::Bcrypt {
            rounds: 1,
            salt: vec![1; 65]
        })
        .is_err());
        let key: PrivateKey = ssh_key::private::Ed25519Keypair::from_seed(&[81; 32]).into();
        let mut vault = Vault::default();
        for id in 0..MAX_UNLOCKED {
            vault.admit([id as u8; 32], key.clone()).unwrap();
        }
        assert!(vault.admit([255; 32], key.clone()).is_err());
        vault.admit([0; 32], key.clone()).unwrap();
        vault.forget(
            &key.public_key()
                .fingerprint(ssh_key::HashAlg::Sha256)
                .to_string(),
        );
        assert!(vault.keys.is_empty());
    }
}

#[cfg(test)]
mod saved_phrase_tests {
    use super::*;
    #[test]
    fn saved_phrase_decrypts_only_current_source_and_failure_does_not_cache() {
        let _test = TEST_UNLOCK.lock().unwrap();
        let private: PrivateKey = ssh_key::private::Ed25519Keypair::from_seed(&[93; 32]).into();
        let encrypted = private
            .encrypt_with(
                ssh_key::Cipher::Aes256Ctr,
                ssh_key::Kdf::Bcrypt {
                    rounds: 1,
                    salt: vec![7; 16],
                },
                42,
                "test-only-saved-phrase",
            )
            .unwrap();
        let directory =
            std::env::temp_dir().join(format!("st-saved-test-{}", rand::random::<u128>()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("identity");
        std::fs::write(
            &path,
            encrypted
                .to_openssh(ssh_key::LineEnding::LF)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let initial = inspect(&path).unwrap();
        assert!(!initial.unlocked);
        assert!(
            load_with_saved(&path, Some(|_| Ok(Some(Zeroizing::new("wrong".into()))))).is_err()
        );
        assert!(!inspect(&path).unwrap().unlocked);
        assert!(load_with_saved(
            &path,
            Some(|_| {
                vault().lock().unwrap().generation += 1;
                Ok(Some(Zeroizing::new("test-only-saved-phrase".into())))
            })
        )
        .is_err());
        assert!(!inspect(&path).unwrap().unlocked);
        let restored = load_with_saved(
            &path,
            Some(|_| Ok(Some(Zeroizing::new("test-only-saved-phrase".into())))),
        )
        .unwrap();
        assert_eq!(restored.public_key(), private.public_key());
        assert!(inspect(&path).unwrap().unlocked);
        // Re-importing the original bytes at another path retains the same binding.
        let other = directory.join("copied");
        std::fs::copy(&path, &other).unwrap();
        assert_eq!(initial.key_id, inspect(&other).unwrap().key_id);
        forget(&initial.fingerprint).unwrap();
        assert!(!inspect(&path).unwrap().unlocked);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
