use ring::{
    aead, hkdf,
    rand::{SecureRandom, SystemRandom},
};
use russh::keys::ssh_key::PrivateKey;
use secret_tunnel_files::crypto::{pq, secrecy::ExposeSecret};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;
const DOMAIN: &[u8] = b"secret-tunnel/drive/ssh-wrap/v1";
pub const BAD: &str = "Ключ SSH не открывает этот Drive. Проверьте ключ конечного сервера, адрес, порт и пользователя.";
pub const INVALID: &str = "Не удалось прочитать защищённый ключ Drive. Проверьте права на ~/.config/secret-tunnel/drive-key-v1.json и целостность файла.";
const UNSUPPORTED: &str =
    "Для доступа к Drive по SSH нужен файловый ключ Ed25519, ECDSA или RSA от 2048 бит.";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyError {
    InvalidEnvelope,
    Unsupported,
    InvalidKey,
    UnwrapRejected,
}
impl KeyError {
    pub fn message(self) -> &'static str {
        match self {
            Self::InvalidEnvelope => INVALID,
            Self::Unsupported => UNSUPPORTED,
            Self::InvalidKey | Self::UnwrapRejected => BAD,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u8,
    salt: [u8; 32],
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
}

fn wrapping_key(
    private: &PrivateKey,
    salt: &[u8; 32],
    scope: &str,
) -> Result<aead::LessSafeKey, KeyError> {
    let extract = hkdf::Salt::new(hkdf::HKDF_SHA256, salt);
    let data = private.key_data();
    let secret = if let Some(pair) = data.ed25519() {
        extract.extract(&*Zeroizing::new(pair.private.to_bytes()))
    } else if let Some(pair) = data.ecdsa() {
        extract.extract(pair.private_key_bytes())
    } else if let Some(pair) = data.rsa().filter(|k| k.key_size() >= 2048) {
        extract.extract(pair.private().d().as_bytes())
    } else {
        return Err(KeyError::Unsupported);
    };
    let public = private
        .public_key()
        .to_bytes()
        .map_err(|_| KeyError::InvalidKey)?;
    let info = [DOMAIN, scope.as_bytes(), public.as_slice()];
    let key = secret
        .expand(&info, &aead::AES_256_GCM)
        .map_err(|_| KeyError::InvalidKey)?;
    Ok(aead::LessSafeKey::new(key.into()))
}

pub fn seal(ssh: &PrivateKey, scope: &str, owner: &pq::Identity) -> Result<Vec<u8>, String> {
    let rng = SystemRandom::new();
    let mut salt = [0; 32];
    let mut nonce = [0; 12];
    rng.fill(&mut salt).map_err(|_| INVALID)?;
    rng.fill(&mut nonce).map_err(|_| INVALID)?;
    let key = wrapping_key(ssh, &salt, scope).map_err(|error| error.message())?;
    let mut bytes = Zeroizing::new(owner.to_string().expose_secret().as_bytes().to_vec());
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::from(DOMAIN),
        &mut *bytes,
    )
    .map_err(|_| INVALID)?;
    serde_json::to_vec(&Envelope {
        version: 1,
        salt,
        nonce,
        ciphertext: bytes.to_vec(),
    })
    .map_err(|_| INVALID.into())
}

pub fn open(ssh: &PrivateKey, scope: &str, blob: &[u8]) -> Result<pq::Identity, String> {
    open_typed(ssh, scope, blob).map_err(|error| error.message().into())
}
pub fn open_typed(ssh: &PrivateKey, scope: &str, blob: &[u8]) -> Result<pq::Identity, KeyError> {
    if blob.len() > 2048 {
        return Err(KeyError::InvalidEnvelope);
    }
    let envelope: Envelope = serde_json::from_slice(blob).map_err(|_| KeyError::InvalidEnvelope)?;
    if envelope.version != 1 || envelope.ciphertext.len() > 256 {
        return Err(KeyError::InvalidEnvelope);
    }
    let key = wrapping_key(ssh, &envelope.salt, scope)?;
    let mut bytes = Zeroizing::new(envelope.ciphertext);
    let plain = key
        .open_in_place(
            aead::Nonce::assume_unique_for_key(envelope.nonce),
            aead::Aad::from(DOMAIN),
            &mut bytes,
        )
        .map_err(|_| KeyError::UnwrapRejected)?;
    std::str::from_utf8(plain)
        .map_err(|_| KeyError::InvalidEnvelope)?
        .parse()
        .map_err(|_| KeyError::InvalidEnvelope)
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::ssh_key::{self, private::Ed25519Keypair};
    use secret_tunnel_files::crypto;
    #[test]
    fn same_key_reencoded_opens_original_files() {
        let identity = pq::Identity::generate();
        let mut first: PrivateKey = Ed25519Keypair::from_seed(&[21; 32]).into();
        let sealed = seal(&first, "one", &identity).unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("AGE-SECRET"));
        assert_ne!(sealed, seal(&first, "one", &identity).unwrap());
        first.set_comment("different machine");
        let new_encoding = first.to_openssh(ssh_key::LineEnding::CRLF).unwrap();
        let second = PrivateKey::from_openssh(&*new_encoding).unwrap();
        let same = open(&second, "one", &sealed).unwrap();
        let bytes = crypto::seal_layout(b"existing folders", &identity.to_public()).unwrap();
        assert_eq!(
            crypto::open_layout(&bytes, &same).unwrap(),
            b"existing folders"
        );
        let other: PrivateKey = Ed25519Keypair::from_seed(&[22; 32]).into();
        assert!(open(&other, "one", &sealed).is_err());
        assert!(open(&second, "two", &sealed).is_err());
        let mut forged: Envelope = serde_json::from_slice(&sealed).unwrap();
        forged.ciphertext[0] ^= 1;
        assert!(open(&second, "one", &serde_json::to_vec(&forged).unwrap()).is_err());
        assert!(open(&second, "one", &sealed[..sealed.len() - 1]).is_err());
        assert!(open(&second, "one", &[0; 2049]).is_err());
    }
}
