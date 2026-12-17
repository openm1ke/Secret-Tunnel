//! Durable transfer intent and recovery policy shared by all native adapters.
//! Platforms own credentials and background leases; this file never persists either.
use super::api::{
    DriveError, ErrorCode, RecoveryCommand as Control, RecoveryPhase, RecoveryStatus,
};
use super::*;
use serde::Serialize;
use std::time::Instant;

const STATE_ERROR: ErrorCode = ErrorCode::RecoveryState;
const PAUSED: ErrorCode = ErrorCode::Cancelled;
const CONFLICT: ErrorCode = ErrorCode::QueueConflict;
const LIMIT: u64 = 8 * 1024 * 1024;
static JOURNAL: Mutex<()> = Mutex::new(());
static RUNNER: Mutex<()> = Mutex::new(());
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
static ONLINE: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u8,
    server: String,
    enabled: bool,
    request: Value,
    #[serde(default)]
    generation: u64,
    #[serde(default)]
    selection_sha256: Option<String>,
}
struct Active {
    epoch: u64,
    generation: u64,
    events: Arc<super::events::Hub>,
    root: PathBuf,
    cancel: Arc<AtomicBool>,
    phase: RecoveryPhase,
    attempt: usize,
}
fn download(request: &Value) -> bool {
    request["op"]
        .as_str()
        .unwrap_or_default()
        .contains("downloads")
}
fn validate(request: &Value) -> Result<(), DriveError> {
    let allowed: &[&str] = match request["op"].as_str() {
        Some("enqueue") => &["op", "sources", "folder"],
        Some("enqueue_downloads") => &["op", "files"],
        Some("run_queue" | "run_downloads") => &["op"],
        _ => return Err(STATE_ERROR.into()),
    };
    if !request
        .as_object()
        .is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())))
    {
        return Err(STATE_ERROR.into());
    }
    let parsed: Request = serde_json::from_value(request.clone()).map_err(|_| STATE_ERROR)?;
    match parsed {
        Request::Enqueue { sources, .. }
            if !sources.is_empty()
                && sources.len() <= 8192
                && sources.iter().all(|p| p.is_absolute()) =>
        {
            Ok(())
        }
        Request::EnqueueDownloads { files } if !files.is_empty() && files.len() <= 256 => Ok(()),
        Request::RunQueue {} | Request::RunDownloads {} => Ok(()),
        _ => Err(STATE_ERROR.into()),
    }
}
fn path(root: &Path) -> PathBuf {
    root.join("queue-recovery.json")
}
fn load(root: &Path) -> Result<Option<Intent>, DriveError> {
    let file = match File::open(path(root)) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(STATE_ERROR.into()),
    };
    let mut bytes = vec![];
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| STATE_ERROR)?;
    if bytes.len() as u64 > LIMIT {
        return Err(STATE_ERROR.into());
    }
    let intent: Intent = serde_json::from_slice(&bytes).map_err(|_| STATE_ERROR)?;
    if intent.version != 1 || intent.server.trim().is_empty() || intent.server.len() > 1024 {
        return Err(STATE_ERROR.into());
    }
    validate(&intent.request)?;
    Ok(Some(intent))
}
fn sync_dir(root: &Path) -> Result<(), DriveError> {
    #[cfg(not(unix))]
    let _ = root;
    #[cfg(unix)]
    File::open(root)
        .and_then(|f| f.sync_all())
        .map_err(|_| STATE_ERROR)?;
    Ok(())
}
fn save(root: &Path, intent: &Intent) -> Result<(), DriveError> {
    private_dir(root).map_err(|_| DriveError::from(STATE_ERROR))?;
    let bytes = serde_json::to_vec(intent).map_err(|_| STATE_ERROR)?;
    if bytes.len() as u64 > LIMIT {
        return Err(STATE_ERROR.into());
    }
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|_| STATE_ERROR)?;
    file.write_all(&bytes).map_err(|_| STATE_ERROR)?;
    file.as_file().sync_all().map_err(|_| STATE_ERROR)?;
    file.persist(path(root)).map_err(|_| STATE_ERROR)?;
    sync_dir(root)?;
    super::events::hub(root).intent(Some((&intent.server, intent.generation, intent.enabled)));
    Ok(())
}
fn remove(root: &Path) -> Result<(), DriveError> {
    match fs::remove_file(path(root)) {
        Ok(()) => sync_dir(root)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(STATE_ERROR.into()),
    }
    super::events::hub(root).intent(None);
    Ok(())
}
pub(super) fn seed_events(root: &Path, hub: &super::events::Hub) -> Result<(), DriveError> {
    let _lock = JOURNAL.lock().map_err(|_| STATE_ERROR)?;
    let intent = load(root)?;
    hub.intent(
        intent
            .as_ref()
            .map(|i| (i.server.as_str(), i.generation, i.enabled)),
    );
    Ok(())
}

