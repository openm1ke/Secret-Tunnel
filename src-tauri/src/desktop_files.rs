use crate::{
    embedded_route, embedded_server, embedded_ssh, load_config, server_by_id, validate_server,
};
use secret_tunnel_files::crypto::{
    self, pq,
    secrecy::{ExposeSecret, SecretString},
};
use secret_tunnel_files::{Client, Error, Failure, ObjectId, ObjectSpec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

mod layout;
#[cfg(test)]
mod live;
#[cfg(test)]
mod live_load;
pub(crate) mod setup;
pub(crate) mod share;
pub(crate) mod ssh_drive;
pub(crate) mod traffic;
pub(crate) mod upload;
pub(crate) use layout::Edit;

const JOB_COMMAND: &str = "\"$HOME/.local/bin/secret-tunnel-agent\" --download-stdio-v1";
const FILE_COMMAND: &str = "\"$HOME/.local/bin/secret-tunnel-agent\" --file-stdio-v1";
const KEY_MISSING: &str = "Сначала создайте или восстановите ключ файлов.";
static KEY_LOCK: Mutex<()> = Mutex::new(());

fn entry(account: &str) -> Result<keyring_core::Entry, String> {
    let namespace = crate::config_app_name("secret-tunnel");
    #[cfg(test)]
    let namespace = if let Ok(dir) = std::env::var("ST_DESKTOP_FILES_QA") {
        format!("qa.{:x}", Sha256::digest(dir.as_bytes()))
    } else {
        namespace.to_owned()
    };
    crate::key_store::native_entry(
        &format!("dev.secrettunnel.{namespace}.file-age.v1"),
        account,
    )
}

fn load_key(entry: &keyring_core::Entry) -> Result<Option<pq::Identity>, String> {
    match entry.get_password() {
        Ok(secret) => Zeroizing::new(secret)
            .parse()
            .map(Some)
            .map_err(|_| "Не удалось прочитать сохранённый ключ файлов.".into()),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(_) => Err("Системное хранилище паролей недоступно.".into()),
    }
}

fn save_key(entry: &keyring_core::Entry, identity: &pq::Identity) -> Result<(), String> {
    entry
        .set_password(identity.to_string().expose_secret())
        .map_err(|_| "Не удалось сохранить ключ файлов в системном хранилище.".into())
}

// Direct and jump profiles refer to the same Drive. Never derive a keychain
// account from an editable profile label or from a remote server response.
fn key_scope(server: &embedded_ssh::EmbeddedServer) -> String {
    let data = serde_json::to_vec(&(&server.user, &server.host, server.port)).unwrap();
    format!("{:x}", Sha256::digest(data))
}

fn active_key(scope: &str) -> Result<Option<pq::Identity>, String> {
    match load_key(&entry(scope)?)? {
        Some(identity) => Ok(Some(identity)),
        None => load_key(&entry("device")?),
    }
}

#[derive(Serialize)]
pub(crate) struct KeyInfo {
    fingerprint: String,
    server_only: bool,
    ssh: bool,
}

fn describe(identity: &pq::Identity, server_only: bool) -> KeyInfo {
    let hash = format!(
        "{:X}",
        Sha256::digest(identity.to_public().to_string().as_bytes())
    );
    KeyInfo {
        fingerprint: format!(
            "{}-{}-{}-{}",
            &hash[..4],
            &hash[4..8],
            &hash[8..12],
            &hash[12..16]
        ),
        server_only,
        ssh: false,
    }
}

#[tauri::command]
pub(crate) async fn files_key(server_id: String, create: bool) -> Result<Option<KeyInfo>, String> {
    let access = ssh_drive::access(&credentials(&server_id)?).await?;
    tauri::async_runtime::spawn_blocking(move || {
        resolve_key(access, create).map(|key| key.map(|(_, info)| info))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn resolve_key(
    access: ssh_drive::Access,
    create: bool,
) -> Result<Option<(pq::Identity, KeyInfo)>, String> {
    let pair = |identity: pq::Identity, scoped| {
        let info = describe(&identity, scoped);
        Some((identity, info))
    };
    let scope = match access {
        ssh_drive::Access::Bound(id) => {
            let mut info = describe(&id, true);
            info.ssh = true;
            return Ok(Some((id, info)));
        }
        ssh_drive::Access::Local(scope) => scope,
    };
    let _lock = KEY_LOCK.lock().map_err(|_| "Хранилище занято.")?;
    if let Some(identity) = load_key(&entry(&scope)?)? {
        return Ok(pair(identity, true));
    }
    let device = entry("device")?;
    if let Some(identity) = load_key(&device)? {
        return Ok(pair(identity, false));
    }
    if !create {
        return Ok(None);
    }
    let identity = pq::Identity::generate();
    save_key(&device, &identity)?;
    Ok(pair(identity, false))
}

const OTHER_KEY: &str = "Копия не открывает этот Drive. Проверьте сервер и выберите ключ с компьютера, где открываются файлы.";
const KEY_SET: &str = "Для этого сервера уже сохранён отдельный ключ. Текущий ключ не изменён.";
const NO_PROOF: &str =
    "В Drive нет зашифрованного каталога или имён для проверки копии. Текущий ключ не изменён.";

fn verify_restore(client: &mut FileClient, candidate: &pq::Identity) -> Result<bool, String> {
    let info = client.info().map_err(transfer_error)?;
    if !info.drive {
        return Err("FILES_SETUP_REQUIRED".into());
    }
    if info.folders {
        let bytes = client.layout().map_err(transfer_error)?;
        if !bytes.is_empty() {
            layout::Layout::open(&bytes, Some(candidate)).map_err(|_| OTHER_KEY)?;
            return Ok(true);
        }
    }
    // A flat Drive may have no layout at all. Authenticate existing metadata
    // instead of trusting a successful password check on an unrelated backup.
    let entries = read_entries(client, true, Some(candidate))?;
    if entries.iter().any(|file| file.authenticated.is_some()) {
        return Ok(true);
    }
    if entries.iter().any(|file| file.metadata_unreadable) {
        return Err(OTHER_KEY.into());
    }
    Ok(false)
}

fn store_restored(
    device: &keyring_core::Entry,
    scoped: &keyring_core::Entry,
    candidate: &pq::Identity,
    verified: bool,
) -> Result<(), String> {
    let _lock = KEY_LOCK.lock().map_err(|_| "Хранилище занято.")?;
    if let Some(current) = load_key(scoped)? {
        return if current.to_public().to_string() == candidate.to_public().to_string() {
            Ok(())
        } else {
            Err(KEY_SET.into())
        };
    }
    if let Some(current) = load_key(device)? {
        if current.to_public().to_string() == candidate.to_public().to_string() {
            return Ok(());
        }
        if !verified {
            return Err(NO_PROOF.into());
        }
        return save_key(scoped, candidate);
    }
    // Keep the original first-device restore behaviour for an empty Drive.
    save_key(if verified { scoped } else { device }, candidate)
}

#[tauri::command]
pub(crate) async fn files_key_backup(
    app: AppHandle,
    server_id: String,
    restore: bool,
    passphrase: String,
    title: String,
) -> Result<bool, String> {
    let passphrase = SecretString::from(passphrase);
    if passphrase.expose_secret().chars().count() < 12 || passphrase.expose_secret().len() > 1024 {
        return Err("Введите пароль резервной копии длиной не менее 12 символов.".into());
    }
    let target = credentials(&server_id)?;
    let scope = key_scope(&target.0);
    let access = ssh_drive::access(&target).await?;
    if restore && matches!(access, ssh_drive::Access::Bound(_)) {
        return Err(KEY_SET.into());
    }
    let selected = tauri::async_runtime::spawn_blocking(move || {
        let mut picker = app.dialog().file().set_title(title);
        if !restore {
            picker = picker.set_file_name("secret-tunnel-files-key.age");
        }
        let path = if restore {
            picker.blocking_pick_file()
        } else {
            picker.blocking_save_file()
        };
        let Some(path) = path else {
            return Ok::<_, String>(None);
        };
        let path = path.into_path().map_err(|error| error.to_string())?;
        if restore {
            let file = File::open(path).map_err(|_| "Не удалось открыть резервную копию ключа.")?;
            let identity = crypto::restore_identity(file, passphrase)
                .map_err(|_| "Проверьте пароль и файл резервной копии.")?;
            Ok(Some(Some(identity)))
        } else {
            let identity = access.key()?;
            crypto::backup_identity(&identity, passphrase, &path)
                .map_err(|_| "Не удалось сохранить резервную копию. Выберите новый файл.")?;
            Ok(Some(None))
        }
    })
    .await
    .map_err(|error| error.to_string())??;
    let Some(candidate) = selected else {
        return Ok(false);
    };
    let Some(identity) = candidate else {
        return Ok(true);
    };
    if scope != key_scope(&credentials(&server_id)?.0) {
        return Err(layout::STALE.into());
    }
    file_command_on(target, move |client| {
        let verified = verify_restore(client, &identity)?;
        store_restored(&entry("device")?, &entry(&scope)?, &identity, verified)
    })
    .await?;
    Ok(true)
}

fn credentials(
    server_id: &str,
) -> Result<(embedded_ssh::EmbeddedServer, embedded_ssh::EmbeddedOptions), String> {
    let config = load_config()?;
    let server = server_by_id(&config, server_id)?;
    validate_server(&server)?;
    if server.strict_host_key_checking == "no" {
        return Err("Включите проверку ключа хоста в профиле сервера.".into());
    }
    let route = embedded_route(&config, &server)?;
    Ok((embedded_server(&server), route))
}

#[tauri::command]
pub(crate) async fn share_status(
    server_id: String,
) -> Result<secret_tunnel_files::share_control::Status, String> {
    status_on(credentials(&server_id)?).await
}

async fn status_on(
    (server, route): Target,
) -> Result<secret_tunnel_files::share_control::Status, String> {
    use secret_tunnel_files::share_control::{Status, PROTOCOL, QUERY_COMMAND, STATUS_COMMAND};
    let reply =
        embedded_ssh::probe_share(server, route, PROTOCOL, QUERY_COMMAND, STATUS_COMMAND).await?;
    Ok(match reply {
        (None, _) => Status::Unsupported,
        (Some(PROTOCOL), Some(bytes)) => Status::parse(&bytes),
        (Some(PROTOCOL), None) => Status::Unavailable,
        _ => Status::Incompatible,
    })
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DownloadCommand {
    Snapshot,
    Enqueue {
        id: ObjectId,
        url: String,
        max_bytes: u64,
    },
    Retry {
        id: ObjectId,
    },
    Cancel {
        id: ObjectId,
    },
    Forget {
        id: ObjectId,
    },
}

#[derive(Deserialize, serde::Serialize)]
struct QueueSnapshot {
    version: u16,
    jobs: Vec<QueueJob>,
    worker_running: bool,
    staging_reserved_bytes: u64,
    staging_limit_bytes: u64,
    #[serde(default)]
    max_input_bytes: Option<u64>,
}

#[derive(Deserialize, serde::Serialize)]
struct QueueJob {
    id: ObjectId,
    state: QueueState,
    received_bytes: u64,
    max_bytes: u64,
    fault: Option<String>,
    object_id: Option<ObjectId>,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum QueueState {
    Queued,
    Fetching,
    Publishing,
    Ready,
    Cancelled,
    Failed,
}

#[tauri::command]
pub(crate) async fn download_jobs(
    server_id: String,
    command: DownloadCommand,
) -> Result<Value, String> {
    let snapshot = matches!(&command, DownloadCommand::Snapshot);
    let (server, route) = credentials(&server_id)?;
    let request = match command {
        DownloadCommand::Snapshot => json!({"op":"snapshot"}),
        DownloadCommand::Enqueue { id, url, max_bytes } => {
            if url.len() > 2048 || max_bytes == 0 {
                return Err("Введите HTTPS-ссылку и размер файла.".into());
            }
            let access = ssh_drive::access(&(server.clone(), route.clone())).await?;
            let recipient = tauri::async_runtime::spawn_blocking(move || {
                access
                    .key()
                    .map(|identity| identity.to_public().to_string())
            })
            .await
            .map_err(|error| error.to_string())??;
            json!({"op":"enqueue","id":id,"download":{"url":url,"max_bytes":max_bytes,"recipient":recipient}})
        }
        DownloadCommand::Retry { id } => json!({"op":"retry","id":id}),
        DownloadCommand::Cancel { id } => json!({"op":"cancel","id":id}),
        DownloadCommand::Forget { id } => json!({"op":"forget","id":id}),
    };
    let input =
        serde_json::to_vec(&request).map_err(|_| "Не удалось подготовить файловый запрос.")?;
    let (exit, output, _) =
        embedded_ssh::run_on_server(server, route, JOB_COMMAND, input, Duration::from_secs(12))
            .await?;
    if exit != 0 {
        if snapshot {
            return Err("FILES_SETUP_REQUIRED".into());
        }
        return Err("Download недоступен. Проверьте сборку и настройки агента.".into());
    }
    let mut response: Value = serde_json::from_str(&output)
        .map_err(|_| "Агент вернул несовместимый ответ файлового сервиса.")?;
    let object = response
        .as_object_mut()
        .ok_or("Агент вернул несовместимый ответ файлового сервиса.")?;
    if let Some(ok) = object.remove("ok") {
        if snapshot {
            let view: QueueSnapshot = serde_json::from_value(ok)
                .map_err(|_| "Агент вернул несовместимый ответ файлового сервиса.")?;
            if view.version != 1 || view.jobs.len() > 64 {
                return Err("Версия файлового сервиса не поддерживается.".into());
            }
            return serde_json::to_value(view).map_err(|error| error.to_string());
        }
        return Ok(ok);
    }
    Err(match object.get("error").and_then(Value::as_str) {
        Some("limit") => "На сервере недостаточно квоты для загрузки.",
        Some("invalid") => "Проверьте HTTPS-ссылку и лимит размера.",
        Some("conflict") => "Состояние задания изменилось. Обновите список.",
        Some("not_found") => "Задание не найдено.",
        _ => "Агент не смог выполнить файловую операцию.",
    }
    .into())
}

struct BlockingIo<T> {
    io: T,
    handle: tokio::runtime::Handle,
}

impl<T: AsyncRead + Unpin> Read for BlockingIo<T> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.handle
            .block_on(async { timed(self.io.read(data)).await })
    }
}
impl<T: AsyncWrite + Unpin> Write for BlockingIo<T> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.handle
            .block_on(async { timed(self.io.write(data)).await })
    }
    fn flush(&mut self) -> io::Result<()> {
        self.handle.block_on(async { timed(self.io.flush()).await })
    }
}

async fn timed<T>(operation: impl std::future::Future<Output = io::Result<T>>) -> io::Result<T> {
    tokio::time::timeout(Duration::from_secs(20), operation)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "File channel timed out"))?
}

