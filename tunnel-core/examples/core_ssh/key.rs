use russh::keys::ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey};
use std::fs::OpenOptions;
use std::io::Write;

pub fn fixture(path: &str, phrase: &[u8]) -> Result<String, Box<dyn std::error::Error>> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let public = key.public_key().to_openssh()?;
    let pin = key.public_key().fingerprint(HashAlg::Sha256);
    let key = if phrase.is_empty() {
        key
    } else {
        key.encrypt(&mut rand::rng(), phrase)?
    };
    let encoded = key.to_openssh(LineEnding::LF)?;
    options.open(path)?.write_all(encoded.as_bytes())?;
    writeln!(options.open(format!("{path}.pub"))?, "{public}")?;
    Ok(pin.to_string())
}
