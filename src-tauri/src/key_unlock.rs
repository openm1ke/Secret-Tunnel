use serde_json::Value;
use zeroize::Zeroizing;

#[tauri::command(async)]
pub fn ssh_key_state(key_path: String) -> Result<Value, String> {
    #[cfg(feature = "embedded-ssh")]
    return serde_json::to_value(crate::embedded_ssh::identity::inspect(
        std::path::Path::new(&crate::expand_home(&key_path)),
    )?)
    .map_err(|_| "Не удалось получить состояние ключа.".into());
    #[cfg(not(feature = "embedded-ssh"))]
    {
        let _ = key_path;
        Err("Эта сборка не содержит встроенный SSH.".into())
    }
}

#[tauri::command(async)]
pub fn ssh_key_unlock(key_path: String, passphrase: String) -> Result<Value, String> {
    let passphrase = Zeroizing::new(passphrase);
    #[cfg(feature = "embedded-ssh")]
    return serde_json::to_value(crate::embedded_ssh::identity::unlock(
        std::path::Path::new(&crate::expand_home(&key_path)),
        &passphrase,
    )?)
    .map_err(|_| "Не удалось получить состояние ключа.".into());
    #[cfg(not(feature = "embedded-ssh"))]
    {
        let _ = (key_path, passphrase);
        Err("Эта сборка не содержит встроенный SSH.".into())
    }
}

#[tauri::command(async)]
pub fn ssh_key_forget(fingerprint: String) -> Result<(), String> {
    #[cfg(feature = "embedded-ssh")]
    return crate::embedded_ssh::identity::forget(&fingerprint);
    #[cfg(not(feature = "embedded-ssh"))]
    {
        let _ = fingerprint;
        Err("Эта сборка не содержит встроенный SSH.".into())
    }
}
