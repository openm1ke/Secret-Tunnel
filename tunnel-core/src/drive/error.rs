//! Stable causes, safe messages and explicit retry decisions. Never classify translated text.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    UnsupportedVersion,
    InvalidEndpoint,
    Busy,
    Cancelled,
    QueueConflict,
    RecoveryState,
    OperationFailed,
    Internal,
    NetworkUnavailable,
    Timeout,
    TcpConnectFailed,
    SshHandshakeFailed,
    ChannelOpenTimeout,
    AgentResponseTimeout,
    StmuxHandshakeFailed,
    TransportHeartbeatTimeout,
    AgentExecFailed,
    OsCaptureFailed,
    DnsFailed,
    RecoveryFailed,
    SshUnavailable,
    SshAuthentication,
    HostKeyRejected,
    KeyUnavailable,
    KeyMismatch,
    AgentIncompatible,
    SetupRequired,
    NotFound,
    Conflict,
    QuotaExceeded,
    Incomplete,
    Integrity,
    Storage,
    PermissionDenied,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriveError {
    pub code: ErrorCode,
    pub message: String,
}
impl std::fmt::Display for DriveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}
impl std::error::Error for DriveError {}
impl From<ErrorCode> for DriveError {
    fn from(code: ErrorCode) -> Self {
        let message = match code {
            ErrorCode::InvalidRequest => "Не удалось прочитать параметры файловой операции.",
            ErrorCode::UnsupportedVersion => {
                "Версия API Drive не поддерживается. Обновите приложение."
            }
            ErrorCode::InvalidEndpoint => {
                "Проверьте SSH-профиль и подтверждённые ключи всех узлов."
            }
            ErrorCode::Busy => "Дождитесь завершения файловой операции.",
            ErrorCode::Cancelled => "Передача остановлена",
            ErrorCode::QueueConflict => "Завершите или отмените текущую очередь.",
            ErrorCode::RecoveryState => {
                "Не удалось прочитать или сохранить очередь восстановления."
            }
            ErrorCode::OperationFailed => super::ERROR,
            ErrorCode::NetworkUnavailable => "Соединение прервано. Проверьте сеть.",
            ErrorCode::Timeout => "Сервер не ответил вовремя.",
            ErrorCode::TcpConnectFailed => "Не удалось установить TCP-соединение.",
            ErrorCode::SshHandshakeFailed => "Не удалось согласовать параметры SSH.",
            ErrorCode::ChannelOpenTimeout => {
                "SSH-аутентификация успешна, но сервер не подтвердил открытие канала."
            }
            ErrorCode::AgentResponseTimeout => "Агент не ответил вовремя.",
            ErrorCode::StmuxHandshakeFailed => "Не удалось запустить STMUX003.",
            ErrorCode::TransportHeartbeatTimeout => "Не получен ответ heartbeat STMUX003.",
            ErrorCode::AgentExecFailed => "Сервер отклонил запуск агента.",
            ErrorCode::OsCaptureFailed => "Перехват трафика недоступен.",
            ErrorCode::DnsFailed => "Не удалось получить ответ DNS.",
            ErrorCode::RecoveryFailed => "Не удалось восстановить соединение.",
            ErrorCode::SshUnavailable => "Не удалось открыть соединение SSH.",
            ErrorCode::SshAuthentication => {
                "Сервер отклонил ключ SSH. Проверьте пользователя и доступ."
            }
            ErrorCode::HostKeyRejected => "Ключ SSH-хоста не совпадает с подтверждённым.",
            ErrorCode::KeyUnavailable => "Проверьте доступ и разблокировку ключа SSH.",
            ErrorCode::KeyMismatch => super::binding::BAD,
            ErrorCode::AgentIncompatible => "Обновите серверный агент.",
            ErrorCode::SetupRequired => "FILES_SETUP_REQUIRED",
            ErrorCode::NotFound => "Файл не найден.",
            ErrorCode::Conflict => "Данные изменились. Обновите Drive.",
            ErrorCode::QuotaExceeded => "На сервере недостаточно квоты для загрузки.",
            ErrorCode::Incomplete => "Файл ещё загружается на сервер.",
            ErrorCode::Integrity => "Не удалось проверить целостность данных.",
            ErrorCode::Storage => "Не удалось прочитать или записать данные.",
            ErrorCode::PermissionDenied => "Нет доступа к файлу или каталогу.",
            ErrorCode::Internal => "Не удалось обработать ответ Drive.",
        };
        Self {
            code,
            message: message.into(),
        }
    }
}
impl DriveError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn endpoint<T>(_message: T) -> Self {
        ErrorCode::InvalidEndpoint.into()
    }
    pub fn operation(message: String) -> Self {
        Self {
            code: ErrorCode::OperationFailed,
            message,
        }
    }
}

