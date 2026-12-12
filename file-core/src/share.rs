//! SH-01. Prepare one immutable Drive snapshot locally. No server API or plaintext spool.

use crate::crypto::{self, DriveMetadata};
use crate::{inspect, Failure, ObjectSpec, Result};
use age::pq;
use age::secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use zeroize::Zeroizing;

pub const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_DRIVE: u64 = MAX_FILE + 64 * 1024;
const MAGIC: &[u8] = b"STSHARE1";

/// Only spec and token_hash belong in a publication request. Never log the fragment.
pub struct Snapshot {
    pub spec: ObjectSpec,
    pub token_hash: [u8; 32],
    token: SecretString,
    key: SecretString,
}

impl Snapshot {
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
