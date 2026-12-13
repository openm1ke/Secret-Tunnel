use crate::bandwidth::Direction;
use crate::protocol::{self, Reply, Request};
use crate::{
    CatalogPage, DrivePage, Failure, Info, ObjectId, ObjectSpec, Result, Status, CATALOG_PAGE_SIZE,
    MAX_CHUNK, MAX_LAYOUT, MAX_METADATA, PROTOCOL_VERSION,
};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// A single ordered exchange over an already authenticated SSH channel.
/// Drop the channel and reconnect after a transport or framing error.
pub struct Client<R, W> {
    reader: R,
    writer: W,
    pace: Option<fn(Direction, usize) -> usize>,
}

impl<R: Read, W: Write> Client<R, W> {
    pub fn new(reader: R, writer: W) -> Self {
        Self {
            reader,
            writer,
            pace: None,
        }
    }

    /// Only file bodies consume the budget. The protocol stays compatible
    /// with v1 servers, including 1 MiB durable upload checkpoints.
    pub fn with_pacing(mut self, pace: fn(Direction, usize) -> usize) -> Self {
        self.pace = Some(pace);
        self
    }

    fn allowance(&self, direction: Direction, remaining: usize) -> usize {
        self.pace.map_or(remaining, |pace| {
            pace(direction, remaining).clamp(1, remaining)
        })
    }

