//! Client-side file encryption using the age v1 format.

pub use age::{pq, secrecy, Identity, Recipient};

use crate::{atomic_output, inspect, Failure, ObjectId, ObjectSpec, Result, MAX_METADATA};
use age::{Decryptor, Encryptor};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const MAX_HEADER: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
pub struct DriveMetadata {
    version: u16,
    id: ObjectId,
    pub spec: ObjectSpec,
    pub name: String,
    #[serde(default)]
    pub original_bytes: Option<u64>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub folder: Option<ObjectId>,
}

impl DriveMetadata {
    pub fn from_file(
        id: ObjectId,
        spec: ObjectSpec,
        name: String,
        file: &mut File,
        folder: Option<ObjectId>,
    ) -> Result<Self> {
        let length = file.metadata()?.len();
        let mut header = [0; 32];
        file.rewind()?;
        let count = length.min(header.len() as u64) as usize;
        let prefix = &mut header[..count];
        file.read_exact(prefix)?;
        Ok(Self {
            version: 1,
            id,
            spec,
            name,
            original_bytes: Some(length),
            signature: signature(prefix).map(str::to_owned),
            folder,
        })
    }

    pub fn seal(&self, recipient: &pq::Recipient) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|_| Failure::InvalidRequest)?;
        let encrypted = age::encrypt(recipient, &bytes).map_err(|_| Failure::Integrity)?;
        if encrypted.len() > MAX_METADATA {
            return Err(Failure::InvalidRequest.into());
        }
        Ok(encrypted)
    }

    pub fn open(id: ObjectId, encrypted: &[u8], identity: &pq::Identity) -> Result<Self> {
        if encrypted.len() > MAX_METADATA {
            return Err(Failure::InvalidRequest.into());
        }
        let bytes = age::decrypt(identity, encrypted).map_err(|_| Failure::Integrity)?;
        let value: Self = serde_json::from_slice(&bytes).map_err(|_| Failure::Integrity)?;
        if value.version != 1 || value.id != id {
            return Err(Failure::Integrity.into());
        }
        Ok(value)
    }
}

pub fn seal_layout(bytes: &[u8], recipient: &pq::Recipient) -> Result<Vec<u8>> {
    let encrypted = age::encrypt(recipient, bytes).map_err(|_| Failure::Integrity)?;
    if encrypted.len() > crate::MAX_LAYOUT {
        return Err(Failure::QuotaExceeded.into());
    }
    Ok(encrypted)
}

pub fn open_layout(bytes: &[u8], identity: &pq::Identity) -> Result<Vec<u8>> {
    if bytes.len() > crate::MAX_LAYOUT {
        return Err(Failure::InvalidRequest.into());
    }
    age::decrypt(identity, bytes).map_err(|_| Failure::Integrity.into())
}

// Keep only a display hint inside encrypted metadata. Never store the raw prefix.
fn signature(prefix: &[u8]) -> Option<&'static str> {
    let formats: &[(&[u8], &str)] = &[
        (b"%PDF-", "pdf"),
        (b"\x89PNG\r\n\x1a\n", "png"),
        (b"\xff\xd8\xff", "jpg"),
        (b"GIF87a", "gif"),
        (b"GIF89a", "gif"),
        (b"PK\x03\x04", "zip"),
        (b"PK\x05\x06", "zip"),
        (b"7z\xbc\xaf\x27\x1c", "7z"),
        (b"Rar!\x1a\x07", "rar"),
        (b"\x1f\x8b\x08", "gz"),
        (b"ID3", "mp3"),
        (b"fLaC", "flac"),
        (b"OggS", "ogg"),
        (b"SQLite format 3\0", "sqlite"),
    ];
    if prefix.starts_with(b"RIFF") {
        return match prefix.get(8..12)? {
            b"WEBP" => Some("webp"),
            b"WAVE" => Some("wav"),
            b"AVI " => Some("avi"),
            _ => None,
        };
    }
    if prefix.get(4..8) == Some(b"ftyp") {
        return match prefix.get(8..12)? {
            b"avif" | b"avis" => Some("avif"),
            b"heic" | b"heix" | b"mif1" => Some("heic"),
            b"M4A " => Some("m4a"),
            b"qt  " => Some("mov"),
            b"isom" | b"mp41" | b"mp42" | b"avc1" => Some("mp4"),
            _ => None,
        };
    }
    formats
        .iter()
        .find_map(|(magic, kind)| prefix.starts_with(magic).then_some(*kind))
}