type FileStream = russh::ChannelStream<russh::client::Msg>;
type Target = (embedded_ssh::EmbeddedServer, embedded_ssh::EmbeddedOptions);
type FileClient = Client<
    BlockingIo<tokio::io::ReadHalf<FileStream>>,
    BlockingIo<tokio::io::WriteHalf<FileStream>>,
>;

async fn file_command<T: Send + 'static>(
    server_id: &str,
    action: impl FnOnce(&mut FileClient) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    file_command_on(credentials(server_id)?, action).await
}

async fn file_command_on<T: Send + 'static>(
    target: Target,
    action: impl FnOnce(&mut FileClient) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    file_protocol_on(target, FILE_COMMAND, action).await
}

async fn file_protocol_on<T: Send + 'static>(
    (server, route): Target,
    command: &'static str,
    action: impl FnOnce(&mut FileClient) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    traffic::init()?;
    embedded_ssh::with_command_stream(server, route, command, |stream| async move {
        let handle = tokio::runtime::Handle::current();
        let (reader, writer) = tokio::io::split(stream);
        tauri::async_runtime::spawn_blocking(move || {
            let mut client = Client::new(
                BlockingIo {
                    io: reader,
                    handle: handle.clone(),
                },
                BlockingIo { io: writer, handle },
            )
            .with_pacing(traffic::pace);
            action(&mut client)
        })
        .await
        .map_err(|error| error.to_string())?
    })
    .await
}

