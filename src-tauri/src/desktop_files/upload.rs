use super::{
    catalog_on, credentials, file_command_on, layout, safe_name, ssh_drive, transfer_error, Target,
};
use secret_tunnel_files::{
    crypto::{self, pq, DriveMetadata},
    Error, ObjectId, ObjectSpec,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

const BUSY: &str = "Для этого сервера уже есть отправка.";
const LOCAL_ERROR: &str = "Проверьте свободное место и права на папку отправки.";
const INVALID_STATE: &str = "Данные отправки изменились. Обновите Drive.";
const KEY_ERROR: &str = "Ключ этого устройства не подходит для файла.";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VersionTarget {
    id: ObjectId,
    revision: ObjectSpec,
}

#[derive(Deserialize, Serialize)]
struct Pending {
    id: ObjectId,
    spec: ObjectSpec,
    metadata: Vec<u8>,
    #[serde(default)]
    version: Option<Vec<u8>>,
}

impl Pending {
    fn load(root: &Path) -> Result<Option<Self>, String> {
        let dir = root.join("pending");
        if !dir.try_exists().map_err(|_| LOCAL_ERROR)? {
            return Ok(None);
        }
        let file = File::open(dir.join("record.json")).map_err(|_| LOCAL_ERROR)?;
        serde_json::from_reader(file.take(40 * 1024))
            .map(Some)
            .map_err(|_| INVALID_STATE.into())
    }

    fn name(&self, identity: &pq::Identity) -> Result<String, String> {
        let value =
            DriveMetadata::open(self.id, &self.metadata, identity).map_err(|_| KEY_ERROR)?;
        if value.spec != self.spec {
            return Err(INVALID_STATE.into());
        }
        Ok(safe_name(&value.name, self.id))
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Encrypting,
    Sending,
    Pausing,
    Paused,
    Cancelling,
}

#[derive(Clone, Serialize)]
pub(crate) struct Progress {
    id: ObjectId,
    name: Option<String>,
    stage: Stage,
    bytes: u64,
    offset: u64,
}

static ACTIVE: LazyLock<Mutex<HashMap<PathBuf, Progress>>> = LazyLock::new(Default::default);

fn spool(server_id: &str, target: &Target) -> Result<PathBuf, String> {
    let (server, route) = target;
    let endpoint = serde_json::to_vec(&(
        server_id,
        &server.host,
        server.port,
        &server.user,
        &route.host_key_sha256,
    ))
    .map_err(|_| INVALID_STATE)?;
    let folder = format!("{:x}", Sha256::digest(endpoint));
    #[cfg(windows)]
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(LOCAL_ERROR)?)
        .join(crate::config_app_name("secret-tunnel"));
    #[cfg(not(windows))]
    let base = crate::app_config_dir("secret-tunnel")?;
    Ok(base.join("drive-uploads-v1").join(folder))
}

pub(super) fn sync_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| LOCAL_ERROR)?;
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

// The OS lock survives webview navigation and is released on process exit.
// Only the encrypted snapshot and its resume record outlive the process.
struct Upload {
    root: PathBuf,
    _lock: File,
}

impl Drop for Upload {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            active.remove(&self.root);
        }
    }
}