    fn exchange(&mut self, request: Request, bytes: &[u8]) -> Result<Reply> {
        protocol::write(&mut self.writer, &request)?;
        if matches!(request, Request::Append { .. }) {
            let mut rest = bytes;
            while !rest.is_empty() {
                let count = self.allowance(Direction::Upload, rest.len());
                self.writer.write_all(&rest[..count])?;
                rest = &rest[count..];
            }
        } else {
            self.writer.write_all(bytes)?;
        }
        self.writer.flush()?;
        match protocol::read(&mut self.reader)? {
            Some(Reply::Error(code)) => Err(code.into()),
            Some(reply) => Ok(reply),
            None => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "File channel closed").into()),
        }
    }

    pub fn info(&mut self) -> Result<Info> {
        match self.exchange(Request::Info, &[])? {
            Reply::Info(info)
                if info.version == PROTOCOL_VERSION && info.max_chunk == MAX_CHUNK =>
            {
                Ok(info)
            }
            _ => Err(Failure::Incompatible.into()),
        }
    }

    pub fn list(&mut self, after: Option<ObjectId>) -> Result<CatalogPage> {
        self.catalog(after, false)
    }

    pub fn layout(&mut self) -> Result<Vec<u8>> {
        match self.exchange(Request::Layout, &[])? {
            Reply::Layout(len) if len as usize <= MAX_LAYOUT => {
                let mut bytes = vec![0; len as usize];
                self.reader.read_exact(&mut bytes)?;
                Ok(bytes)
            }
            _ => Err(Failure::Incompatible.into()),
        }
    }

    pub fn save_layout(&mut self, expected: ObjectSpec, encrypted: &[u8]) -> Result<()> {
        if encrypted.len() > MAX_LAYOUT {
            return Err(Failure::InvalidRequest.into());
        }
        let len = encrypted.len() as u32;
        match self.exchange(Request::SaveLayout { expected, len }, encrypted)? {
            Reply::LayoutSaved => Ok(()),
            _ => Err(Failure::Incompatible.into()),
        }
    }

    /// Delete one logical file and all its revisions under the same CAS as
    /// the encrypted index. A concurrent restore must never lose its content.
    pub fn purge(&mut self, expected: ObjectSpec, ids: &[ObjectId], layout: &[u8]) -> Result<()> {
        if ids.is_empty() || ids.len() > crate::MAX_OBJECTS as usize || layout.len() > MAX_LAYOUT {
            return Err(Failure::InvalidRequest.into());
        }
        let mut payload = Vec::with_capacity(ids.len() * 16 + layout.len());
        for id in ids {
            payload.extend_from_slice(id.as_bytes());
        }
        payload.extend_from_slice(layout);
        let request = Request::Purge {
            expected,
            count: ids.len() as u32,
            len: layout.len() as u32,
        };
        match self.exchange(request, &payload)? {
            Reply::Removed => Ok(()),
            _ => Err(Failure::Incompatible.into()),
        }
    }

    fn catalog(&mut self, after: Option<ObjectId>, drive: bool) -> Result<CatalogPage> {
        let request = if drive {
            Request::Drive { after }
        } else {
            Request::List { after }
        };
        let page = match self.exchange(request, &[])? {
            Reply::List(page) if !drive => page,
            Reply::Drive(page) if drive => page,
            _ => return Err(Failure::Incompatible.into()),
        };
        if page.files.len() > CATALOG_PAGE_SIZE
            || page.files.windows(2).any(|pair| pair[0].id >= pair[1].id)
            || page
                .files
                .first()
                .is_some_and(|first| after.is_some_and(|id| id >= first.id))
            || page
                .next
                .is_some_and(|next| page.files.last().is_none_or(|last| last.id != next))
        {
            return Err(Failure::Incompatible.into());
        }
        Ok(page)
    }

    pub fn drive_page(&mut self, after: Option<ObjectId>) -> Result<DrivePage> {
        let catalog = self.catalog(after, true)?;
        let mut metadata = Vec::with_capacity(catalog.files.len());
        for _ in &catalog.files {
            let mut size = [0; 4];
            self.reader.read_exact(&mut size)?;
            let len = u32::from_be_bytes(size) as usize;
            if len > MAX_METADATA {
                return Err(Failure::Incompatible.into());
            }
            let mut blob = vec![0; len];
            self.reader.read_exact(&mut blob)?;
            metadata.push(blob);
        }
        Ok(DrivePage { catalog, metadata })
    }

    fn status_reply(&mut self, request: Request, bytes: &[u8]) -> Result<Status> {
        match self.exchange(request, bytes)? {
            Reply::Status(status)
                if status.offset <= status.spec.bytes
                    && (!status.ready || status.offset == status.spec.bytes) =>
            {
                Ok(status)
            }
            _ => Err(Failure::Incompatible.into()),
        }
    }

    pub fn begin(&mut self, id: ObjectId, spec: ObjectSpec) -> Result<Status> {
        self.status_reply(Request::Begin { id, spec }, &[])
    }

    pub fn status(&mut self, id: ObjectId) -> Result<Status> {
        self.status_reply(Request::Status { id }, &[])
    }

    pub fn append(&mut self, id: ObjectId, offset: u64, bytes: &[u8]) -> Result<Status> {
        if bytes.is_empty() || bytes.len() > MAX_CHUNK as usize {
            return Err(Failure::InvalidRequest.into());
        }
        let len = bytes.len() as u32;
        self.status_reply(Request::Append { id, offset, len }, bytes)
    }

    pub fn commit(&mut self, id: ObjectId) -> Result<Status> {
        self.status_reply(Request::Commit { id }, &[])
    }

    pub fn remove(&mut self, id: ObjectId) -> Result<()> {
        match self.exchange(Request::Remove { id }, &[])? {
            Reply::Removed => Ok(()),
            _ => Err(Failure::Incompatible.into()),
        }
    }

    /// Returns a committed status if the upload finished before the abort.
    pub fn abort(&mut self, id: ObjectId, spec: ObjectSpec) -> Result<Option<Status>> {
        match self.exchange(Request::Abort { id, spec }, &[])? {
            Reply::Removed => Ok(None),
            Reply::Status(status)
                if status.ready && status.spec == spec && status.offset == spec.bytes =>
            {
                Ok(Some(status))
            }
            _ => Err(Failure::Incompatible.into()),
        }
    }

    pub fn read(&mut self, id: ObjectId, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        if buffer.is_empty() || buffer.len() > MAX_CHUNK as usize {
            return Err(Failure::InvalidRequest.into());
        }
        // Meter the request before the server sends bytes. Slowing reads
        // from the local SSH buffer alone still lets a whole window burst.
        let len = self.allowance(Direction::Download, buffer.len()) as u32;
        match self.exchange(Request::Read { id, offset, len }, &[])? {
            Reply::Chunk(received) if received <= len => {
                let len = received;
                self.reader.read_exact(&mut buffer[..len as usize])?;
                Ok(len as usize)
            }
            _ => Err(Failure::Incompatible.into()),
        }
    }

    /// Keep the same ID and input bytes across SSH reconnects.
    pub fn upload(
        &mut self,
        id: ObjectId,
        spec: ObjectSpec,
        input: impl Read + Seek,
    ) -> Result<()> {
        self.upload_with_progress(id, spec, input, &[], |_| Ok(()))
    }

    /// Progress reports only durable offsets. Stopping here leaves a resumable upload.
    pub fn upload_with_progress(
        &mut self,
        id: ObjectId,
        spec: ObjectSpec,
        mut input: impl Read + Seek,
        metadata: &[u8],
        mut progress: impl FnMut(u64) -> io::Result<()>,
    ) -> Result<()> {
        if metadata.len() > MAX_METADATA {
            return Err(Failure::InvalidRequest.into());
        }
        if input.seek(SeekFrom::End(0))? != spec.bytes {
            return Err(Failure::Integrity.into());
        }
        let status = if metadata.is_empty() {
            self.begin(id, spec)?
        } else {
            let len = metadata.len() as u32;
            self.status_reply(Request::BeginDrive { id, spec, len }, metadata)?
        };
        if status.spec != spec {
            return Err(Failure::Conflict.into());
        }
        if status.ready {
            return Ok(());
        }
        let mut offset = status.offset;
        progress(offset)?;
        input.seek(SeekFrom::Start(offset))?;
        let mut buffer = vec![0; MAX_CHUNK as usize];
        while offset < spec.bytes {
            let count = (spec.bytes - offset).min(u64::from(MAX_CHUNK)) as usize;
            input.read_exact(&mut buffer[..count])?;
            let next = self.append(id, offset, &buffer[..count])?;
            offset += count as u64;
            if next.spec != spec || next.offset != offset {
                return Err(Failure::Conflict.into());
            }
            progress(offset)?;
        }
        let status = self.commit(id)?;
        if !status.ready || status.spec != spec {
            return Err(Failure::Integrity.into());
        }
        Ok(())
    }

    /// Save a verified ciphertext copy without overwriting an existing file.
    pub fn download(
        &mut self,
        id: ObjectId,
        expected: ObjectSpec,
        destination: &Path,
    ) -> Result<()> {
        let status = self.status(id)?;
        if !status.ready {
            return Err(Failure::Incomplete.into());
        }
        if status.spec != expected {
            return Err(Failure::Integrity.into());
        }
        crate::atomic_output(destination, |output| {
            let mut buffer = vec![0; MAX_CHUNK as usize];
            let mut digest = Sha256::new();
            let mut offset = 0;
            while offset < expected.bytes {
                let count = (expected.bytes - offset).min(u64::from(MAX_CHUNK)) as usize;
                let len = self.read(id, offset, &mut buffer[..count])?;
                if len == 0 {
                    return Err(Failure::Incomplete.into());
                }
                output.write_all(&buffer[..len])?;
                digest.update(&buffer[..len]);
                offset += len as u64;
            }
            if expected.sha256 != <[u8; 32]>::from(digest.finalize()) {
                return Err(Failure::Integrity.into());
            }
            Ok(())
        })
    }
}
