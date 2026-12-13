//! Prepare one immutable Drive snapshot locally. Stage only its encrypted bytes.

use crate::crypto::{self, DriveMetadata};
use crate::{inspect, Failure, ObjectSpec, Result};
use age::pq;
use age::secrecy::{ExposeSecret, SecretString};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use zeroize::Zeroizing;

pub use crate::share_control::MAX_FILE;
const MAX_DRIVE: u64 = MAX_FILE + 64 * 1024;
const MAGIC: &[u8] = b"STSHARE1";

/// Only spec and token_hash belong in a publication request. Never log the fragment.
pub struct Snapshot {
    pub spec: ObjectSpec,
    pub token_hash: [u8; 32],
    original_bytes: u64,
    token: SecretString,
    key: SecretString,
}

// Borrow secret strings directly from a zeroizing plaintext buffer instead
// of deriving Serialize/Debug for Snapshot or cloning its bearer and key.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recovery<'a, T> {
    format: u8,
    spec: ObjectSpec,
    original_bytes: u64,
    token: &'a str,
    key: &'a str,
    context: T,
}

impl Snapshot {
    /// Local-only record. Persist this before the first SSH upload, so a
    /// lost publish acknowledgement does not strand a live link.
    pub fn protect<T: Serialize>(&self, recipient: &pq::Recipient, context: &T) -> Result<Vec<u8>> {
        let record = Recovery {
            format: 1,
            spec: self.spec,
            original_bytes: self.original_bytes,
            token: self.token.expose_secret(),
            key: self.key.expose_secret(),
            context,
        };
        let bytes = Zeroizing::new(serde_json::to_vec(&record).map_err(|_| Failure::Storage)?);
        crypto::seal_layout(&bytes, recipient)
    }

    pub fn recover<T: DeserializeOwned>(record: &[u8], owner: &pq::Identity) -> Result<(Self, T)> {
        let bytes = Zeroizing::new(crypto::open_layout(record, owner)?);
        let saved: Recovery<'_, T> = serde_json::from_slice(&bytes).map_err(|_| Failure::Integrity)?;
        if saved.format != 1
            || saved.original_bytes > MAX_FILE
            || !(1..=MAX_FILE + crate::share_control::ENVELOPE_ALLOWANCE).contains(&saved.spec.bytes)
            || saved.token.len() != 64
            || !saved.token.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(Failure::Integrity.into());
        }
        let key = saved.key.parse::<pq::Identity>().map_err(|_| Failure::Integrity)?;
        Ok((Self {
            spec: saved.spec,
            token_hash: Sha256::digest(saved.token.as_bytes()).into(),
            original_bytes: saved.original_bytes,
            token: SecretString::from(saved.token),
            key: key.to_string(),
        }, saved.context))
    }

    /// Retry with the same operation ID, snapshot and encrypted spool. Never
    /// send a replaced local file, the read token or the decryption key.
    pub fn stage<R: Read, W: std::io::Write>(
        &self,
        client: &mut crate::Client<R, W>,
        id: crate::ObjectId,
        source: impl Read,
        status: &crate::share_control::Status,
        progress: impl FnMut(u64) -> std::io::Result<()>,
    ) -> Result<()> {
        let crate::share_control::Status::Online {
            max_file_bytes,
            upload: Some(limits),
            ..
        } = status
        else {
            return Err(Failure::Incompatible.into());
        };
        if self.original_bytes > (*max_file_bytes).min(MAX_FILE)
            || self.spec.bytes > MAX_FILE + crate::share_control::ENVELOPE_ALLOWANCE
            || self.spec.bytes > limits.bytes
        {
            return Err(Failure::QuotaExceeded.into());
        }
        let info = client.info()?;
        if info.limits != *limits || info.catalog || info.drive || info.folders || info.recycle {
            return Err(Failure::Incompatible.into());
        }
        let mut cipher = Vec::with_capacity(self.spec.bytes as usize + 1);
        source.take(self.spec.bytes + 1).read_to_end(&mut cipher)?;
        if inspect(&cipher[..])? != self.spec {
            return Err(Failure::Integrity.into());
        }
        client.upload_with_progress(id, self.spec, std::io::Cursor::new(cipher), &[], progress)
    }

    /// Pass the server's absolute expiration time after successful publication.
    pub fn fragment(&self, expires_unix: u64) -> SecretString {
        format!(
            "#v=1&token={}&key={}&sha256={}&bytes={}&expires={}",
            self.token.expose_secret(),
            self.key.expose_secret(),
            hex(&self.spec.sha256),
            self.spec.bytes,
            expires_unix,
        )
        .into()
    }
}