pub fn encrypt(
    mut input: impl Read,
    recipient: &dyn Recipient,
    destination: &Path,
) -> Result<ObjectSpec> {
    atomic_output(destination, |temp| {
        let encryptor = Encryptor::with_recipients(std::iter::once(recipient))
            .map_err(|_| Failure::Integrity)?;
        let mut output = encryptor.wrap_output(temp.as_file_mut())?;
        io::copy(&mut input, &mut output)?;
        let file = output.finish()?;
        file.seek(SeekFrom::Start(0))?;
        Ok(inspect(file)?)
    })
}

/// A file is published only after the final authenticated age chunk is read.
pub fn decrypt(input: impl Read, identity: &dyn Identity, destination: &Path) -> Result<()> {
    with_decrypted(input, identity, |mut plaintext| {
        atomic_output(destination, |temp| {
            io::copy(&mut plaintext, temp)?;
            Ok(())
        })
    })
}

pub(crate) fn with_decrypted<T>(
    input: impl Read,
    identity: &dyn Identity,
    consume: impl FnOnce(&mut dyn Read) -> Result<T>,
) -> Result<T> {
    let header_budget = Cell::new(Some(MAX_HEADER));
    let input = HeaderReader {
        input,
        budget: &header_budget,
    };
    let decryptor =
        Decryptor::new_buffered(BufReader::new(input)).map_err(|_| Failure::Integrity)?;
    header_budget.set(None);
    let mut plaintext = decryptor
        .decrypt(std::iter::once(identity))
        .map_err(|_| Failure::Integrity)?;
    consume(&mut plaintext)
}

struct HeaderReader<'a, R> {
    input: R,
    budget: &'a Cell<Option<usize>>,
}

impl<R: Read> Read for HeaderReader<'_, R> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if let Some(budget) = self.budget.get() {
            let len = data.len().min(budget);
            let count = self.input.read(&mut data[..len])?;
            self.budget.set(Some(budget - count));
            Ok(count)
        } else {
            self.input.read(data)
        }
    }
}

/// Export the local PQ identity as a password-protected age file.
pub fn backup_identity(
    identity: &pq::Identity,
    passphrase: secrecy::SecretString,
    destination: &Path,
) -> Result<()> {
    use secrecy::ExposeSecret;
    use std::io::Write;

    // Use the same portable work factor on export and restore.
    let mut recipient = age::scrypt::Recipient::new(passphrase);
    recipient.set_work_factor(17);
    atomic_output(destination, |temp| {
        let encryptor = Encryptor::with_recipients(std::iter::once(&recipient as &dyn Recipient))
            .map_err(|_| Failure::Integrity)?;
        let mut output = encryptor.wrap_output(temp.as_file_mut())?;
        let key = identity.to_string();
        output.write_all(key.expose_secret().as_bytes())?;
        output.finish()?;
        Ok(())
    })
}

pub fn restore_identity(
    input: impl Read,
    passphrase: secrecy::SecretString,
) -> Result<pq::Identity> {
    use zeroize::Zeroizing;

    let mut bytes = Vec::new();
    input.take(16_385).read_to_end(&mut bytes)?;
    if bytes.len() > 16_384 {
        return Err(Failure::InvalidRequest.into());
    }
    let decryptor = Decryptor::new_buffered(bytes.as_slice()).map_err(|_| Failure::Integrity)?;
    let mut identity = age::scrypt::Identity::new(passphrase);
    identity.set_max_work_factor(17);
    let mut plaintext = Zeroizing::new(Vec::new());
    decryptor
        .decrypt(std::iter::once(&identity as &dyn Identity))
        .map_err(|_| Failure::Integrity)?
        .take(4097)
        .read_to_end(&mut plaintext)?;
    if plaintext.len() > 4096 {
        return Err(Failure::InvalidRequest.into());
    }
    std::str::from_utf8(&plaintext)
        .map_err(|_| Failure::Integrity)?
        .parse()
        .map_err(|_| Failure::Integrity.into())
}
