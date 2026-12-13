mod https;
mod queue;
#[cfg(test)]
mod tests;

use reqwest::blocking::Client;
use secret_tunnel_files::{crypto, inspect, Failure, ObjectId, Store, MAX_CHUNK};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, Instant};

use queue::{Job, Queue, State};

const CHUNK: usize = MAX_CHUNK as usize;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Fault {
    Invalid,
    NotFound,
    Conflict,
    Limit,
    Network,
    AddressPolicy,
    Source,
    Storage,
    Cancelled,
}

impl From<io::Error> for Fault {
    fn from(_: io::Error) -> Self {
        Self::Storage
    }
}

impl From<secret_tunnel_files::Error> for Fault {
    fn from(error: secret_tunnel_files::Error) -> Self {
        match error {
            secret_tunnel_files::Error::Rejected(Failure::QuotaExceeded) => Self::Limit,
            secret_tunnel_files::Error::Rejected(Failure::Conflict) => Self::Conflict,
            _ => Self::Storage,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Resume {
    url: String,
    etag: String,
    total: u64,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Download {
    url: String,
    max_bytes: u64,
    recipient: String,
}

impl Download {
    fn validated(mut self) -> Result<Self, Fault> {
        self.url = https::url(&self.url)?.to_string();
        if self.recipient.len() > 4096 {
            return Err(Fault::Invalid);
        }
        let recipient =
            crypto::pq::Recipient::from_str(&self.recipient).map_err(|_| Fault::Invalid)?;
        self.recipient = recipient.to_string();
        self.reserve().ok_or(Fault::Limit)?;
        Ok(self)
    }

    fn max_sealed(&self) -> Option<u64> {
        Self::sealed_size(self.max_bytes)
    }

    fn sealed_size(bytes: u64) -> Option<u64> {
        // One age PQ recipient, plus authenticated 64 KiB chunks and the
        // final chunk. Leave headroom for the header and payload nonce.
        let overhead = (bytes.div_ceil(65_536) + 1).checked_mul(16)?;
        bytes.checked_add(overhead)?.checked_add(16_384)
    }

    fn max_input(room: u64) -> u64 {
        // Find the exact bound including chunk tags and the age header.
        let (mut lo, mut hi) = (0, room / 2);
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if Self::sealed_size(mid).is_some_and(|size| size <= room - mid) {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }

    fn reserve(&self) -> Option<u64> {
        self.max_sealed()?.checked_add(self.max_bytes)
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Info,
    Snapshot,
    Enqueue { id: ObjectId, download: Download },
    Status { id: ObjectId },
    List,
    Cancel { id: ObjectId },
    Retry { id: ObjectId },
    Forget { id: ObjectId },
}

pub(super) fn control() -> io::Result<()> {
    let queue = Queue::for_home(&crate::files::home()?)?;
    let mut input = Vec::new();
    io::stdin().lock().take(8193).read_to_end(&mut input)?;
    if input.len() > 8192 {
        return Err(io::Error::other("Download command exceeds 8 KiB"));
    }
    let request =
        serde_json::from_slice(&input).map_err(|_| io::Error::other("Invalid download command"))?;
    let value = match request {
        Request::Info => queue.info(),
        Request::Snapshot => queue.snapshot(),
        Request::Enqueue { id, download } => download
            .validated()
            .and_then(|spec| queue.enqueue(id, spec))
            .map(|job| job.view()),
        Request::Status { id } => queue.status(id).map(|job| job.view()),
        Request::List => queue
            .list()
            .map(|jobs| serde_json::json!(jobs.iter().map(Job::view).collect::<Vec<_>>())),
        Request::Cancel { id } => queue.cancel(id).map(|job| job.view()),
        Request::Retry { id } => queue.retry(id).map(|job| job.view()),
        Request::Forget { id } => queue
            .forget(id)
            .map(|()| serde_json::json!({"removed": true})),
    };
    let reply = match value {
        Ok(value) => serde_json::json!({"ok": value}),
        Err(error) => serde_json::json!({"error": error}),
    };
    serde_json::to_writer(io::stdout().lock(), &reply).map_err(io::Error::other)
}

pub(super) fn worker() -> io::Result<()> {
    let home = crate::files::home()?;
    let queue = Queue::for_home(&home)?;
    let _worker_lock = queue.acquire_worker()?;
    crate::files::open_store(&home)?;
    let client = https::client()?;
    loop {
        if let Some(job) = queue
            .next()
            .map_err(|_| io::Error::other("Cannot read download queue"))?
        {
            // A user can change the Drive limit while this worker is idle.
            let store = crate::files::open_store(&home)?;
            execute(&queue, &store, &client, job)
                .map_err(|_| io::Error::other("Cannot persist download result"))?;
        } else {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

fn execute(queue: &Queue, store: &Store, client: &Client, job: Job) -> Result<(), Fault> {
    let dir = queue.dir(job.id);
    let sealed = dir.join("sealed/object.age");
    let id = job.id;
    if job.state.is_active() {
        let result = run(queue, store, client, &dir, job);
        if let Err(fault) = result {
            queue.change(id, |job| {
                if job.state.is_active() {
                    job.fault = Some(fault);
                }
                Ok(())
            })?;
        }
    }
    let job = queue.status(id)?;
    if job.state == State::Cancelled && sealed.try_exists()? {
        // The job may have reached the object store before cancellation.
        // Match our ciphertext before deleting anything in the other store.
        let expected = inspect(File::open(&sealed)?)?;
        match store.status(job.object) {
            Ok(status) if status.spec == expected => store.remove(job.object)?,
            Ok(_) | Err(secret_tunnel_files::Error::Rejected(Failure::NotFound)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if job.state.is_terminal() {
        queue.release(job)?;
    }
    Ok(())
}

fn run(
    queue: &Queue,
    store: &Store,
    client: &Client,
    dir: &Path,
    mut job: Job,
) -> Result<(), Fault> {
    job = queue.change(job.id, |current| {
        current.ensure_active()?;
        if current.state == State::Queued {
            current.state = State::Fetching;
        }
        Ok(())
    })?;
    let input = dir.join("input.part");
    if job.state == State::Fetching {
        job = fetch(queue, client, job, &input)?;
    }

    let id = job.id;
    let sealed_dir = dir.join("sealed");
    let sealed = sealed_dir.join("object.age");
    let spec = if sealed.try_exists()? {
        inspect(File::open(&sealed)?)?
    } else {
        remove_dir(&sealed_dir)?;
        fs::create_dir(&sealed_dir)?;
        let recipient =
            crypto::pq::Recipient::from_str(&job.download.recipient).map_err(|_| Fault::Invalid)?;
        let mut file = File::open(&input)?;
        let mut disk_full = false;
        let input = CheckedReader {
            file: &mut file,
            queue,
            id,
            next_check: 0,
            offset: 0,
            disk_full: &mut disk_full,
        };
        let encrypted = crypto::encrypt(input, &recipient, &sealed);
        if disk_full {
            return Err(Fault::Limit);
        }
        encrypted?
    };
    if spec.bytes > job.download.max_sealed().ok_or(Fault::Limit)? {
        return Err(Fault::Limit);
    }
    queue.status(id)?.ensure_active()?;
    // age encryption is randomized. A restarted publisher must reuse the
    // metadata already committed with the reservation, including old nameless jobs.
    let status = match store.status(job.object) {
        Ok(status) if status.spec == spec => status,
        Ok(_) => return Err(Fault::Conflict),
        Err(secret_tunnel_files::Error::Rejected(Failure::NotFound)) => {
            let url = https::url(&job.download.url)?;
            let basename = url.path().rsplit('/').next().unwrap_or_default();
            let name: String = percent_encoding::percent_decode_str(basename)
                .decode_utf8_lossy()
                .chars()
                .filter(|c| !c.is_control() && !matches!(c, '/' | '\\'))
                .take(120)
                .collect();
            let recipient = crypto::pq::Recipient::from_str(&job.download.recipient)
                .map_err(|_| Fault::Invalid)?;
            let metadata = crypto::DriveMetadata::from_file(
                job.object,
                spec,
                name,
                &mut File::open(&input)?,
                None,
            )?
            .seal(&recipient)?;
            store.import_sealed(job.object, spec, &metadata, &sealed)?
        }
        Err(error) => return Err(error.into()),
    };
    if !status.ready {
        let mut file = File::open(&sealed)?;
        file.seek(SeekFrom::Start(status.offset))?;
        let mut offset = status.offset;
        let mut buffer = vec![0; CHUNK];
        while offset < spec.bytes {
            queue.status(id)?.ensure_active()?;
            let len = (spec.bytes - offset).min(CHUNK as u64) as usize;
            file.read_exact(&mut buffer[..len])?;
            offset = store.append(job.object, offset, &buffer[..len])?.offset;
        }
        store.commit(job.object)?;
    }
    queue.change(id, |current| {
        current.ensure_active()?;
        current.state = State::Ready;
        current.resume = None;
        Ok(())
    })?;
    Ok(())
}

struct CheckedReader<'a> {
    file: &'a mut File,
    queue: &'a Queue,
    id: ObjectId,
    next_check: u64,
    offset: u64,
    disk_full: &'a mut bool,
}

impl Read for CheckedReader<'_> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.offset >= self.next_check {
            self.queue
                .status(self.id)
                .and_then(|job| job.ensure_active())
                .map_err(|_| io::Error::other("Download cancelled"))?;
            let remaining = self.file.metadata()?.len().saturating_sub(self.offset);
            if remaining > 0
                && self
                    .queue
                    .check_space(remaining.min(CHUNK as u64) + 65536)
                    .is_err()
            {
                *self.disk_full = true;
                return Err(io::Error::other("Disk reserve reached"));
            }
            self.next_check = self.offset + CHUNK as u64;
        }
        let read = self.file.read(data)?;
        self.offset += read as u64;
        Ok(read)
    }
}

fn fetch(queue: &Queue, client: &Client, job: Job, input: &Path) -> Result<Job, Fault> {
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(input)?;
    let offset = if file.metadata()?.len() >= job.received {
        job.received
    } else {
        0
    };
    let cap = job.download.max_bytes;
    let mut body = https::get(client, &job.download.url, job.resume.as_ref(), offset, cap)?;
    let mut written = body.offset;
    // Invalidate the old checkpoint before truncating a changed representation.
    queue.change(job.id, |current| {
        current.ensure_active()?;
        current.received = written;
        current.resume = body.resume.take();
        Ok(())
    })?;
    file.set_len(written)?;
    file.seek(SeekFrom::Start(written))?;
    let mut bytes = vec![0; 64 * 1024];
    // The per-account worker fetches one job at a time. Backpressure
    // the HTTPS reader before the next disk write and network read.
    let mut budget = secret_tunnel_files::bandwidth::RateClock::default();
    let mut durable = written;
    let deadline = Instant::now() + Duration::from_secs(3600);
    loop {
        if Instant::now() >= deadline {
            return Err(Fault::Network);
        }
        queue.status(job.id)?.ensure_active()?;
        let read = body.response.read(&mut bytes).map_err(|_| Fault::Network)?;
        if read == 0 {
            break;
        }
        written = written.checked_add(read as u64).ok_or(Fault::Limit)?;
        if written > cap || body.length.is_some_and(|expected| written > expected) {
            return Err(Fault::Limit);
        }
        let delay = budget.reserve(Instant::now(), read, crate::BACKGROUND_KIB_S);
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        queue.check_space(read as u64)?;
        file.write_all(&bytes[..read])?;
        if written - durable >= CHUNK as u64 {
            file.sync_all()?;
            queue.change(job.id, |current| {
                current.ensure_active()?;
                current.received = written;
                Ok(())
            })?;
            durable = written;
        }
    }
    if body.length.is_some_and(|expected| written != expected) {
        return Err(Fault::Network);
    }
    file.sync_all()?;
    queue.change(job.id, |current| {
        current.ensure_active()?;
        current.received = written;
        current.state = State::Publishing;
        Ok(())
    })
}

fn remove_dir(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
