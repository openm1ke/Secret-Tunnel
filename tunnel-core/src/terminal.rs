//! Small JSON boundary for native clients; credentials are supplied by their existing vault.
use crate::ssh_terminal::{self, Action, Size};
use serde::Deserialize;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    id: String,
    size: Size,
}
pub fn open_json(config: &str, request: &str) -> String {
    let result = (|| -> Result<ssh_terminal::Frame, String> {
        let endpoint: crate::drive::Endpoint =
            serde_json::from_str(config).map_err(|_| "Не удалось прочитать профиль сервера.")?;
        let open: Open =
            serde_json::from_str(request).map_err(|_| "Некорректный запрос терминала.")?;
        let (server, options) = endpoint.target()?;
        ssh_terminal::start(open.id, server, options, open.size)
    })();
    match result {
        Ok(value) => serde_json::to_string(&value).unwrap(),
        Err(error) => serde_json::json!({"error":error}).to_string(),
    }
}
pub fn action_json(request: &str) -> String {
    let result = (|| {
        if request.len() > 32768 {
            return Err("Слишком большой запрос терминала.".to_owned());
        }
        let action: Action =
            serde_json::from_str(request).map_err(|_| "Некорректный запрос терминала.")?;
        ssh_terminal::action(action)
    })();
    match result {
        Ok(value) => serde_json::to_string(&value).unwrap(),
        Err(error) => serde_json::json!({"error":error}).to_string(),
    }
}
