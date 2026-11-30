//! One update trust root for desktop, Android and iOS. Never trust a key from
//! a downloaded signature; a future rotation must ship in a trusted app first.
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
};

pub const KEY_ID: &str = "secret-tunnel-release-2026-01";
pub const PUBLIC_KEY_HEX: &str = include_str!("../release.pub");
pub const SUMS_NAME: &str = "SHA256SUMS.txt";
pub const SIGNATURE_NAME: &str = "SHA256SUMS.txt.sig";
pub const MAX_SUMS: usize = 64 * 1024;
pub const MAX_SIGNATURE: usize = 1024;
const FORMAT: &str = "secret-tunnel-sha256-v1";
#[cfg(feature = "signing")]
const CANDIDATE_FORMAT: &str = "secret-tunnel-candidate-sha256-v1";
const INVALID: &str = "Подпись обновления не прошла проверку. Установка отменена.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: String,
    version: String,
    key_id: String,
    signature: String,
}

pub struct VerifiedSums(BTreeMap<String, String>);

impl VerifiedSums {
    pub fn digest(&self, name: &str) -> Result<&str, String> {
        self.0
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| "Файла нет в подписанном списке обновления.".into())
    }
    pub fn digests(&self) -> &BTreeMap<String, String> {
        &self.0
    }
}

pub fn valid_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && (p.len() == 1 || !p.starts_with('0'))
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u32>().is_ok()
        })
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex<const N: usize>(text: &str) -> Result<[u8; N], String> {
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID.into());
    }
    let mut result = [0; N];
    for (i, b) in result.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| INVALID)?;
    }
    Ok(result)
}

#[cfg(test)]
fn message(version: &str, sums: &[u8]) -> Vec<u8> {
    message_for(FORMAT, version, sums)
}

fn message_for(format: &str, version: &str, sums: &[u8]) -> Vec<u8> {
    [format.as_bytes(), b"\0", version.as_bytes(), b"\0", sums].concat()
}

fn parse_sums(sums: &[u8], version: &str) -> Result<VerifiedSums, String> {
    if sums.is_empty() || sums.len() > MAX_SUMS || !valid_version(version) {
        return Err(INVALID.into());
    }
    let text = std::str::from_utf8(sums).map_err(|_| INVALID)?;
    let mut entries = BTreeMap::new();
    for line in text.lines() {
        let (hash, name) = line.split_once("  ").ok_or(INVALID)?;
        let name = name.strip_prefix("./").unwrap_or(name);
        if hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || !name.starts_with(&format!("SecretTunnel-{version}-"))
            || name.len() > 160
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            || name.contains("..")
            || entries.len() >= 32
            || entries
                .insert(name.into(), hash.to_ascii_lowercase())
                .is_some()
        {
            return Err(INVALID.into());
        }
    }
    if entries.is_empty() {
        return Err(INVALID.into());
    }
    Ok(VerifiedSums(entries))
}

fn verify_with_key(
    sums: &[u8],
    signature: &[u8],
    version: &str,
    key: &[u8; 32],
) -> Result<VerifiedSums, String> {
    verify_for_format(sums, signature, version, key, FORMAT)
}

fn verify_for_format(
    sums: &[u8],
    signature: &[u8],
    version: &str,
    key: &[u8; 32],
    format: &str,
) -> Result<VerifiedSums, String> {
    if signature.len() > MAX_SIGNATURE || sums.len() > MAX_SUMS || !valid_version(version) {
        return Err(INVALID.into());
    }
    let envelope: Envelope = serde_json::from_slice(signature).map_err(|_| INVALID)?;
    if envelope.format != format || envelope.version != version || envelope.key_id != KEY_ID {
        return Err(INVALID.into());
    }
    let key = VerifyingKey::from_bytes(key).map_err(|_| INVALID)?;
    key.verify_strict(
        &message_for(format, version, sums),
        &Signature::from_bytes(&unhex::<64>(&envelope.signature)?),
    )
    .map_err(|_| INVALID)?;
    parse_sums(sums, version)
}

pub fn verify_sums(sums: &[u8], signature: &[u8], version: &str) -> Result<VerifiedSums, String> {
    verify_with_key(
        sums,
        signature,
        version,
        &unhex::<32>(PUBLIC_KEY_HEX.trim())?,
    )
}

pub fn evidence_paths(file: &Path) -> [PathBuf; 2] {
    [SUMS_NAME, SIGNATURE_NAME].map(|suffix| {
        let mut path = file.as_os_str().to_os_string();
        path.push(".");
        path.push(suffix);
        path.into()
    })
}

fn bounded_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "Не найдены подписанные данные обновления. Скачайте файл заново.")?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(INVALID.into());
    }
    Ok(bytes)
}

/// Hash the actual bytes that will be sent over SSH, not an earlier read of the
/// same pathname. Proof files live beside each download, avoiding version races.
pub fn read_verified_file(
    file: &Path,
    version: &str,
    name: &str,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let expected = signed_digest(file, version, name)?;
    let bytes = bounded_file(file, limit)?;
    if hex(&Sha256::digest(&bytes)) != expected {
        return Err("Файл обновления изменён или повреждён. Скачайте его заново.".into());
    }
    Ok(bytes)
}

