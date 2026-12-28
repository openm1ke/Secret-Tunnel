// Card metadata is independent of authorized_keys and never consulted for authorization.
use super::*;
use ring::signature::{UnparsedPublicKey, ED25519};

pub(super) fn path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join(format!(".st-card-{id}"))
}

pub(super) fn challenge<'a>(row: &'a Entry<'_>) -> io::Result<&'a str> {
    let (prefix, _) = row.raw.split_once(MARK).ok_or_else(deny)?;
    blob(prefix.rsplit_once("\" ").ok_or_else(deny)?.1)
}

fn verify(row: &Entry, key: &str, signature: &str) -> io::Result<()> {
    let public = STANDARD.decode(key).map_err(|_| deny())?;
    require(public.len() == 32 && STANDARD.encode(&public) == key)?;
    let message = installation_message(&row.device.id, challenge(row)?);
    UnparsedPublicKey::new(&ED25519, public)
        .verify(
            message.as_bytes(),
            &STANDARD.decode(signature).map_err(|_| deny())?,
        )
        .map_err(|_| deny())
}

pub(super) fn read_key(dir: &Path, row: &Entry) -> Option<String> {
    if row.device.relay.is_some() || row.device.expires.is_some() {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path(dir, &row.device.id))
        .ok()?;
    let meta = file.metadata().ok()?;
    check_meta(&meta).ok()?;
    if !meta.is_file() || meta.len() > 160 {
        return None;
    }
    let mut data = String::new();
    file.take(161).read_to_string(&mut data).ok()?;
    let (key, signature) = data.split_once(' ')?;
    verify(row, key, signature).ok()?;
    Some(key.into())
}

pub(super) fn link(dir: &Path, grant: &str, key: &str, signature: &str) -> io::Result<()> {
    let _guard = registry_lock(dir)?;
    let raw = read(dir)?;
    let rows = entries(&raw)?;
    let actor = control::actor(&rows, Some(grant))?.ok_or_else(deny)?;
    require(actor.relay.is_none())?;
    let row = rows
        .iter()
        .find(|r| r.device.id == grant)
        .ok_or_else(deny)?;
    verify(row, key, signature)?;
    if let Some(existing) = read_key(dir, row) {
        return require(existing == key);
    }
    let tmp = dir.join(format!(".st-card-tmp-{}", id()?));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        write!(file, "{key} {signature}")?;
        file.sync_all()?;
        fs::hard_link(&tmp, path(dir, grant))
    })();
    let _ = fs::remove_file(tmp);
    result
}
