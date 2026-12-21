use serde_json::Value;
use zeroize::Zeroizing;

fn state_value(state: crate::embedded_ssh::identity::KeyState) -> Result<Value, String> {
    let remembered = crate::key_store::remembered(&state.key_id);
    let mut value =
        serde_json::to_value(state).map_err(|_| "Не удалось получить состояние ключа.")?;
    value["remembered"] = remembered.as_ref().copied().unwrap_or(false).into();
    // Missing/corrupt store metadata must not prevent a manual SSH unlock.
    if let Err(error)=remembered {value["save_error"]=error.into();}
    value["can_remember"] = crate::key_store::supported().into();
    Ok(value)
}

#[tauri::command(async)]
pub fn ssh_key_state(key_path: String) -> Result<Value, String> {
    return state_value(crate::embedded_ssh::identity::inspect(
        std::path::Path::new(&crate::expand_home(&key_path)),
    )?);
}

#[tauri::command(async)]
pub fn ssh_key_unlock(
    key_path: String,
    passphrase: String,
    remember: Option<bool>,
) -> Result<Value, String> {
    let passphrase = Zeroizing::new(passphrase);
    {
        let state = crate::embedded_ssh::identity::unlock(
            std::path::Path::new(&crate::expand_home(&key_path)),
            &passphrase,
        )?;
        let save_error = if remember.unwrap_or(false) && state.encrypted {
            crate::key_store::save(&state.key_id, &passphrase).err()
        } else {
            None
        };
        let mut value = state_value(state)?;
        if let Some(error) = save_error {
            value["save_error"] = error.into();
        }
        Ok(value)
    }
}

#[tauri::command(async)]
pub fn ssh_key_remove_saved(key_path: String) -> Result<(), String> {
    {
        let state = crate::embedded_ssh::identity::inspect(std::path::Path::new(
            &crate::expand_home(&key_path),
        ))?;
        crate::key_store::remove(&state.key_id)?;
        crate::embedded_ssh::identity::forget(&state.fingerprint)
    }
}

#[tauri::command(async)]
pub fn ssh_key_forget(fingerprint: String) -> Result<(), String> {
    return crate::embedded_ssh::identity::forget(&fingerprint);
}
