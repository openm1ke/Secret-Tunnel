use super::{remove_dir, Download, Fault, Resume};
use secret_tunnel_files::ObjectId;
use serde::{Deserialize, Serialize};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

const VERSION: u16 = 1;
const CREATE: &str = ".creating-";
const REMOVE: &str = ".removed-";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    staging_bytes: u64,
    jobs: u32,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Queued,
    Fetching,
    Publishing,
    Ready,
    Cancelled,
}

impl State {
    pub(super) fn is_terminal(self) -> bool {
        matches!(self, Self::Ready | Self::Cancelled)
    }

    pub(super) fn is_active(self) -> bool {
        !self.is_terminal()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Job {
    version: u16,
    pub(super) id: ObjectId,
    pub(super) object: ObjectId,
    pub(super) download: Download,
    pub(super) state: State,
    pub(super) fault: Option<Fault>,
    sequence: u64,
    pub(super) received: u64,
    pub(super) resume: Option<Resume>,
    released: bool,
}

impl Job {
    pub(super) fn view(&self) -> serde_json::Value {
        let state = if self.fault.is_some() && self.state.is_active() {
            serde_json::json!("failed")
        } else {
            serde_json::json!(self.state)
        };
        serde_json::json!({
            "id": self.id,
            "state": state,
            "received_bytes": self.received,
            "max_bytes": self.download.max_bytes,
            "fault": self.fault,
            "object_id": (self.state == State::Ready).then_some(self.object),
        })
    }

    pub(super) fn ensure_active(&self) -> Result<(), Fault> {
        if self.state.is_active() && self.fault.is_none() {
            Ok(())
        } else {
            Err(Fault::Cancelled)
        }
    }

    fn reserve(&self) -> Result<u64, Fault> {
        if self.released {
            Ok(0)
        } else {
            self.download.reserve().ok_or(Fault::Storage)
        }
    }

    fn load(dir: &Path) -> Result<Self, Fault> {
        let file = match File::open(dir.join("job.json")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(Fault::NotFound),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(16_385).read_to_end(&mut bytes)?;
        if bytes.len() > 16_384 {
            return Err(Fault::Storage);
        }
        let job: Self = serde_json::from_slice(&bytes).map_err(|_| Fault::Storage)?;
        if job.version != VERSION || job.received > job.download.max_bytes {
            return Err(Fault::Storage);
        }
        Ok(job)
    }

    fn write(&self, dir: &Path) -> Result<(), Fault> {
        let next = dir.join("job.next");
        let mut file = File::create(&next)?;
        serde_json::to_writer(&mut file, self).map_err(|_| Fault::Storage)?;
        file.sync_all()?;
        fs::rename(next, dir.join("job.json"))?;
        sync(dir)?;
        Ok(())
    }
}

pub(super) struct Queue {
    root: PathBuf,
    policy: Policy,
}

impl Queue {
    pub(super) fn for_home(home: &Path) -> io::Result<Self> {
        let policy = crate::files::read_policy(home, "download.json")?;
        Self::open(home.join(".local/share/secret-tunnel/downloads-v1"), policy)
    }

    pub(super) fn open(root: PathBuf, policy: Policy) -> io::Result<Self> {
        if policy.staging_bytes == 0 || !(1..=64).contains(&policy.jobs) {
            return Err(io::Error::other("Invalid download staging limits"));
        }
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&root)?;
        let metadata = fs::symlink_metadata(&root)?;
        if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other("Download queue directory is not private"));
        }
        let queue = Self { root, policy };
        let _lock = queue.lock(true)?;
        for entry in queue.root.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(CREATE) || name.starts_with(REMOVE) {
                remove_dir(&entry.path())?;
            }
        }
        sync(&queue.root)?;
        Ok(queue)
    }

    fn lock(&self, write: bool) -> io::Result<File> {
        let file = lock_file(&self.root.join("queue.lock"))?;
        if write {
            file.lock()?;
        } else {
            file.lock_shared()?;
        }
        Ok(file)
    }

    pub(super) fn acquire_worker(&self) -> io::Result<File> {
        let file = lock_file(&self.root.join("worker.lock"))?;
        file.try_lock()
            .map_err(|_| io::Error::other("Download worker already running or locked"))?;
        Ok(file)
    }

    pub(super) fn dir(&self, id: ObjectId) -> PathBuf {
        self.root.join(id.to_string())
    }

    fn scan(&self) -> Result<Vec<Job>, Fault> {
        let mut jobs = Vec::new();
        for entry in self.root.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Ok(id) = ObjectId::parse_str(name) else {
                continue;
            };
            if id.to_string() != name || !entry.file_type()?.is_dir() || jobs.len() == 64 {
                return Err(Fault::Storage);
            }
            let job = Job::load(&entry.path())?;
            if job.id != id {
                return Err(Fault::Storage);
            }
            jobs.push(job);
        }
        jobs.sort_by_key(|job| (job.sequence, job.id));
        Ok(jobs)
    }

    fn reserved(jobs: &[Job]) -> Result<u64, Fault> {
        jobs.iter().try_fold(0_u64, |sum, job| {
            sum.checked_add(job.reserve()?).ok_or(Fault::Storage)
        })
    }

    pub(super) fn info(&self) -> Result<serde_json::Value, Fault> {
        let jobs = self.list()?;
        Ok(serde_json::json!({
            "version": VERSION,
            "jobs": jobs.len(),
            "max_jobs": self.policy.jobs,
            "staging_reserved_bytes": Self::reserved(&jobs)?,
            "staging_limit_bytes": self.policy.staging_bytes,
        }))
    }

    pub(super) fn snapshot(&self) -> Result<serde_json::Value, Fault> {
        let jobs = self.list()?;
        let lease = lock_file(&self.root.join("worker.lock"))?;
        let worker_running = match lease.try_lock_shared() {
            Ok(()) => false,
            Err(std::fs::TryLockError::WouldBlock) => true,
            Err(error) => return Err(Fault::from(io::Error::from(error))),
        };
        Ok(serde_json::json!({
            "version": VERSION,
            "worker_running": worker_running,
            "max_input_bytes": Download::max_input(self.staging_room(&jobs)?),
            "staging_reserved_bytes": Self::reserved(&jobs)?,
            "staging_limit_bytes": self.policy.staging_bytes,
            "jobs": jobs.iter().map(Job::view).collect::<Vec<_>>(),
        }))
    }

    pub(super) fn list(&self) -> Result<Vec<Job>, Fault> {
        let _lock = self.lock(false)?;
        self.scan()
    }

    pub(super) fn next(&self) -> Result<Option<Job>, Fault> {
        let jobs = self.list()?;
        Ok(jobs.into_iter().find(|job| {
            (job.state.is_active() && job.fault.is_none())
                || (job.state.is_terminal() && !job.released)
        }))
    }

    pub(super) fn check_space(&self, bytes: u64) -> Result<(), Fault> {
        secret_tunnel_files::space::Space::probe(&self.root)?.check(bytes)?;
        Ok(())
    }

    fn staging_room(&self, jobs: &[Job]) -> Result<u64, Fault> {
        if jobs.len() >= self.policy.jobs as usize {
            return Ok(0);
        }
        let available = self
            .policy
            .staging_bytes
            .saturating_sub(Self::reserved(jobs)?);
        // The input and its encrypted output coexist until publication.
        let pending = jobs.iter().try_fold(0u64, |sum, job| {
            Ok::<_, Fault>(sum.saturating_add(job.reserve()?.saturating_sub(job.received)))
        })?;
        // Keep queue inspection and cancellation available if the probe fails.
        let disk = secret_tunnel_files::space::Space::probe(&self.root).unwrap_or_default();
        Ok(available.min(disk.writable().saturating_sub(pending)))
    }

    pub(super) fn enqueue(&self, id: ObjectId, download: Download) -> Result<Job, Fault> {
        if id.is_nil() {
            return Err(Fault::Invalid);
        }
        let _lock = self.lock(true)?;
        let dest = self.dir(id);
        if dest.try_exists()? {
            let job = Job::load(&dest)?;
            if job.download == download {
                return Ok(job);
            }
            return Err(Fault::Conflict);
        }
        let jobs = self.scan()?;
        if download.reserve().ok_or(Fault::Limit)? > self.staging_room(&jobs)? {
            return Err(Fault::Limit);
        }
        let job = Job {
            version: VERSION,
            id,
            object: ObjectId::new_v4(),
            download,
            state: State::Queued,
            fault: None,
            sequence: jobs
                .last()
                .map(|job| job.sequence)
                .unwrap_or_default()
                .checked_add(1)
                .ok_or(Fault::Storage)?,
            received: 0,
            resume: None,
            released: false,
        };
        let staging = self.root.join(format!("{CREATE}{id}"));
        remove_dir(&staging)?;
        DirBuilder::new().mode(0o700).create(&staging)?;
        job.write(&staging)?;
        fs::rename(staging, dest)?;
        sync(&self.root)?;
        Ok(job)
    }

    pub(super) fn status(&self, id: ObjectId) -> Result<Job, Fault> {
        let _lock = self.lock(false)?;
        Job::load(&self.dir(id))
    }

    pub(super) fn change(
        &self,
        id: ObjectId,
        update: impl FnOnce(&mut Job) -> Result<(), Fault>,
    ) -> Result<Job, Fault> {
        let _lock = self.lock(true)?;
        let dir = self.dir(id);
        let mut job = Job::load(&dir)?;
        update(&mut job)?;
        job.write(&dir)?;
        Ok(job)
    }

    pub(super) fn cancel(&self, id: ObjectId) -> Result<Job, Fault> {
        self.change(id, |job| {
            if job.state == State::Ready {
                return Err(Fault::Conflict);
            }
            job.state = State::Cancelled;
            job.fault = None;
            job.resume = None;
            Ok(())
        })
    }

    pub(super) fn retry(&self, id: ObjectId) -> Result<Job, Fault> {
        self.change(id, |job| {
            if job.state.is_terminal() || job.fault.is_none() {
                return Err(Fault::Conflict);
            }
            job.fault = None;
            Ok(())
        })
    }

    pub(super) fn release(&self, job: Job) -> Result<(), Fault> {
        let dir = self.dir(job.id);
        match fs::remove_file(dir.join("input.part")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => result?,
        }
        remove_dir(&dir.join("sealed"))?;
        sync(&dir)?;
        self.change(job.id, |job| {
            job.released = true;
            Ok(())
        })?;
        Ok(())
    }

    pub(super) fn forget(&self, id: ObjectId) -> Result<(), Fault> {
        let _lock = self.lock(true)?;
        let dir = self.dir(id);
        let job = Job::load(&dir)?;
        if !job.state.is_terminal() || !job.released {
            return Err(Fault::Conflict);
        }
        let removed = self.root.join(format!("{REMOVE}{id}"));
        fs::rename(dir, &removed)?;
        sync(&self.root)?;
        remove_dir(&removed)?;
        Ok(())
    }
}

fn lock_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
}

fn sync(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}
