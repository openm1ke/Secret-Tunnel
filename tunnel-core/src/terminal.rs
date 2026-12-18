//! Versioned terminal boundary. Credentials never enter renderer requests.
use crate::{
    session_api::{ApiError, ErrorCode},
    ssh_terminal::{self, Action, Frame, Size},
};
use serde::{Deserialize, Serialize};
pub const VERSION: u16 = 1;
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Open { id: String, size: Size },
    Action { request: Action },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    version: u16,
    action: Command,
}
#[derive(Serialize)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
enum Body {
    Ok(Frame),
    Error(ApiError),
}
#[derive(Serialize)]
struct Reply {
    version: u16,
    #[serde(flatten)]
    body: Body,
}
pub fn response(result: Result<Frame, ApiError>) -> String {
    let result = result.map_err(|mut error| {
        match error.code {
            ErrorCode::InvalidRequest => error.message = "Некорректный запрос терминала.".into(),
            ErrorCode::UnsupportedVersion => {
                error.message = "Версия API туннеля не поддерживается. Обновите приложение.".into()
            }
            ErrorCode::Internal => error.message = "Не удалось обработать ответ ядра.".into(),
            _ => {}
        };
        error
    });
    serde_json::to_string(&Reply{version:VERSION,body:match result{Ok(frame)=>Body::Ok(frame),Err(error)=>Body::Error(error)}})
        .unwrap_or_else(|_|r#"{"version":1,"status":"error","value":{"code":"internal","message":"Terminal API error"}}"#.into())
}
/// Resolve credentials lazily for Open only; all other operations use the existing capability.
pub fn dispatch(
    raw: &str,
    mut open: impl FnMut(String, Size) -> Result<Frame, ApiError>,
) -> String {
    let mut run = || -> Result<Frame, ApiError> {
        if raw.len() > 32768 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let call: Call = serde_json::from_str(raw).map_err(|_| ErrorCode::InvalidRequest)?;
        if call.version != VERSION {
            return Err(ErrorCode::UnsupportedVersion.into());
        }
        match call.action {
            Command::Open { id, size } => {
                if !ssh_terminal::valid_id(&id) {
                    return Err(ErrorCode::InvalidRequest.into());
                }
                open(id, size.validate()?)
            }
            Command::Action { request } => {
                let id = match &request {
                    Action::Poll { id, .. }
                    | Action::Status { id }
                    | Action::Input { id, .. }
                    | Action::Resize { id, .. }
                    | Action::Close { id }
                    | Action::Touch { id } => id,
                };
                if !ssh_terminal::valid_id(id) {
                    return Err(ErrorCode::InvalidRequest.into());
                }
                ssh_terminal::action_typed(request)
            }
        }
    };
    response(run())
}
pub fn dispatch_endpoint(config: &str, raw: &str) -> String {
    dispatch(raw, |id, size| {
        if config.len() > 1024 * 1024 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let endpoint: crate::drive::Endpoint =
            serde_json::from_str(config).map_err(|_| ErrorCode::InvalidEndpoint)?;
        let (server, options) = endpoint.target().map_err(ApiError::endpoint)?;
        ssh_terminal::start_typed(id, server, options, size)
    })
}

// Old exports remain source/renderer-compatible; recovery never inspects their strings.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    id: String,
    size: Size,
}
pub fn open_json(config: &str, request: &str) -> String {
    let result = (|| -> Result<Frame, ApiError> {
        if config.len() > 1024 * 1024 || request.len() > 32768 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let endpoint: crate::drive::Endpoint =
            serde_json::from_str(config).map_err(|_| ErrorCode::InvalidEndpoint)?;
        let open: Open = serde_json::from_str(request).map_err(|_| ErrorCode::InvalidRequest)?;
        let (server, options) = endpoint.target().map_err(ApiError::endpoint)?;
        ssh_terminal::start_typed(open.id, server, options, open.size)
    })();
    legacy_response(result)
}
pub fn action_json(request: &str) -> String {
    let result = (|| -> Result<Frame, ApiError> {
        if request.len() > 32768 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let action: Action =
            serde_json::from_str(request).map_err(|_| ErrorCode::InvalidRequest)?;
        ssh_terminal::action_typed(action)
    })();
    legacy_response(result)
}
fn legacy_response(result: Result<Frame, ApiError>) -> String {
    match result {
        Ok(frame) => serde_json::to_string(&frame).unwrap(),
        Err(error) => serde_json::json!({"error":error.message}).to_string(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn refuse(_: String, _: Size) -> Result<Frame, ApiError> {
        panic!("malformed/action request reached credential resolver")
    }
    #[test]
    fn invalid_requests_are_bounded_and_do_not_echo_inputs_or_touch_credentials() {
        for raw in ["{}".into(),"secret".repeat(10000),r#"{"version":1,"action":{"op":"open","id":"secret","size":{"cols":80,"rows":24}}}"#.into(),r#"{"version":1,"action":{"op":"action","request":{"op":"status","id":"0123456789abcdef0123456789abcdef","password":"secret"}}}"#.into()] {
            let reply=dispatch(&raw,refuse);assert!(!reply.contains("secret"));
            let value:serde_json::Value=serde_json::from_str(&reply).unwrap();assert_eq!(value["status"],"error");
        }
    }
    #[test]
    fn close_before_open_is_idempotent_and_cannot_resurrect_a_capability() {
        let id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let raw=serde_json::json!({"version":1,"action":{"op":"action","request":{"op":"close","id":id}}}).to_string();
        for _ in 0..2 {
            let reply: serde_json::Value = serde_json::from_str(&dispatch(&raw, refuse)).unwrap();
            assert_eq!(reply["status"], "ok");
            assert_eq!(reply["value"]["phase"], "closed");
        }
        let raw=serde_json::json!({"version":1,"action":{"op":"action","request":{"op":"input","id":id,"data":"AA=="}}}).to_string();
        let reply: serde_json::Value = serde_json::from_str(&dispatch(&raw, refuse)).unwrap();
        assert_eq!(reply["value"]["code"], "not_found");
    }
}