fn hex(input: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(input.len() * 2);
    for byte in input {
        write!(result, "{byte:02x}").expect("writing to a String");
    }
    result
}

fn safe_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 240 || name.trim() != name || name.ends_with('.') {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
    }) {
        return false;
    }
    !name.chars().any(|c| {
        c.is_control() || r#"\/:*?"<>|"#.contains(c) ||
        matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    })
}

/// Use metadata already authenticated with DriveMetadata::open. Read exactly the
/// verified ciphertext once so a changed spool cannot substitute a different version.
pub fn prepare(
    source: impl Read,
    metadata: &DriveMetadata,
    owner: &pq::Identity,
    destination: &Path,
) -> Result<Snapshot> {
    let name = &metadata.name;
    if !safe_name(name) {
        return Err(Failure::InvalidRequest.into());
    }
    if metadata.spec.bytes > MAX_DRIVE || metadata.original_bytes.is_some_and(|n| n > MAX_FILE) {
        return Err(Failure::QuotaExceeded.into());
    }
    let mut ciphertext = Vec::with_capacity(metadata.spec.bytes as usize + 1);
    source
        .take(metadata.spec.bytes + 1)
        .read_to_end(&mut ciphertext)?;
    if inspect(&ciphertext[..])? != metadata.spec {
        return Err(Failure::Integrity.into());
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(ciphertext.len()));
    crypto::with_decrypted(&ciphertext[..], owner, |input| {
        input.take(MAX_FILE + 1).read_to_end(&mut plain)?;
        Ok(())
    })?;
    drop(ciphertext);
    if plain.len() as u64 > MAX_FILE {
        return Err(Failure::QuotaExceeded.into());
    }
    if metadata
        .original_bytes
        .is_some_and(|n| n != plain.len() as u64)
    {
        return Err(Failure::Integrity.into());
    }

    let key = pq::Identity::generate();
    let mut random = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *random).map_err(|_| Failure::Storage)?;
    let token = SecretString::from(hex(&*random));
    let token_hash = Sha256::digest(token.expose_secret().as_bytes()).into();

    // Only the framing is ours. age authenticates the complete name and payload.
    let mut frame = Zeroizing::new(Vec::with_capacity(14 + name.len()));
    frame.extend_from_slice(MAGIC);
    frame.extend_from_slice(&(name.len() as u16).to_be_bytes());
    frame.extend_from_slice(&(plain.len() as u32).to_be_bytes());
    frame.extend_from_slice(name.as_bytes());
    let spec = crypto::encrypt(
        frame.as_slice().chain(plain.as_slice()),
        &key.to_public(),
        destination,
    )?;
    Ok(Snapshot {
        spec,
        token_hash,
        original_bytes: plain.len() as u64,
        token,
        key: key.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, ObjectId};
    use std::fs;
    use std::io::{Seek, Write};
    use tempfile::tempdir;

    fn drive(owner: &pq::Identity) -> (DriveMetadata, Vec<u8>) {
        let data = b"payload";
        let recipient = owner.to_public();
        let cipher = age::encrypt(&recipient, data).unwrap();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(data).unwrap();
        file.rewind().unwrap();
        let id = ObjectId::new_v4();
        let meta = DriveMetadata::from_file(
            id,
            inspect(&cipher[..]).unwrap(),
            "Май.zip".into(),
            &mut file,
            None,
        )
        .unwrap();
        let sealed = meta.seal(&recipient).unwrap();
        (DriveMetadata::open(id, &sealed, owner).unwrap(), cipher)
    }

    #[test]
    fn encrypted_resume_record_keeps_the_same_capability_and_rejects_another_owner() {
        let dir = tempdir().unwrap();
        let owner = pq::Identity::generate();
        let (metadata, source) = drive(&owner);
        let snapshot = prepare(&source[..], &metadata, &owner, &dir.path().join("sealed")).unwrap();
        let mut record = snapshot.protect(&owner.to_public(), &"fixture").unwrap();
        for value in [snapshot.key.expose_secret(), snapshot.token.expose_secret(), "fixture"] {
            assert!(!record.windows(value.len()).any(|s| s == value.as_bytes()));
        }
        let (restored, name) = Snapshot::recover::<String>(&record, &owner).unwrap();
        assert_eq!(name, "fixture");
        assert_eq!(restored.spec, snapshot.spec);
        assert!(restored.fragment(777).expose_secret() == snapshot.fragment(777).expose_secret());
        assert!(Snapshot::recover::<String>(&record, &pq::Identity::generate()).is_err());
        *record.last_mut().unwrap() ^= 1;
        assert!(Snapshot::recover::<String>(&record, &owner).is_err());
    }

    #[test]
    fn each_recipient_gets_one_version_and_an_independent_capability() {
        let dir = tempdir().unwrap();
        let owner = pq::Identity::generate();
        let (meta, data) = drive(&owner);
        let path = dir.path().join("one");
        let a = prepare(&data[..], &meta, &owner, &path).unwrap();
        let b = prepare(&data[..], &meta, &owner, &dir.path().join("two")).unwrap();
        assert_ne!(a.token_hash, b.token_hash);
        assert!(a.key.expose_secret() != b.key.expose_secret());
        assert_ne!(a.spec, b.spec);
        let first = fs::read(&path).unwrap();
        assert_eq!(inspect(&first[..]).unwrap(), a.spec);
        let key = |s: &Snapshot| s.key.expose_secret().parse::<pq::Identity>().unwrap();
        assert!(age::decrypt(&key(&b), &first).is_err());
        assert!(age::decrypt(&key(&a), &data).is_err());
        assert!(age::decrypt(&owner, &first).is_err());
        let plain = age::decrypt(&key(&a), &first).unwrap();
        assert_eq!(&plain[..8], MAGIC);
        assert_eq!(&plain[14..], "Май.zippayload".as_bytes());
        assert!(prepare(&data[..], &meta, &owner, &path).is_err());
        assert!(fs::read(path).unwrap() == first);
    }

    #[test]
    fn rejected_inputs_leave_no_output() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("snapshot");
        let owner = pq::Identity::generate();
        let (mut meta, mut data) = drive(&owner);
        assert!(prepare(&data[..], &meta, &pq::Identity::generate(), &path).is_err());
        assert!(prepare(&data[1..], &meta, &owner, &path).is_err());
        data[0] ^= 1;
        assert!(prepare(&data[..], &meta, &owner, &path).is_err());
        data[0] ^= 1;
        meta.original_bytes = Some(6);
        assert!(prepare(&data[..], &meta, &owner, &path).is_err());
        meta.original_bytes = Some(MAX_FILE + 1);
        assert!(matches!(
            prepare(&data[..], &meta, &owner, &path),
            Err(Error::Rejected(Failure::QuotaExceeded))
        ));
        meta.original_bytes = None;
        meta.name = "../secret".into();
        assert!(prepare(&data[..], &meta, &owner, &path).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn portable_names() {
        for name in [
            "",
            ".",
            "..",
            "aux.dat",
            "COM1",
            "con .txt",
            "foo.",
            "foo ",
            "x:y",
            "a\\b",
            "a/b",
            "abc\u{202e}txt",
            "LPT²",
        ] {
            assert!(!safe_name(name));
        }
        assert!(!safe_name(&"я".repeat(121)));
        assert!(safe_name("Фото 12.12.2026.jpg"));
    }
}