fn signed_digest(file: &Path, version: &str, name: &str) -> Result<String, String> {
    let [sums, signature] = evidence_paths(file);
    let verified = verify_sums(
        &bounded_file(&sums, MAX_SUMS)?,
        &bounded_file(&signature, MAX_SIGNATURE)?,
        version,
    )?;
    Ok(verified.digest(name)?.to_owned())
}

/// APK verification must not allocate the entire package on low-memory TVs.
pub fn verify_file(file: &Path, version: &str, name: &str, limit: u64) -> Result<(), String> {
    let expected = signed_digest(file, version, name)?;
    let mut source = std::fs::File::open(file)
        .map_err(|e| e.to_string())?
        .take(limit + 1);
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buffer = [0; 65536];
    loop {
        let length = source.read(&mut buffer).map_err(|e| e.to_string())?;
        if length == 0 {
            break;
        }
        total += length as u64;
        if total > limit {
            return Err("Недопустимый размер обновления.".into());
        }
        hash.update(&buffer[..length]);
    }
    if hex(&hash.finalize()) != expected {
        return Err("Файл обновления изменён или повреждён. Скачайте его заново.".into());
    }
    Ok(())
}

pub fn read_verified_agent(file: &Path, version: &str) -> Result<Vec<u8>, String> {
    read_verified_file(
        file,
        version,
        &format!("SecretTunnel-{version}-server-linux-x86_64.tar.gz"),
        32 * 1024 * 1024,
    )
}

pub fn verification_json(sums: &str, signature: &str, version: &str) -> String {
    match verify_sums(sums.as_bytes(), signature.as_bytes(), version) {
        Ok(sums) => serde_json::json!({"digests": sums.digests()}).to_string(),
        Err(error) => serde_json::json!({"error": error}).to_string(),
    }
}

#[cfg(feature = "signing")]
pub fn sign_sums(sums: &[u8], version: &str, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
    sign_for_format(sums, version, secret, FORMAT)
}

#[cfg(feature = "signing")]
pub fn sign_candidate_sums(
    sums: &[u8],
    version: &str,
    secret: &[u8; 32],
) -> Result<Vec<u8>, String> {
    sign_for_format(sums, version, secret, CANDIDATE_FORMAT)
}

#[cfg(feature = "signing")]
pub fn verify_candidate_sums(
    sums: &[u8],
    signature: &[u8],
    version: &str,
) -> Result<VerifiedSums, String> {
    verify_for_format(
        sums,
        signature,
        version,
        &unhex::<32>(PUBLIC_KEY_HEX.trim())?,
        CANDIDATE_FORMAT,
    )
}

