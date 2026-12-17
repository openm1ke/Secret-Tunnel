//! Encrypted, durable upload plan shared by desktop, Android and iOS.
//! A completed entry is checkpointed before the next file is opened.
use super::*;
use std::collections::BTreeMap;
const MAX_ENTRIES: usize = 8192;
#[derive(serde::Serialize, Deserialize)]
pub(super) struct Batch {
    version: u8,
    entries: Vec<Item>,
    next: usize,
    parent: Option<ObjectId>,
    folders: BTreeMap<String, ObjectId>,
    total_bytes: u64,
    completed_bytes: u64,
}
#[derive(serde::Serialize, Deserialize)]
struct Item {
    source: PathBuf,
    relative: String,
    directory: bool,
    bytes: u64,
    #[serde(default)]
    id: Option<ObjectId>,
}
impl Batch {
    pub(super) fn load(dir: &Path, owner: &pq::Identity) -> DriveResult<Option<Self>> {
        let path = dir.join("batch.age");
        let file = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = vec![];
        file.take(8 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(api::DriveError::from)?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err(api::ErrorCode::Integrity.into());
        }
        let plain = zeroize::Zeroizing::new(
            crypto::open_layout(&bytes, owner).map_err(api::DriveError::file)?,
        );
        let value: Self = serde_json::from_slice(&plain).map_err(api::DriveError::from)?;
        if value.version != 1
            || value.entries.len() > MAX_ENTRIES
            || value.next > value.entries.len()
        {
            return Err(api::ErrorCode::Integrity.into());
        }
        Ok(Some(value))
    }
    fn save(&self, dir: &Path, owner: &pq::Identity) -> DriveResult<()> {
        let plain =
            zeroize::Zeroizing::new(serde_json::to_vec(self).map_err(api::DriveError::from)?);
        let sealed =
            crypto::seal_layout(&plain, &owner.to_public()).map_err(api::DriveError::file)?;
        let mut f = tempfile::NamedTempFile::new_in(dir).map_err(api::DriveError::from)?;
        f.write_all(&sealed).map_err(api::DriveError::from)?;
        f.as_file().sync_all().map_err(api::DriveError::from)?;
        f.persist(dir.join("batch.age"))
            .map_err(api::DriveError::from)?;
        #[cfg(unix)]
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(api::DriveError::from)?;
        Ok(())
    }
    pub(super) fn status(&self) -> api::UploadQueue {
        api::UploadQueue {
            entries: self
                .entries
                .iter()
                .enumerate()
                .map(|(i, f)| api::UploadItem {
                    name: f.relative.clone(),
                    directory: f.directory,
                    bytes: f.bytes,
                    state: if i < self.next {
                        api::UploadState::Done
                    } else {
                        api::UploadState::Queued
                    },
                })
                .collect(),
            completed: self.next,
            count: self.entries.len(),
            total_bytes: self.total_bytes,
            completed_bytes: self.completed_bytes,
        }
    }
    fn append(&mut self, path: &Path, relative: String, depth: usize) -> DriveResult<()> {
        if self.entries.len() >= MAX_ENTRIES || depth > 32 {
            return Err(api::DriveError::new(
                api::ErrorCode::InvalidRequest,
                "Слишком много файлов или вложенных папок. Разделите загрузку.",
            ));
        }
        let metadata = fs::symlink_metadata(path).map_err(api::DriveError::from)?;
        if metadata.file_type().is_symlink() || (!metadata.is_file() && !metadata.is_dir()) {
            return Err(api::DriveError::new(
                api::ErrorCode::InvalidRequest,
                "Символические ссылки и специальные файлы не загружаются.",
            ));
        }
        let directory = metadata.is_dir();
        let bytes = if directory { 0 } else { metadata.len() };
        self.total_bytes = self
            .total_bytes
            .checked_add(bytes)
            .ok_or(api::ErrorCode::Integrity)?;
        self.entries.push(Item {
            source: path.to_owned(),
            relative: relative.clone(),
            directory,
            bytes,
            id: None,
        });
        if directory {
            let mut children = fs::read_dir(path)
                .map_err(api::DriveError::from)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(api::DriveError::from)?;
            children.sort_by_key(|e| e.file_name());
            for child in children {
                let name = child.file_name().into_string().map_err(|_| {
                    api::DriveError::new(
                        api::ErrorCode::InvalidRequest,
                        "Имя файла не поддерживается.",
                    )
                })?;
                let clean = catalog::safe_name(&name, ObjectId::nil());
                if clean != name {
                    return Err(api::DriveError::new(
                        api::ErrorCode::InvalidRequest,
                        "Имя файла содержит недопустимые знаки.",
                    ));
                }
                self.append(&child.path(), format!("{relative}/{name}"), depth + 1)?;
            }
        }
        Ok(())
    }
}
pub(super) async fn enqueue(
    target: Target,
    job: Arc<Job>,
    dir: PathBuf,
    owner: pq::Identity,
    sources: Vec<PathBuf>,
    parent: Option<ObjectId>,
) -> DriveResult<api::UploadQueue> {
    if sources.is_empty() || sources.len() > MAX_ENTRIES {
        return Err(api::DriveError::new(
            api::ErrorCode::InvalidRequest,
            "Выберите файлы или папку.",
        ));
    }
    if dir.join("pending.json").exists() {
        return Err(api::DriveError::new(
            api::ErrorCode::QueueConflict,
            "Сначала продолжите или отмените прежнюю отправку.",
        ));
    }
    let mut batch = Batch::load(&dir, &owner)?.unwrap_or(Batch {
        version: 1,
        entries: vec![],
        next: 0,
        parent,
        folders: BTreeMap::new(),
        total_bytes: 0,
        completed_bytes: 0,
    });
    if batch.parent != parent {
        return Err(api::DriveError::new(
            api::ErrorCode::QueueConflict,
            "Завершите очередь перед загрузкой в другую папку.",
        ));
    }
    for path in sources {
        if !path.is_absolute() {
            return Err(api::ErrorCode::Integrity.into());
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(api::ErrorCode::Integrity)?
            .to_owned();
        if catalog::safe_name(&name, ObjectId::nil()) != name {
            return Err(api::DriveError::new(
                api::ErrorCode::InvalidRequest,
                "Имя файла содержит недопустимые знаки.",
            ));
        }
        batch.append(&path, name, 0)?;
    }
    let remaining = batch.total_bytes.saturating_sub(batch.completed_bytes);
    connected(target, job, move |client| {
        let p = page(client, Some(&owner))?;
        if p.folder_error.is_some() || parent.is_some_and(|id| !p.folders.contains_key(&id)) {
            return Err(api::DriveError::new(
                api::ErrorCode::Conflict,
                layout::STALE,
            ));
        }
        // Account for per-file headers and encrypted names before starting.
        let needed = remaining
            .saturating_add((batch.entries.len().saturating_sub(batch.next) as u64) * 8192);
        let available = p
            .capacity
            .map(|c| c.available_bytes)
            .unwrap_or(p.limit_bytes.saturating_sub(p.reserved_bytes));
        if needed > available {
            return Err(api::DriveError::new(
                api::ErrorCode::QuotaExceeded,
                "На сервере недостаточно квоты для загрузки.",
            ));
        }
        batch.save(&dir, &owner)?;
        Ok(batch.status())
    })
    .await
}
pub(super) async fn run(
    target: Target,
    job: Arc<Job>,
    dir: PathBuf,
    owner: pq::Identity,
) -> DriveResult<api::UploadQueue> {
    let mut batch = Batch::load(&dir, &owner)?.ok_or("Очередь загрузки пуста.")?;
    while batch.next < batch.entries.len() {
        stopped(&job).map_err(|_| api::DriveError::from(api::ErrorCode::Cancelled))?;
        let i = batch.next;
        let item = &batch.entries[i];
        job.queue(api::QueueProgress {
            completed: i,
            count: batch.entries.len(),
            name: item.relative.clone(),
            completed_bytes: batch.completed_bytes,
            total_bytes: batch.total_bytes,
            direction: None,
        });
        job.done.store(0, Ordering::Relaxed);
        job.total.store(0, Ordering::Relaxed);
        let (prefix, name) = item
            .relative
            .rsplit_once('/')
            .unwrap_or(("", item.relative.as_str()));
        let folder = if prefix.is_empty() {
            batch.parent
        } else {
            Some(*batch.folders.get(prefix).ok_or(api::ErrorCode::Integrity)?)
        };
        let copy = owner.clone();
        let page = connected(target.clone(), job.clone(), move |client| {
            page(client, Some(&copy))
        })
        .await?;
        let revision = page
            .revision
            .ok_or_else(|| api::DriveError::new(api::ErrorCode::Conflict, layout::STALE))?;
        if item.directory {
            let relative = item.relative.clone();
            // The folder may already exist after a lost checkpoint acknowledgement.
            let page = if page
                .folders
                .iter()
                .any(|(_, f)| f.parent == folder && f.name == name)
            {
                page
            } else {
                let name = name.to_owned();
                let copy = owner.clone();
                connected(target.clone(), job.clone(), move |client| {
                    catalog::catalog_on_typed(
                        client,
                        Some(layout::Edit {
                            revision,
                            change: layout::Change::Create {
                                parent: folder,
                                name,
                            },
                        }),
                        || Ok(Some(copy)),
                    )
                })
                .await?
            };
            let id = page
                .folders
                .iter()
                .find(|(_, f)| f.parent == folder && f.name == name)
                .map(|(id, _)| *id)
                .ok_or(api::ErrorCode::Integrity)?;
            batch.folders.insert(relative, id);
        } else {
            // Allocate an ID durably before any network write, for retries after a crash.
            if batch.entries[i].id.is_none() {
                batch.entries[i].id = Some(ObjectId::new_v4());
                batch.save(&dir, &owner)?;
            }
            let item = &batch.entries[i];
            let id = item.id.unwrap();
            if !page
                .files
                .iter()
                .any(|f| f.id == id && f.expected.is_some())
            {
                let pending = match File::open(dir.join("pending.json")) {
                    Ok(f) => {
                        let p: Pending =
                            serde_json::from_reader(f).map_err(api::DriveError::from)?;
                        if p.id != id {
                            return Err(api::ErrorCode::Integrity.into());
                        }
                        p
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        let metadata = fs::symlink_metadata(&item.source)
                            .map_err(|_| "Исходный файл больше не доступен.")?;
                        if !metadata.is_file() || metadata.len() != item.bytes {
                            return Err(
                                "Исходный файл изменился. Удалите очередь и выберите файлы заново."
                                    .into(),
                            );
                        }
                        let mut input = File::open(&item.source).map_err(api::DriveError::from)?;
                        let sealed = dir.join("pending.age");
                        if sealed.exists() {
                            fs::remove_file(&sealed).map_err(api::DriveError::from)?;
                        }
                        let spec = crypto::encrypt(
                            Cancellable {
                                input: &mut input,
                                job: &job,
                            },
                            &owner.to_public(),
                            &sealed,
                        )
                        .map_err(api::DriveError::file)?;
                        let name = item
                            .relative
                            .rsplit('/')
                            .next()
                            .ok_or(api::ErrorCode::Integrity)?
                            .to_owned();
                        let metadata =
                            crypto::DriveMetadata::from_file(id, spec, name, &mut input, folder)
                                .map_err(api::DriveError::file)?
                                .seal(&owner.to_public())
                                .map_err(api::DriveError::file)?;
                        let p = Pending {
                            id,
                            spec,
                            metadata,
                            revision,
                            version: None,
                        };
                        let mut f =
                            tempfile::NamedTempFile::new_in(&dir).map_err(api::DriveError::from)?;
                        serde_json::to_writer(&mut f, &p).map_err(api::DriveError::from)?;
                        f.as_file().sync_all().map_err(api::DriveError::from)?;
                        f.persist_noclobber(dir.join("pending.json"))
                            .map_err(api::DriveError::from)?;
                        p
                    }
                    Err(error) => return Err(error.into()),
                };
                // Ordinary file uploads do not write the folder index and can
                // resume after another file changes it. Verify the destination.
                if folder.is_some_and(|id| !page.folders.contains_key(&id)) {
                    return Err(api::DriveError::new(
                        api::ErrorCode::Conflict,
                        layout::STALE,
                    ));
                }
                let mut pending = pending;
                pending.revision = revision;
                send(
                    target.clone(),
                    job.clone(),
                    dir.clone(),
                    owner.clone(),
                    pending,
                )
                .await?;
            } else {
                for name in ["pending.json", "pending.age"] {
                    let _ = fs::remove_file(dir.join(name));
                }
            }
            batch.completed_bytes = batch.completed_bytes.saturating_add(item.bytes);
        }
        batch.next += 1;
        batch.save(&dir, &owner)?;
    }
    let status = batch.status();
    fs::remove_file(dir.join("batch.age")).map_err(api::DriveError::from)?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted_plan_keeps_names_and_resumes_checkpoint() {
        let root = tempfile::tempdir().unwrap();
        let owner = pq::Identity::generate();
        let input = root.path().join("private-name.txt");
        fs::write(&input, b"fixture").unwrap();
        let mut q = Batch {
            version: 1,
            entries: vec![],
            next: 0,
            parent: None,
            folders: BTreeMap::new(),
            total_bytes: 0,
            completed_bytes: 0,
        };
        q.append(&input, "private-name.txt".into(), 0).unwrap();
        q.save(root.path(), &owner).unwrap();
        let bytes = fs::read(root.path().join("batch.age")).unwrap();
        assert!(!bytes.windows(12).any(|s| s == b"private-name"));
        assert!(Batch::load(root.path(), &pq::Identity::generate()).is_err());
        let mut q = Batch::load(root.path(), &owner).unwrap().unwrap();
        assert_eq!(q.total_bytes, 7);
        q.next = 1;
        q.save(root.path(), &owner).unwrap();
        assert_eq!(Batch::load(root.path(), &owner).unwrap().unwrap().next, 1);
    }
    #[cfg(unix)]
    #[test]
    fn directory_plan_preserves_empty_folders_and_rejects_symlink() {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("Folder");
        fs::create_dir(&input).unwrap();
        fs::create_dir(input.join("Empty")).unwrap();
        fs::write(input.join("a.txt"), b"a").unwrap();
        let mut q = Batch {
            version: 1,
            entries: vec![],
            next: 0,
            parent: None,
            folders: BTreeMap::new(),
            total_bytes: 0,
            completed_bytes: 0,
        };
        q.append(&input, "Folder".into(), 0).unwrap();
        assert_eq!(q.entries.len(), 3);
        assert_eq!(q.entries[1].relative, "Folder/Empty");
        std::os::unix::fs::symlink(input.join("a.txt"), input.join("link")).unwrap();
        assert!(q.append(&input, "Folder".into(), 0).is_err());
    }
}