impl Upload {
    fn claim(root: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&root).map_err(|_| LOCAL_ERROR)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("upload.lock"))
            .map_err(|_| LOCAL_ERROR)?;
        lock.try_lock().map_err(|_| BUSY)?;
        // An interrupted preparation has never contacted the server. A finished
        // directory is only renamed after a confirmed commit or abort.
        for name in ["preparing", "finished"] {
            let path = root.join(name);
            if path.try_exists().map_err(|_| LOCAL_ERROR)? {
                fs::remove_dir_all(path).map_err(|_| LOCAL_ERROR)?;
            }
        }
        Ok(Self { root, _lock: lock })
    }

    fn prepare(
        &self,
        path: &Path,
        identity: &pq::Identity,
        folder: Option<ObjectId>,
        version: Option<VersionTarget>,
    ) -> Result<Pending, String> {
        if self
            .root
            .join("pending")
            .try_exists()
            .map_err(|_| LOCAL_ERROR)?
        {
            return Err(BUSY.into());
        }
        let id = ObjectId::new_v4();
        let name = safe_name(path.file_name().and_then(|n| n.to_str()).unwrap_or(""), id);
        let source = File::open(path).map_err(|_| "Не удалось открыть выбранный файл.")?;
        let info = source.metadata().map_err(|_| LOCAL_ERROR)?;
        if !info.is_file() {
            return Err("Выберите обычный файл.".into());
        }
        ACTIVE.lock().map_err(|_| BUSY)?.insert(
            self.root.clone(),
            Progress {
                id,
                name: Some(name.clone()),
                stage: Stage::Encrypting,
                bytes: info.len(),
                offset: 0,
            },
        );
        let temp = tempfile::Builder::new()
            .prefix("preparing")
            .rand_bytes(0)
            .tempdir_in(&self.root)
            .map_err(|_| LOCAL_ERROR)?;
        let recipient = identity.to_public();
        let mut reader = source.take(info.len().saturating_add(1));
        let spec = crypto::encrypt(&mut reader, &recipient, &temp.path().join("object.age"))
            .map_err(|_| LOCAL_ERROR)?;
        let details = DriveMetadata::from_file(id, spec, name, reader.get_mut(), folder)
            .map_err(transfer_error)?;
        let final_info = reader.get_ref().metadata().map_err(|_| LOCAL_ERROR)?;
        if reader.limit() != 1
            || info.modified().ok() != final_info.modified().ok()
            || info.len() != final_info.len()
        {
            return Err("Файл изменился во время шифрования. Выберите его заново.".into());
        }
        let metadata = details.seal(&recipient).map_err(transfer_error)?;
        let version = version
            .map(|target| {
                let bytes = serde_json::to_vec(&target).map_err(|_| INVALID_STATE.to_string())?;
                crypto::seal_layout(&bytes, &recipient).map_err(transfer_error)
            })
            .transpose()?;
        let pending = Pending {
            id,
            spec,
            metadata,
            version,
        };
        let mut record = File::create(temp.path().join("record.json")).map_err(|_| LOCAL_ERROR)?;
        serde_json::to_writer(&mut record, &pending).map_err(|_| LOCAL_ERROR)?;
        record.sync_all().map_err(|_| LOCAL_ERROR)?;
        drop(record);
        drop(reader);
        sync_dir(temp.path())?;
        fs::rename(temp.path(), self.root.join("pending")).map_err(|_| LOCAL_ERROR)?;
        sync_dir(&self.root)?;
        Ok(pending)
    }

    fn finish(&self) -> Result<(), String> {
        let finished = self.root.join("finished");
        fs::rename(self.root.join("pending"), &finished).map_err(|_| LOCAL_ERROR)?;
        sync_dir(&self.root)?;
        fs::remove_dir_all(finished).map_err(|_| LOCAL_ERROR.into())
    }

    fn verify_resume(&self, pending: &Pending, identity: &pq::Identity) -> Result<String, String> {
        let name = pending.name(identity)?;
        let file = File::open(self.root.join("pending/object.age")).map_err(|_| LOCAL_ERROR)?;
        if secret_tunnel_files::inspect(file).map_err(|_| LOCAL_ERROR)? != pending.spec {
            return Err("Контрольная сумма файла не совпала.".into());
        }
        Ok(name)
    }

    fn progress(&self, offset: u64) -> io::Result<()> {
        let mut active = ACTIVE.lock().map_err(|_| io::Error::other(BUSY))?;
        let state = active
            .get_mut(&self.root)
            .ok_or_else(|| io::Error::other(INVALID_STATE))?;
        state.offset = offset;
        if state.stage == Stage::Pausing {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }

    async fn transfer(
        self,
        target: Target,
        pending: Pending,
        name: Option<String>,
        identity: Option<pq::Identity>,
    ) -> Result<Outcome, String> {
        let Pending {
            id,
            spec,
            metadata,
            version,
        } = pending;
        let cancel = identity.is_none();
        let replacement = match (version, identity) {
            (Some(encrypted), Some(owner)) => {
                let bytes = crypto::open_layout(&encrypted, &owner).map_err(|_| KEY_ERROR)?;
                let version: VersionTarget =
                    serde_json::from_slice(&bytes).map_err(|_| INVALID_STATE)?;
                Some((version, owner))
            }
            _ => None,
        };
        ACTIVE.lock().map_err(|_| BUSY)?.insert(
            self.root.clone(),
            Progress {
                id,
                name,
                stage: if cancel {
                    Stage::Cancelling
                } else {
                    Stage::Sending
                },
                bytes: spec.bytes,
                offset: 0,
            },
        );
        file_command_on(target, move |client| {
            let info = client.info().map_err(transfer_error)?;
            if !info.drive {
                return Err("Обновите агент для отправки файлов в Drive.".into());
            }
            if replacement.is_some() && !info.recycle {
                return Err("Обновите агент для работы с корзиной и версиями.".into());
            }
            let outcome = if cancel {
                if client.abort(id, spec).map_err(transfer_error)?.is_some() {
                    Outcome::Sent
                } else {
                    Outcome::Cancelled
                }
            } else {
                let input =
                    File::open(self.root.join("pending/object.age")).map_err(|_| LOCAL_ERROR)?;
                match client.upload_with_progress(id, spec, input, &metadata, |offset| {
                    self.progress(offset)
                }) {
                    Ok(()) => {
                        if let Some((version, owner)) = replacement {
                            let edit = layout::Edit {
                                revision: version.revision,
                                change: layout::Change::NewVersion {
                                    id: version.id,
                                    source: id,
                                },
                            };
                            // The blob is committed. Never retry against a newer
                            // head or delete it on a lost index acknowledgement.
                            match catalog_on(client, Some(edit), || Ok(Some(owner))) {
                                Ok(_) => Outcome::Version,
                                Err(_) => Outcome::Unconfirmed,
                            }
                        } else {
                            Outcome::Sent
                        }
                    }
                    Err(Error::Io(error)) if error.kind() == io::ErrorKind::Interrupted => {
                        return Ok(Outcome::Paused)
                    }
                    Err(error) => return Err(transfer_error(error)),
                }
            };
            self.finish()?;
            Ok(outcome)
        })
        .await
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Pick {
        title: String,
        folder: Option<ObjectId>,
        version: Option<VersionTarget>,
    },
    Resume {
        id: ObjectId,
    },
    Cancel {
        id: ObjectId,
    },
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Sent,
    Version,
    Unconfirmed,
    Paused,
    Cancelled,
}

#[tauri::command]
pub(crate) async fn drive_upload(
    app: AppHandle,
    server_id: String,
    action: Action,
) -> Result<Option<Outcome>, String> {
    let target = credentials(&server_id)?;
    if super::batch::present(&target)? { return Err("Сначала завершите очередь загрузки.".into()); }
    let root = spool(&server_id, &target)?;
    let access = ssh_drive::access(&target).await?;
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        let upload = Upload::claim(root)?;
        match action {
            Action::Pick {
                title,
                folder,
                version,
            } => {
                let identity = access.key()?;
                let Some(path) = app.dialog().file().set_title(title).blocking_pick_file() else {
                    return Ok::<_, String>(None);
                };
                let pending = upload.prepare(
                    &path.into_path().map_err(|_| LOCAL_ERROR)?,
                    &identity,
                    folder,
                    version,
                )?;
                let name = pending.name(&identity)?;
                Ok(Some((upload, pending, Some(name), Some(identity))))
            }
            Action::Resume { id } | Action::Cancel { id } => {
                let pending = Pending::load(&upload.root)?
                    .filter(|file| file.id == id)
                    .ok_or(INVALID_STATE)?;
                let cancel = matches!(action, Action::Cancel { .. });
                let (name, identity) = if cancel {
                    (None, None)
                } else {
                    let owner = access.key()?;
                    (Some(upload.verify_resume(&pending, &owner)?), Some(owner))
                };
                Ok(Some((upload, pending, name, identity)))
            }
        }
    })
    .await
    .map_err(|error| error.to_string())??;
    let Some((upload, pending, name, identity)) = prepared else {
        return Ok(None);
    };
    upload
        .transfer(target, pending, name, identity)
        .await
        .map(Some)
}

