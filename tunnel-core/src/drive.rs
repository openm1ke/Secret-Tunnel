//! Mobile file operations use the desktop crypto and catalog, over verified SSH.
//! The caller supplies sandbox paths and runs this API off its UI thread.
use crate::{
    drive_catalog::{self as catalog, layout, DriveCatalog, KeyInfo},
    drive_key_crypto as binding, embedded_ssh as ssh,
};
use secret_tunnel_files::{
    crypto::{
        self, pq,
        secrecy::{ExposeSecret, SecretString},
    },
    Client, ObjectId, ObjectSpec,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

type Target = (ssh::EmbeddedServer, ssh::EmbeddedOptions);
#[path = "drive/api.rs"]
pub mod api;
#[path = "drive/batch.rs"]
mod batch;
#[path = "drive/downloads.rs"]
mod downloads;
#[path = "drive/error.rs"]
pub mod error;
type DriveResult<T> = Result<T, api::DriveError>;
#[path = "drive/events.rs"]
pub mod events;
#[path = "drive/recovery.rs"]
pub mod recovery;
const COMMAND: &str = "\"$HOME/.local/bin/secret-tunnel-agent\" --file-stdio-v1";
const SCRIPT: &[u8] = include_bytes!("../../scripts/drive-key.py");
const MISSING:&str="На компьютере, где открываются файлы, включите «Доступ с других устройств». Затем обновите Drive. Для пустого хранилища настройте доступ здесь.";
const ERROR: &str = "Не удалось выполнить файловую операцию.";
#[derive(Deserialize)]
pub struct Endpoint {
    #[serde(default)]
    name: String,
    host: String,
    port: u16,
    user: String,
    key_path: String,
    host_key_sha256: String,
    #[serde(default)]
    ssh_jumps: Vec<Endpoint>,
}
impl Endpoint {
    fn server(&self) -> Result<ssh::EmbeddedServer, String> {
        if self.host.trim().is_empty()
            || self.user.trim().is_empty()
            || self.port == 0
            || self.key_path.is_empty()
            || !self.host_key_sha256.starts_with("SHA256:")
        {
            return Err("Укажите сервер, ключ и подтверждённый отпечаток".into());
        }
        Ok(ssh::EmbeddedServer {
            name: self.name.clone(),
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            key_path: self.key_path.clone(),
            strict_host_key_checking: "yes".into(),
        })
    }
    pub(crate) fn target(&self) -> Result<Target, String> {
        if self.ssh_jumps.len() > ssh::MAX_SSH_JUMPS {
            return Err(ERROR.into());
        }
        let mut jumps = vec![];
        for hop in &self.ssh_jumps {
            if !hop.ssh_jumps.is_empty() {
                return Err(ERROR.into());
            }
            jumps.push(ssh::EmbeddedJump {
                server: hop.server()?,
                host_key_sha256: Some(hop.host_key_sha256.clone()),
            });
        }
        Ok((
            self.server()?,
            ssh::EmbeddedOptions {
                host_key_sha256: Some(self.host_key_sha256.clone()),
                jumps,
                ..Default::default()
            },
        ))
    }
}
#[derive(serde::Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Enqueue {
        sources: Vec<PathBuf>,
        folder: Option<ObjectId>,
    },
    RunQueue {},
    EnqueueDownloads {
        files: Vec<api::DownloadFile>,
    },
    RunDownloads {},
    DiscardDownloads {},
    LocalQueue {},
    DiscardQueue {},
    Page {},
    Setup {},
    Bind {},
    Edit {
        edit: layout::Edit,
    },
    Upload {
        source: PathBuf,
        name: String,
        folder: Option<ObjectId>,
        #[serde(default)]
        version: Option<ObjectId>,
        revision: ObjectSpec,
    },
    Resume {},
    Discard {},
    Save {
        id: ObjectId,
        expected: ObjectSpec,
        destination: PathBuf,
    },
    Purge {
        id: ObjectId,
        revision: ObjectSpec,
    },
    Export {
        destination: PathBuf,
        #[serde(deserialize_with = "secret", serialize_with = "serialize_secret")]
        passphrase: SecretString,
    },
    Import {
        source: PathBuf,
        #[serde(deserialize_with = "secret", serialize_with = "serialize_secret")]
        passphrase: SecretString,
    },
}
fn serialize_secret<S: serde::Serializer>(value: &SecretString, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(value.expose_secret())
}
fn secret<'de, D: serde::Deserializer<'de>>(d: D) -> Result<SecretString, D::Error> {
    String::deserialize(d).map(SecretString::from)
}
struct Cancellable<'a> {
    input: &'a mut File,
    job: &'a Job,
}
impl Read for Cancellable<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        stopped(self.job)?;
        self.input.read(bytes)
    }
}
struct Job {
    events: Arc<events::Hub>,
    scope: String,
    cancel: Arc<AtomicBool>,
    done: AtomicU64,
    total: AtomicU64,
    queue: Mutex<Option<api::QueueProgress>>,
}
static JOB: OnceLock<Mutex<Option<Arc<Job>>>> = OnceLock::new();
static EXTERNAL_TRAFFIC: AtomicBool = AtomicBool::new(false);
static PACE_OVERRIDE: OnceLock<fn(secret_tunnel_files::bandwidth::Direction, usize) -> usize> =
    OnceLock::new();