#[cfg(feature = "signing")]
fn sign_for_format(
    sums: &[u8],
    version: &str,
    secret: &[u8; 32],
    format: &str,
) -> Result<Vec<u8>, String> {
    use ed25519_dalek::{Signer, SigningKey};
    parse_sums(sums, version)?;
    let key = SigningKey::from_bytes(secret);
    if hex(&key.verifying_key().to_bytes()) != PUBLIC_KEY_HEX.trim() {
        return Err("Signing key does not match the public key embedded in the apps".into());
    }
    let signature = key.sign(&message_for(format, version, sums));
    serde_json::to_vec(&Envelope {
        format: format.into(),
        version: version.into(),
        key_id: KEY_ID.into(),
        signature: hex(&signature.to_bytes()),
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    fn fixture(sums: &[u8], version: &str) -> ([u8; 32], Vec<u8>) {
        // Public RFC 8032 test vector seed, never a release credential.
        let key = SigningKey::from_bytes(
            &unhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap(),
        );
        let sig = serde_json::to_vec(&Envelope {
            format: FORMAT.into(),
            version: version.into(),
            key_id: KEY_ID.into(),
            signature: hex(&key.sign(&message(version, sums)).to_bytes()),
        })
        .unwrap();
        (key.verifying_key().to_bytes(), sig)
    }
    const SUMS: &[u8] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  ./SecretTunnel-1.2.3-android.apk\n";
    #[test]
    fn rejects_modified_list_wrong_version_key_and_signature() {
        let (key, sig) = fixture(SUMS, "1.2.3");
        assert!(verify_with_key(SUMS, &sig, "1.2.3", &key).is_ok());
        let mut changed = SUMS.to_vec();
        changed[0] = b'f';
        assert!(verify_with_key(&changed, &sig, "1.2.3", &key).is_err());
        assert!(verify_with_key(SUMS, &sig, "1.2.4", &key).is_err());
        assert!(verify_with_key(
            SUMS,
            &sig,
            "1.2.3",
            &SigningKey::from_bytes(&[7; 32]).verifying_key().to_bytes()
        )
        .is_err());
        assert!(verify_with_key(SUMS, b"{}", "1.2.3", &key).is_err());
        let mut sig: serde_json::Value = serde_json::from_slice(&sig).unwrap();
        sig["key_id"] = "attacker".into();
        assert!(verify_with_key(SUMS, &serde_json::to_vec(&sig).unwrap(), "1.2.3", &key).is_err());
    }
    #[test]
    fn rejects_ambiguous_names_paths_and_duplicate_envelope_fields() {
        for sums in [
            SUMS.repeat(2),
            SUMS[..SUMS.len() - 1]
                .iter()
                .copied()
                .chain(b"/../other\n".iter().copied())
                .collect(),
            String::from_utf8_lossy(SUMS)
                .replace("1.2.3", "1.2.4")
                .into_bytes(),
        ] {
            let (key, sig) = fixture(&sums, "1.2.3");
            assert!(verify_with_key(&sums, &sig, "1.2.3", &key).is_err());
        }
        let (key, sig) = fixture(SUMS, "1.2.3");
        let duplicate = String::from_utf8(sig)
            .unwrap()
            .replacen('{', "{\"version\":\"1.2.3\",", 1);
        assert!(verify_with_key(SUMS, duplicate.as_bytes(), "1.2.3", &key).is_err());
    }
    #[test]
    fn rejects_oversized_proofs_and_noncanonical_versions() {
        assert!(!valid_version("01.2.3"));
        assert!(!valid_version("1.2.3\n"));
        let (key, sig) = fixture(SUMS, "1.2.3");
        assert!(verify_with_key(&vec![0; MAX_SUMS + 1], &sig, "1.2.3", &key).is_err());
        assert!(verify_with_key(SUMS, &vec![0; MAX_SIGNATURE + 1], "1.2.3", &key).is_err());
    }

    #[test]
    fn signed_public_fixture_uses_the_shipped_trust_root() {
        let sums = include_bytes!("../fixtures/SHA256SUMS.txt");
        let signature = include_bytes!("../fixtures/SHA256SUMS.txt.sig");
        let verified = verify_sums(sums, signature, "0.0.0").unwrap();
        assert_eq!(
            verified
                .digest("SecretTunnel-0.0.0-security-fixture.txt")
                .unwrap(),
            hex(&Sha256::digest(include_bytes!(
                "../fixtures/SecretTunnel-0.0.0-security-fixture.txt"
            )))
        );
        assert!(verify_sums(sums, signature, "0.0.1").is_err());
    }

    #[test]
    fn candidate_signatures_cannot_authorize_stable_updates() {
        let candidate = "secret-tunnel-candidate-sha256-v1";
        let key = SigningKey::from_bytes(&[19; 32]);
        let envelope = Envelope {
            format: candidate.into(),
            version: "1.2.3".into(),
            key_id: KEY_ID.into(),
            signature: hex(&key.sign(&message_for(candidate, "1.2.3", SUMS)).to_bytes()),
        };
        let mut signature = serde_json::to_value(envelope).unwrap();
        let public = key.verifying_key().to_bytes();
        assert!(verify_for_format(
            SUMS,
            &serde_json::to_vec(&signature).unwrap(),
            "1.2.3",
            &public,
            candidate
        )
        .is_ok());
        assert!(verify_with_key(
            SUMS,
            &serde_json::to_vec(&signature).unwrap(),
            "1.2.3",
            &public
        )
        .is_err());
        signature["format"] = FORMAT.into();
        assert!(verify_with_key(
            SUMS,
            &serde_json::to_vec(&signature).unwrap(),
            "1.2.3",
            &public
        )
        .is_err());
    }

    #[test]
    fn changing_both_payload_and_checksum_cannot_bypass_the_signature() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("download.bin");
        let [sums, signature] = evidence_paths(&file);
        std::fs::write(
            &file,
            include_bytes!("../fixtures/SecretTunnel-0.0.0-security-fixture.txt"),
        )
        .unwrap();
        std::fs::write(&sums, include_bytes!("../fixtures/SHA256SUMS.txt")).unwrap();
        std::fs::write(&signature, include_bytes!("../fixtures/SHA256SUMS.txt.sig")).unwrap();
        let name = "SecretTunnel-0.0.0-security-fixture.txt";
        assert!(read_verified_file(&file, "0.0.0", name, 1024).is_ok());
        assert!(verify_file(&file, "0.0.0", name, 1024).is_ok());
        assert!(verify_file(&file, "0.0.0", name, 1).is_err());
        std::fs::write(&file, b"substituted executable").unwrap();
        assert!(read_verified_file(&file, "0.0.0", name, 1024).is_err());
        assert!(verify_file(&file, "0.0.0", name, 1024).is_err());
        std::fs::write(
            &sums,
            format!(
                "{}  ./{name}\n",
                hex(&Sha256::digest(b"substituted executable"))
            ),
        )
        .unwrap();
        assert!(read_verified_file(&file, "0.0.0", name, 1024).is_err());
        std::fs::remove_file(signature).unwrap();
        assert!(read_verified_file(&file, "0.0.0", name, 1024).is_err());
    }
}
