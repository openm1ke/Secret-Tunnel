//! Single-owner Share store. Only this process can see its local filesystem.
//! A link and its object have the same ID. The viewer can only present a token.

use super::{sync_directory, Record, Store};
use crate::share_control::{LinkCommand, LinkReply, LinkState, ENVELOPE_ALLOWANCE, MAX_FILE};
use crate::{Error, Failure, Limits, ObjectId, ObjectSpec, Result, MAX_OBJECTS};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const INDEX: &str = "links-v1.json";
const INDEX_LIMIT: u64 = 4 * 1024 * 1024;
const STAGING_SECONDS: u64 = 24 * 3600;

pub struct ShareStorage {
    store: Store,
    max_file: u64,
    max_ttl: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    id: ObjectId,
    spec: ObjectSpec,
    token_hash: [u8; 32],
    created: u64,
    ttl: u32,
    revoked: bool,
    #[serde(default)]
    retired_at: Option<u64>,
}

impl Link {
    fn expires(&self) -> u64 {
        self.created.saturating_add(u64::from(self.ttl))
    }

    fn state(&self, now: u64) -> LinkState {
        if self.revoked {
            LinkState::Revoked
        } else if self.retired_at.is_some() || now < self.created || now >= self.expires() {
            LinkState::Expired
        } else {
            LinkState::Active
        }
    }

    fn info(&self, now: u64) -> LinkReply {
        LinkReply::Link {
            id: self.id,
            state: self.state(now),
            expires_unix: self.expires(),
        }
    }
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Failure::Storage)?
        .as_secs())
}

impl ShareStorage {
    pub fn with_host_reserve(mut self) -> Self {
        self.store = self.store.with_host_reserve(false);
        self
    }

    pub fn open(path: PathBuf, limits: Limits, max_file: u64, max_ttl: u32) -> Result<Self> {
        if !(1..=MAX_FILE).contains(&max_file) || max_ttl == 0 {
            return Err(Failure::InvalidRequest.into());
        }
        let storage = Self {
            store: Store::open(path, limits)?,
            max_file,
            max_ttl,
        };
        storage.collect()?;
        Ok(storage)
    }

    pub fn serve(&self, input: impl Read, output: impl Write) -> io::Result<()> {
        self.store.serve_share_upload(input, output, self.max_file)
    }