pub fn tunnel_active(active: bool) {
    EXTERNAL_TRAFFIC.store(active, Ordering::Relaxed);
}
pub fn pacing_override(pace: fn(secret_tunnel_files::bandwidth::Direction, usize) -> usize) {
    let _ = PACE_OVERRIDE.set(pace);
}
impl Job {
    fn publish(&self) {
        self.events.counters(
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        );
    }
    fn queue(&self, value: api::QueueProgress) {
        self.events.queue(Some(value.clone()));
        *self.queue.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
    }
}
fn progress_snapshot() -> api::Progress {
    let job = JOB
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let recovery = recovery::status();
    match job.as_ref() {
        Some(j) => api::Progress {
            busy: true,
            done: j.done.load(Ordering::Relaxed),
            total: j.total.load(Ordering::Relaxed),
            queue: j.queue.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            recovery,
        },
        None => api::Progress {
            busy: recovery.is_some(),
            done: 0,
            total: 0,
            queue: None,
            recovery,
        },
    }
}
pub fn progress() -> String {
    serde_json::to_string(&progress_snapshot()).unwrap_or_else(|_| "{}".into())
}

pub fn cancel() {
    if let Some(j) = JOB
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        j.cancel.store(true, Ordering::Relaxed);
    }
}
struct Guard(Arc<events::Hub>);
impl Drop for Guard {
    fn drop(&mut self) {
        *JOB.get().unwrap().lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.0.job(false);
    }
}
fn scope(target: &Target) -> String {
    Sha256::digest(serde_json::to_vec(&(&target.0.user, &target.0.host, target.0.port)).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn private_dir(path: &Path) -> DriveResult<()> {
    fs::create_dir_all(path).map_err(api::DriveError::from)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(api::DriveError::from)?;
    }
    Ok(())
}
pub fn execute(config: &str, request: &str, root: &str) -> String {
    execute_with_identity(config, request, root, None)
}
pub fn execute_with_identity(
    config: &str,
    request: &str,
    root: &str,
    local: Option<pq::Identity>,
) -> String {
    let target = serde_json::from_str::<Endpoint>(config)
        .map_err(|_| "Не удалось прочитать SSH-профиль файлового хранилища.".to_owned())
        .and_then(|endpoint| endpoint.target());
    match target {
        Ok(target) => execute_on_route(target, request, root, local),
        Err(error) => json!({"error":error}).to_string(),
    }
}

/// Desktop already has a validated route with its known_hosts/pin trust policy.
/// Keep that policy, tuning and socket binding instead of round-tripping it
/// through the pin-only mobile JSON format. Native mobile JSON stays pin-only.
pub fn execute_on_route(
    target: Target,
    request: &str,
    root: &str,
    local: Option<pq::Identity>,
) -> String {
    execute_route_controlled(
        target,
        request,
        root,
        local,
        Arc::new(AtomicBool::new(false)),
    )
}
#[cfg(test)]
fn execute_controlled(config: &str, request: &str, root: &str, cancel: Arc<AtomicBool>) -> String {
    match serde_json::from_str::<Endpoint>(config)
        .map_err(|_| ERROR.to_owned())
        .and_then(|e| e.target())
    {
        Ok(target) => execute_route_controlled(target, request, root, None, cancel),
        Err(e) => json!({"error":e}).to_string(),
    }
}
fn execute_route_controlled(
    target: Target,
    request: &str,
    root: &str,
    local: Option<pq::Identity>,
    cancel: Arc<AtomicBool>,
) -> String {
    if cancel.load(Ordering::SeqCst) {
        return json!({"error":api::DriveError::from(api::ErrorCode::Cancelled).message})
            .to_string();
    }
    let result = serde_json::from_str::<Request>(request)
        .map_err(|_| api::DriveError::from(api::ErrorCode::InvalidRequest))
        .and_then(|req| execute_request_on_route(target, req, Path::new(root), local, cancel));
    match result {
        Ok(v) => match v.legacy() {
            Ok(v) => v.to_string(),
            Err(e) => json!({"error":e.message}).to_string(),
        },
        Err(e) => json!({"error":e.message}).to_string(),
    }
}
fn execute_request_on_route(
    target: Target,
    req: Request,
    root: &Path,
    local: Option<pq::Identity>,
    cancel: Arc<AtomicBool>,
) -> Result<api::Output, api::DriveError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(api::ErrorCode::Cancelled.into());
    }
    validate_route(&target).map_err(api::DriveError::endpoint)?;
    let root = PathBuf::from(root);
    if !root.is_absolute() {
        return Err(api::ErrorCode::InvalidRequest.into());
    }
    private_dir(&root)?;
    let events = events::hub(&root);
    let job = Arc::new(Job {
        events: events.clone(),
        scope: scope(&target),
        cancel,
        done: AtomicU64::new(0),
        total: AtomicU64::new(0),
        queue: Mutex::new(None),
    });
    {
        let mut active = JOB
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| api::ErrorCode::Internal)?;
        if active.is_some() {
            return Err(api::ErrorCode::Busy.into());
        }
        *active = Some(job.clone());
    }
    events.job(true);
    let _guard = Guard(events);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|_| api::ErrorCode::Internal)?;
    let cancellation = job.cancel.clone();
    let result = runtime.block_on(run(target, req, root, job, local));
    if cancellation.load(Ordering::SeqCst) {
        return Err(api::ErrorCode::Cancelled.into());
    }
    result
}

