//! Durable receive queue. Only authenticated ciphertext survives interruptions.
use super::*;
use std::io::Seek;

#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    id: ObjectId,
    expected: ObjectSpec,
    name: String,
    #[serde(default)]
    done: bool,
}
impl From<super::api::DownloadFile> for Entry {
    fn from(file: super::api::DownloadFile) -> Self {
        Self {
            id: file.id,
            expected: file.expected,
            name: file.name,
            done: false,
        }
    }
}
#[derive(serde::Serialize, Deserialize)]
struct Queue {
    version: u8,
    entries: Vec<Entry>,
}
impl Queue {
    fn load(dir: &Path, owner: &pq::Identity) -> DriveResult<Self> {
        let path = dir.join("downloads.age");
        if !path.exists() {
            return Ok(Self {
                version: 1,
                entries: vec![],
            });
        }
        let mut bytes = vec![];
        File::open(path)
            .map_err(api::DriveError::from)?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(api::DriveError::from)?;
        if bytes.len() > 1024 * 1024 {
            return Err(api::ErrorCode::Integrity.into());
        }
        let plain = zeroize::Zeroizing::new(
            crypto::open_layout(&bytes, owner).map_err(api::DriveError::file)?,
        );
        let q: Self = serde_json::from_slice(&plain).map_err(api::DriveError::from)?;
        if q.version != 1 || q.entries.len() > 256 {
            return Err(api::ErrorCode::Integrity.into());
        }
        Ok(q)
    }
    fn save(&self, dir: &Path, owner: &pq::Identity) -> DriveResult<()> {
        let plain =
            zeroize::Zeroizing::new(serde_json::to_vec(self).map_err(api::DriveError::from)?);
        let bytes =
            crypto::seal_layout(&plain, &owner.to_public()).map_err(api::DriveError::file)?;
        let mut f = tempfile::NamedTempFile::new_in(dir).map_err(api::DriveError::from)?;
        f.write_all(&bytes).map_err(api::DriveError::from)?;
        f.as_file().sync_all().map_err(api::DriveError::from)?;
        f.persist(dir.join("downloads.age"))
            .map_err(api::DriveError::from)?;
        #[cfg(unix)]
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(api::DriveError::from)?;
        Ok(())
    }
    fn status(&self, dir: &Path) -> api::DownloadQueue {
        api::DownloadQueue {
            count: self.entries.len(),
            completed: self.entries.iter().filter(|e| e.done).count(),
            entries: self
                .entries
                .iter()
                .map(|e| api::DownloadItem {
                    id: e.id,
                    name: e.name.clone(),
                    bytes: e.expected.bytes,
                    done: e.done,
                    destination: if e.done { Some(output(dir, e)) } else { None },
                })
                .collect(),
        }
    }
}
fn output(dir: &Path, e: &Entry) -> PathBuf {
    dir.join("received")
        .join(e.id.to_string())
        .join("content")
        .join(&e.name)
}
pub(super) fn status(dir: &Path, owner: &pq::Identity) -> DriveResult<api::DownloadQueue> {
    Ok(Queue::load(dir, owner)?.status(dir))
}
pub(super) fn enqueue(
    dir: &Path,
    owner: &pq::Identity,
    files: Vec<Entry>,
) -> DriveResult<api::DownloadQueue> {
    if files.is_empty() || files.len() > 256 {
        return Err(api::DriveError::new(
            api::ErrorCode::InvalidRequest,
            "Выберите файлы для скачивания.",
        ));
    }
    let mut q = Queue::load(dir, owner)?;
    for mut e in files {
        if catalog::safe_name(&e.name, e.id) != e.name || e.name.is_empty() {
            return Err(api::ErrorCode::Integrity.into());
        }
        e.done = false;
        if let Some(old) = q.entries.iter().find(|old| old.id == e.id) {
            if old.expected != e.expected || old.name != e.name {
                return Err(api::DriveError::new(
                    api::ErrorCode::Conflict,
                    layout::STALE,
                ));
            }
        } else {
            q.entries.push(e)
        }
    }
    if q.entries.len() > 256 {
        return Err(api::DriveError::new(
            api::ErrorCode::InvalidRequest,
            "В очереди скачивания не более 256 файлов.",
        ));
    }
    q.save(dir, owner)?;
    Ok(q.status(dir))
}
pub(super) fn discard(dir: &Path, owner: &pq::Identity) -> DriveResult<()> {
    // Read/authenticate before deleting any local queue data.
    let _ = Queue::load(dir, owner)?;
    let received = dir.join("received");
    if received.exists() {
        fs::remove_dir_all(received).map_err(api::DriveError::from)?
    }
    Queue {
        version: 1,
        entries: vec![],
    }
    .save(dir, owner)?;
    Ok(())
}
pub(super) async fn run(
    target: Target,
    job: Arc<Job>,
    dir: PathBuf,
    owner: pq::Identity,
) -> DriveResult<api::DownloadQueue> {
    let mut q = Queue::load(&dir, &owner)?;
    let d = dir.clone();
    let j = job.clone();
    connected(target, job, move |client| {
        for n in 0..q.entries.len() {
            if q.entries[n].done {
                continue;
            }
            stopped(&j).map_err(|_| api::DriveError::from(api::ErrorCode::Cancelled))?;
            let e = q.entries[n].clone();
            j.queue(api::QueueProgress {
                count: q.entries.len(),
                completed: n,
                name: e.name.clone(),
                direction: Some("download".into()),
                completed_bytes: 0,
                total_bytes: 0,
            });
            receive(client, &d, &e, &owner, &j)?;
            q.entries[n].done = true;
            q.save(&d, &owner)?;
            let _ = fs::remove_file(
                d.join("received")
                    .join(e.id.to_string())
                    .join("cipher.part"),
            );
        }
        Ok(q.status(&d))
    })
    .await
}
fn receive<R: Read, W: Write>(
    client: &mut Client<R, W>,
    dir: &Path,
    e: &Entry,
    owner: &pq::Identity,
    job: &Job,
) -> DriveResult<()> {
    let status = client.status(e.id).map_err(api::DriveError::file)?;
    if !status.ready || status.spec != e.expected {
        return Err(api::DriveError::new(
            api::ErrorCode::Conflict,
            layout::STALE,
        ));
    }
    let destination = output(dir, e);
    let parent = destination.parent().ok_or(api::ErrorCode::Integrity)?;
    private_dir(parent)?;
    let part = parent
        .parent()
        .ok_or(api::ErrorCode::Integrity)?
        .join("cipher.part");
    if fs::symlink_metadata(&part).is_ok_and(|m| !m.is_file() || m.file_type().is_symlink()) {
        return Err(api::ErrorCode::Integrity.into());
    }
    let mut f = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&part)
        .map_err(api::DriveError::from)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(api::DriveError::from)?;
    }
    let mut offset = f.metadata().map_err(api::DriveError::from)?.len();
    if offset > e.expected.bytes {
        f.set_len(0).map_err(api::DriveError::from)?;
        offset = 0
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; secret_tunnel_files::MAX_CHUNK as usize];
    loop {
        stopped(job).map_err(|_| api::DriveError::from(api::ErrorCode::Cancelled))?;
        let n = f.read(&mut buffer).map_err(api::DriveError::from)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    f.seek(io::SeekFrom::Start(offset))
        .map_err(api::DriveError::from)?;
    job.total.store(e.expected.bytes, Ordering::Relaxed);
    job.done.store(offset, Ordering::Relaxed);
    job.publish();
    while offset < e.expected.bytes {
        stopped(job).map_err(|_| api::DriveError::from(api::ErrorCode::Cancelled))?;
        let want = (e.expected.bytes - offset).min(buffer.len() as u64) as usize;
        let n = client
            .read(e.id, offset, &mut buffer[..want])
            .map_err(api::DriveError::file)?;
        if n == 0 {
            return Err(api::ErrorCode::NetworkUnavailable.into());
        }
        f.write_all(&buffer[..n]).map_err(api::DriveError::from)?;
        f.sync_data().map_err(api::DriveError::from)?;
        hash.update(&buffer[..n]);
        offset += n as u64;
        job.done.store(offset, Ordering::Relaxed);
        job.publish();
    }
    if <[u8; 32]>::from(hash.finalize()) != e.expected.sha256 {
        drop(f);
        fs::remove_file(part).map_err(api::DriveError::from)?;
        return Err(api::DriveError::new(
            api::ErrorCode::Integrity,
            "Проверка целостности скачанного файла не прошла.",
        ));
    }
    stopped(job).map_err(|_| api::DriveError::from(api::ErrorCode::Cancelled))?;
    let temp = tempfile::tempdir_in(parent).map_err(api::DriveError::from)?;
    let verified = temp.path().join("verified");
    let mut input = File::open(&part).map_err(api::DriveError::from)?;
    crypto::decrypt(
        Cancellable {
            input: &mut input,
            job,
        },
        owner,
        &verified,
    )
    .map_err(api::DriveError::file)?;
    if destination.exists() {
        // A crash may happen after publishing plaintext but before checkpointing.
        if secret_tunnel_files::inspect(File::open(&destination).map_err(api::DriveError::from)?)
            .map_err(api::DriveError::from)?
            != secret_tunnel_files::inspect(File::open(&verified).map_err(api::DriveError::from)?)
                .map_err(api::DriveError::from)?
        {
            return Err(api::ErrorCode::Integrity.into());
        }
    } else {
        // Android app sandboxes may deny hard links. The single native Job owns
        // this private object directory, so rename publishes the verified file atomically.
        fs::rename(&verified, &destination)
            .map_err(|e| format!("Не удалось сохранить скачанный файл ({:?}).", e.kind()))?;
    }
    File::open(&destination)
        .and_then(|f| f.sync_all())
        .map_err(api::DriveError::from)?;
    #[cfg(unix)]
    File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(api::DriveError::from)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    fn job() -> Job {
        Job {
            events: events::hub(Path::new("/test-download-events")),
            scope: "test".into(),
            cancel: Arc::new(AtomicBool::new(false)),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            queue: Mutex::new(None),
        }
    }
    #[test]
    fn resumed_ciphertext_is_verified_and_plaintext_is_published_once() {
        let root = tempfile::tempdir().unwrap();
        let owner = pq::Identity::generate();
        let plain: Vec<u8> = (0..(2 * 1024 * 1024 + 31))
            .map(|i| (i % 251) as u8)
            .collect();
        let cipher = root.path().join("source.age");
        crypto::encrypt(&plain[..], &owner.to_public(), &cipher).unwrap();
        let spec = secret_tunnel_files::inspect(File::open(&cipher).unwrap()).unwrap();
        let data = fs::read(&cipher).unwrap();
        let id = ObjectId::new_v4();
        let store = secret_tunnel_files::Store::open(
            root.path().join("store"),
            secret_tunnel_files::Limits {
                bytes: 64 * 1024 * 1024,
                objects: 16,
            },
        )
        .unwrap();
        let (a, b) = UnixStream::pair().unwrap();
        let task = std::thread::spawn(move || {
            let _ = store.serve(b.try_clone().unwrap(), b);
        });
        let mut client = Client::new(a.try_clone().unwrap(), a);
        client
            .upload(id, spec, File::open(&cipher).unwrap())
            .unwrap();
        let dir = root.path().join("queue");
        private_dir(&dir).unwrap();
        let e = Entry {
            id,
            expected: spec,
            name: "cipher.part".into(),
            done: false,
        };
        enqueue(&dir, &owner, vec![e.clone()]).unwrap();
        enqueue(&dir, &owner, vec![e.clone()]).unwrap();
        assert_eq!(Queue::load(&dir, &owner).unwrap().entries.len(), 1);
        let output = output(&dir, &e);
        private_dir(output.parent().unwrap()).unwrap();
        let part = output
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("cipher.part");
        fs::write(&part, &data[..65536]).unwrap();
        let j = job();
        j.cancel.store(true, Ordering::Relaxed);
        assert!(receive(&mut client, &dir, &e, &owner, &j).is_err());
        assert!(!output.exists());
        assert_eq!(fs::metadata(&part).unwrap().len(), 65536);
        j.cancel.store(false, Ordering::Relaxed);
        receive(&mut client, &dir, &e, &owner, &j).unwrap();
        assert_eq!(fs::read(&output).unwrap(), plain);
        // Crash after publish, before manifest acknowledgment: do not overwrite or duplicate.
        receive(&mut client, &dir, &e, &owner, &j).unwrap();
        assert_eq!(fs::read(&output).unwrap(), plain);
        assert_eq!(j.done.load(Ordering::Relaxed), spec.bytes);
        assert!(Queue::load(&dir, &pq::Identity::generate()).is_err());
        fs::remove_file(&output).unwrap();
        fs::write(&part, vec![0; data.len()]).unwrap();
        assert!(receive(&mut client, &dir, &e, &owner, &j).is_err());
        assert!(!output.exists());
        assert!(!part.exists());
        assert!(enqueue(
            &dir,
            &owner,
            vec![Entry {
                name: "../escape".into(),
                ..e.clone()
            }]
        )
        .is_err());
        drop(client);
        task.join().unwrap();
    }
}