fn transfer_error(error: Error) -> String {
    match error {
        Error::Rejected(Failure::NotFound) => "Файл не найден на сервере.",
        Error::Rejected(Failure::Integrity) => "Контрольная сумма файла не совпала.",
        Error::Rejected(Failure::Incomplete) => "Файл ещё загружается на сервер.",
        Error::Rejected(Failure::QuotaExceeded) => "На сервере недостаточно квоты для загрузки.",
        Error::Rejected(Failure::Conflict) => "Данные отправки изменились. Обновите Drive.",
        Error::Rejected(Failure::Storage) => "Сервер не записал файл. Проверьте место и права.",
        Error::Io(ref error) if error.kind() == io::ErrorKind::AlreadyExists => {
            "Файл с таким именем уже существует. Выберите новое имя."
        }
        Error::Io(ref error) if error.kind() == io::ErrorKind::TimedOut => {
            "Сервер не ответил вовремя."
        }
        _ => "Не удалось выполнить файловую операцию.",
    }
    .into()
}

#[derive(Serialize)]
pub(crate) struct DriveCatalog {
    key_info: Option<KeyInfo>,
    pending_label: Option<(ObjectId, String)>,
    files: Vec<DriveEntry>,
    folders: std::collections::BTreeMap<ObjectId, layout::Folder>,
    versions: std::collections::BTreeMap<ObjectId, Vec<ObjectId>>,
    trash: std::collections::BTreeMap<ObjectId, u64>,
    can_recycle: bool,
    revision: Option<ObjectSpec>,
    folder_error: Option<&'static str>,
    reserved_bytes: u64,
    limit_bytes: u64,
    capacity: Option<secret_tunnel_files::Capacity>,
    can_upload: bool,
}

