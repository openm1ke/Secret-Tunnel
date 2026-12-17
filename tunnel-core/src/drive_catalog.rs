use crate::drive::api::{DriveError, ErrorCode};
use secret_tunnel_files::crypto::{self, pq};
use secret_tunnel_files::{self, Client, Error, Failure, ObjectId, ObjectSpec};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
#[path = "drive_layout.rs"]
pub mod layout;
use layout::Edit;
const KEY_MISSING: &str = "Сначала создайте или восстановите ключ файлов.";
#[derive(Serialize, Deserialize)]
pub struct KeyInfo {
    pub fingerprint: String,
    pub server_only: bool,
    pub ssh: bool,
}

pub fn transfer_error(error: Error) -> String {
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
pub struct DriveCatalog {
    pub key_info: Option<KeyInfo>,
    pub pending_label: Option<(ObjectId, String)>,
    pub files: Vec<DriveEntry>,
    pub folders: std::collections::BTreeMap<ObjectId, layout::Folder>,
    pub versions: std::collections::BTreeMap<ObjectId, Vec<ObjectId>>,
    pub trash: std::collections::BTreeMap<ObjectId, u64>,
    pub can_recycle: bool,
    pub revision: Option<ObjectSpec>,
    pub folder_error: Option<&'static str>,
    pub reserved_bytes: u64,
    pub limit_bytes: u64,
    pub capacity: Option<secret_tunnel_files::Capacity>,
    pub can_upload: bool,
}

#[derive(Serialize, Deserialize)]
pub struct DriveEntry {
    #[serde(skip)]
    pub authenticated: Option<crypto::DriveMetadata>,
    pub id: ObjectId,
    pub bytes: u64,
    pub original_bytes: Option<u64>,
    pub signature: Option<String>,
    pub uploaded_at: Option<u64>,
    pub folder: Option<ObjectId>,
    pub name: Option<String>,
    pub expected: Option<ObjectSpec>,
    pub metadata_unreadable: bool,
}

pub fn read_entries<R: Read, W: Write>(
    client: &mut Client<R, W>,
    drive: bool,
    key: Option<&pq::Identity>,
) -> Result<Vec<DriveEntry>, String> {
    read_entries_typed(client, drive, key).map_err(|error| error.message)
}
pub fn read_entries_typed<R: Read, W: Write>(
    client: &mut Client<R, W>,
    drive: bool,
    key: Option<&pq::Identity>,
) -> Result<Vec<DriveEntry>, DriveError> {
    let mut files = Vec::new();
    let mut after = None;
    loop {
        let (page, metadata) = if drive {
            let result = client.drive_page(after).map_err(DriveError::file)?;
            (result.catalog, result.metadata)
        } else {
            (client.list(after).map_err(DriveError::file)?, Vec::new())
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

pub fn catalog_on<R: Read, W: Write>(
    client: &mut Client<R, W>,
    edit: Option<Edit>,
    read_key: impl FnOnce() -> Result<Option<pq::Identity>, String>,
) -> Result<DriveCatalog, String> {
    catalog_on_typed(client, edit, || read_key().map_err(DriveError::operation))
        .map_err(|error| error.message)
}
pub fn catalog_on_typed<R: Read, W: Write>(
    client: &mut Client<R, W>,
    edit: Option<Edit>,
    read_key: impl FnOnce() -> Result<Option<pq::Identity>, DriveError>,
) -> Result<DriveCatalog, DriveError> {
    let info = client.info().map_err(|error| {
        let timeout = matches!(&error,Error::Io(e) if e.kind()==io::ErrorKind::TimedOut);
        let mut failure = DriveError::file(error);
        if !timeout {
            failure.message = "FILES_SETUP_REQUIRED".into();
        }
        failure
    })?;
    if !info.catalog {
        return Err(ErrorCode::SetupRequired.into());
    }
    let encrypted = if info.folders {
        client.layout().map_err(DriveError::file)?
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
        read_entries_typed(client, info.drive, key.as_ref())?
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
            return Err(DriveError {
                code: ErrorCode::Conflict,
                message: layout::STALE.into(),
            });
        }
        let trash = matches!(&edit.change, layout::Change::Trash { .. });
        tree = tree.changed(edit.change, &files)?;
        let updated = tree.seal(key.as_ref().ok_or(KEY_MISSING)?)?;
        client
            .save_layout(revision, &updated)
            .map_err(|error| match error {
                Error::Rejected(Failure::Conflict) => DriveError {
                    code: ErrorCode::Conflict,
                    message: layout::STALE.into(),
                },
                Error::Rejected(Failure::QuotaExceeded) if trash => DriveError {
                    code: ErrorCode::QuotaExceeded,
                    message: "DRIVE_TRASH_FULL".into(),
                },
                other => DriveError::file(other),
            })?;
        info = client.info().map_err(DriveError::file)?;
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

pub fn safe_name(value: &str, id: ObjectId) -> String {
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
