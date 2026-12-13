//! Local-only Share state. An encrypted record is made durable before any
//! public action. No link secrets or filenames enter paths or JSON logs.
use super::{sha256, Target};
use crate::desktop_files::{crypto::pq, upload::sync_dir};
use secret_tunnel_files::crypto::secrecy::ExposeSecret;
use secret_tunnel_files::{share::Snapshot, share_control::LinkState, ObjectId};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const LOCAL: &str =
    "Не удалось сохранить состояние Share. Проверьте права и свободное место на устройстве.";
const KEY: &str = "Ключ файлов не подходит для журнала Share или запись повреждена.";
const MAX_RECORD: u64 = 16 * 1024;
const MAX_ENTRIES: usize = 128;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    pub id: ObjectId,
    pub name: String,
    pub created: u64,
    pub ttl: u32,
    pub expires: Option<u64>,
    pub state: Option<LinkState>,
    pub instance: String,
}

pub(super) struct Record {
    pub item: Item,
    pub snapshot: Snapshot,
}

pub(super) struct Journal {
    path: PathBuf,
    owner: pq::Identity,
    _lease: File,
}

impl Journal {
    pub fn identity(&self) -> Result<pq::Identity, String> {
        self.owner
            .to_string()
            .expose_secret()
            .parse()
            .map_err(|_| KEY.into())
    }

    pub fn open(target: &Target, owner: pq::Identity) -> Result<Self, String> {
        // Direct and multi-hop profiles of the same SSH user share this history.
        let key = serde_json::to_vec(&(&target.0.user, &target.0.host, target.0.port))
            .map_err(|_| LOCAL)?;
        let path = crate::app_config_dir("secret-tunnel")?
            .join("share-links-v1")
            .join(sha256(&key));
        Self::at(path, owner)
    }

    pub(super) fn at(path: PathBuf, owner: pq::Identity) -> Result<Self, String> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&path).map_err(|_| LOCAL)?;
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            return Err(LOCAL.into());
        }
        let lease = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path.join("lock"))
            .map_err(|_| LOCAL)?;
        lease
            .try_lock()
            .map_err(|_| "Для этого сервера уже выполняется операция Share.")?;
        Ok(Self {
            path,
            owner,
            _lease: lease,
        })
    }

    fn directory(&self, id: ObjectId) -> PathBuf {
        self.path.join(id.to_string())
    }

    pub fn payload(&self, id: ObjectId) -> PathBuf {
        self.directory(id).join("snapshot.age")
    }

    pub fn temp(&self) -> Result<tempfile::TempDir, String> {
        if self.ids()?.len() >= MAX_ENTRIES {
            return Err("Журнал Share заполнен. Уберите завершённые ссылки.".into());
        }
        tempfile::Builder::new()
            .prefix("creating-")
            .tempdir_in(&self.path)
            .map_err(|_| LOCAL.into())
    }

    fn save_at(&self, folder: &Path, record: &Record) -> Result<(), String> {
        let data = record
            .snapshot
            .protect(&self.owner.to_public(), &record.item)
            .map_err(|_| KEY)?;
        if data.len() as u64 > MAX_RECORD {
            return Err(LOCAL.into());
        }
        let mut next = tempfile::NamedTempFile::new_in(folder).map_err(|_| LOCAL)?;
        next.write_all(&data).map_err(|_| LOCAL)?;
        next.as_file().sync_all().map_err(|_| LOCAL)?;
        next.persist(folder.join("record.age")).map_err(|_| LOCAL)?;
        sync_dir(folder)
    }

    pub fn stage(&self, tmp: tempfile::TempDir, record: &Record) -> Result<(), String> {
        self.save_at(tmp.path(), record)?;
        fs::rename(tmp.path(), self.directory(record.item.id)).map_err(|_| LOCAL)?;
        sync_dir(&self.path)
    }

    pub fn finish(&self, record: &Record) -> Result<(), String> {
        self.save_at(&self.directory(record.item.id), record)?;
        // An acknowledged link needs only its small encrypted recovery record.
        let _ = fs::remove_file(self.payload(record.item.id));
        Ok(())
    }

    pub fn read(&self, id: ObjectId) -> Result<Record, String> {
        let folder = self.directory(id);
        if !fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
            return Err(KEY.into());
        }
        let path = folder.join("record.age");
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err(KEY.into());
        }
        let mut bytes = vec![];
        File::open(path)
            .map_err(|_| KEY)?
            .take(MAX_RECORD + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| KEY)?;
        if bytes.len() as u64 > MAX_RECORD {
            return Err(KEY.into());
        }
        let (snapshot, item) = Snapshot::recover::<Item>(&bytes, &self.owner).map_err(|_| KEY)?;
        if item.id != id
            || item.instance.len() != 32
            || item.name.len() > 240
            || !(1..=604800).contains(&item.ttl)
        {
            return Err(KEY.into());
        }
        Ok(Record { snapshot, item })
    }

    fn ids(&self) -> Result<Vec<ObjectId>, String> {
        let mut ids = Vec::new();
        for entry in self.path.read_dir().map_err(|_| LOCAL)? {
            let name = entry.map_err(|_| LOCAL)?.file_name();
            if let Some(id) = name.to_str().and_then(|s| ObjectId::parse_str(s).ok()) {
                ids.push(id);
                if ids.len() > MAX_ENTRIES {
                    return Err(LOCAL.into());
                }
            }
        }
        Ok(ids)
    }

    pub fn list(&self) -> Result<(Vec<Item>, usize), String> {
        let mut items = Vec::new();
        let mut unreadable = 0;
        for id in self.ids()? {
            match self.read(id) {
                Ok(record) => items.push(record.item),
                Err(_) => unreadable += 1,
            }
        }
        items.sort_by_key(|r| std::cmp::Reverse(r.created));
        Ok((items, unreadable))
    }

    pub fn forget(&self, id: ObjectId) -> Result<(), String> {
        if !matches!(
            self.read(id)?.item.state,
            Some(LinkState::Expired | LinkState::Revoked)
        ) {
            return Err("Сначала отзовите ссылку или проверьте срок действия.".into());
        }
        fs::remove_dir_all(self.directory(id)).map_err(|_| LOCAL)?;
        sync_dir(&self.path)
    }
}
