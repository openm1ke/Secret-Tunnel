use super::{crypto, pq, transfer_error, DriveEntry};
use secret_tunnel_files::{ObjectId, ObjectSpec, MAX_OBJECTS};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const STALE: &str =
    "Каталог изменился на другом устройстве. Обновите список и повторите действие.";
const INVALID: &str =
    "Не удалось открыть папки Drive. Проверьте ключ файлов и целостность каталога.";
const DEPTH: &str =
    "Папку нельзя переместить в себя или во вложенную папку. Максимальная глубина — 32 уровня.";
const NAME: &str = "Введите имя до 120 символов без служебных знаков.";
const DUPLICATE: &str = "Папка с таким именем уже существует.";
const NOT_EMPTY: &str = "Сначала переместите содержимое папки.";
const LIMIT: &str = "В Drive можно создать до 1024 папок.";

#[derive(Serialize, Deserialize)]
pub(super) struct Folder {
    parent: Option<ObjectId>,
    name: String,
    created_at: u64,
}

#[derive(Serialize, Deserialize)]
struct Placement {
    parent: Option<ObjectId>,
    name: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Layout {
    version: u16,
    pub(super) folders: BTreeMap<ObjectId, Folder>,
    files: BTreeMap<ObjectId, Placement>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) trash: BTreeMap<ObjectId, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) versions: BTreeMap<ObjectId, Vec<ObjectId>>,
}

#[derive(Deserialize)]
pub(crate) struct Edit {
    pub(super) revision: ObjectSpec,
    pub(super) change: Change,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Change {
    Create {
        parent: Option<ObjectId>,
        name: String,
    },
    RenameFolder {
        id: ObjectId,
        name: String,
    },
    MoveFolder {
        id: ObjectId,
        parent: Option<ObjectId>,
    },
    RemoveFolder {
        id: ObjectId,
    },
    RenameFile {
        id: ObjectId,
        name: String,
    },
    MoveFiles {
        ids: Vec<ObjectId>,
        parent: Option<ObjectId>,
    },
    Trash {
        ids: Vec<ObjectId>,
    },
    Restore {
        ids: Vec<ObjectId>,
    },
    RestoreVersion {
        id: ObjectId,
        version: ObjectId,
    },
    TrashVersion {
        id: ObjectId,
        version: ObjectId,
    },
    // Only the native transfer can attach a freshly committed object.
    #[serde(skip)]
    NewVersion {
        id: ObjectId,
        source: ObjectId,
    },
}

fn checked_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty()
        || name.trim() != name
        || name.ends_with('.')
        || name.chars().count() > 120
        || name
            .chars()
            .any(|c| c.is_control() || r#"/\:<>"|?*"#.contains(c))
    {
        return Err(NAME);
    }
    Ok(())
}

impl Layout {
    pub(super) fn empty() -> Self {
        Self {
            version: 1,
            folders: BTreeMap::new(),
            files: BTreeMap::new(),
            trash: BTreeMap::new(),
            versions: BTreeMap::new(),
        }
    }

    pub(super) fn open(bytes: &[u8], key: Option<&pq::Identity>) -> Result<Self, &'static str> {
        if bytes.is_empty() {
            return Ok(Self::empty());
        }
        let plain = crypto::open_layout(bytes, key.ok_or(INVALID)?).map_err(|_| INVALID)?;
        let layout: Self = serde_json::from_slice(&plain).map_err(|_| INVALID)?;
        layout.validate().map_err(|_| INVALID)?;
        Ok(layout)
    }

    pub(super) fn seal(&self, identity: &pq::Identity) -> Result<Vec<u8>, String> {
        if self.folders.is_empty()
            && self.files.is_empty()
            && self.trash.is_empty()
            && self.versions.is_empty()
        {
            return Ok(Vec::new());
        }
        let bytes = serde_json::to_vec(self).map_err(|_| INVALID)?;
        crypto::seal_layout(&bytes, &identity.to_public()).map_err(transfer_error)
    }