fn validate_route(target: &Target) -> Result<(), String> {
    let safe = |s: &ssh::EmbeddedServer| {
        !s.host.trim().is_empty()
            && !s.user.trim().is_empty()
            && s.port != 0
            && !s.key_path.is_empty()
            && matches!(s.strict_host_key_checking.as_str(), "yes" | "accept-new")
    };
    if !safe(&target.0)
        || target.1.jumps.len() > ssh::MAX_SSH_JUMPS
        || target.1.jumps.iter().any(|hop| !safe(&hop.server))
    {
        return Err("Проверьте SSH-профиль и включите проверку ключа хоста для всех узлов.".into());
    }
    Ok(())
}

async fn remote(target: &Target, data: &[u8]) -> DriveResult<Option<Vec<u8>>> {
    let cmd=format!("python3 -I -c 'import sys; exec(compile(sys.stdin.buffer.read({}),\"drive-key\",\"exec\"))'",SCRIPT.len());
    let (exit, out, _) = ssh::run_on_server_typed(
        target.0.clone(),
        target.1.clone(),
        &cmd,
        [SCRIPT, data].concat(),
        Duration::from_secs(20),
    )
    .await
    .map_err(api::DriveError::from)?;
    if exit != 0 || out.is_empty() || out.len() > 2048 {
        return Err(api::DriveError::new(
            api::ErrorCode::Integrity,
            binding::INVALID,
        ));
    }
    if data.is_empty() && out == "none" {
        return Ok(None);
    }
    if !data.is_empty() && out.as_bytes() != data {
        return Err(
            "Доступ по SSH уже настроен. Обновите список. Существующий ключ не заменён.".into(),
        );
    }
    Ok(Some(out.into_bytes()))
}
async fn identity(target: &Target, dir: &Path) -> DriveResult<Option<pq::Identity>> {
    let blob = remote(target, &[]).await?;
    let pin = dir.join("pin");
    let Some(blob) = blob else {
        if pin.exists() {
            return Err(api::DriveError::new(api::ErrorCode::Integrity,"Защищённый ключ Drive на сервере изменился или удалён. Проверьте сервер и резервную копию."));
        }
        return Ok(None);
    };
    let identity = binding::open_typed(
        &ssh::identity::load(Path::new(&target.0.key_path))
            .map_err(|_| api::DriveError::from(api::ErrorCode::KeyUnavailable))?,
        &scope(target),
        &blob,
    )?;
    let hash = Sha256::digest(&blob);
    if pin.exists() {
        if fs::read(&pin).map_err(api::DriveError::from)? != hash[..] {
            return Err(api::DriveError::new(
                api::ErrorCode::Integrity,
                binding::INVALID,
            ));
        }
    } else {
        let mut f = File::options()
            .write(true)
            .create_new(true)
            .open(pin)
            .map_err(api::DriveError::from)?;
        f.write_all(&hash).map_err(api::DriveError::from)?;
        f.sync_all().map_err(api::DriveError::from)?;
    }
    Ok(Some(identity))
}
struct Io<T> {
    io: T,
    handle: tokio::runtime::Handle,
    job: Arc<Job>,
}
fn stopped(job: &Job) -> io::Result<()> {
    if job.cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "Передача остановлена",
        ))
    } else {
        Ok(())
    }
}
impl<T: AsyncRead + Unpin> Read for Io<T> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        stopped(&self.job)?;
        self.handle.block_on(async {
            tokio::time::timeout(Duration::from_secs(20), self.io.read(b))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, ERROR))?
        })
    }
}
impl<T: AsyncWrite + Unpin> Write for Io<T> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        stopped(&self.job)?;
        self.handle.block_on(async {
            tokio::time::timeout(Duration::from_secs(20), self.io.write(b))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, ERROR))?
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        stopped(&self.job)?;
        self.handle.block_on(async {
            tokio::time::timeout(Duration::from_secs(20), self.io.flush())
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, ERROR))?
        })
    }
}
type Channel = russh::ChannelStream<russh::client::Msg>;
type Files = Client<Io<tokio::io::ReadHalf<Channel>>, Io<tokio::io::WriteHalf<Channel>>>;
async fn connected<T: Send + 'static>(
    target: Target,
    job: Arc<Job>,
    f: impl FnOnce(&mut Files) -> DriveResult<T> + Send + 'static,
) -> DriveResult<T> {
    ssh::with_command_stream_typed(target.0, target.1, COMMAND, |stream| async move {
        let handle = tokio::runtime::Handle::current();
        let (r, w) = tokio::io::split(stream);
        tokio::task::spawn_blocking(move || {
            let mut client = Client::new(
                Io {
                    io: r,
                    handle: handle.clone(),
                    job: job.clone(),
                },
                Io {
                    io: w,
                    handle,
                    job: job.clone(),
                },
            )
            .with_pacing(pace);
            f(&mut client)
        })
        .await
        .map_err(|_| api::DriveError::from(api::ErrorCode::Internal))?
    })
    .await
}
fn info(owner: &pq::Identity) -> KeyInfo {
    let hash = Sha256::digest(owner.to_public().to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<String>();
    KeyInfo {
        fingerprint: format!(
            "{}-{}-{}-{}",
            &hash[..4],
            &hash[4..8],
            &hash[8..12],
            &hash[12..16]
        ),
        server_only: true,
        ssh: true,
    }
}
fn page(client: &mut Files, owner: Option<&pq::Identity>) -> DriveResult<DriveCatalog> {
    let mut result = catalog::catalog_on_typed(client, None, || Ok(owner.cloned()))?;
    result.key_info = owner.map(info);
    Ok(result)
}
#[derive(serde::Serialize, Deserialize)]
struct Pending {
    id: ObjectId,
    spec: ObjectSpec,
    metadata: Vec<u8>,
    revision: ObjectSpec,
    version: Option<ObjectId>,
}
async fn run(
    target: Target,
    request: Request,
    root: PathBuf,
    job: Arc<Job>,
    local: Option<pq::Identity>,
) -> DriveResult<api::Output> {
    let dir = root.join(&job.scope);
    private_dir(&dir)?;
    // Recovery must distinguish an acknowledged queue from an interrupted enqueue
    // without depending on network availability or reading private file names.
    if matches!(request, Request::LocalQueue {}) {
        return Ok(api::Output::LocalQueue(api::LocalQueue {
            queued: dir.join("batch.age").is_file(),
            pending: dir.join("pending.json").is_file(),
        }));
    }
    if matches!(request, Request::Setup {}) {
        let (exit, out, _) = ssh::run_on_server_typed(
            target.0,
            target.1,
            "python3 -I - setup",
            crate::agent_update::FILES_BOOTSTRAP.as_bytes().to_vec(),
            Duration::from_secs(45),
        )
        .await
        .map_err(api::DriveError::from)?;
        if exit != 0 {
            return Err(api::DriveError::new(
                api::ErrorCode::SetupRequired,
                "Не удалось настроить файлы на сервере.",
            ));
        }
        let report: api::SetupReport = serde_json::from_str(&out).map_err(api::DriveError::from)?;
        if !report.drive {
            return Err(format!("Не удалось настроить Drive ({})", report.detail).into());
        }
        return Ok(api::Output::Setup(report));
    }
    let owner = identity(&target, &dir).await?.or(local);
    if matches!(request, Request::Bind {} | Request::Import { .. }) {
        if owner.is_some() {
            return Err(api::DriveError::new(
                api::ErrorCode::Conflict,
                "Доступ по SSH уже настроен. Обновите список.",
            ));
        }
        if dir.join("pending.json").exists() {
            return Err(api::DriveError::new(
                api::ErrorCode::QueueConflict,
                "Завершите или отмените отправку.",
            ));
        }
        let candidate = match request {
            Request::Import { source, passphrase } => crypto::restore_identity(
                File::open(source).map_err(api::DriveError::from)?,
                passphrase,
            )
            .map_err(|_| {
                api::DriveError::new(
                    api::ErrorCode::KeyMismatch,
                    "Проверьте пароль и файл резервной копии.",
                )
            })?,
            _ => pq::Identity::generate(),
        };
        let copy = candidate.clone();
        connected(target.clone(), job.clone(), move |client| {
            let info = client.info().map_err(api::DriveError::file)?;
            if !info.drive || !info.folders {
                return Err(api::DriveError::new(
                    api::ErrorCode::SetupRequired,
                    "FILES_SETUP_REQUIRED",
                ));
            }
            let layout = client.layout().map_err(api::DriveError::file)?;
            let entries = catalog::read_entries_typed(client, true, Some(&copy))?;
            if !layout.is_empty() {
                layout::Layout::open(&layout, Some(&copy)).map_err(|_| {
                    api::DriveError::new(
                        api::ErrorCode::KeyMismatch,
                        "Копия не открывает этот Drive.",
                    )
                })?;
            } else if !entries.is_empty() && !entries.iter().any(|e| e.authenticated.is_some()) {
                return Err(api::DriveError::new(
                    api::ErrorCode::KeyUnavailable,
                    MISSING,
                ));
            }
            Ok(())
        })
        .await?;
        let blob = binding::seal(
            &ssh::identity::load(Path::new(&target.0.key_path))
                .map_err(|_| api::DriveError::from(api::ErrorCode::KeyUnavailable))?,
            &scope(&target),
            &candidate,
        )?;
        remote(&target, &blob).await?;
        identity(&target, &dir).await?;
        return Ok(api::Output::Key {
            key_info: info(&candidate),
        });
    }
    if let Request::Page {} = request {
        let dir2 = dir.clone();
        return connected(target, job, move |client| {
            let mut result = api::Page::from(page(client, owner.as_ref())?);
            result.needs_key = owner.is_none();
            result.downloads = owner
                .as_ref()
                .map(|owner| downloads::status(&dir2, owner))
                .transpose()?;
            result.queue = match owner.as_ref() {
                Some(owner) => batch::Batch::load(&dir2, owner)?.map(|b| b.status()),
                None => None,
            };
            result.pending = if dir2.join("pending.json").exists() {
                Some(
                    serde_json::from_reader(
                        File::open(dir2.join("pending.json")).map_err(api::DriveError::from)?,
                    )
                    .map_err(api::DriveError::from)?,
                )
            } else {
                None
            };
            Ok(api::Output::Page(Box::new(result)))
        })
        .await;
    }
    let owner =
        owner.ok_or_else(|| api::DriveError::new(api::ErrorCode::KeyUnavailable, MISSING))?;
    match request {
        Request::Enqueue { sources, folder } => {
            batch::enqueue(target, job, dir, owner, sources, folder)
                .await
                .map(api::Output::UploadQueue)
        }
        Request::RunQueue {} => batch::run(target, job, dir, owner)
            .await
            .map(api::Output::UploadQueue),
        Request::EnqueueDownloads { files } => {
            downloads::enqueue(&dir, &owner, files.into_iter().map(Into::into).collect())
                .map(api::Output::DownloadQueue)
        }
        Request::RunDownloads {} => downloads::run(target, job, dir, owner)
            .await
            .map(api::Output::DownloadQueue),
        Request::DiscardDownloads {} => {
            downloads::discard(&dir, &owner).map(|_| api::Output::Success {})
        }
        Request::DiscardQueue {} => {
            if dir.join("pending.json").exists() {
                return Err(api::DriveError::new(
                    api::ErrorCode::QueueConflict,
                    "Сначала отмените текущую отправку.",
                ));
            }
            match fs::remove_file(dir.join("batch.age")) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
            Ok(api::Output::Success {})
        }
        Request::Export {
            destination,
            passphrase,
        } => {
            if passphrase.expose_secret().chars().count() < 12
                || passphrase.expose_secret().len() > 1024
            {
                return Err(api::DriveError::new(
                    api::ErrorCode::InvalidRequest,
                    "Введите пароль резервной копии длиной не менее 12 символов.",
                ));
            }
            crypto::backup_identity(&owner, passphrase, &destination)
                .map_err(api::DriveError::file)?;
            Ok(api::Output::Success {})
        }
        Request::Edit { edit } => {
            connected(target, job, move |client| {
                Ok(api::Output::Page(Box::new(api::Page::from(
                    catalog::catalog_on_typed(client, Some(edit), || Ok(Some(owner)))?,
                ))))
            })
            .await
        }
        Request::Save {
            id,
            expected,
            destination,
        } => {
            connected(target, job, move |client| {
                let temp = tempfile::tempdir_in(
                    destination.parent().ok_or(api::ErrorCode::InvalidRequest)?,
                )
                .map_err(api::DriveError::from)?;
                let path = temp.path().join("received.age");
                client
                    .download(id, expected, &path)
                    .map_err(api::DriveError::file)?;
                crypto::decrypt(
                    File::open(path).map_err(api::DriveError::from)?,
                    &owner,
                    &destination,
                )
                .map_err(api::DriveError::file)?;
                Ok(api::Output::Success {})
            })
            .await
        }
        Request::Purge { id, revision } => {
            connected(target, job, move |client| {
                let bytes = client.layout().map_err(api::DriveError::file)?;
                if secret_tunnel_files::inspect(&bytes[..]).map_err(api::DriveError::from)?
                    != revision
                {
                    return Err(api::DriveError::new(
                        api::ErrorCode::Conflict,
                        layout::STALE,
                    ));
                }
                let mut tree = layout::Layout::open(&bytes, Some(&owner))?;
                let ids = tree.purge(id)?;
                client
                    .purge(revision, &ids, &tree.seal(&owner)?)
                    .map_err(api::DriveError::file)?;
                Ok(api::Output::Success {})
            })
            .await
        }
        Request::Discard {} => {
            if let Ok(f) = File::open(dir.join("pending.json")) {
                let p: Pending = serde_json::from_reader(f).map_err(api::DriveError::from)?;
                connected(target, job, move |client| {
                    client.abort(p.id, p.spec).map_err(api::DriveError::file)?;
                    Ok(())
                })
                .await?;
            }
            for name in ["pending.json", "pending.age", "batch.age"] {
                match fs::remove_file(dir.join(name)) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error.into()),
                }
            }
            Ok(api::Output::Success {})
        }
        Request::Upload {
            source,
            name,
            folder,
            version,
            revision,
        } => {
            if dir.join("pending.json").exists() {
                return Err(api::DriveError::new(
                    api::ErrorCode::QueueConflict,
                    "Сначала продолжите или отмените прежнюю отправку.",
                ));
            }
            let id = ObjectId::new_v4();
            let mut input = File::open(&source).map_err(api::DriveError::from)?;
            // An encryption completed just before a crash may lack its record.
            // Only remove this fixed sandbox file when no pending record exists.
            match fs::remove_file(dir.join("pending.age")) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
            let spec = crypto::encrypt(
                Cancellable {
                    input: &mut input,
                    job: &job,
                },
                &owner.to_public(),
                &dir.join("pending.age"),
            )
            .map_err(api::DriveError::file)?;
            let metadata = crypto::DriveMetadata::from_file(
                id,
                spec,
                catalog::safe_name(&name, id),
                &mut input,
                folder,
            )
            .map_err(api::DriveError::file)?
            .seal(&owner.to_public())
            .map_err(api::DriveError::file)?;
            let pending = Pending {
                id,
                spec,
                metadata,
                revision,
                version,
            };
            let mut f = tempfile::NamedTempFile::new_in(&dir).map_err(api::DriveError::from)?;
            serde_json::to_writer(&mut f, &pending).map_err(api::DriveError::from)?;
            f.as_file().sync_all().map_err(api::DriveError::from)?;
            f.persist_noclobber(dir.join("pending.json"))
                .map_err(api::DriveError::from)?;
            send(target, job, dir, owner, pending)
                .await
                .map(|_| api::Output::Success {})
        }
        Request::Resume {} => {
            let pending: Pending = serde_json::from_reader(
                File::open(dir.join("pending.json"))
                    .map_err(|_| "Нет приостановленной отправки.")?,
            )
            .map_err(api::DriveError::from)?;
            crypto::DriveMetadata::open(pending.id, &pending.metadata, &owner)
                .map_err(api::DriveError::file)?;
            send(target, job, dir, owner, pending)
                .await
                .map(|_| api::Output::Success {})
        }
        _ => Err(api::ErrorCode::Internal.into()),
    }
}
async fn send(
    target: Target,
    job: Arc<Job>,
    dir: PathBuf,
    owner: pq::Identity,
    p: Pending,
) -> DriveResult<()> {
    connected(target, job.clone(), move |client| {
        // Folder and version targets must still refer to the revision selected before upload.
        let page = page(client, Some(&owner))?;
        if page.revision != Some(p.revision) {
            return Err(api::DriveError::new(
                api::ErrorCode::Conflict,
                layout::STALE,
            ));
        }
        job.total.store(p.spec.bytes, Ordering::Relaxed);
        job.publish();
        client
            .upload_with_progress(
                p.id,
                p.spec,
                File::open(dir.join("pending.age")).map_err(api::DriveError::from)?,
                &p.metadata,
                |n| {
                    stopped(&job)?;
                    job.done.store(n, Ordering::Relaxed);
                    job.publish();
                    Ok(())
                },
            )
            .map_err(api::DriveError::file)?;
        if let Some(id) = p.version {
            catalog::catalog_on_typed(
                client,
                Some(layout::Edit {
                    revision: p.revision,
                    change: layout::Change::NewVersion { id, source: p.id },
                }),
                || Ok(Some(owner)),
            )?;
        }
        fs::remove_file(dir.join("pending.json")).map_err(api::DriveError::from)?;
        fs::remove_file(dir.join("pending.age")).map_err(api::DriveError::from)?;
        Ok(())
    })
    .await
}