impl ErrorCode {
    /// Unknown legacy failures retain their bounded retry behaviour. Definitive
    /// key, integrity and policy failures must wait for a user action.
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::TcpConnectFailed
                | Self::SshHandshakeFailed
                | Self::ChannelOpenTimeout
                | Self::AgentResponseTimeout
                | Self::StmuxHandshakeFailed
                | Self::TransportHeartbeatTimeout
                | Self::NetworkUnavailable
                | Self::Timeout
                | Self::SshUnavailable
                | Self::OperationFailed
        )
    }
}
impl From<String> for DriveError {
    fn from(message: String) -> Self {
        Self::operation(message)
    }
}
impl From<&str> for DriveError {
    fn from(message: &str) -> Self {
        Self::operation(message.into())
    }
}
fn io_code(kind: std::io::ErrorKind) -> ErrorCode {
    use std::io::ErrorKind::*;
    match kind {
        TimedOut | WouldBlock => ErrorCode::Timeout,
        ConnectionRefused | ConnectionReset | ConnectionAborted | NotConnected | BrokenPipe
        | UnexpectedEof | NetworkUnreachable | HostUnreachable => ErrorCode::NetworkUnavailable,
        PermissionDenied => ErrorCode::PermissionDenied,
        NotFound => ErrorCode::NotFound,
        AlreadyExists => ErrorCode::Conflict,
        InvalidData => ErrorCode::Integrity,
        _ => ErrorCode::Storage,
    }
}
impl From<std::io::Error> for DriveError {
    fn from(error: std::io::Error) -> Self {
        io_code(error.kind()).into()
    }
}
impl From<serde_json::Error> for DriveError {
    fn from(_: serde_json::Error) -> Self {
        ErrorCode::Integrity.into()
    }
}
impl From<tempfile::PersistError> for DriveError {
    fn from(error: tempfile::PersistError) -> Self {
        error.error.into()
    }
}
impl DriveError {
    pub fn file(error: secret_tunnel_files::Error) -> Self {
        use secret_tunnel_files::{Error, Failure};
        match error {
            Error::Io(io) => {
                let code = io_code(io.kind());
                Self {
                    code,
                    message: crate::drive_catalog::transfer_error(Error::Io(io)),
                }
            }
            Error::Rejected(failure) => {
                let code = match failure {
                    Failure::InvalidRequest => ErrorCode::InvalidRequest,
                    Failure::Incompatible => ErrorCode::AgentIncompatible,
                    Failure::NotFound => ErrorCode::NotFound,
                    Failure::Conflict => ErrorCode::Conflict,
                    Failure::QuotaExceeded => ErrorCode::QuotaExceeded,
                    Failure::Incomplete => ErrorCode::Incomplete,
                    Failure::Integrity => ErrorCode::Integrity,
                    Failure::Storage => ErrorCode::Storage,
                };
                Self {
                    code,
                    message: crate::drive_catalog::transfer_error(Error::Rejected(failure)),
                }
            }
        }
    }
}

impl From<crate::embedded_ssh::CommandError> for DriveError {
    fn from(error: crate::embedded_ssh::CommandError) -> Self {
        use crate::embedded_ssh::CommandErrorKind;
        let code = match error.kind {
            CommandErrorKind::Timeout => ErrorCode::Timeout,
            CommandErrorKind::Unavailable => ErrorCode::SshUnavailable,
            CommandErrorKind::Authentication => ErrorCode::SshAuthentication,
            CommandErrorKind::HostKey => ErrorCode::HostKeyRejected,
            CommandErrorKind::KeyUnavailable => ErrorCode::KeyUnavailable,
        };
        // Native transport details are not part of the public, stable error contract.
        code.into()
    }
}

impl From<crate::drive_key_crypto::KeyError> for DriveError {
    fn from(error: crate::drive_key_crypto::KeyError) -> Self {
        use crate::drive_key_crypto::KeyError;
        let code = match error {
            KeyError::InvalidEnvelope => ErrorCode::Integrity,
            KeyError::Unsupported | KeyError::InvalidKey => ErrorCode::KeyUnavailable,
            KeyError::UnwrapRejected => ErrorCode::KeyMismatch,
        };
        Self {
            code,
            message: error.message().into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_file_causes_survive_translation() {
        use secret_tunnel_files::{Error, Failure};
        for (cause, code) in [
            (Failure::QuotaExceeded, ErrorCode::QuotaExceeded),
            (Failure::Integrity, ErrorCode::Integrity),
            (Failure::Conflict, ErrorCode::Conflict),
            (Failure::Storage, ErrorCode::Storage),
            (Failure::Incompatible, ErrorCode::AgentIncompatible),
        ] {
            let error = DriveError::file(Error::Rejected(cause));
            assert_eq!(error.code, code);
            assert!(!error.code.retryable());
        }
        let error = DriveError::file(Error::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "DO NOT EXPOSE /private/key",
        )));
        assert_eq!(error.code, ErrorCode::Timeout);
        assert!(error.code.retryable());
        assert!(!serde_json::to_string(&error)
            .unwrap()
            .contains("/private/key"));
    }
    #[test]
    fn transport_and_local_errors_have_structural_codes() {
        for (kind, code) in [
            (
                std::io::ErrorKind::ConnectionReset,
                ErrorCode::NetworkUnavailable,
            ),
            (
                std::io::ErrorKind::PermissionDenied,
                ErrorCode::PermissionDenied,
            ),
            (std::io::ErrorKind::AlreadyExists, ErrorCode::Conflict),
        ] {
            let error = DriveError::from(std::io::Error::new(kind, "private detail"));
            assert_eq!(error.code, code);
            assert!(!error.message.contains("private detail"));
        }
        for (kind, code) in [
            (
                crate::embedded_ssh::CommandErrorKind::Authentication,
                ErrorCode::SshAuthentication,
            ),
            (
                crate::embedded_ssh::CommandErrorKind::HostKey,
                ErrorCode::HostKeyRejected,
            ),
            (
                crate::embedded_ssh::CommandErrorKind::KeyUnavailable,
                ErrorCode::KeyUnavailable,
            ),
        ] {
            let error = DriveError::from(crate::embedded_ssh::CommandError {
                kind,
                message: "private detail".into(),
            });
            assert_eq!(error.code, code);
            assert!(!error.code.retryable());
            assert!(!error.message.contains("private detail"));
        }
    }
}