    fn validate(&self) -> Result<(), &'static str> {
        if !matches!(self.version, 1 | 2)
            || self.files.len() > MAX_OBJECTS as usize
            || self.trash.len() > MAX_OBJECTS as usize
            || (self.version == 1 && (!self.trash.is_empty() || !self.versions.is_empty()))
        {
            return Err(INVALID);
        }
        let mut hidden = BTreeSet::new();
        for versions in self.versions.values() {
            if versions.is_empty() {
                return Err(INVALID);
            }
            for id in versions {
                if self.versions.contains_key(id)
                    || self.trash.contains_key(id)
                    || self.files.contains_key(id)
                    || !hidden.insert(id)
                {
                    return Err(INVALID);
                }
            }
        }
        if hidden.len() + self.versions.len() > MAX_OBJECTS as usize {
            return Err(INVALID);
        }
        if self.folders.len() > 1024 {
            return Err(LIMIT);
        }
        let mut names = BTreeSet::new();
        for (id, folder) in &self.folders {
            checked_name(&folder.name)?;
            if !names.insert((folder.parent, folder.name.to_lowercase())) {
                return Err(DUPLICATE);
            }
            let mut cursor = Some(*id);
            let mut depth = 0;
            while let Some(ancestor) = cursor {
                depth += 1;
                if depth > 32 {
                    return Err(DEPTH);
                }
                cursor = self.folders.get(&ancestor).ok_or(STALE)?.parent;
            }
        }
        for file in self.files.values() {
            if let Some(name) = &file.name {
                checked_name(name)?;
            }
            if file
                .parent
                .is_some_and(|id| !self.folders.contains_key(&id))
            {
                return Err(STALE);
            }
        }
        Ok(())
    }

    pub(super) fn apply(&self, files: &mut [DriveEntry]) {
        for file in files {
            if let Some(placement) = self.files.get(&file.id) {
                file.folder = placement.parent;
                if let Some(name) = &placement.name {
                    file.name = Some(name.clone());
                }
            }
            // An upload may have been paused when its destination was deleted.
            file.folder = file.folder.filter(|id| self.folders.contains_key(id));
        }
    }

    pub(super) fn purge(&mut self, id: ObjectId) -> Result<Vec<ObjectId>, &'static str> {
        self.trash.remove(&id).ok_or(STALE)?;
        self.files.remove(&id);
        let mut ids = self.versions.remove(&id).unwrap_or_default();
        ids.push(id);
        Ok(ids)
    }

    fn promote(&mut self, current: &DriveEntry, next: ObjectId) -> Result<(), &'static str> {
        let id = current.id;
        if current.metadata_unreadable
            || self.trash.contains_key(&id)
            || self.trash.contains_key(&next)
            || self.versions.contains_key(&next)
            || next == id
        {
            return Err(STALE);
        }
        let mut versions = self.versions.remove(&id).unwrap_or_default();
        versions.retain(|version| *version != next);
        versions.insert(0, id);
        self.versions.insert(next, versions);
        self.files.remove(&id);
        self.files.insert(
            next,
            Placement {
                parent: current.folder,
                name: current.name.clone(),
            },
        );
        Ok(())
    }

    // Consume the working copy so a rejected edit cannot be published partially.
    pub(super) fn changed(
        mut self,
        change: Change,
        files: &[DriveEntry],
    ) -> Result<Self, &'static str> {
        let current: BTreeMap<_, _> = files.iter().map(|file| (file.id, file)).collect();
        let history: BTreeSet<_> = self.versions.values().flatten().copied().collect();
        let visible = |id: &ObjectId| {
            current
                .get(id)
                .copied()
                .filter(|file| !file.metadata_unreadable && !history.contains(id))
                .ok_or(STALE)
        };
        let now = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        };
        if self
            .trash
            .keys()
            .chain(self.versions.keys())
            .chain(history.iter())
            .any(|id| !current.contains_key(id))
        {
            return Err(STALE);
        }
        self.files.retain(|id, _| current.contains_key(id));
        match change {
            Change::Create { parent, name } => {
                let created_at = now();
                self.folders.insert(
                    ObjectId::new_v4(),
                    Folder {
                        parent,
                        name,
                        created_at,
                    },
                );
            }
            Change::RenameFolder { id, name } => {
                self.folders.get_mut(&id).ok_or(STALE)?.name = name
            }
            Change::MoveFolder { id, parent } => {
                self.folders.get_mut(&id).ok_or(STALE)?.parent = parent
            }
            Change::RemoveFolder { id } => {
                if self.folders.values().any(|item| item.parent == Some(id))
                    || files.iter().any(|file| {
                        file.folder == Some(id)
                            && !self.trash.contains_key(&file.id)
                            && !history.contains(&file.id)
                    })
                {
                    return Err(NOT_EMPTY);
                }
                self.folders.remove(&id).ok_or(STALE)?;
                for placement in self
                    .files
                    .values_mut()
                    .filter(|item| item.parent == Some(id))
                {
                    placement.parent = None;
                }
            }
            Change::RenameFile { id, name } => {
                let file = visible(&id)?;
                if self.trash.contains_key(&id) {
                    return Err(STALE);
                }
                self.files.insert(
                    id,
                    Placement {
                        parent: file.folder,
                        name: Some(name),
                    },
                );
            }
            Change::MoveFiles { ids, parent } => {
                if ids.is_empty() || ids.len() > current.len() {
                    return Err(STALE);
                }
                for id in ids {
                    visible(&id)?;
                    if self.trash.contains_key(&id) {
                        return Err(STALE);
                    }
                    self.files
                        .entry(id)
                        .or_insert(Placement { parent, name: None })
                        .parent = parent;
                }
            }
            Change::Trash { ids } => {
                if ids.is_empty() || ids.len() > current.len() {
                    return Err(STALE);
                }
                let deleted = now();
                for id in ids {
                    visible(&id)?;
                    if self.trash.insert(id, deleted).is_some() {
                        return Err(STALE);
                    }
                }
            }
            Change::Restore { ids } => {
                if ids.is_empty() || ids.len() > current.len() {
                    return Err(STALE);
                }
                for id in ids {
                    visible(&id)?;
                    self.trash.remove(&id).ok_or(STALE)?;
                }
            }
            Change::NewVersion { id, source } => {
                visible(&source)?;
                if self.files.contains_key(&source) {
                    return Err(STALE);
                }
                self.promote(visible(&id)?, source)?;
            }
            Change::RestoreVersion { id, version } | Change::TrashVersion { id, version } => {
                let head = visible(&id)?;
                if self.trash.contains_key(&id)
                    || current
                        .get(&version)
                        .is_none_or(|file| file.metadata_unreadable)
                {
                    return Err(STALE);
                }
                let group = self.versions.get_mut(&id).ok_or(STALE)?;
                let index = group.iter().position(|v| *v == version).ok_or(STALE)?;
                if matches!(change, Change::RestoreVersion { .. }) {
                    self.promote(head, version)?;
                } else {
                    group.remove(index);
                    if group.is_empty() {
                        self.versions.remove(&id);
                    }
                    self.files.insert(
                        version,
                        Placement {
                            parent: head.folder,
                            name: head.name.clone(),
                        },
                    );
                    self.trash.insert(version, now());
                }
            }
        }
        // A v1 client must not silently discard archived revisions on save.
        if !self.versions.is_empty() || !self.trash.is_empty() {
            self.version = 2;
        }
        self.validate()?;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(parent: Option<ObjectId>, name: &str) -> Change {
        Change::Create {
            parent,
            name: name.into(),
        }
    }

    #[test]
    fn archived_versions_stay_attached_after_restore_and_folder_deletion() {
        let owner = pq::Identity::generate();
        let mut files = ["report.pdf", "second.pdf", "third.pdf"].map(|name| DriveEntry {
            authenticated: None,
            id: ObjectId::new_v4(),
            bytes: 42,
            original_bytes: Some(12),
            signature: Some("pdf".into()),
            uploaded_at: Some(1),
            folder: None,
            name: Some(name.into()),
            expected: None,
            metadata_unreadable: false,
        });
        let [a, b, c] = files.each_ref().map(|file| file.id);
        let tree = Layout::empty()
            .changed(create(None, "Исходная"), &files)
            .unwrap();
        let dir = *tree.folders.keys().next().unwrap();
        files[0].folder = Some(dir);
        let mut tree = tree
            .changed(Change::NewVersion { id: a, source: b }, &files)
            .unwrap();
        tree.apply(&mut files);
        tree = tree
            .changed(Change::NewVersion { id: b, source: c }, &files)
            .unwrap();
        tree.apply(&mut files);
        assert_eq!(tree.versions[&c], vec![b, a]);
        let bytes = tree.seal(&owner).unwrap();
        assert!(!bytes.windows(10).any(|s| s == b"report.pdf"));
        let load = || Layout::open(&bytes, Some(&owner)).unwrap();
        assert!(matches!(
            load().changed(Change::Trash { ids: vec![c, b] }, &files),
            Err(STALE)
        ));
        assert!(matches!(
            load().changed(Change::RestoreVersion { id: b, version: a }, &files),
            Err(STALE)
        ));
        let mut trash = load()
            .changed(Change::Trash { ids: vec![c] }, &files)
            .unwrap();
        assert!(trash.purge(a).is_err());
        trash = trash
            .changed(Change::RemoveFolder { id: dir }, &files)
            .unwrap();
        trash.apply(&mut files);
        assert_eq!(files[2].folder, None);
        let restored = trash
            .changed(Change::Restore { ids: vec![c] }, &files)
            .unwrap();
        let restored = restored
            .changed(Change::RestoreVersion { id: c, version: a }, &files)
            .unwrap();
        restored.apply(&mut files);
        assert_eq!(restored.versions[&a], vec![c, b]);
        assert_eq!(files[0].name.as_deref(), Some("report.pdf"));
        let mut detached = restored
            .changed(Change::TrashVersion { id: a, version: b }, &files)
            .unwrap();
        assert_eq!(detached.versions[&a], vec![c]);
        assert_eq!(detached.purge(b).unwrap(), vec![b]);
        assert_eq!(detached.versions[&a], vec![c]);
        assert!(detached.trash.is_empty());
    }

    #[test]
    fn reject_shared_or_cyclic_version_references_and_legacy_writes() {
        let a = ObjectId::new_v4();
        let b = ObjectId::new_v4();
        let c = ObjectId::new_v4();
        let mut tree = Layout::empty();
        tree.versions.insert(a, vec![b]);
        assert_eq!(tree.validate(), Err(INVALID));
        tree.version = 2;
        assert!(tree.validate().is_ok());
        tree.versions.insert(c, vec![b]);
        assert_eq!(tree.validate(), Err(INVALID));
        tree.versions.remove(&c);
        tree.versions.insert(b, vec![a]);
        assert_eq!(tree.validate(), Err(INVALID));
        tree.versions.remove(&b);
        tree.trash.insert(b, 1);
        assert_eq!(tree.validate(), Err(INVALID));
    }

    #[test]
    fn bulk_move_survives_reopen_and_never_partially_commits() {
        let owner = pq::Identity::generate();
        let mut files = ["image.jpg", "slides.pdf"].map(|name| DriveEntry {
            authenticated: None,
            id: ObjectId::new_v4(),
            bytes: 42,
            original_bytes: None,
            signature: None,
            uploaded_at: None,
            folder: None,
            name: Some(name.into()),
            expected: None,
            metadata_unreadable: false,
        });
        let tree = Layout::empty()
            .changed(create(None, "2026"), &files)
            .unwrap();
        let folder = *tree.folders.keys().next().unwrap();
        let move_both = || Change::MoveFiles {
            ids: files.iter().map(|file| file.id).collect(),
            parent: Some(folder),
        };
        let valid = move_both();
        let invalid = move_both();
        let sealed = tree.seal(&owner).unwrap();
        let load = || Layout::open(&sealed, Some(&owner)).unwrap();
        files[1].metadata_unreadable = true;
        assert!(matches!(load().changed(invalid, &files), Err(STALE)));
        files[1].metadata_unreadable = false;
        load().apply(&mut files);
        assert!(files.iter().all(|file| file.folder.is_none()));
        let updated = load().changed(valid, &files).unwrap().seal(&owner).unwrap();
        let moved = Layout::open(&updated, Some(&owner)).unwrap();
        moved.apply(&mut files);
        assert!(files.iter().all(|file| file.folder == Some(folder)));
        assert!(matches!(
            moved.changed(Change::RemoveFolder { id: folder }, &files),
            Err(NOT_EMPTY)
        ));
        // A paused upload can finish after the target folder has been removed.
        Layout::empty().apply(&mut files);
        assert!(files.iter().all(|file| file.folder.is_none()));
    }

    #[test]
    fn directory_is_private_and_rejects_cycles_duplicates_and_nonempty_deletion() {
        let owner = pq::Identity::generate();
        let tree = Layout::empty()
            .changed(create(None, "Работа"), &[])
            .unwrap();
        let root = *tree.folders.keys().next().unwrap();
        let tree = tree.changed(create(Some(root), "Счета"), &[]).unwrap();
        let child = *tree.folders.keys().find(|id| **id != root).unwrap();
        let sealed = tree.seal(&owner).unwrap();
        assert!(!sealed
            .windows("Работа".len())
            .any(|part| part == "Работа".as_bytes()));
        assert!(Layout::open(&sealed, Some(&pq::Identity::generate())).is_err());
        let load = || Layout::open(&sealed, Some(&owner)).unwrap();
        assert!(matches!(
            load().changed(
                Change::MoveFolder {
                    id: root,
                    parent: Some(child)
                },
                &[]
            ),
            Err(DEPTH)
        ));
        assert!(matches!(
            load().changed(create(None, "работа"), &[]),
            Err(DUPLICATE)
        ));
        assert!(matches!(
            load().changed(create(None, "../bad"), &[]),
            Err(NAME)
        ));
        assert!(matches!(
            load().changed(Change::RemoveFolder { id: root }, &[]),
            Err(NOT_EMPTY)
        ));
        let tree = load()
            .changed(
                Change::MoveFolder {
                    id: child,
                    parent: None,
                },
                &[],
            )
            .unwrap();
        assert!(tree.changed(Change::RemoveFolder { id: root }, &[]).is_ok());
    }
}
