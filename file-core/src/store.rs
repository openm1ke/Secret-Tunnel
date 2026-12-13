use crate::protocol::{self, Reply, Request};
use crate::space::Space;
use crate::{
    inspect, CatalogPage, DrivePage, Error, Failure, FileEntry, Info, Limits, ObjectId, ObjectSpec,
    Result, Status, Usage, CATALOG_PAGE_SIZE, MAX_CHUNK, MAX_LAYOUT, MAX_METADATA, MAX_OBJECTS,
    PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::Builder;

#[cfg(feature = "share-storage")]
pub(crate) mod links;

const STORE_VERSION: u16 = 1;
const CREATE_PREFIX: &str = ".creating-";
const REMOVE_PREFIX: &str = ".removed-";
const PURGE: &str = ".purge";

/// Filesystem store for one SSH user on a local Unix filesystem.
pub struct Store {
    root: PathBuf,
    limits: Limits,
    guard: bool,
    adaptive: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u16,
    spec: ObjectSpec,
    offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata_bytes: Option<u32>,
}

impl Record {
    fn load(dir: &Path) -> Result<Self> {
        let input = File::open(dir.join("record.json"))?;
        let record: Self = serde_json::from_reader(input.take(4096)).map_err(io::Error::other)?;
        if record.version != STORE_VERSION {
            return Err(Failure::Incompatible.into());
        }
        if record.offset > record.spec.bytes
            || record.spec.bytes == 0
            || record
                .metadata_bytes
                .is_some_and(|len| len == 0 || len as usize > MAX_METADATA)
        {
            return Err(Failure::Integrity.into());
        }
        Ok(record)
    }

    fn metadata(&self, dir: &Path) -> Result<Vec<u8>> {
        let Some(len) = self.metadata_bytes else {
            return Ok(Vec::new());
        };
        let mut bytes = Vec::new();
        File::open(dir.join("metadata.age"))?
            .take(u64::from(len) + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() != len as usize {
            return Err(Failure::Integrity.into());
        }
        Ok(bytes)
    }

    fn save(&self, dir: &Path) -> Result<()> {
        let next = dir.join("record.next");
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&next)?;
        serde_json::to_writer(&mut file, self).map_err(io::Error::other)?;
        file.sync_all()?;
        fs::rename(next, dir.join("record.json"))?;
        sync_directory(dir)?;
        Ok(())
    }

    fn status(&self, dir: &Path) -> Result<Status> {
        let ready = dir.join("object").try_exists()?;
        let expected = if ready { self.spec.bytes } else { self.offset };
        let observed = fs::metadata(dir.join(if ready { "object" } else { "pending" }))?.len();
        if observed < expected || (ready && (observed != expected || self.offset != expected)) {
            return Err(Failure::Integrity.into());
        }
        Ok(Status {
            spec: self.spec,
            offset: expected,
            ready,
        })
    }
}

impl Store {
    pub fn open(root: PathBuf, limits: Limits) -> Result<Self> {
        if limits.bytes == 0 || !(1..=MAX_OBJECTS).contains(&limits.objects) {
            return Err(Failure::InvalidRequest.into());
        }
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&root)?;
        let metadata = fs::symlink_metadata(&root)?;
        if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(Failure::Storage.into());
        }
        let store = Self {
            root,
            limits,
            guard: false,
            adaptive: false,
        };
        let _lock = store.lock(true)?;
        store.clean_interrupted_changes()?;
        Ok(store)
    }

    /// Enable host-space admission for server stores. Embedded scratch
    /// stores used by clients have only their explicitly supplied limits.
    pub fn with_host_reserve(mut self, adaptive: bool) -> Self {
        self.guard = true;
        self.adaptive = adaptive;
        self
    }

    fn lock(&self, exclusive: bool) -> io::Result<File> {
        let lock = open_lock(&self.root.join("store.lock"))?;
        if !exclusive {
            lock.lock_shared()?;
            if !self.root.join(PURGE).try_exists()? {
                return Ok(lock);
            }
            lock.unlock()?;
        }
        lock.lock()?;
        // Existing SSH sessions may outlive another agent that died midway.
        // Complete the durable intent before allowing even a catalog read.
        if self.root.join(PURGE).try_exists()? {
            self.finish_purge()?;
        }
        Ok(lock)
    }

    fn dir(&self, id: ObjectId) -> PathBuf {
        self.root.join(id.to_string())
    }

    fn clean_interrupted_changes(&self) -> io::Result<()> {
        for entry in self.root.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(CREATE_PREFIX) || name.starts_with(REMOVE_PREFIX) {
                fs::remove_dir_all(entry.path())?;
            } else if name.starts_with(".purge-next-") || name == ".layout.next" {
                fs::remove_file(entry.path())?;
            }
        }
        sync_directory(&self.root)
    }

    fn measure(&self) -> Result<(Usage, u64)> {
        let mut pending = 0u64;
        let mut usage = Usage {
            reserved_bytes: 0,
            objects: 0,
        };
        for entry in self.root.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name == "layout.age" {
                usage.reserved_bytes = usage
                    .reserved_bytes
                    .checked_add(entry.metadata()?.len())
                    .ok_or(Failure::Storage)?;
                continue;
            }
            let Ok(id) = ObjectId::parse_str(name) else {
                continue;
            };
            if id.to_string() != name || !entry.file_type()?.is_dir() {
                return Err(Failure::Storage.into());
            }
            let record = Record::load(&entry.path())?;
            pending = pending
                .checked_add(record.spec.bytes - record.offset)
                .ok_or(Failure::Storage)?;
            usage.reserved_bytes = usage
                .reserved_bytes
                .checked_add(record.spec.bytes)
                .and_then(|total| total.checked_add(u64::from(record.metadata_bytes.unwrap_or(0))))
                .ok_or(Failure::Storage)?;
            usage.objects = usage.objects.checked_add(1).ok_or(Failure::Storage)?;
        }
        Ok((usage, pending))
    }

    pub fn info(&self) -> Result<Info> {
        let _lock = self.lock(false)?;
        let (usage, pending) = self.measure()?;
        let mut limits = self.limits;
        let capacity = if self.guard {
            // A failed probe stops writes without blocking reads and cleanup.
            let disk = Space::probe(&self.root).unwrap_or_default();
            if self.adaptive {
                limits.bytes = usage
                    .reserved_bytes
                    .saturating_add(disk.writable().saturating_sub(pending));
            }
            Some(disk.capacity(self.adaptive, self.limits, usage, pending))
        } else {
            None
        };
        Ok(Info {
            version: PROTOCOL_VERSION,
            max_chunk: MAX_CHUNK,
            limits,
            usage,
            capacity,
            catalog: true,
            drive: true,
            folders: true,
            recycle: true,
        })
    }

    fn layout_locked(&self) -> Result<Vec<u8>> {
        let file = match File::open(self.root.join("layout.age")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_LAYOUT as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len() > MAX_LAYOUT {
            return Err(Failure::Integrity.into());
        }
        Ok(bytes)
    }

    fn save_layout(&self, expected: ObjectSpec, bytes: &[u8]) -> Result<()> {
        let _lock = self.lock(true)?;
        let current = self.layout_locked()?;
        if current == bytes {
            return Ok(());
        }
        if inspect(current.as_slice())? != expected {
            return Err(Failure::Conflict.into());
        }
        if !bytes.is_empty() {
            let growth = bytes.len().saturating_sub(current.len()) as u64;
            let (usage, pending) = self.measure()?;
            if !self.adaptive && growth > self.limits.bytes.saturating_sub(usage.reserved_bytes) {
                return Err(Failure::QuotaExceeded.into());
            }
            if self.guard && growth != 0 {
                Space::probe(&self.root)?.check(pending.saturating_add(growth))?;
            }
        }
        self.install_layout(bytes)?;
        Ok(())
    }

    fn install_layout(&self, bytes: &[u8]) -> io::Result<()> {
        let path = self.root.join("layout.age");
        if bytes.is_empty() {
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
        } else {
            let next = self.root.join(".layout.next");
            let mut file = File::create(&next)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(next, path)?;
        }
        sync_directory(&self.root)
    }

    fn purge(&self, expected: ObjectSpec, count: u32, payload: &[u8]) -> Result<()> {
        let _lock = self.lock(true)?;
        let current = self.layout_locked()?;
        if inspect(current.as_slice())? != expected {
            return Err(Failure::Conflict.into());
        }
        let (ids, layout) = purge_parts(count, payload)?;
        let mut released = current.len() as u64;
        for id in &ids {
            let dir = self.dir(*id);
            let record = Record::load(&dir)?;
            if !record.status(&dir)?.ready {
                return Err(Failure::Incomplete.into());
            }
            released = released
                .checked_add(record.spec.bytes)
                .and_then(|n| n.checked_add(u64::from(record.metadata_bytes.unwrap_or(0))))
                .ok_or(Failure::Storage)?;
        }
        if !self.adaptive
            && layout.len() as u64
                > released.saturating_add(
                    self.limits
                        .bytes
                        .saturating_sub(self.measure()?.0.reserved_bytes),
                )
        {
            return Err(Failure::QuotaExceeded.into());
        }
        // A single durable record makes deletion recoverable between any two
        // renames. No decrypted names, paths or key material enter the journal.
        let mut next = Builder::new()
            .prefix(".purge-next-")
            .tempfile_in(&self.root)?;
        let mut body = count.to_be_bytes().to_vec();
        body.extend_from_slice(payload);
        next.write_all(&inspect(body.as_slice())?.sha256)?;
        next.write_all(&body)?;
        next.as_file().sync_all()?;
        next.persist(self.root.join(PURGE))
            .map_err(|error| error.error)?;
        sync_directory(&self.root)?;
        self.finish_purge()?;
        Ok(())
    }

    fn finish_purge(&self) -> io::Result<()> {
        let path = self.root.join(PURGE);
        let mut file = File::open(&path)?;
        let mut checksum = [0; 32];
        file.read_exact(&mut checksum)?;
        let mut body = Vec::new();
        file.take((5 + MAX_OBJECTS as usize * 16 + MAX_LAYOUT) as u64)
            .read_to_end(&mut body)?;
        if body.len() < 4 || inspect(body.as_slice())?.sha256 != checksum {
            return Err(io::Error::other("Damaged Drive purge record"));
        }
        let count = u32::from_be_bytes(body[..4].try_into().unwrap());
        let (ids, layout) = purge_parts(count, &body[4..])?;
        for id in ids {
            self.remove_locked(id)?;
        }
        self.install_layout(layout)?;
        fs::remove_file(path)?;
        sync_directory(&self.root)
    }

    pub fn list(&self, after: Option<ObjectId>) -> Result<CatalogPage> {
        let _lock = self.lock(false)?;
        self.list_locked(after)
    }

    fn drive_page(&self, after: Option<ObjectId>) -> Result<DrivePage> {
        let _lock = self.lock(false)?;
        let catalog = self.list_locked(after)?;
        let mut metadata = Vec::with_capacity(catalog.files.len());
        for file in &catalog.files {
            let dir = self.dir(file.id);
            metadata.push(Record::load(&dir)?.metadata(&dir)?);
        }
        Ok(DrivePage { catalog, metadata })
    }

    fn list_locked(&self, after: Option<ObjectId>) -> Result<CatalogPage> {
        let mut files = Vec::new();
        for entry in self.root.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Ok(id) = ObjectId::parse_str(name) else {
                continue;
            };
            if id.to_string() != name || !entry.file_type()?.is_dir() {
                return Err(Failure::Storage.into());
            }
            if after.is_some_and(|after| id <= after) {
                continue;
            }
            // Commit publishes the immutable ciphertext by atomic rename.
            match fs::metadata(entry.path().join("object")) {
                Ok(file) if file.is_file() => files.push(FileEntry {
                    id,
                    bytes: file.len(),
                    uploaded_at: file
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                        .map(|duration| duration.as_secs()),
                }),
                Ok(_) => return Err(Failure::Storage.into()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        files.sort_by_key(|file| file.id);
        let more = files.len() > CATALOG_PAGE_SIZE;
        files.truncate(CATALOG_PAGE_SIZE);
        let next = if more {
            files.last().map(|file| file.id)
        } else {
            None
        };
        Ok(CatalogPage { files, next })
    }

    pub fn begin(&self, id: ObjectId, spec: ObjectSpec) -> Result<Status> {
        self.begin_with_metadata(id, spec, &[])
    }

    pub fn begin_with_metadata(
        &self,
        id: ObjectId,
        spec: ObjectSpec,
        metadata: &[u8],
    ) -> Result<Status> {
        self.begin_inner(id, spec, metadata, None)
    }

    /// Only for the local worker's immutable ciphertext. The worker must
    /// unlink the staging file after publication and never modify it.
    /// No client-provided filesystem paths are accepted by the wire protocol.
    pub fn import_sealed(
        &self,
        id: ObjectId,
        spec: ObjectSpec,
        metadata: &[u8],
        source: &Path,
    ) -> Result<Status> {
        if !fs::symlink_metadata(source)?.is_file() || inspect(File::open(source)?)? != spec {
            return Err(Failure::Integrity.into());
        }
        self.begin_inner(id, spec, metadata, Some(source))
    }

    fn begin_inner(
        &self,
        id: ObjectId,
        spec: ObjectSpec,
        metadata: &[u8],
        sealed: Option<&Path>,
    ) -> Result<Status> {
        if id.is_nil() || spec.bytes == 0 || metadata.len() > MAX_METADATA {
            return Err(Failure::InvalidRequest.into());
        }
        let _lock = self.lock(true)?;
        let dir = self.dir(id);
        if dir.try_exists()? {
            let record = Record::load(&dir)?;
            if record.spec != spec || record.metadata(&dir)? != metadata {
                return Err(Failure::Conflict.into());
            }
            return record.status(&dir);
        }
        self.clean_interrupted_changes()?;
        let (usage, pending) = self.measure()?;
        let required = spec
            .bytes
            .checked_add(metadata.len() as u64)
            .ok_or(Failure::QuotaExceeded)?;
        if usage.objects >= self.limits.objects
            || (!self.adaptive && required > self.limits.bytes.saturating_sub(usage.reserved_bytes))
        {
            return Err(Failure::QuotaExceeded.into());
        }
        let stage = Builder::new()
            .prefix(CREATE_PREFIX)
            .tempdir_in(&self.root)?;
        // A link publishes the same blocks. If the stores are on different
        // mounts, fall back to the normal resumable, quota-checked copy.
        let object = stage.path().join("object");
        let linked = sealed.is_some_and(|path| fs::hard_link(path, &object).is_ok());
        if self.guard {
            let allocation = if linked {
                metadata.len() as u64
            } else {
                required
            };
            Space::probe(&self.root)?.check(allocation.saturating_add(pending))?;
        }
        if linked {
            File::open(object)?.sync_all()?;
        } else {
            File::create(stage.path().join("pending"))?.sync_all()?;
        }
        if !metadata.is_empty() {
            let mut file = File::create(stage.path().join("metadata.age"))?;
            file.write_all(metadata)?;
            file.sync_all()?;
        }
        let record = Record {
            version: STORE_VERSION,
            spec,
            offset: if linked { spec.bytes } else { 0 },
            metadata_bytes: (!metadata.is_empty()).then_some(metadata.len() as u32),
        };
        record.save(stage.path())?;
        fs::rename(stage.path(), &dir)?;
        sync_directory(&self.root)?;
        record.status(&dir)
    }

    // Holding the store lock keeps an object from being removed while its data
    // or record is open. An independent object lock lets other transfers proceed.
    fn with_object<T>(
        &self,
        id: ObjectId,
        exclusive: bool,
        operation: impl FnOnce(&Path, Record) -> Result<T>,
    ) -> Result<T> {
        let _store_lock = self.lock(false)?;
        let dir = self.dir(id);
        if !dir.try_exists()? {
            return Err(Failure::NotFound.into());
        }
        let lock = open_lock(&dir.join("object.lock"))?;
        if exclusive {
            lock.lock()?;
        } else {
            lock.lock_shared()?;
        }
        operation(&dir, Record::load(&dir)?)
    }

    pub fn status(&self, id: ObjectId) -> Result<Status> {
        self.with_object(id, false, |dir, record| record.status(dir))
    }

    pub fn append(&self, id: ObjectId, offset: u64, bytes: &[u8]) -> Result<Status> {
        if bytes.is_empty() || bytes.len() > MAX_CHUNK as usize {
            return Err(Failure::InvalidRequest.into());
        }
        self.with_object(id, true, |dir, mut record| {
            let status = record.status(dir)?;
            let end = offset
                .checked_add(bytes.len() as u64)
                .ok_or(Failure::InvalidRequest)?;
            if end > status.spec.bytes || offset > status.offset {
                return Err(Failure::Conflict.into());
            }
            if end <= status.offset {
                // A reply may be lost after the write was committed.
                let mut file =
                    File::open(dir.join(if status.ready { "object" } else { "pending" }))?;
                file.seek(SeekFrom::Start(offset))?;
                let mut existing = vec![0; bytes.len()];
                file.read_exact(&mut existing)?;
                if existing != bytes {
                    return Err(Failure::Conflict.into());
                }
                return Ok(status);
            }
            if offset != status.offset {
                return Err(Failure::Conflict.into());
            }
            let mut file = OpenOptions::new().write(true).open(dir.join("pending"))?;
            // If a process died prior to persisting its record, discard the
            // unacknowledged tail even when it happens to contain full chunks.
            file.set_len(offset)?;
            file.seek(SeekFrom::Start(offset))?;
            // Restrict only allocation, not fsync or the entire SSH stream.
            // A new log or a second transfer can consume the space visible
            // at begin. Never advance the checkpoint after a refusal.
            if self.guard {
                let gate = open_lock(&self.root.join("space.lock"))?;
                gate.lock()?;
                Space::probe(dir)?.check(bytes.len() as u64)?;
                file.write_all(bytes)?;
            } else {
                file.write_all(bytes)?;
            }
            file.sync_all()?;
            record.offset = end;
            record.save(dir)?;
            record.status(dir)
        })
    }

    pub fn commit(&self, id: ObjectId) -> Result<Status> {
        self.with_object(id, true, |dir, record| {
            let status = record.status(dir)?;
            if status.ready {
                return Ok(status);
            }
            if status.offset != status.spec.bytes {
                return Err(Failure::Incomplete.into());
            }
            let pending = dir.join("pending");
            let mut file = OpenOptions::new().read(true).write(true).open(&pending)?;
            file.set_len(record.offset)?;
            if inspect(&mut file)? != status.spec {
                return Err(Failure::Integrity.into());
            }
            // A transfer can be paused for days after the last append.
            file.set_modified(SystemTime::now())?;
            file.sync_all()?;
            fs::rename(pending, dir.join("object"))?;
            sync_directory(dir)?;
            record.status(dir)
        })
    }

    pub fn read(&self, id: ObjectId, offset: u64, len: u32) -> Result<Vec<u8>> {
        if len == 0 || len > MAX_CHUNK {
            return Err(Failure::InvalidRequest.into());
        }
        self.with_object(id, false, |dir, record| {
            let status = record.status(dir)?;
            if !status.ready {
                return Err(Failure::Incomplete.into());
            }
            let remaining = status
                .spec
                .bytes
                .checked_sub(offset)
                .ok_or(Failure::InvalidRequest)?;
            let mut file = File::open(dir.join("object"))?;
            file.seek(SeekFrom::Start(offset))?;
            let mut bytes = vec![0; remaining.min(u64::from(len)) as usize];
            file.read_exact(&mut bytes)?;
            Ok(bytes)
        })
    }

    pub fn remove(&self, id: ObjectId) -> Result<()> {
        let _lock = self.lock(true)?;
        Ok(self.remove_locked(id)?)
    }

    // A lost commit reply must never turn a later cancellation into a delete.
    fn abort(&self, id: ObjectId, spec: ObjectSpec) -> Result<Reply> {
        let _lock = self.lock(true)?;
        let dir = self.dir(id);
        if dir.try_exists()? {
            let record = Record::load(&dir)?;
            if record.spec != spec {
                return Err(Failure::Conflict.into());
            }
            let status = record.status(&dir)?;
            if status.ready {
                return Ok(Reply::Status(status));
            }
            self.remove_locked(id)?;
        }
        Ok(Reply::Removed)
    }

    fn remove_locked(&self, id: ObjectId) -> io::Result<()> {
        let dir = self.dir(id);
        if dir.try_exists()? {
            let removed = self.root.join(format!("{REMOVE_PREFIX}{id}"));
            fs::rename(dir, &removed)?;
            sync_directory(&self.root)?;
            fs::remove_dir_all(removed)?;
            sync_directory(&self.root)?;
        }
        Ok(())
    }

    pub fn serve(&self, input: impl Read, output: impl Write) -> io::Result<()> {
        self.serve_protocol(input, output, None)
    }

    /// Dedicated Share store. The SSH uploader can only stage opaque snapshots.
    /// It has no read, listing, Drive metadata or committed-object removal API.
    pub fn serve_share_upload(
        &self,
        input: impl Read,
        output: impl Write,
        max_file_bytes: u64,
    ) -> io::Result<()> {
        use crate::share_control::{ENVELOPE_ALLOWANCE, MAX_FILE};
        if !(1..=MAX_FILE).contains(&max_file_bytes) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.serve_protocol(input, output, Some(max_file_bytes + ENVELOPE_ALLOWANCE))
    }

    fn serve_protocol(
        &self,
        mut input: impl Read,
        mut output: impl Write,
        share_limit: Option<u64>,
    ) -> io::Result<()> {
        while let Some(request) = protocol::read(&mut input)? {
            if let Some(max_bytes) = share_limit {
                match &request {
                    Request::Begin { spec, .. } if spec.bytes > max_bytes => {
                        protocol::write(&mut output, &Reply::Error(Failure::QuotaExceeded))?;
                        output.flush()?;
                        continue;
                    }
                    Request::Info
                    | Request::Begin { .. }
                    | Request::Append { .. }
                    | Request::Status { .. }
                    | Request::Commit { .. }
                    | Request::Abort { .. } => {}
                    // Fail closed on new commands. Don't interpret a denied
                    // command's binary payload as the header of another request.
                    _ => return Err(io::ErrorKind::PermissionDenied.into()),
                }
            }
            let mut payload = Vec::new();
            let reply = match request {
                Request::Info => self.info().map(|mut info| {
                    if share_limit.is_some() {
                        info.capacity = None;
                        info.catalog = false;
                        info.drive = false;
                        info.folders = false;
                        info.recycle = false;
                    }
                    Reply::Info(info)
                }),
                Request::Layout => {
                    let _lock = self.lock(false)?;
                    self.layout_locked().map(|bytes| {
                        payload = bytes;
                        Reply::Layout(payload.len() as u32)
                    })
                }
                Request::SaveLayout { expected, len } => {
                    if len as usize > MAX_LAYOUT {
                        return Err(io::Error::other("Invalid Drive layout length"));
                    }
                    let mut layout = vec![0; len as usize];
                    input.read_exact(&mut layout)?;
                    self.save_layout(expected, &layout)
                        .map(|()| Reply::LayoutSaved)
                }
                Request::Purge {
                    expected,
                    count,
                    len,
                } => {
                    if !(1..=MAX_OBJECTS).contains(&count) || len as usize > MAX_LAYOUT {
                        return Err(io::Error::other("Invalid Drive purge length"));
                    }
                    let mut data = vec![0; count as usize * 16 + len as usize];
                    input.read_exact(&mut data)?;
                    self.purge(expected, count, &data).map(|()| Reply::Removed)
                }
                Request::List { after } => self.list(after).map(Reply::List),
                Request::Drive { after } => self.drive_page(after).map(|page| {
                    for metadata in page.metadata {
                        payload.extend_from_slice(&(metadata.len() as u32).to_be_bytes());
                        payload.extend_from_slice(&metadata);
                    }
                    Reply::Drive(page.catalog)
                }),
                Request::Begin { id, spec } => self.begin(id, spec).map(Reply::Status),
                Request::BeginDrive { id, spec, len } => {
                    if len == 0 || len as usize > MAX_METADATA {
                        return Err(io::Error::other("Invalid Drive metadata length"));
                    }
                    let mut metadata = vec![0; len as usize];
                    input.read_exact(&mut metadata)?;
                    self.begin_with_metadata(id, spec, &metadata)
                        .map(Reply::Status)
                }
                Request::Abort { id, spec } => self.abort(id, spec),
                Request::Status { id } => self.status(id).map(Reply::Status),
                Request::Append { id, offset, len } => {
                    if len == 0 || len > MAX_CHUNK {
                        return Err(io::Error::other("Invalid file-transfer append length"));
                    }
                    payload.resize(len as usize, 0);
                    input.read_exact(&mut payload)?;
                    let result = self.append(id, offset, &payload).map(Reply::Status);
                    payload.clear();
                    result
                }
                Request::Commit { id } => self.commit(id).map(Reply::Status),
                Request::Read { id, offset, len } => self.read(id, offset, len).map(|bytes| {
                    payload = bytes;
                    Reply::Chunk(payload.len() as u32)
                }),
                Request::Remove { id } => self.remove(id).map(|()| Reply::Removed),
            };
            let reply = reply.unwrap_or_else(|error| match error {
                Error::Rejected(failure) => Reply::Error(failure),
                Error::Io(_) => Reply::Error(Failure::Storage),
            });
            protocol::write(&mut output, &reply)?;
            output.write_all(&payload)?;
            output.flush()?;
        }
        Ok(())
    }
}

fn purge_parts(
    count: u32,
    payload: &[u8],
) -> io::Result<(std::collections::BTreeSet<ObjectId>, &[u8])> {
    if !(1..=MAX_OBJECTS).contains(&count) || payload.len() < count as usize * 16 {
        return Err(io::Error::other("Invalid Drive purge size"));
    }
    let (ids, layout) = payload.split_at(count as usize * 16);
    let unique: std::collections::BTreeSet<_> = ids
        .as_chunks::<16>()
        .0
        .iter()
        .copied()
        .map(ObjectId::from_bytes)
        .collect();
    if unique.len() != count as usize
        || unique.contains(&ObjectId::nil())
        || layout.len() > MAX_LAYOUT
    {
        return Err(io::Error::other("Invalid Drive purge"));
    }
    Ok((unique, layout))
}

fn open_lock(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}