#[derive(Serialize)]
struct DriveEntry {
    #[serde(skip)]
    authenticated: Option<crypto::DriveMetadata>,
    id: ObjectId,
    bytes: u64,
    original_bytes: Option<u64>,
    signature: Option<String>,
    uploaded_at: Option<u64>,
    folder: Option<ObjectId>,
    name: Option<String>,
    expected: Option<ObjectSpec>,
    metadata_unreadable: bool,
}

#[tauri::command]
pub(crate) async fn drive_page(server_id: String) -> Result<DriveCatalog, String> {
    let target = credentials(&server_id)?;
    let access = ssh_drive::access(&target).await?;
    file_command_on(target.clone(), move |client| {
        // The key indicator and catalog must refer to the same SSH lookup.
        let (key, info) = resolve_key(access, false)?.unzip();
        let pending = key
            .as_ref()
            .and_then(|owner| upload::pending_label(&server_id, &target, owner));
        let mut page = catalog_on(client, None, || Ok(key))?;
        page.key_info = info;
        page.pending_label = pending;
        Ok(page)
    })
    .await
}

#[tauri::command]
pub(crate) async fn drive_edit(server_id: String, edit: Edit) -> Result<DriveCatalog, String> {
    let target = credentials(&server_id)?;
    let access = ssh_drive::access(&target).await?;
    file_command_on(target, move |client| {
        catalog_on(client, Some(edit), || access.key().map(Some))
    })
    .await
}

