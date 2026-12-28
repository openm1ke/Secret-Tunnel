// An installation key signs only card associations. Never include it in profile exports.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::{io::Write, path::Path};

fn load(dir: &Path) -> Option<Ed25519KeyPair> {
    let path = dir.join("device-card-v1.pk8");
    if !path.try_exists().ok()? {
        std::fs::create_dir_all(dir).ok()?;
        let pkcs = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).ok()?;
        let mut file = tempfile::NamedTempFile::new_in(dir).ok()?;
        file.write_all(pkcs.as_ref()).ok()?;
        file.as_file().sync_all().ok()?;
        // Simultaneous reads of several servers must use the same winner.
        if let Err(e) = file.persist_noclobber(&path) {
            if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                return None;
            }
        }
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 256 {
        return None;
    }
    let bytes = zeroize::Zeroizing::new(std::fs::read(path).ok()?);
    Ed25519KeyPair::from_pkcs8(&bytes).ok()
}

pub(super) fn proof(dir: &Path, id: &str, blob: &str) -> Option<Request> {
    if !valid_id(id) || STANDARD.decode(blob).ok()?.len() != 51 {
        return None;
    }
    let pair = load(dir)?;
    let signature = pair.sign(installation_message(id, blob).as_bytes());
    Some(Request::LinkInstallation {
        key: STANDARD.encode(pair.public_key().as_ref()),
        signature: STANDARD.encode(signature.as_ref()),
    })
}

pub(super) fn migrate(
    dash: &mut Dashboard,
    dir: &Path,
    run: impl FnOnce(&Request) -> Result<(u32, String, String), String>,
) -> Option<()> {
    let state = dash.states.get_mut(&dash.me)?;
    let blob = state.link_challenge.take()?;
    let request = proof(dir, &dash.me, &blob)?;
    let (0, data, _) = run(&request).ok()? else {
        return None;
    };
    let reply = decode(&data).ok()?;
    if reply.owner || reply.devices.len() != 1 || reply.devices[0].id != dash.me {
        return None;
    }
    if let Request::LinkInstallation { key, .. } = request {
        state.installation = Some(key);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_first_use_and_reopening_share_one_key_per_installation() {
        let dir = tempfile::tempdir().unwrap();
        let key = |path: &Path| load(path).unwrap().public_key().as_ref().to_vec();
        let keys = std::thread::scope(|s| {
            let jobs: Vec<_> = (0..8).map(|_| s.spawn(|| key(dir.path()))).collect();
            jobs.into_iter()
                .map(|j| j.join().unwrap())
                .collect::<Vec<_>>()
        });
        let saved = key(dir.path());
        assert!(keys.iter().all(|k| k == &saved));
        assert_ne!(saved, key(tempfile::tempdir().unwrap().path()));
    }
}