    // All reads and replacements are under the same store lock as abort/commit.
    fn links(&self) -> Result<Vec<Link>> {
        let path = self.store.root.join(INDEX);
        let mut file = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        (&mut file).take(INDEX_LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > INDEX_LIMIT {
            return Err(Failure::Integrity.into());
        }
        let links: Vec<Link> = serde_json::from_slice(&bytes).map_err(|_| Failure::Integrity)?;
        let mut ids = HashSet::new();
        let mut hashes = HashSet::new();
        if links.len() > MAX_OBJECTS as usize
            || links.iter().any(|link| {
                link.id.is_nil()
                    || link.ttl == 0
                    || !ids.insert(link.id)
                    || !hashes.insert(link.token_hash)
            })
        {
            return Err(Failure::Integrity.into());
        }
        Ok(links)
    }

    fn save(&self, links: &[Link]) -> Result<()> {
        let root = &self.store.root;
        let next = root.join(".links-next");
        let bytes = serde_json::to_vec(links).map_err(|_| Failure::Storage)?;
        if bytes.len() as u64 > INDEX_LIMIT {
            return Err(Failure::QuotaExceeded.into());
        }
        let mut file = File::create(&next)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(next, root.join(INDEX))?;
        sync_directory(root)?;
        Ok(())
    }

    fn ready(&self, id: ObjectId, expected: ObjectSpec) -> Result<PathBuf> {
        let dir = self.store.dir(id);
        if !dir.try_exists()? {
            return Err(Failure::NotFound.into());
        }
        let status = Record::load(&dir)?.status(&dir)?;
        if !status.ready {
            return Err(Failure::Incomplete.into());
        }
        if status.spec != expected || expected.bytes > self.max_file + ENVELOPE_ALLOWANCE {
            return Err(Failure::Conflict.into());
        }
        Ok(dir.join("object"))
    }

    pub fn manage(&self, command: LinkCommand) -> LinkReply {
        self.change(command, now)
            .unwrap_or_else(|error| LinkReply::Error {
                code: match error {
                    Error::Rejected(failure) => failure,
                    Error::Io(_) => Failure::Storage,
                },
            })
    }

    fn change(
        &self,
        command: LinkCommand,
        clock: impl FnOnce() -> Result<u64>,
    ) -> Result<LinkReply> {
        let _lock = self.store.lock(true)?;
        let mut links = self.links()?;
        let now = clock()?;
        match command {
            LinkCommand::Publish {
                id,
                spec,
                token_hash,
                ttl_seconds,
            } => {
                if id.is_nil()
                    || token_hash == [0; 32]
                    || !(1..=self.max_ttl).contains(&ttl_seconds)
                {
                    return Err(Failure::InvalidRequest.into());
                }
                self.ready(id, spec)?;
                if let Some(link) = links
                    .iter()
                    .find(|l| l.id == id || l.token_hash == token_hash)
                {
                    if link.id != id
                        || link.spec != spec
                        || link.token_hash != token_hash
                        || link.ttl != ttl_seconds
                    {
                        return Err(Failure::Conflict.into());
                    }
                    // A lost ACK must never extend the lifetime or undo revocation.
                    return Ok(link.info(now));
                }
                if links.len() >= MAX_OBJECTS as usize {
                    return Err(Failure::QuotaExceeded.into());
                }
                let link = Link {
                    id,
                    spec,
                    token_hash,
                    created: now,
                    ttl: ttl_seconds,
                    revoked: false,
                    retired_at: None,
                };
                let info = link.info(now);
                links.push(link);
                self.save(&links)?;
                Ok(info)
            }
            LinkCommand::Inspect { id } => Ok(links
                .iter()
                .find(|l| l.id == id)
                .ok_or(Failure::NotFound)?
                .info(now)),
            LinkCommand::Revoke { id } => {
                let link = links
                    .iter_mut()
                    .find(|l| l.id == id)
                    .ok_or(Failure::NotFound)?;
                link.revoked = true;
                let info = link.info(now);
                self.save(&links)?;
                Ok(info)
            }
        }
    }

    /// The open handle is the authorization point. New requests are refused
    /// after revocation, transfers already authorized may finish.
    pub fn redeem(&self, token: &[u8]) -> Result<(File, u64)> {
        self.grant(token, now)
    }

    fn grant(&self, token: &[u8], clock: impl FnOnce() -> Result<u64>) -> Result<(File, u64)> {
        if token.len() != 64
            || !token
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        {
            return Err(Failure::NotFound.into());
        }
        let hash: [u8; 32] = Sha256::digest(token).into();
        let _lock = self.store.lock(false)?;
        let links = self.links()?;
        let link = links
            .iter()
            .find(|l| l.token_hash == hash)
            .ok_or(Failure::NotFound)?;
        let object = File::open(self.ready(link.id, link.spec)?)?;
        if link.state(clock()?) != LinkState::Active {
            return Err(Failure::NotFound.into());
        }
        Ok((object, link.spec.bytes))
    }

    pub fn collect(&self) -> Result<()> {
        self.sweep(now)
    }

    fn sweep(&self, clock: impl FnOnce() -> Result<u64>) -> Result<()> {
        let _lock = self.store.lock(true)?;
        let mut links = self.links()?;
        let now = clock()?;
        let count = links.len();
        // Keep revoked/expired decisions durable until after the bytes are
        // removed. An interrupted sweep can safely be retried on startup.
        let mut changed = false;
        for link in &mut links {
            if link.retired_at.is_none() && (link.revoked || now >= link.expires()) {
                self.store.remove_locked(link.id)?;
                link.retired_at = Some(now);
                changed = true;
            }
        }
        // A delayed owner retry may re-upload the same bytes after cleanup.
        // Keep the decision for at least the original lifetime and a day of retries.
        links.retain(|l| {
            l.retired_at
                .is_none_or(|t| now < l.expires() || now.saturating_sub(t) < STAGING_SECONDS)
        });
        if changed || links.len() != count {
            self.save(&links)?;
        }
        let linked: HashSet<_> = links
            .iter()
            .filter(|l| l.retired_at.is_none())
            .map(|l| l.id)
            .collect();
        for entry in self.store.root.read_dir()? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(id) = ObjectId::parse_str(&name) else {
                continue;
            };
            if name != id.to_string() || !entry.file_type()?.is_dir() {
                return Err(Failure::Integrity.into());
            }
            if linked.contains(&id) {
                continue;
            }
            let dir = entry.path();
            let ready = dir.join("object");
            let path = if ready.try_exists()? {
                ready
            } else {
                dir.join("record.json")
            };
            let modified = fs::metadata(path)?
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map_err(|_| Failure::Integrity)?
                .as_secs();
            if now.saturating_sub(modified) >= STAGING_SECONDS {
                self.store.remove_locked(id)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{inspect, ObjectSpec};

    fn setup() -> (tempfile::TempDir, ShareStorage, ObjectId, ObjectSpec) {
        let tmp = tempfile::tempdir().unwrap();
        let storage = reopen(&tmp);
        let id = ObjectId::new_v4();
        let spec = inspect(b"snapshot".as_slice()).unwrap();
        storage.store.begin(id, spec).unwrap();
        (tmp, storage, id, spec)
    }

    fn reopen(tmp: &tempfile::TempDir) -> ShareStorage {
        ShareStorage::open(
            tmp.path().join("share"),
            Limits {
                bytes: 64,
                objects: 4,
            },
            64,
            3600,
        )
        .unwrap()
    }

    fn publish(id: ObjectId, spec: ObjectSpec, ttl_seconds: u32) -> LinkCommand {
        LinkCommand::Publish {
            id,
            spec,
            token_hash: Sha256::digest([b'a'; 64]).into(),
            ttl_seconds,
        }
    }

    #[test]
    fn publication_requires_a_committed_snapshot_and_retries_never_extend_ttl() {
        let (_tmp, s, id, spec) = setup();
        let at = now().unwrap();
        assert_eq!(
            s.manage(publish(id, spec, 60)),
            LinkReply::Error {
                code: Failure::Incomplete
            }
        );
        s.store.append(id, 0, b"snapshot").unwrap();
        s.store.commit(id).unwrap();
        for ttl in [0, 3601] {
            assert_eq!(
                s.manage(publish(id, spec, ttl)),
                LinkReply::Error {
                    code: Failure::InvalidRequest
                }
            );
        }
        let reply = s.change(publish(id, spec, 60), || Ok(at)).unwrap();
        assert_eq!(
            reply,
            LinkReply::Link {
                id,
                state: LinkState::Active,
                expires_unix: at + 60
            }
        );
        assert_eq!(
            s.change(publish(id, spec, 60), || Ok(at + 50)).unwrap(),
            reply
        );
        assert_eq!(
            s.manage(publish(id, spec, 61)),
            LinkReply::Error {
                code: Failure::Conflict
            }
        );
        let next = ObjectId::new_v4();
        s.store.begin(next, spec).unwrap();
        s.store.append(next, 0, b"snapshot").unwrap();
        s.store.commit(next).unwrap();
        assert_eq!(
            s.manage(publish(next, spec, 60)),
            LinkReply::Error {
                code: Failure::Conflict
            }
        );
        assert!(s.grant(&[b'a'; 64], || Ok(at + 59)).is_ok());
        assert!(s.grant(&[b'a'; 64], || Ok(at + 60)).is_err());
        assert!(s.grant(&[b'a'; 64], || Ok(at - 1)).is_err());
        assert_eq!(
            s.change(publish(id, spec, 60), || Ok(at + 60)).unwrap(),
            LinkReply::Link {
                id,
                state: LinkState::Expired,
                expires_unix: at + 60
            }
        );
        s.sweep(|| Ok(at + 61)).unwrap();
        assert_eq!(s.store.info().unwrap().usage.objects, 1);
        assert!(s.store.status(next).unwrap().ready);
    }

    #[test]
    fn revocation_survives_restart_but_does_not_break_an_existing_grant() {
        let (tmp, s, id, spec) = setup();
        s.store.append(id, 0, b"snapshot").unwrap();
        s.store.commit(id).unwrap();
        let grant = s.manage(publish(id, spec, 600));
        drop(s);
        let s = reopen(&tmp);
        assert_eq!(s.manage(LinkCommand::Inspect { id }), grant);
        let token = [b'a'; 64];
        assert!(!fs::read_to_string(s.store.root.join(INDEX))
            .unwrap()
            .contains(&"a".repeat(64)));
        assert!(s.redeem(&[b'b'; 64]).is_err());
        assert!(s.redeem(&[b'A'; 64]).is_err());
        let (mut file, len) = s.redeem(&token).unwrap();
        let revoked = s.manage(LinkCommand::Revoke { id });
        assert!(matches!(
            revoked,
            LinkReply::Link {
                state: LinkState::Revoked,
                ..
            }
        ));
        assert_eq!(s.manage(publish(id, spec, 600)), revoked);
        assert!(s.redeem(&token).is_err());
        drop(s);
        let s = reopen(&tmp);
        assert!(s.redeem(&token).is_err());
        assert_eq!(
            s.manage(publish(id, spec, 600)),
            LinkReply::Error {
                code: Failure::NotFound
            }
        );
        assert_eq!(s.store.info().unwrap().usage.reserved_bytes, 0);
        s.store.begin(id, spec).unwrap();
        s.store.append(id, 0, b"snapshot").unwrap();
        s.store.commit(id).unwrap();
        assert_eq!(s.manage(publish(id, spec, 600)), revoked);
        assert!(s.redeem(&token).is_err());
        let other = ObjectId::new_v4();
        s.store.begin(other, spec).unwrap();
        s.store.append(other, 0, b"snapshot").unwrap();
        s.store.commit(other).unwrap();
        assert_eq!(
            s.manage(publish(other, spec, 600)),
            LinkReply::Error {
                code: Failure::Conflict
            }
        );
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        assert_eq!(len, 8);
        assert_eq!(bytes, b"snapshot");
    }

    #[test]
    fn cleanup_preserves_live_links_and_refuses_a_corrupt_index() {
        let (_tmp, s, id, spec) = setup();
        let pending = ObjectId::new_v4();
        s.store.begin(pending, spec).unwrap();
        s.store.append(id, 0, b"snapshot").unwrap();
        s.store.commit(id).unwrap();
        let later = now().unwrap() + STAGING_SECONDS + 5;
        s.change(publish(id, spec, 60), || Ok(later)).unwrap();
        s.sweep(|| Ok(later + 1)).unwrap();
        assert!(s.store.status(pending).is_err());
        assert!(s.store.status(id).unwrap().ready);
        fs::write(s.store.root.join(INDEX), b"broken").unwrap();
        assert!(s.collect().is_err());
        assert!(s.redeem(&[b'a'; 64]).is_err());
        assert!(s.store.status(id).unwrap().ready);
    }
}