// Sorting, folder contents and empty-folder checks require the whole catalog.
// Fetch all bounded pages over one SSH connection and load the OS identity once.
fn read_entries(
    client: &mut FileClient,
    drive: bool,
    key: Option<&pq::Identity>,
) -> Result<Vec<DriveEntry>, String> {
    let mut files = Vec::new();
    let mut after = None;
    loop {
        let (page, metadata) = if drive {
            let result = client.drive_page(after).map_err(transfer_error)?;
            (result.catalog, result.metadata)
        } else {
            (client.list(after).map_err(transfer_error)?, Vec::new())
        };
        if files.len() + page.files.len() > secret_tunnel_files::MAX_OBJECTS as usize {
            return Err("Агент вернул несовместимый ответ файлового сервиса.".into());
        }
        for (index, file) in page.files.into_iter().enumerate() {
            let blob = metadata.get(index).filter(|blob| !blob.is_empty());
            let decoded = blob
                .and_then(|blob| crypto::DriveMetadata::open(file.id, blob, key?).ok())
                .filter(|value| value.spec.bytes == file.bytes);
            files.push(DriveEntry {
                id: file.id,
                bytes: file.bytes,
                uploaded_at: file.uploaded_at,
                original_bytes: decoded.as_ref().and_then(|value| value.original_bytes),
                folder: decoded.as_ref().and_then(|value| value.folder),
                signature: decoded.as_ref().and_then(|value| value.signature.clone()),
                metadata_unreadable: blob.is_some() && decoded.is_none(),
                name: decoded
                    .as_ref()
                    .map(|value| safe_name(&value.name, file.id)),
                expected: decoded.as_ref().map(|value| value.spec),
                authenticated: decoded,
            });
        }
        after = page.next;
        if after.is_none() {
            return Ok(files);
        }
    }
}

#[cfg(test)]
async fn read_catalog(
    server_id: &str,
    edit: Option<Edit>,
    read_key: impl FnOnce() -> Result<Option<pq::Identity>, String> + Send + 'static,
) -> Result<DriveCatalog, String> {
    file_command(server_id, move |client| catalog_on(client, edit, read_key)).await
}

fn catalog_on(
    client: &mut FileClient,
    edit: Option<Edit>,
    read_key: impl FnOnce() -> Result<Option<pq::Identity>, String>,
) -> Result<DriveCatalog, String> {
    let info = client.info().map_err(|error| match &error {
        Error::Io(e) if e.kind() == io::ErrorKind::TimedOut => transfer_error(error),
        _ => "FILES_SETUP_REQUIRED".into(),
    })?;
    if !info.catalog {
        return Err("FILES_SETUP_REQUIRED".into());
    }
    let encrypted = if info.folders {
        client.layout().map_err(transfer_error)?
    } else {
        Vec::new()
    };
    let key = if info.drive
        && (!encrypted.is_empty() || info.usage.reserved_bytes > 0 || edit.is_some())
    {
        read_key()?
    } else {
        None
    };
    let mut revision =
        secret_tunnel_files::inspect(encrypted.as_slice()).map_err(|_| layout::STALE)?;
    let (mut tree, folder_error) = match layout::Layout::open(&encrypted, key.as_ref()) {
        Ok(tree) => (tree, None),
        Err(error) => {
            if edit.is_some() {
                return Err(error.into());
            }
            // Never expose deleted or archived objects as live files
            // when the index cannot be decrypted.
            (layout::Layout::empty(), Some(error))
        }
    };
    let mut files = if folder_error.is_some() {
        Vec::new()
    } else {
        read_entries(client, info.drive, key.as_ref())?
    };
    tree.apply(&mut files);
    let mut info = info;
    if let Some(edit) = edit {
        if !info.recycle
            && matches!(
                &edit.change,
                layout::Change::Trash { .. }
                    | layout::Change::Restore { .. }
                    | layout::Change::RestoreVersion { .. }
                    | layout::Change::TrashVersion { .. }
                    | layout::Change::NewVersion { .. }
            )
        {
            return Err("Обновите агент для работы с корзиной и версиями.".into());
        }
        if !info.folders || edit.revision != revision {
            return Err(layout::STALE.into());
        }
        let trash = matches!(&edit.change, layout::Change::Trash { .. });
        tree = tree.changed(edit.change, &files)?;
        let updated = tree.seal(key.as_ref().ok_or(KEY_MISSING)?)?;
        client
            .save_layout(revision, &updated)
            .map_err(|error| match error {
                Error::Rejected(Failure::Conflict) => layout::STALE.to_owned(),
                Error::Rejected(Failure::QuotaExceeded) if trash => "DRIVE_TRASH_FULL".to_owned(),
                other => transfer_error(other),
            })?;
        info = client.info().map_err(transfer_error)?;
        revision = secret_tunnel_files::inspect(updated.as_slice()).map_err(|_| layout::STALE)?;
        tree.apply(&mut files);
    }
    Ok(DriveCatalog {
        key_info: None,
        pending_label: None,
        files,
        folders: tree.folders,
        trash: tree.trash,
        versions: tree.versions,
        can_recycle: info.folders && info.recycle,
        revision: (info.folders && folder_error.is_none()).then_some(revision),
        folder_error,
        reserved_bytes: info.usage.reserved_bytes,
        limit_bytes: info.limits.bytes,
        capacity: info.capacity,
        can_upload: info.drive,
    })
}

