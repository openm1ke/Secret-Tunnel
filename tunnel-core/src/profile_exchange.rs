//! FFI adapters share key validation as well as the envelope format.
use crate::embedded_ssh::identity;
use crate::profile_transfer::{self as transfer, Document};

fn keys(document: &mut Document) -> Result<Vec<bool>, String> {
    document.validate()?;
    let mut encrypted = Vec::new();
    for server in &mut document.servers {
        let key = identity::prepare_transfer(&server.private_key)?;
        encrypted.push(key.encrypted);
        server.replace_key(key.encoded.to_string());
    }
    Ok(encrypted)
}
pub fn export(raw: &str) -> Result<String, String> {
    if raw.len() > transfer::MAX_PLAIN {
        return Err("Слишком много данных для переноса".into());
    }
    let mut document: Document =
        serde_json::from_str(raw).map_err(|_| "Некорректные данные серверов")?;
    let encrypted = keys(&mut document)?;
    let code = transfer::generate_code();
    let link = transfer::encrypt(&document, &code)?;
    Ok(serde_json::json!({"qr_available":transfer::qr_svg(&link).is_some(),"link":link,"code":code,"server_count":document.servers.len(),"encrypted_keys":encrypted.iter().filter(|value| **value).count()}).to_string())
}
pub fn open(payload: &str, code: &str, preview: bool) -> Result<String, String> {
    open_installed(payload, code, preview, None)
}
pub fn open_installed(
    payload: &str,
    code: &str,
    preview: bool,
    dir: Option<&std::path::Path>,
) -> Result<String, String> {
    let mut document = crate::embedded_ssh::devices::decrypt(payload, code)?;
    let encrypted = keys(&mut document)?;
    if preview {
        let mut value =
            serde_json::to_value(document.preview()).map_err(|_| "Не удалось прочитать перенос")?;
        for (server, encrypted) in value["servers"]
            .as_array_mut()
            .ok_or("Не удалось прочитать перенос")?
            .iter_mut()
            .zip(encrypted)
        {
            server["key_encrypted"] = encrypted.into();
        }
        crate::embedded_ssh::devices::preview(&document, &mut value)?;
        serde_json::to_string(&value)
    } else {
        crate::embedded_ssh::devices::accept_installed(&mut document, dir)?;
        serde_json::to_string(&document)
    }
    .map_err(|_| "Не удалось прочитать перенос".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::ssh_key::{self, PrivateKey};

    #[test]
    fn encrypted_key_survives_the_transfer_and_requires_its_original_phrase() {
        let _gate = identity::TEST_UNLOCK.lock().unwrap();
        let key: PrivateKey = ssh_key::private::Ed25519Keypair::from_seed(&[144; 32]).into();
        let phrase = "  transfer fixture 🔐  ";
        let encrypted = key
            .encrypt_with(
                ssh_key::Cipher::Aes256Ctr,
                ssh_key::Kdf::Bcrypt {
                    rounds: 1,
                    salt: vec![17; 16],
                },
                123,
                phrase,
            )
            .unwrap()
            .to_openssh(ssh_key::LineEnding::LF)
            .unwrap();
        let document = Document {
            version: 1,
            roots: vec!["fixture".into()],
            servers: vec![transfer::Server {
                id: "fixture".into(),
                name: "Encrypted key QA".into(),
                host: "203.0.113.20".into(),
                port: 2222,
                user: "demo".into(),
                host_key_sha256: format!("SHA256:{}", "A".repeat(43)),
                private_key: encrypted.to_string(),
                jump_id: None,
            }],
        };
        let exported: serde_json::Value =
            serde_json::from_str(&export(&serde_json::to_string(&document).unwrap()).unwrap())
                .unwrap();
        assert_eq!(exported["encrypted_keys"], 1);
        assert_eq!(exported["qr_available"], true);
        assert!(!exported.to_string().contains(phrase));
        assert!(!exported.to_string().contains("PRIVATE KEY"));
        let payload = exported["link"].as_str().unwrap();
        let code = exported["code"].as_str().unwrap();
        assert!(open(payload, &transfer::generate_code(), true).is_err());
        let preview: serde_json::Value =
            serde_json::from_str(&open(payload, code, true).unwrap()).unwrap();
        assert_eq!(preview["servers"][0]["key_encrypted"], true);
        assert!(!preview.to_string().contains("private_key"));
        assert!(!preview.to_string().contains(phrase));
        let restored: Document =
            serde_json::from_str(&open(payload, code, false).unwrap()).unwrap();
        assert_eq!(
            restored.servers[0].private_key.as_bytes(),
            encrypted.as_bytes()
        );
        let path =
            std::env::temp_dir().join(format!("st-profile-key-{}.key", rand::random::<u128>()));
        struct Cleanup(std::path::PathBuf, String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
                let _ = identity::forget(&self.1);
            }
        }
        let _cleanup = Cleanup(
            path.clone(),
            key.public_key()
                .fingerprint(ssh_key::HashAlg::Sha256)
                .to_string(),
        );
        std::fs::write(&path, &restored.servers[0].private_key).unwrap();
        assert!(!identity::inspect(&path).unwrap().unlocked);
        assert!(identity::unlock(&path, "wrong fixture phrase").is_err());
        identity::unlock(&path, phrase).unwrap();
        assert_eq!(
            identity::load(&path).unwrap().public_key(),
            key.public_key()
        );
        assert_eq!(std::fs::read(&path).unwrap(), encrypted.as_bytes());
    }
}
