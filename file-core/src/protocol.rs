use crate::{CatalogPage, Failure, Info, ObjectId, ObjectSpec, Status};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

const MAX_CONTROL: usize = 4096;

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Info,
    Layout,
    SaveLayout {
        expected: ObjectSpec,
        len: u32,
    },
    Purge {
        expected: ObjectSpec,
        count: u32,
        len: u32,
    },
    List {
        after: Option<ObjectId>,
    },
    Drive {
        after: Option<ObjectId>,
    },
    Begin {
        id: ObjectId,
        spec: ObjectSpec,
    },
    BeginDrive {
        id: ObjectId,
        spec: ObjectSpec,
        len: u32,
    },
    Abort {
        id: ObjectId,
        spec: ObjectSpec,
    },
    Status {
        id: ObjectId,
    },
    Append {
        id: ObjectId,
        offset: u64,
        len: u32,
    },
    Commit {
        id: ObjectId,
    },
    Read {
        id: ObjectId,
        offset: u64,
        len: u32,
    },
    Remove {
        id: ObjectId,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "result", content = "data", rename_all = "snake_case")]
pub(crate) enum Reply {
    Info(Info),
    Layout(u32),
    LayoutSaved,
    List(CatalogPage),
    Drive(CatalogPage),
    Status(Status),
    Chunk(u32),
    Removed,
    Error(Failure),
}

pub(crate) fn read<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<Option<T>> {
    let mut length = [0; 4];
    // EOF at a frame boundary is a clean disconnect.
    match input.read_exact(&mut length[..1]) {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        result => result?,
    }
    input.read_exact(&mut length[1..])?;
    let size = u32::from_be_bytes(length) as usize;
    if size == 0 || size > MAX_CONTROL {
        return Err(io::Error::other("Invalid file-transfer frame length"));
    }
    let mut bytes = vec![0; size];
    input.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::other)
}

pub(crate) fn write(output: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > MAX_CONTROL {
        return Err(io::Error::other("File-transfer control frame is too long"));
    }
    output.write_all(&(bytes.len() as u32).to_be_bytes())?;
    output.write_all(&bytes)
}