#[tauri::command]
pub(crate) async fn drive_save(
    app: AppHandle,
    server_id: String,
    id: ObjectId,
    expected: Option<ObjectSpec>,
    name: String,
    title: String,
) -> Result<bool, String> {
    let access = ssh_drive::access(&credentials(&server_id)?).await?;
    let selection = tauri::async_runtime::spawn_blocking(move || {
        let identity = access.key()?;
        let name = safe_name(&name, id);
        let path = app
            .dialog()
            .file()
            .set_title(title)
            .set_file_name(name)
            .blocking_save_file();
        path.map(|path| {
            path.into_path()
                .map(|path| (identity, path))
                .map_err(|error| error.to_string())
        })
        .transpose()
    })
    .await
    .map_err(|error| error.to_string())??;
    let Some((identity, destination)) = selection else {
        return Ok(false);
    };
    receive_file(&server_id, id, expected, identity, destination).await?;
    Ok(true)
}

async fn receive_file(
    server_id: &str,
    id: ObjectId,
    expected: Option<ObjectSpec>,
    identity: pq::Identity,
    destination: std::path::PathBuf,
) -> Result<(), String> {
    file_command(server_id, move |client| {
        let spec = match expected {
            Some(spec) => spec,
            None => client.status(id).map_err(transfer_error)?.spec,
        };
        let parent = destination
            .parent()
            .ok_or("Не удалось создать временную папку.")?;
        let temp =
            tempfile::tempdir_in(parent).map_err(|_| "Не удалось создать временную папку.")?;
        let sealed = temp.path().join("received.age");
        client.download(id, spec, &sealed).map_err(transfer_error)?;
        let file = File::open(sealed).map_err(|_| "Не удалось открыть скачанный файл.")?;
        crypto::decrypt(file, &identity, &destination).map_err(|error| {
            if matches!(error, Error::Rejected(Failure::Integrity)) {
                "Ключ этого устройства не подходит для файла.".into()
            } else {
                transfer_error(error)
            }
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn drive_remove(
    app: AppHandle,
    server_id: String,
    id: ObjectId,
    revision: ObjectSpec,
    full_quota: bool,
    title: String,
) -> Result<bool, String> {
    let confirm = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .message(title)
            .buttons(MessageDialogButtons::YesNo)
            .blocking_show()
    })
    .await
    .map_err(|error| error.to_string())?;
    if !confirm {
        return Ok(false);
    }
    let access = ssh_drive::access(&credentials(&server_id)?).await?;
    remove_entry(&server_id, id, revision, full_quota, move || access.key()).await?;
    Ok(true)
}

async fn remove_entry(
    server_id: &str,
    id: ObjectId,
    revision: ObjectSpec,
    full_quota: bool,
    read_key: impl FnOnce() -> Result<pq::Identity, String> + Send + 'static,
) -> Result<(), String> {
    file_command(&server_id, move |client| {
        let info = client.info().map_err(transfer_error)?;
        if !info.recycle {
            return Err("Обновите агент для работы с корзиной и версиями.".into());
        }
        let encrypted = client.layout().map_err(transfer_error)?;
        if secret_tunnel_files::inspect(encrypted.as_slice()).map_err(|_| layout::STALE)?
            != revision
        {
            return Err(layout::STALE.into());
        }
        let owner = read_key()?;
        let mut tree = layout::Layout::open(&encrypted, Some(&owner))?;
        if full_quota {
            // Only a second, explicitly confirmed action may free space when
            // even the trash marker does not fit. Recheck the same revision.
            let mut files = read_entries(client, info.drive, Some(&owner))?;
            tree.apply(&mut files);
            tree = tree.changed(layout::Change::Trash { ids: vec![id] }, &files)?;
            let extra = tree.seal(&owner)?.len().saturating_sub(encrypted.len()) as u64;
            let room = info
                .capacity
                .map(|c| c.layout_available_bytes)
                .unwrap_or_else(|| info.limits.bytes.saturating_sub(info.usage.reserved_bytes));
            if extra <= room {
                return Err("Место для корзины доступно. Повторите перемещение в корзину.".into());
            }
        }
        let ids = tree.purge(id)?;
        client
            .purge(revision, &ids, &tree.seal(&owner)?)
            .map_err(|error| match error {
                Error::Rejected(Failure::Conflict) => layout::STALE.to_owned(),
                other => transfer_error(other),
            })
    })
    .await
}

fn safe_name(value: &str, id: ObjectId) -> String {
    let cleaned: String = value
        .chars()
        .take(120)
        .filter(|c| !c.is_control() && !"/\\:<>\"|?*".contains(*c))
        .collect();
    let clean = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if clean.is_empty() {
        format!("secret-tunnel-{}", &id.to_string()[..8])
    } else {
        clean.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        process::{Command, Stdio},
    };

    #[test]
    fn drive_key_scope_uses_only_the_final_ssh_account() {
        let mut endpoint = embedded_server(&crate::default_config().servers[0]);
        let original = key_scope(&endpoint);
        endpoint.name = "Via relay".into();
        endpoint.key_path = "different-key".into();
        assert_eq!(key_scope(&endpoint), original);
        endpoint.port += 1;
        assert_ne!(key_scope(&endpoint), original);
        endpoint.port -= 1;
        endpoint.user.push('2');
        assert_ne!(key_scope(&endpoint), original);
        endpoint.user.pop();
        endpoint.host.push('2');
        assert_ne!(key_scope(&endpoint), original);
    }

    #[test]
    #[ignore = "uses only two random test entries in the native credential store"]
    fn restore_keeps_device_and_scoped_keys_separate() {
        let open = || {
            crate::key_store::native_entry(
                "dev.secrettunnel.qa.file-age",
                &ObjectId::new_v4().to_string(),
            )
            .unwrap()
        };
        let device = open();
        let scoped = open();
        let original = pq::Identity::generate();
        let imported = pq::Identity::generate();
        save_key(&device, &original).unwrap();
        let test = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_eq!(
                store_restored(&device, &scoped, &imported, false),
                Err(NO_PROOF.into())
            );
            assert!(load_key(&scoped).unwrap().is_none());
            store_restored(&device, &scoped, &imported, true).unwrap();
            store_restored(&device, &scoped, &imported, true).unwrap();
            assert_eq!(
                store_restored(&device, &scoped, &original, true),
                Err(KEY_SET.into())
            );
            for (slot, expected) in [(&device, &original), (&scoped, &imported)] {
                let actual = load_key(slot).unwrap().unwrap();
                assert!(actual.to_public().to_string() == expected.to_public().to_string());
            }
        }));
        let cleanup = [device.delete_credential(), scoped.delete_credential()];
        if let Err(panic) = test {
            std::panic::resume_unwind(panic);
        }
        assert!(cleanup.into_iter().all(|result| result.is_ok()));
    }

    #[test]
    #[ignore = "writes and deletes a disposable file identity in the OS credential store"]
    fn drive_key_roundtrip_in_native_store() {
        let account = ObjectId::new_v4().to_string();
        let entry =
            crate::key_store::native_entry("dev.secrettunnel.qa.file-age", &account).unwrap();
        assert!(load_key(&entry).unwrap().is_none());
        let owner = pq::Identity::generate();
        save_key(&entry, &owner).unwrap();
        let restored = load_key(&entry);
        entry.delete_credential().unwrap();
        assert!(load_key(&entry).unwrap().is_none());
        assert!(
            restored.unwrap().unwrap().to_public().to_string() == owner.to_public().to_string()
        );
    }

    pub(super) fn configure_fixture() -> (PathBuf, String) {
        let fixture = PathBuf::from(std::env::var("ST_DESKTOP_FILES_QA").unwrap());
        let target_config = PathBuf::from(std::env::var("SECRET_TUNNEL_TEST_CONFIG_DIR").unwrap());
        assert!(target_config.starts_with(&fixture));
        assert_eq!(
            crate::config_path().unwrap(),
            target_config.join("config.json")
        );

        let mut config = crate::default_config();
        config.settings.bypass_vpn_for_ssh = false;
        let server: crate::ServerProfile =
            serde_json::from_reader(File::open(fixture.join("server.json")).unwrap()).unwrap();
        let server_id = server.id.clone();
        config.servers = vec![server];
        config.selected_server_id = server_id.clone();
        crate::save_config(config).unwrap();
        (fixture, server_id)
    }

    #[tokio::test]
    #[ignore = "requires an isolated SSH profile and an expected SH-02 status"]
    async fn private_share_over_embedded_ssh() {
        use secret_tunnel_files::share_control::Status;
        let (_, server_id) = configure_fixture();
        let expected: Status =
            serde_json::from_str(&std::env::var("ST_SHARE_EXPECTED").unwrap()).unwrap();
        assert_eq!(share_status(server_id).await.unwrap(), expected);
    }

    #[tokio::test]
    #[ignore = "isolated SSH and Share worker, one encrypted fixture, run before/after restart"]
    async fn private_share_upload_over_embedded_ssh() {
        use secret_tunnel_files::{inspect, share_control, MAX_CHUNK};
        let (fixture, server_id) = configure_fixture();
        let target = credentials(&server_id).unwrap();
        let share_control::Status::Online {
            upload: Some(limits),
            ..
        } = share_status(server_id).await.unwrap()
        else {
            panic!("expected an isolated Share worker with staging enabled");
        };
        let phase = std::env::var("ST_SHARE_PHASE").unwrap();
        let id = ObjectId::parse_str(&std::env::var("ST_SHARE_ID").unwrap()).unwrap();
        file_protocol_on(target, share_control::UPLOAD_COMMAND, move |client| {
            let path = fixture.join("snapshot.age");
            let spec = inspect(File::open(&path).unwrap()).unwrap();
            let info = client.info().unwrap();
            assert!(!info.catalog && !info.drive);
            assert_eq!(info.limits, limits);
            let offset = u64::from(MAX_CHUNK);
            assert!(spec.bytes > offset);
            match phase.as_str() {
                "pause" => {
                    assert_eq!(info.usage.objects, 0);
                    client.begin(id, spec).unwrap();
                    let mut first = vec![0; MAX_CHUNK as usize];
                    File::open(path).unwrap().read_exact(&mut first).unwrap();
                    let ack = client.append(id, 0, &first).unwrap();
                    assert_eq!(ack.offset, offset);
                    assert!(!ack.ready);
                    assert!(matches!(
                        client.begin(ObjectId::new_v4(), spec),
                        Err(Error::Rejected(Failure::QuotaExceeded))
                    ));
                }
                "resume" => {
                    assert_eq!(info.usage.objects, 1);
                    assert_eq!(info.usage.reserved_bytes, spec.bytes);
                    assert_eq!(client.status(id).unwrap().offset, offset);
                    client.upload(id, spec, File::open(path).unwrap()).unwrap();
                    let ack = client.commit(id).unwrap();
                    assert!(ack.ready);
                    assert_eq!(client.abort(id, spec).unwrap(), Some(ack));
                }
                _ => panic!("unexpected lab phase"),
            }
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires an isolated local SSH and Download worker fixture"]
    async fn desktop_catalog_and_save_over_embedded_ssh() {
        let (fixture, server_id) = configure_fixture();

        let initial = download_jobs(server_id.clone(), DownloadCommand::Snapshot)
            .await
            .unwrap();
        assert_eq!(initial["jobs"].as_array().unwrap().len(), 0);
        let identity = pq::Identity::generate();
        let job_id = ObjectId::new_v4();
        let request = json!({
            "op": "enqueue", "id": job_id,
            "download": {
                "url": "https://files.example/fixture.txt",
                "max_bytes": 1_048_576,
                "recipient": identity.to_public().to_string(),
            }
        });
        let (server, route) = credentials(&server_id).unwrap();
        let (exit, _, _) = embedded_ssh::run_on_server(
            server,
            route,
            JOB_COMMAND,
            serde_json::to_vec(&request).unwrap(),
            Duration::from_secs(8),
        )
        .await
        .unwrap();
        assert_eq!(exit, 0);
        let data = b"Secret Tunnel Drive SSH integration fixture";
        let home = fixture.join("home");
        let job = home
            .join(".local/share/secret-tunnel/downloads-v1")
            .join(job_id.to_string());
        fs::write(job.join("input.part"), data).unwrap();
        let record = job.join("job.json");
        let mut state: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        state["state"] = json!("publishing");
        state["received"] = json!(data.len());
        fs::write(record, serde_json::to_vec(&state).unwrap()).unwrap();

        struct Worker(std::process::Child);
        impl Drop for Worker {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let _worker = Worker(
            Command::new(home.join(".local/bin/secret-tunnel-agent"))
                .arg("--download-worker-v1")
                .env("HOME", &home)
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        let object_id = loop {
            let status = download_jobs(server_id.clone(), DownloadCommand::Snapshot)
                .await
                .unwrap();
            let ready = &status["jobs"][0];
            assert_ne!(ready["state"], "failed", "{ready}");
            if ready["state"] == "ready" && status["staging_reserved_bytes"] == 0 {
                break serde_json::from_value::<ObjectId>(ready["object_id"].clone()).unwrap();
            }
            assert!(std::time::Instant::now() < deadline, "{ready}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        download_jobs(server_id.clone(), DownloadCommand::Forget { id: job_id })
            .await
            .unwrap();
        let reader: pq::Identity = identity.to_string().expose_secret().parse().unwrap();
        let page = read_catalog(&server_id, None, move || Ok(Some(reader)))
            .await
            .unwrap();
        assert_eq!(page.files.len(), 1);
        assert_eq!(page.files[0].id, object_id);
        assert_eq!(page.files[0].name.as_deref(), Some("fixture.txt"));

        let local = fixture.join("received.txt");
        receive_file(
            &server_id,
            object_id,
            page.files[0].expected,
            identity,
            local.clone(),
        )
        .await
        .unwrap();
        assert_eq!(fs::read(local).unwrap(), data);
        file_command(&server_id, move |client| {
            client.remove(object_id).map_err(transfer_error)
        })
        .await
        .unwrap();
        assert!(drive_page(server_id).await.unwrap().files.is_empty());
    }
}
