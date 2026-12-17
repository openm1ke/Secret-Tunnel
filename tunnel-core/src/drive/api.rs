//! Versioned, typed Drive contract. JSON is an adapter transport, not the domain API.
//! Keep credentials out of errors, Debug output and durable recovery intent.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadFile {
    pub id: ObjectId,
    pub expected: ObjectSpec,
    pub name: String,
}
pub use super::Request as Command;
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VERSION: u16 = 1;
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
}
#[derive(Debug, Serialize, Deserialize)]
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
            ErrorCode::Internal => "Не удалось обработать ответ Drive.",
        };
        Self {
            code,
            message: message.into(),
        }
    }
}
impl DriveError {
    pub fn endpoint(_message: String) -> Self {
        ErrorCode::InvalidEndpoint.into()
    }
    pub fn operation(message: String) -> Self {
        Self {
            code: ErrorCode::OperationFailed,
            message,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransferPlan {
    Enqueue {
        sources: Vec<PathBuf>,
        folder: Option<ObjectId>,
    },
    RunQueue {},
    EnqueueDownloads {
        files: Vec<DownloadFile>,
    },
    RunDownloads {},
}
impl TransferPlan {
    pub fn is_download(&self) -> bool {
        matches!(self, Self::EnqueueDownloads { .. } | Self::RunDownloads {})
    }
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecoveryCommand {
    Read {},
    Begin {
        server: String,
        request: TransferPlan,
    },
    Running {
        server: String,
        #[serde(default)]
        downloads: bool,
    },
    Pause {},
    Suspend {},
    Clear {},
    Network {
        available: bool,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryIntent {
    pub version: u8,
    pub server: String,
    pub enabled: bool,
    pub request: TransferPlan,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub selection_sha256: Option<String>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryPhase {
    Running,
    Retrying,
    WaitingNetwork,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct RecoveryStatus {
    pub phase: RecoveryPhase,
    pub attempt: usize,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct QueueProgress {
    pub completed: usize,
    pub count: usize,
    pub name: String,
    #[serde(default)]
    pub completed_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub direction: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Progress {
    pub busy: bool,
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub total: u64,
    pub queue: Option<QueueProgress>,
    pub recovery: Option<RecoveryStatus>,
}
#[derive(Serialize, Deserialize)]
pub struct UploadItem {
    pub name: String,
    pub directory: bool,
    pub bytes: u64,
    pub state: UploadState,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadState {
    Queued,
    Done,
}
#[derive(Serialize, Deserialize)]
pub struct UploadQueue {
    pub entries: Vec<UploadItem>,
    pub completed: usize,
    pub count: usize,
    pub total_bytes: u64,
    pub completed_bytes: u64,
}
#[derive(Serialize, Deserialize)]
pub struct DownloadItem {
    pub id: ObjectId,
    pub name: String,
    pub bytes: u64,
    pub done: bool,
    pub destination: Option<PathBuf>,
}
#[derive(Serialize, Deserialize)]
pub struct DownloadQueue {
    pub entries: Vec<DownloadItem>,
    pub completed: usize,
    pub count: usize,
}
#[derive(Serialize, Deserialize)]
pub struct PendingUpload {
    pub id: ObjectId,
    pub spec: ObjectSpec,
    pub metadata: Vec<u8>,
    pub revision: ObjectSpec,
    pub version: Option<ObjectId>,
}
#[derive(Serialize, Deserialize)]
pub struct Page {
    pub key_info: Option<catalog::KeyInfo>,
    pub pending_label: Option<(ObjectId, String)>,
    pub files: Vec<catalog::DriveEntry>,
    pub folders: BTreeMap<ObjectId, layout::Folder>,
    pub versions: BTreeMap<ObjectId, Vec<ObjectId>>,
    pub trash: BTreeMap<ObjectId, u64>,
    pub can_recycle: bool,
    pub revision: Option<ObjectSpec>,
    pub folder_error: Option<String>,
    pub reserved_bytes: u64,
    pub limit_bytes: u64,
    pub capacity: Option<secret_tunnel_files::Capacity>,
    pub can_upload: bool,
    #[serde(default)]
    pub needs_key: bool,
    #[serde(default)]
    pub downloads: Option<DownloadQueue>,
    #[serde(default)]
    pub queue: Option<UploadQueue>,
    #[serde(default)]
    pub pending: Option<PendingUpload>,
}
#[derive(Serialize, Deserialize)]
pub struct SetupReport {
    pub drive: bool,
    pub download: bool,
    pub worker: bool,
    pub detail: String,
}
#[derive(Serialize, Deserialize)]
pub struct LocalQueue {
    pub queued: bool,
    pub pending: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Output {
    Page(Box<Page>),
    UploadQueue(UploadQueue),
    DownloadQueue(DownloadQueue),
    Key { key_info: catalog::KeyInfo },
    Setup(SetupReport),
    LocalQueue(LocalQueue),
    Success {},
    Recovery(Option<RecoveryIntent>),
    Progress(Progress),
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum Outcome {
    Ok(Output),
    Error(DriveError),
}
#[derive(Serialize, Deserialize)]
pub struct Response {
    pub version: u16,
    #[serde(flatten)]
    pub outcome: Outcome,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub version: u16,
    pub action: Action,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Execute { command: Command },
    Control { command: RecoveryCommand },
    Transfer { generation: u64 },
    Progress { cancel: bool },
}

impl From<catalog::DriveCatalog> for Page {
    fn from(p: catalog::DriveCatalog) -> Self {
        Self {
            key_info: p.key_info,
            pending_label: p.pending_label,
            files: p.files,
            folders: p.folders,
            versions: p.versions,
            trash: p.trash,
            can_recycle: p.can_recycle,
            revision: p.revision,
            folder_error: p.folder_error.map(str::to_owned),
            reserved_bytes: p.reserved_bytes,
            limit_bytes: p.limit_bytes,
            capacity: p.capacity,
            can_upload: p.can_upload,
            needs_key: false,
            downloads: None,
            queue: None,
            pending: None,
        }
    }
}
impl Output {
    /// Compatibility is a boundary projection, never the internal result type.
    pub(super) fn legacy(self) -> Result<Value, DriveError> {
        match self {
            Self::Success {} => Ok(json!({"ok":true})),
            value => {
                let mut envelope = serde_json::to_value(value).map_err(|_| ErrorCode::Internal)?;
                Ok(envelope
                    .get_mut("data")
                    .map(Value::take)
                    .unwrap_or(Value::Null))
            }
        }
    }
}
/// The Rust caller supplies parsed types. No string request re-encoding is needed.
pub fn execute(endpoint: Endpoint, command: Command, root: &Path) -> Result<Output, DriveError> {
    if !root.is_absolute() {
        return Err(ErrorCode::InvalidRequest.into());
    }
    let target = endpoint.target().map_err(DriveError::endpoint)?;
    super::execute_request_on_route(
        target,
        command,
        root,
        None,
        Arc::new(AtomicBool::new(false)),
    )
}

pub fn control(root: &Path, command: RecoveryCommand) -> Result<Output, DriveError> {
    let network = matches!(command, RecoveryCommand::Network { .. });
    let value = super::recovery::control_typed(root, command)?;
    if network {
        Ok(Output::Success {})
    } else {
        Ok(Output::Recovery(value))
    }
}
pub fn transfer(config: &str, root: &Path, generation: u64) -> Result<Output, DriveError> {
    if generation > i64::MAX as u64 {
        return Err(ErrorCode::InvalidRequest.into());
    }
    super::recovery::transfer_result(config, root, generation)
}

pub fn progress(cancel: bool) -> Result<Output, DriveError> {
    if cancel {
        super::cancel();
    }
    Ok(Output::Progress(super::progress_snapshot()))
}
/// Versioned wire adapter used by JNI and C. Never echo malformed input or secrets.
pub fn dispatch(config: &str, root: &str, request: &str) -> String {
    let result = (|| -> Result<Output, DriveError> {
        if config.len() > 1024 * 1024 || request.len() > 8 * 1024 * 1024 || root.len() > 32768 {
            return Err(ErrorCode::InvalidRequest.into());
        }
        // Check version separately so a future-version client gets a stable diagnosis.
        let value: Value = serde_json::from_str(request).map_err(|_| ErrorCode::InvalidRequest)?;
        if value.get("version").and_then(Value::as_u64) != Some(VERSION.into()) {
            return Err(ErrorCode::UnsupportedVersion.into());
        }
        let call: Call = serde_json::from_value(value).map_err(|_| ErrorCode::InvalidRequest)?;
        let root = Path::new(root);
        if !root.is_absolute() {
            return Err(ErrorCode::InvalidRequest.into());
        }
        match call.action {
            Action::Execute { command } => execute(
                serde_json::from_str(config).map_err(|_| ErrorCode::InvalidEndpoint)?,
                command,
                root,
            ),
            Action::Control { command } => control(root, command),
            Action::Transfer { generation } => transfer(config, root, generation),
            Action::Progress { cancel } => progress(cancel),
        }
    })();
    response(result)
}
pub fn response(result: Result<Output, DriveError>) -> String {
    let response = Response {
        version: VERSION,
        outcome: match result {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        },
    };
    serde_json::to_string(&response).unwrap_or_else(|_|r#"{"version":1,"status":"error","value":{"code":"internal","message":"Drive API unavailable"}}"#.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixtures() -> Value {
        serde_json::from_str(include_str!(
            "../../fixtures/drive-api/drive-api-contract.json"
        ))
        .unwrap()
    }
    fn response_value(request: Value, root: &Path) -> Value {
        serde_json::from_str(&dispatch(
            "{}",
            root.to_str().unwrap(),
            &request.to_string(),
        ))
        .unwrap()
    }
    #[test]
    fn every_command_and_response_decodes_with_the_same_contract() {
        let f = fixtures();
        assert_eq!(f["commands"].as_array().unwrap().len(), 27);
        for v in f["commands"].as_array().unwrap() {
            let c: Command = serde_json::from_value(v.clone()).unwrap();
            let round = serde_json::to_value(c).unwrap();
            let _: Command = serde_json::from_value(round).unwrap();
        }
        for v in f["responses"].as_array().unwrap() {
            let response: Response = serde_json::from_value(v.clone()).unwrap();
            assert_eq!(serde_json::to_value(response).unwrap(), *v);
        }
    }
    #[test]
    fn reject_unknown_fields_operations_and_versions_without_echoing_input() {
        let dir = tempfile::tempdir().unwrap();
        for value in [
            json!({"version":1,"action":{"op":"execute","command":{"op":"page","passphrase":"DO-NOT-ECHO"}}}),
            json!({"version":1,"action":{"op":"control","command":{"op":"pause","unknown":true}}}),
            json!({"version":1,"action":{"op":"execute","command":{"op":"other"}}}),
            json!({"version":1,"action":{"op":"progress","cancel":false},"secret":"DO-NOT-ECHO"}),
        ] {
            let result = response_value(value, dir.path());
            assert_eq!(result["value"]["code"], "invalid_request");
            assert!(!result.to_string().contains("DO-NOT-ECHO"));
        }
        assert_eq!(
            response_value(
                json!({"version":2,"action":{"op":"progress","cancel":false}}),
                dir.path()
            )["value"]["code"],
            "unsupported_version"
        );
    }
    #[test]
    fn recovery_has_typed_conflict_and_stale_generation_errors() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let begin = |server: &str| RecoveryCommand::Begin {
            server: server.into(),
            request: TransferPlan::Enqueue {
                sources: vec![root.join("source")],
                folder: None,
            },
        };
        let Output::Recovery(Some(intent)) = control(root, begin("first")).unwrap() else {
            panic!()
        };
        assert_eq!(
            control(root, begin("other")).err().unwrap().code,
            ErrorCode::QueueConflict
        );
        control(root, RecoveryCommand::Pause {}).unwrap();
        let error=super::super::recovery::transfer_result(&json!({"host":"127.0.0.1","port":22,"user":"qa","key_path":"/unread","host_key_sha256":"SHA256:fixture"}).to_string(),root,intent.generation).err().unwrap();
        assert_eq!(error.code, ErrorCode::Cancelled);
        let Output::Recovery(Some(paused)) = control(root, RecoveryCommand::Read {}).unwrap()
        else {
            panic!()
        };
        assert!(!paused.enabled);
    }
    #[test]
    fn local_queue_and_progress_use_the_typed_rust_api_without_ssh() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint:Endpoint=serde_json::from_value(json!({"host":"203.0.113.1","port":22,"user":"qa","key_path":"/unread","host_key_sha256":"SHA256:fixture"})).unwrap();
        let Output::LocalQueue(value) =
            execute(endpoint, Command::LocalQueue {}, dir.path()).unwrap()
        else {
            panic!()
        };
        assert!(!value.queued);
        assert!(matches!(progress(false).unwrap(), Output::Progress(_)));
    }
    #[test]
    fn old_journal_is_read_without_rewriting_or_exposing_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("queue-recovery.json");
        let original =
            br#"{"version":1,"server":"old","enabled":false,"request":{"op":"run_queue"}}"#;
        fs::write(&p, original).unwrap();
        let Output::Recovery(Some(value)) = control(dir.path(), RecoveryCommand::Read {}).unwrap()
        else {
            panic!()
        };
        assert_eq!(value.generation, 0);
        assert!(!value.enabled);
        assert_eq!(fs::read(p).unwrap(), original);
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    #[test]
    fn pre_api_enqueue_without_optional_folder_can_be_resumed() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let journal = json!({"version":1,"server":"old","enabled":false,"request":{"op":"enqueue","sources":[source]}});
        fs::write(dir.path().join("queue-recovery.json"), journal.to_string()).unwrap();
        let output = control(
            dir.path(),
            RecoveryCommand::Begin {
                server: "old".into(),
                request: TransferPlan::Enqueue {
                    sources: vec![source],
                    folder: None,
                },
            },
        )
        .unwrap();
        let Output::Recovery(Some(value)) = output else {
            panic!()
        };
        assert!(value.enabled);
    }
    #[test]
    fn download_request_has_no_durable_internal_done_field() {
        let plan = TransferPlan::EnqueueDownloads {
            files: vec![DownloadFile {
                id: ObjectId::new_v4(),
                expected: ObjectSpec {
                    bytes: 1,
                    sha256: [0; 32],
                },
                name: "file".into(),
            }],
        };
        let value = serde_json::to_value(plan).unwrap();
        assert!(value["files"][0].get("done").is_none());
    }
}

#[cfg(test)]
mod engine_projection_tests {
    use super::*;
    #[test]
    fn typed_outputs_project_to_the_unchanged_legacy_payload() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../fixtures/drive-api/drive-api-contract.json"
        ))
        .unwrap();
        for raw in fixture["responses"].as_array().unwrap() {
            if raw["status"] != "ok" {
                continue;
            }
            let result: Output = serde_json::from_value(raw["value"].clone()).unwrap();
            let expected = if raw["value"]["kind"] == "success" {
                json!({"ok":true})
            } else {
                raw["value"]["data"].clone()
            };
            assert_eq!(result.legacy().unwrap(), expected);
        }
    }
    #[test]
    fn successful_file_operation_cannot_be_confused_with_a_queue() {
        assert_eq!(Output::Success {}.legacy().unwrap(), json!({"ok":true}));
        let local = Output::LocalQueue(LocalQueue {
            queued: false,
            pending: true,
        });
        let Output::LocalQueue(state) = local else {
            panic!()
        };
        assert!(state.pending);
        assert!(!state.queued);
    }
}