// Read the pending name with the same identity as the catalog. Polling progress
// must never start another SSH connection or persist a plaintext filename.
pub(super) fn pending_label(
    server_id: &str,
    target: &Target,
    identity: &pq::Identity,
) -> Option<(ObjectId, String)> {
    let root = spool(server_id, target).ok()?;
    let pending = Pending::load(&root).ok()??;
    Some((pending.id, pending.name(identity).ok()?))
}

#[tauri::command]
pub(crate) async fn drive_upload_state(server_id: String) -> Result<Option<Progress>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let target = credentials(&server_id)?;
        let root = spool(&server_id, &target)?;
        if let Some(state) = ACTIVE.lock().map_err(|_| BUSY)?.get(&root).cloned() {
            return Ok(Some(state));
        }
        let Some(pending) = Pending::load(&root)? else {
            return Ok(None);
        };
        Ok(Some(Progress {
            id: pending.id,
            name: None,
            stage: Stage::Paused,
            bytes: pending.spec.bytes,
            offset: 0,
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn drive_pause(server_id: String, id: ObjectId) -> Result<(), String> {
    let root = spool(&server_id, &credentials(&server_id)?)?;
    let mut active = ACTIVE.lock().map_err(|_| BUSY)?;
    if let Some(state) = active.get_mut(&root) {
        if state.id == id && state.stage == Stage::Sending {
            state.stage = Stage::Pausing;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_files::{
        file_command, read_catalog, receive_file, remove_entry, tests::configure_fixture,
    };
    use secret_tunnel_files::MAX_CHUNK;

    #[test]
    fn pending_upload_survives_restart_and_rejects_replacement() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("uploads");
        let source = fixture.path().join("private-name.txt");
        let owner = pq::Identity::generate();
        fs::write(&source, b"private text").unwrap();
        let upload = Upload::claim(root.clone()).unwrap();
        let destination = ObjectId::new_v4();
        let pending = upload
            .prepare(&source, &owner, Some(destination), None)
            .unwrap();
        assert!(Upload::claim(root.clone()).is_err());
        drop(upload);
        fs::remove_file(source).unwrap();
        let upload = Upload::claim(root.clone()).unwrap();
        let recovered = Pending::load(&root).unwrap().unwrap();
        assert_eq!(pending.id, recovered.id);
        let record = fs::read_to_string(root.join("pending/record.json")).unwrap();
        assert!(!record.contains("private-name.txt"));
        assert!(!record.contains(&destination.to_string()));
        assert_eq!(
            DriveMetadata::open(pending.id, &recovered.metadata, &owner)
                .unwrap()
                .folder,
            Some(destination)
        );
        assert_eq!(
            upload.verify_resume(&recovered, &owner).unwrap(),
            "private-name.txt"
        );
        assert!(upload
            .verify_resume(&recovered, &pq::Identity::generate())
            .is_err());
        fs::write(root.join("pending/object.age"), b"broken").unwrap();
        assert!(upload.verify_resume(&recovered, &owner).is_err());
        upload.finish().unwrap();
        assert!(Pending::load(&root).unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "requires an isolated SSH file-agent fixture with an empty store"]
    async fn desktop_upload_resume_over_embedded_ssh() {
        let (fixture, server_id) = configure_fixture();
        let target = credentials(&server_id).unwrap();
        let root = fixture.join("upload-test");
        let owner = pq::Identity::generate();
        let source = fixture.join("Данные.bin");
        let data = vec![0x51; MAX_CHUNK as usize * 3 + 41];
        fs::write(&source, &data).unwrap();
        let upload = Upload::claim(root.clone()).unwrap();
        let staged = upload.prepare(&source, &owner, None, None).unwrap();
        let id = staged.id;
        let spec = staged.spec;
        let input = File::open(root.join("pending/object.age")).unwrap();
        let first = file_command(&server_id, move |client| {
            assert!(client.info().unwrap().drive);
            assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
            let result = client.upload_with_progress(id, spec, input, &staged.metadata, |offset| {
                if offset == 0 {
                    Ok(())
                } else {
                    Err(io::ErrorKind::Interrupted.into())
                }
            });
            assert!(matches!(result, Err(Error::Io(e)) if e.kind() == io::ErrorKind::Interrupted));
            assert!(client.drive_page(None).unwrap().catalog.files.is_empty());
            Ok(client.status(id).unwrap().offset)
        })
        .await
        .unwrap();
        assert_eq!(first, u64::from(MAX_CHUNK));
        drop(upload);
        fs::remove_file(&source).unwrap();
        let upload = Upload::claim(root.clone()).unwrap();
        let pending = Pending::load(&root).unwrap().unwrap();
        let name = upload.verify_resume(&pending, &owner).unwrap();
        use crypto::secrecy::ExposeSecret;
        let copy_key = || {
            owner
                .to_string()
                .expose_secret()
                .parse::<pq::Identity>()
                .unwrap()
        };
        let result = upload
            .transfer(target, pending, Some(name), Some(copy_key()))
            .await
            .unwrap();
        assert_eq!(result, Outcome::Sent);
        assert!(!root.join("pending").exists());
        let restored: pq::Identity = owner.to_string().expose_secret().parse().unwrap();
        let page = read_catalog(&server_id, None, move || Ok(Some(restored)))
            .await
            .unwrap();
        assert_eq!(page.files.len(), 1);
        let entry = &page.files[0];
        assert_eq!(entry.name.as_deref(), Some("Данные.bin"));
        assert_eq!(entry.original_bytes, Some(data.len() as u64));
        assert!(entry.uploaded_at.is_some());
        assert_eq!(entry.expected, Some(spec));
        assert_eq!(entry.id, id);
        use crate::desktop_files::layout::{Change, Edit, STALE};
        let identity = || {
            let copy: pq::Identity = owner.to_string().expose_secret().parse().unwrap();
            move || Ok(Some(copy))
        };
        let revision = page.revision.unwrap();
        let new_folder = || Edit {
            revision,
            change: Change::Create {
                parent: None,
                name: "Папка".into(),
            },
        };
        let created = read_catalog(&server_id, Some(new_folder()), identity())
            .await
            .unwrap();
        let folder = *created.folders.keys().next().unwrap();
        let stale = read_catalog(&server_id, Some(new_folder()), identity()).await;
        assert!(matches!(stale, Err(error) if error == STALE));
        let moving = Edit {
            revision: created.revision.unwrap(),
            change: Change::MoveFiles {
                ids: vec![id],
                parent: Some(folder),
            },
        };
        let moved = read_catalog(&server_id, Some(moving), identity())
            .await
            .unwrap();
        let rename = Edit {
            revision: moved.revision.unwrap(),
            change: Change::RenameFile {
                id,
                name: "Архив.bin".into(),
            },
        };
        read_catalog(&server_id, Some(rename), identity())
            .await
            .unwrap();
        let reopened = read_catalog(&server_id, None, identity()).await.unwrap();
        assert_eq!(reopened.files[0].folder, Some(folder));
        assert_eq!(reopened.files[0].name.as_deref(), Some("Архив.bin"));
        assert_eq!(reopened.files[0].uploaded_at, entry.uploaded_at);
        assert_eq!(reopened.files[0].expected, Some(spec));
        let remove = || Edit {
            revision: reopened.revision.unwrap(),
            change: Change::RemoveFolder { id: folder },
        };
        assert!(read_catalog(&server_id, Some(remove()), identity())
            .await
            .is_err());
        let destination = fixture.join("received-drive.bin");
        let reader: pq::Identity = owner.to_string().expose_secret().parse().unwrap();
        receive_file(&server_id, id, entry.expected, reader, destination.clone())
            .await
            .unwrap();
        assert_eq!(fs::read(destination).unwrap(), data);
        let read_key = || {
            let copy: pq::Identity = owner.to_string().expose_secret().parse().unwrap();
            move || Ok(copy)
        };
        assert!(remove_entry(
            &server_id,
            id,
            reopened.revision.unwrap(),
            false,
            read_key()
        )
        .await
        .is_err());
        assert!(
            remove_entry(&server_id, id, reopened.revision.unwrap(), true, read_key())
                .await
                .is_err()
        );
        let next = b"%PDF-1.6 revision two";
        fs::write(&source, next).unwrap();
        let uploader = Upload::claim(root.clone()).unwrap();
        let new_upload = uploader
            .prepare(
                &source,
                &owner,
                Some(folder),
                Some(VersionTarget {
                    id,
                    revision: reopened.revision.unwrap(),
                }),
            )
            .unwrap();
        let newer = new_upload.id;
        drop(uploader);
        let record = fs::read_to_string(root.join("pending/record.json")).unwrap();
        assert!(!record.contains(&id.to_string()));
        fs::remove_file(&source).unwrap();
        let upload = Upload::claim(root.clone()).unwrap();
        let pending = Pending::load(&root).unwrap().unwrap();
        let name = upload.verify_resume(&pending, &owner).unwrap();
        assert_eq!(
            upload
                .transfer(
                    credentials(&server_id).unwrap(),
                    pending,
                    Some(name),
                    Some(copy_key())
                )
                .await
                .unwrap(),
            Outcome::Version
        );
        let updated = read_catalog(&server_id, None, identity()).await.unwrap();
        assert_eq!(updated.versions[&newer], vec![id]);
        let head = updated.files.iter().find(|file| file.id == newer).unwrap();
        assert_eq!(head.name.as_deref(), Some("Архив.bin"));
        assert_eq!(head.signature.as_deref(), Some("pdf"));
        assert_eq!(head.folder, Some(folder));
        let edit = |revision, change| {
            read_catalog(&server_id, Some(Edit { revision, change }), identity())
        };
        let restored = edit(
            updated.revision.unwrap(),
            Change::RestoreVersion {
                id: newer,
                version: id,
            },
        )
        .await
        .unwrap();
        assert_eq!(restored.versions[&id], vec![newer]);
        let old = restored.files.iter().find(|file| file.id == id).unwrap();
        assert_eq!(old.expected, Some(spec));
        assert_eq!(old.name.as_deref(), Some("Архив.bin"));
        let archived = fixture.join("archived.pdf");
        receive_file(
            &server_id,
            newer,
            head.expected,
            copy_key(),
            archived.clone(),
        )
        .await
        .unwrap();
        assert_eq!(fs::read(archived).unwrap(), next);
        let trash = edit(restored.revision.unwrap(), Change::Trash { ids: vec![id] })
            .await
            .unwrap();
        let trash_page = read_catalog(&server_id, None, identity()).await.unwrap();
        assert!(trash_page.trash.contains_key(&id));
        assert_eq!(trash_page.versions[&id], vec![newer]);
        let recovered = edit(trash.revision.unwrap(), Change::Restore { ids: vec![id] })
            .await
            .unwrap();
        let stale = remove_entry(&server_id, id, trash.revision.unwrap(), false, read_key()).await;
        assert!(matches!(stale, Err(error) if error == STALE));
        assert_eq!(recovered.files.len(), 2);
        let trash = edit(recovered.revision.unwrap(), Change::Trash { ids: vec![id] })
            .await
            .unwrap();
        remove_entry(&server_id, id, trash.revision.unwrap(), false, read_key())
            .await
            .unwrap();
        let empty = read_catalog(&server_id, None, identity()).await.unwrap();
        assert!(empty.files.is_empty());
        // age can vary its header length. Check the actual bytes and the
        // decrypted index instead of comparing two encryptions by size.
        let layout = file_command(&server_id, |client| Ok(client.layout().unwrap()))
            .await
            .unwrap();
        assert_eq!(empty.reserved_bytes, layout.len() as u64);
        let tree: serde_json::Value =
            serde_json::from_slice(&crypto::open_layout(&layout, &owner).unwrap()).unwrap();
        assert_eq!(tree["files"], serde_json::json!({}));
        assert_eq!(tree["folders"].as_object().unwrap().len(), 1);
        let cleared = read_catalog(
            &server_id,
            Some(Edit {
                revision: empty.revision.unwrap(),
                change: Change::RemoveFolder { id: folder },
            }),
            identity(),
        )
        .await
        .unwrap();
        assert_eq!(cleared.reserved_bytes, 0);
        assert!(cleared.folders.is_empty());
        // Fill the quota by reserving an unfinished transfer, without writing
        // a huge file. An unsuccessful trash request must preserve the blob.
        // The free space on the fixture can fluctuate between info and begin.
        // Use the fixed cap for this exact-boundary assertion, then restore it.
        let switch = cleared.capacity.filter(|cap| cap.adaptive);
        if let Some(cap) = switch {
            super::super::setup::files_capacity(
                server_id.clone(),
                false,
                cap.fixed_bytes,
                cap.max_objects,
            )
            .await
            .unwrap();
        }
        let single = ObjectId::new_v4();
        let reserved = ObjectId::new_v4();
        let content = b"encrypted fixture blob";
        let quota_spec = file_command(&server_id, move |client| {
            let spec = secret_tunnel_files::inspect(content.as_slice()).unwrap();
            client
                .upload(single, spec, io::Cursor::new(content))
                .unwrap();
            let quota_spec = ObjectSpec {
                bytes: client.info().unwrap().limits.bytes - spec.bytes,
                sha256: [0; 32],
            };
            client.begin(reserved, quota_spec).unwrap();
            Ok(quota_spec)
        })
        .await
        .unwrap();
        let revision = cleared.revision.unwrap();
        let failure = edit(revision, Change::Trash { ids: vec![single] }).await;
        assert!(matches!(failure, Err(error) if error == "DRIVE_TRASH_FULL"));
        let full = read_catalog(&server_id, None, identity()).await.unwrap();
        assert!(full.trash.is_empty());
        assert_eq!(full.files[0].id, single);
        assert_eq!(full.revision, Some(revision));
        assert!(
            remove_entry(&server_id, single, revision, false, read_key())
                .await
                .is_err()
        );
        remove_entry(&server_id, single, revision, true, read_key())
            .await
            .unwrap();
        file_command(&server_id, move |client| {
            assert!(client.abort(reserved, quota_spec).unwrap().is_none());
            assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
            Ok(())
        })
        .await
        .unwrap();
        if let Some(cap) = switch {
            super::super::setup::files_capacity(
                server_id.clone(),
                true,
                cap.fixed_bytes,
                cap.max_objects,
            )
            .await
            .unwrap();
        }
        println!(
            "Drive: {} bytes, resume offset {first}, encrypted name and body verified, reserved=0",
            data.len()
        );
    }
}