fn increment(intent: &mut Intent) -> Result<(), DriveError> {
    intent.generation = intent.generation.checked_add(1).ok_or(STATE_ERROR)?;
    Ok(())
}
fn stop(root: &Path) {
    if let Some(active) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if active.root == root {
            active.cancel.store(true, Ordering::SeqCst);
        }
    }
}
/// JSON control API; bounded metadata contains profile IDs and sandbox paths only.
pub fn control(root: &str, request: &str) -> String {
    let result = serde_json::from_str::<Control>(request)
        .map_err(|_| DriveError::from(STATE_ERROR))
        .and_then(|command| {
            let network = matches!(command, Control::Network { .. });
            let result = control_typed(Path::new(root), command)?;
            if network {
                Ok(json!({}))
            } else {
                serde_json::to_value(result).map_err(|_| STATE_ERROR.into())
            }
        });
    match result {
        Ok(v) => v.to_string(),
        Err(e) => json!({"error":e.message}).to_string(),
    }
}
pub(super) fn control_typed(
    root: &Path,
    command: Control,
) -> Result<Option<api::RecoveryIntent>, DriveError> {
    if !root.is_absolute() {
        return Err(ErrorCode::InvalidRequest.into());
    }
    let _lock = JOURNAL.lock().map_err(|_| STATE_ERROR)?;
    match command {
        Control::Network { available } => {
            ONLINE.store(available, Ordering::Relaxed);
            return Ok(None);
        }
        Control::Clear {} => {
            stop(root);
            remove(root)?;
            super::events::hub(root).requested(super::events::QueueState::Idle);
            return Ok(None);
        }
        Control::Read {} => {}
        Control::Begin { server, request } => {
            let request = serde_json::to_value(request).map_err(|_| STATE_ERROR)?;
            validate(&request)?;
            if server.trim().is_empty() || server.len() > 1024 {
                return Err(STATE_ERROR.into());
            }
            let selection = Sha256::digest(serde_json::to_vec(&request).map_err(|_| STATE_ERROR)?)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            let mut next = if let Some(old) = load(root)? {
                if old.server != server || download(&old.request) != download(&request) {
                    return Err(CONFLICT.into());
                }
                // A replay of enqueue after a crash must keep the acknowledged phase.
                // A different selection must never silently replace pending files.
                if request["op"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("enqueue")
                    && old.request != request
                    && serde_json::from_value::<api::TransferPlan>(old.request.clone())
                        .ok()
                        .and_then(|v| serde_json::to_value(v).ok())
                        .as_ref()
                        != Some(&request)
                    && old.selection_sha256.as_deref() != Some(selection.as_str())
                {
                    return Err(CONFLICT.into());
                }
                old
            } else {
                Intent {
                    version: 1,
                    server,
                    enabled: true,
                    request,
                    generation: 0,
                    selection_sha256: Some(selection),
                }
            };
            increment(&mut next)?;
            next.enabled = true;
            save(root, &next)?;
            stop(root);
        }
        Control::Running { server, downloads } => {
            let mut next = load(root)?.ok_or(STATE_ERROR)?;
            if next.server != server || download(&next.request) != downloads {
                return Err(CONFLICT.into());
            }
            next.request = json!({"op":if downloads {"run_downloads"} else {"run_queue"}});
            save(root, &next)?;
        }
        Control::Pause {} | Control::Suspend {} => {
            stop(root);
            if let Some(mut next) = load(root)? {
                if matches!(command, Control::Pause {}) {
                    next.enabled = false;
                }
                increment(&mut next)?;
                save(root, &next)?;
            }
            super::events::hub(root).requested(if matches!(command, Control::Pause {}) {
                super::events::QueueState::Paused
            } else {
                super::events::QueueState::Suspended
            });
        }
    }
    load(root)?
        .map(|intent| {
            Ok(api::RecoveryIntent {
                version: intent.version,
                server: intent.server,
                enabled: intent.enabled,
                request: serde_json::from_value(intent.request).map_err(|_| STATE_ERROR)?,
                generation: intent.generation,
                selection_sha256: intent.selection_sha256,
            })
        })
        .transpose()
}
fn current(root: &Path, generation: u64, cancel: &AtomicBool) -> Result<Intent, DriveError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(PAUSED.into());
    }
    let intent = load(root)?.ok_or(PAUSED)?;
    if !intent.enabled || intent.generation != generation {
        return Err(PAUSED.into());
    }
    Ok(intent)
}
fn acknowledge(
    root: &Path,
    generation: u64,
    cancel: &AtomicBool,
    complete: bool,
) -> Result<(), DriveError> {
    let _lock = JOURNAL.lock().map_err(|_| STATE_ERROR)?;
    let mut intent = current(root, generation, cancel)?;
    if complete {
        remove(root)
    } else {
        intent.request =
            json!({"op":if download(&intent.request){"run_downloads"}else{"run_queue"}});
        save(root, &intent)
    }
}
fn phase(name: RecoveryPhase, attempt: usize) {
    if let Some(active) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        active.phase = name;
        active.attempt = attempt;
        active
            .events
            .phase(active.generation, active.epoch, name, attempt);
    }
}
pub(super) fn status() -> Option<RecoveryStatus> {
    ACTIVE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|a| RecoveryStatus {
            phase: a.phase,
            attempt: a.attempt,
        })
}
struct Running(Arc<super::events::Hub>);
impl Drop for Running {
    fn drop(&mut self) {
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.0.runner(false);
    }
}
fn wait(
    root: &Path,
    generation: u64,
    cancel: &AtomicBool,
    delay: Duration,
    attempt: usize,
) -> Result<(), DriveError> {
    {
        let _lock = JOURNAL.lock().map_err(|_| STATE_ERROR)?;
        current(root, generation, cancel)?;
    }
    let start = Instant::now();
    loop {
        // Control mutations cancel this token. Do not reread/parse a potentially
        // multi-megabyte enqueue journal on every offline timer wakeup.
        if cancel.load(Ordering::SeqCst) {
            return Err(PAUSED.into());
        }
        let online = ONLINE.load(Ordering::Relaxed);
        if online && start.elapsed() >= delay {
            return Ok(());
        }
        phase(
            if online {
                RecoveryPhase::Retrying
            } else {
                RecoveryPhase::WaitingNetwork
            },
            attempt,
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}
/// Blocking worker API. The key must remain unlocked for this call's lifetime.
/// Generation fences prevent an old worker from undoing pause, suspend or resume.
pub fn transfer(config: &str, root: &str, generation: u64) -> String {
    let result = transfer_result(config, Path::new(root), generation);
    match result {
        Ok(v) => match v.legacy() {
            Ok(v) => v.to_string(),
            Err(e) => json!({"error":e.message}).to_string(),
        },
        Err(e) => json!({"error":e.message}).to_string(),
    }
}
pub(super) fn transfer_result(
    config: &str,
    root: &Path,
    generation: u64,
) -> Result<api::Output, DriveError> {
    let _runner = RUNNER.try_lock().map_err(|_| CONFLICT)?;
    if !root.is_absolute() {
        return Err(ErrorCode::InvalidRequest.into());
    }
    serde_json::from_str::<Endpoint>(config)
        .map_err(|_| ErrorCode::InvalidEndpoint)?
        .target()
        .map_err(DriveError::endpoint)?;
    let cancel = Arc::new(AtomicBool::new(false));
    let events = super::events::hub(root);
    {
        let _lock = JOURNAL.lock().map_err(|_| STATE_ERROR)?;
        let intent = current(root, generation, &cancel)?;
        events.intent(Some((&intent.server, intent.generation, intent.enabled)));
        *ACTIVE.lock().map_err(|_| STATE_ERROR)? = Some(Active {
            epoch: events.epoch(),
            generation,
            events: events.clone(),
            root: root.into(),
            cancel: cancel.clone(),
            phase: RecoveryPhase::Running,
            attempt: 0,
        });
    }
    let epoch = events.epoch();
    events.runner(true);
    let _active = Running(events.clone());
    let result = run(
        root,
        generation,
        &cancel,
        |request| {
            let endpoint =
                serde_json::from_str::<Endpoint>(config).map_err(|_| ErrorCode::InvalidEndpoint)?;
            super::execute_request_on_route(
                endpoint.target().map_err(DriveError::endpoint)?,
                request,
                root,
                None,
                cancel.clone(),
            )
        },
        Duration::from_secs(2),
    );
    if !matches!(&result,Err(e) if e.code==ErrorCode::Cancelled) {
        events.finish(generation, epoch, result.as_ref().err().map(|e| e.code));
    }
    result
}
fn run(
    root: &Path,
    generation: u64,
    cancel: &AtomicBool,
    mut call: impl FnMut(Request) -> Result<api::Output, DriveError>,
    backoff: Duration,
) -> Result<api::Output, DriveError> {
    let mut last: DriveError = PAUSED.into();
    for attempt in 0..4 {
        wait(
            root,
            generation,
            cancel,
            if attempt == 0 {
                Duration::ZERO
            } else {
                backoff * (1 << (attempt - 1))
            },
            attempt,
        )?;
        phase(RecoveryPhase::Running, attempt);
        let result = (|| -> Result<api::Output, DriveError> {
            let intent = {
                let _lock = JOURNAL.lock().map_err(|_| STATE_ERROR)?;
                current(root, generation, cancel)?
            };
            let downloads = download(&intent.request);
            let enqueue = intent.request["op"]
                .as_str()
                .unwrap_or_default()
                .starts_with("enqueue");
            if downloads {
                if enqueue {
                    call(serde_json::from_value(intent.request).map_err(|_| STATE_ERROR)?)?;
                    acknowledge(root, generation, cancel, false)?;
                }
                call(Request::RunDownloads {})
            } else {
                let api::Output::LocalQueue(local) = call(Request::LocalQueue {})? else {
                    return Err(ErrorCode::Internal.into());
                };
                if enqueue {
                    if !local.queued {
                        call(serde_json::from_value(intent.request).map_err(|_| STATE_ERROR)?)?;
                    }
                    acknowledge(root, generation, cancel, false)?;
                }
                if local.queued || enqueue {
                    call(Request::RunQueue {})
                } else {
                    Ok(api::Output::Success {})
                }
            }
        })();
        match result {
            Ok(value) => {
                acknowledge(root, generation, cancel, true)?;
                return Ok(value);
            }
            Err(error) => {
                let retry = error.code.retryable();
                last = error;
                if !retry {
                    break;
                }
            }
        }
    }
    // Exhaustion pauses only this generation. OS suspension keeps automatic intent.
    let _lock = JOURNAL.lock().map_err(|_| STATE_ERROR)?;
    if let Ok(mut intent) = current(root, generation, cancel) {
        intent.enabled = false;
        increment(&mut intent)?;
        save(root, &intent)?;
        let events = super::events::hub(root);
        events.finish(intent.generation, events.epoch(), Some(last.code));
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }
    fn cmd(root: &Path, request: Value) -> Value {
        serde_json::from_str(&control(root.to_str().unwrap(), &request.to_string())).unwrap()
    }
    fn begin(root: &Path) -> u64 {
        cmd(root,json!({"op":"begin","server":"qa","request":{"op":"enqueue","sources":[root.join("source")]}}))["generation"].as_u64().unwrap()
    }
    #[test]
    fn legacy_pause_suspend_and_restart() {
        let dir = root();
        let root = dir.path();
        fs::write(
            path(root),
            br#"{"version":1,"server":"qa","enabled":true,"request":{"op":"run_queue"}}"#,
        )
        .unwrap();
        assert_eq!(cmd(root, json!({"op":"read"}))["generation"], 0);
        cmd(root, json!({"op":"suspend"}));
        assert_eq!(load(root).unwrap().unwrap().enabled, true);
        cmd(root, json!({"op":"pause"}));
        cmd(root, json!({"op":"running","server":"qa"}));
        assert!(!load(root).unwrap().unwrap().enabled);
        let value = cmd(
            root,
            json!({"op":"begin","server":"qa","request":{"op":"run_queue"}}),
        );
        assert_eq!(value["enabled"], true);
        assert_eq!(value["generation"], 3);
    }
    #[test]
    fn stale_completion_cannot_erase_pause_or_resume() {
        let dir = root();
        let root = dir.path();
        let generation = begin(root);
        let cancel = AtomicBool::new(false);
        cmd(root, json!({"op":"pause"}));
        assert!(acknowledge(root, generation, &cancel, true).is_err());
        begin(root);
        assert!(acknowledge(root, generation, &cancel, false).is_err());
        assert!(load(root).unwrap().is_some());
    }
    #[test]
    fn replay_phase_and_reject_different_selection_or_server() {
        let dir = root();
        let root = dir.path();
        begin(root);
        assert!(cmd(
            root,
            json!({"op":"begin","server":"qa","request":{"op":"enqueue","sources":[root.join("different")]}})
        )["error"]
            .is_string());
        assert!(cmd(
            root,
            json!({"op":"begin","server":"other","request":{"op":"run_queue"}})
        )["error"]
            .is_string());
        cmd(root, json!({"op":"running","server":"qa"}));
        begin(root);
        assert_eq!(load(root).unwrap().unwrap().request["op"], "run_queue");
    }
    #[test]
    fn corrupt_or_secret_request_never_overwrites_intent() {
        let dir = root();
        let root = dir.path();
        begin(root);
        let before = fs::read(path(root)).unwrap();
        assert!(cmd(root, json!({"op":"pause","unknown":true}))["error"].is_string());
        assert_eq!(fs::read(path(root)).unwrap(), before);
        let result = cmd(
            root,
            json!({"op":"begin","server":"qa","request":{"op":"run_queue","key_path":"secret"}}),
        );
        assert!(result["error"].is_string());
        assert_eq!(fs::read(path(root)).unwrap(), before);
        fs::write(path(root), b"broken").unwrap();
        assert!(cmd(root, json!({"op":"read"}))["error"].is_string());
        assert!(cmd(
            root,
            json!({"op":"begin","server":"qa","request":{"op":"run_queue"}})
        )["error"]
            .is_string());
        assert_eq!(fs::read(path(root)).unwrap(), b"broken");
    }
    #[test]
    fn retries_do_not_reenqueue_acknowledged_sources() {
        let dir = root();
        let root = dir.path();
        let generation = begin(root);
        let mut enqueued = 0;
        let mut runs = 0;
        let result = run(
            root,
            generation,
            &AtomicBool::new(false),
            |request| match request {
                Request::LocalQueue {} => Ok(api::Output::LocalQueue(api::LocalQueue {
                    queued: enqueued > 0,
                    pending: false,
                })),
                Request::Enqueue { .. } => {
                    enqueued += 1;
                    Ok(api::Output::Success {})
                }
                Request::RunQueue {} => {
                    runs += 1;
                    if runs < 3 {
                        Err(DriveError::operation("connection lost".into()))
                    } else {
                        Ok(api::Output::Success {})
                    }
                }
                _ => panic!(),
            },
            Duration::ZERO,
        )
        .unwrap();
        assert!(matches!(result, api::Output::Success {}));
        assert_eq!(enqueued, 1);
        assert_eq!(runs, 3);
        assert!(load(root).unwrap().is_none());
    }
    #[test]
    fn permanent_causes_pause_without_repeating_or_deleting_intent() {
        for code in [
            ErrorCode::QuotaExceeded,
            ErrorCode::Integrity,
            ErrorCode::KeyMismatch,
            ErrorCode::HostKeyRejected,
            ErrorCode::SshAuthentication,
            ErrorCode::PermissionDenied,
        ] {
            let dir = root();
            let root = dir.path();
            let generation = begin(root);
            let mut calls = 0;
            let error = run(
                root,
                generation,
                &AtomicBool::new(false),
                |_| {
                    calls += 1;
                    Err(code.into())
                },
                Duration::ZERO,
            )
            .err()
            .unwrap();
            assert_eq!(error.code, code);
            assert_eq!(calls, 1);
            let intent = load(root).unwrap().unwrap();
            assert!(!intent.enabled);
            assert_eq!(intent.server, "qa");
        }
    }
    #[test]
    fn transient_codes_retry_without_inspecting_the_message() {
        for code in [
            ErrorCode::Timeout,
            ErrorCode::NetworkUnavailable,
            ErrorCode::SshUnavailable,
        ] {
            let dir = root();
            let root = dir.path();
            let generation = begin(root);
            let mut calls = 0;
            let error = run(
                root,
                generation,
                &AtomicBool::new(false),
                |_| {
                    calls += 1;
                    Err(DriveError::new(code, "arbitrary translated text"))
                },
                Duration::ZERO,
            )
            .err()
            .unwrap();
            assert_eq!(error.code, code);
            assert_eq!(calls, 4);
        }
    }
    #[test]
    fn exhaustion_is_durable_and_bounded() {
        let dir = root();
        let root = dir.path();
        let generation = begin(root);
        let mut calls = 0;
        assert!(run(
            root,
            generation,
            &AtomicBool::new(false),
            |_| {
                calls += 1;
                Err(DriveError::operation("offline".into()))
            },
            Duration::ZERO
        )
        .is_err());
        assert_eq!(calls, 4);
        assert!(!load(root).unwrap().unwrap().enabled);
    }
    #[test]
    fn suspend_during_error_keeps_automatic_intent() {
        let dir = root();
        let root = dir.path();
        let generation = begin(root);
        let result = run(
            root,
            generation,
            &AtomicBool::new(false),
            |_| {
                cmd(root, json!({"op":"suspend"}));
                Err(DriveError::operation("system suspended".into()))
            },
            Duration::ZERO,
        );
        assert!(result.is_err());
        assert!(load(root).unwrap().unwrap().enabled);
    }
    #[test]
    fn downloads_use_same_retry_controller() {
        let dir = root();
        let root = dir.path();
        let state = cmd(
            root,
            json!({"op":"begin","server":"qa","request":{"op":"run_downloads"}}),
        );
        let mut calls = 0;
        run(
            root,
            state["generation"].as_u64().unwrap(),
            &AtomicBool::new(false),
            |q| {
                assert!(matches!(q, Request::RunDownloads {}));
                calls += 1;
                if calls == 1 {
                    Err(DriveError::operation("drop".into()))
                } else {
                    Ok(api::Output::Success {})
                }
            },
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(calls, 2);
    }
    #[test]
    fn cancellation_before_job_exists_is_not_lost() {
        let cancel = Arc::new(AtomicBool::new(true));
        let raw = super::super::execute_controlled(
            &json!({"host":"127.0.0.1","port":22,"user":"qa","key_path":"/unread-key","host_key_sha256":"SHA256:fixture"}).to_string(),
            "{}", "/tmp", cancel,
        );
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap()["error"],
            DriveError::from(PAUSED).message
        );
        let dir = root();
        let generation = begin(dir.path());
        assert!(current(dir.path(), generation, &AtomicBool::new(true)).is_err());
    }
    #[test]
    fn offline_queue_can_be_paused_without_connecting() {
        struct Online;
        impl Drop for Online {
            fn drop(&mut self) {
                ONLINE.store(true, Ordering::Relaxed);
            }
        }
        let _restore = Online;
        let dir = root();
        let root = dir.path();
        let generation = begin(root);
        ONLINE.store(false, Ordering::Relaxed);
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(150));
                cmd(root, json!({"op":"pause"}));
                // The live runner registers this same token in ACTIVE.
                cancel.store(true, Ordering::SeqCst);
            });
            let mut calls = 0;
            assert!(run(
                root,
                generation,
                &cancel,
                |_| {
                    calls += 1;
                    Ok(api::Output::Success {})
                },
                Duration::ZERO
            )
            .is_err());
            assert_eq!(calls, 0);
        });
        assert!(!load(root).unwrap().unwrap().enabled);
    }
    #[cfg(unix)]
    #[test]
    fn metadata_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = root();
        begin(dir.path());
        assert_eq!(
            fs::metadata(path(dir.path())).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}
