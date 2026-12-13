//! Versioned SSH file transfer. The storage side only sees opaque bytes.

pub mod bandwidth;
mod client;
#[cfg(feature = "crypto")]
pub mod crypto;
mod protocol;
#[cfg(feature = "share")]
pub mod share;
pub mod share_control;
#[cfg(unix)]
pub mod space;
#[cfg(unix)]
mod store;

pub use client::Client;
#[cfg(all(unix, feature = "share-storage"))]
pub use store::links::ShareStorage;
#[cfg(unix)]
pub use store::Store;
pub use uuid::Uuid as ObjectId;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::{self, Read};
use std::path::Path;
use tempfile::NamedTempFile;

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_CHUNK: u32 = 1024 * 1024;
pub const MAX_OBJECTS: u32 = 4096;
pub const CATALOG_PAGE_SIZE: usize = 32;
pub const MAX_METADATA: usize = 4096;
pub const MAX_LAYOUT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectSpec {
    pub bytes: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Status {
    pub spec: ObjectSpec,
    pub offset: u64,
    pub ready: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub bytes: u64,
    pub objects: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Usage {
    pub reserved_bytes: u64,
    pub objects: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Capacity {
    pub adaptive: bool,
    pub fixed_bytes: u64,
    pub free_bytes: u64,
    pub reserve_bytes: u64,
    pub pending_bytes: u64,
    pub available_bytes: u64,
    pub layout_available_bytes: u64,
    pub objects: u32,
    pub max_objects: u32,
    pub low_inodes: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Info {
    pub version: u16,
    pub max_chunk: u32,
    pub limits: Limits,
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<Capacity>,
    #[serde(default)]
    pub catalog: bool,
    #[serde(default)]
    pub drive: bool,
    #[serde(default)]
    pub folders: bool,
    #[serde(default)]
    pub recycle: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FileEntry {
    pub id: ObjectId,
    pub bytes: u64,
    #[serde(default)]
    pub uploaded_at: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CatalogPage {
    pub files: Vec<FileEntry>,
    pub next: Option<ObjectId>,
}

pub struct DrivePage {
    pub catalog: CatalogPage,
    /// One opaque blob per entry, empty for an object without a name.
    pub metadata: Vec<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    InvalidRequest,
    Incompatible,
    NotFound,
    Conflict,
    QuotaExceeded,
    Incomplete,
    Integrity,
    Storage,
}

#[derive(Debug)]
pub enum Error {
    Rejected(Failure),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(code) => write!(out, "File transfer: {code:?}"),
            Self::Io(error) => error.fmt(out),
        }
    }
}

impl std::error::Error for Error {}

impl From<Failure> for Error {
    fn from(code: Failure) -> Self {
        Self::Rejected(code)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn inspect(mut reader: impl Read) -> io::Result<ObjectSpec> {
    let mut sha256 = Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            break;
        }
        sha256.update(&buffer[..count]);
        bytes += count as u64;
    }
    Ok(ObjectSpec {
        bytes,
        sha256: sha256.finalize().into(),
    })
}

fn atomic_output<T>(
    destination: &Path,
    write: impl FnOnce(&mut NamedTempFile) -> Result<T>,
) -> Result<T> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut file = NamedTempFile::new_in(parent)?;
    let result = write(&mut file)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(destination)
        .map_err(|error| error.error)?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(result)
}