fn pace(direction: secret_tunnel_files::bandwidth::Direction, size: usize) -> usize {
    if let Some(override_fn) = PACE_OVERRIDE.get() {
        return override_fn(direction, size);
    }
    let rate = if EXTERNAL_TRAFFIC.load(Ordering::Relaxed)
        || ssh::recent_payload(Duration::from_secs(2))
    {
        if ssh::tunnel_delayed() {
            128
        } else {
            512
        }
    } else {
        2048
    };
    static CLOCK: OnceLock<Mutex<secret_tunnel_files::bandwidth::RateClock>> = OnceLock::new();
    let size = size.min(65536);
    let delay = CLOCK
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .reserve(std::time::Instant::now(), size, rate);
    std::thread::sleep(delay);
    size
}

#[cfg(test)]
mod route_adapter_tests {
    use super::*;
    fn target() -> Target {
        (
            ssh::EmbeddedServer {
                name: "Fixture".into(),
                host: "203.0.113.1".into(),
                port: 2222,
                user: "demo".into(),
                key_path: "fixture".into(),
                strict_host_key_checking: "yes".into(),
            },
            ssh::EmbeddedOptions::default(),
        )
    }
    #[test]
    fn desktop_known_hosts_route_keeps_optional_pins_without_mobile_serialization() {
        let route = target();
        assert!(route.1.host_key_sha256.is_none());
        assert!(validate_route(&route).is_ok());
        let mut chain = route.clone();
        chain.1.jumps.push(ssh::EmbeddedJump {
            server: route.0.clone(),
            host_key_sha256: None,
        });
        assert!(validate_route(&chain).is_ok());
        chain.1.jumps[0].server.strict_host_key_checking = "no".into();
        assert!(validate_route(&chain).is_err());
        let mut unsafe_route = route;
        unsafe_route.0.strict_host_key_checking = "no".into();
        assert!(validate_route(&unsafe_route).is_err());
    }
    #[test]
    fn native_mobile_boundary_still_requires_a_confirmed_host_pin() {
        let mut config = json!({"host":"203.0.113.1","port":22,"user":"demo","key_path":"fixture","host_key_sha256":null});
        let response = execute(&config.to_string(), r#"{"op":"page"}"#, "/unused");
        assert!(serde_json::from_str::<Value>(&response)
            .unwrap()
            .get("error")
            .is_some());
        config["host_key_sha256"] = "".into();
        let endpoint: Endpoint = serde_json::from_value(config).unwrap();
        assert!(endpoint.target().is_err());
    }
}
