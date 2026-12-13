#![cfg(all(unix, feature = "share"))]

use secret_tunnel_files::{
    crypto::{pq, DriveMetadata},
    inspect, share, share_control, Client, Error, Failure, Limits, ObjectId, Store, MAX_CHUNK,
};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use tempfile::tempdir;

fn connect(
    path: &Path,
    limits: Limits,
    max_file: u64,
) -> (
    Client<UnixStream, UnixStream>,
    std::thread::JoinHandle<io::Result<()>>,
) {
    let store = Store::open(path.to_owned(), limits)
        .unwrap()
        .with_host_reserve(false);
    let (a, b) = UnixStream::pair().unwrap();
    let task = std::thread::spawn(move || store.serve_share_upload(&b, &b, max_file));
    (Client::new(a.try_clone().unwrap(), a), task)
}

fn online(limits: Limits, max_file_bytes: u64) -> share_control::Status {
    share_control::Status::Online {
        share_protocol: 1,
        worker_version: "0.3.51".into(),
        max_file_bytes,
        max_ttl_seconds: 3600,
        upload: Some(limits),
        lab_links: false,
        public_https: false,
        can_publish: false,
    }
}

#[test]
fn encrypted_snapshot_resumes_after_restart_and_commit_is_idempotent() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("share");
    let path = tmp.path().join("snapshot.age");
    let owner = pq::Identity::generate();
    let file = vec![47; MAX_CHUNK as usize + 11];
    let mut source = tempfile::tempfile().unwrap();
    source.write_all(&file).unwrap();
    let drive = age::encrypt(&owner.to_public(), &file).unwrap();
    let meta = DriveMetadata::from_file(
        ObjectId::new_v4(),
        inspect(&drive[..]).unwrap(),
        "фото.png".into(),
        &mut source,
        None,
    )
    .unwrap();
    let snapshot = share::prepare(&drive[..], &meta, &owner, &path).unwrap();
    let limits = Limits {
        bytes: snapshot.spec.bytes,
        objects: 2,
    };
    let id = ObjectId::new_v4();
    let max = file.len() as u64;
    let status = online(limits, max);
    let (mut client, worker) = connect(&root, limits, max);
    let open = || File::open(&path).unwrap();
    let mut replaced = fs::read(&path).unwrap();
    replaced[0] ^= 1;
    assert!(matches!(
        snapshot.stage(&mut client, id, &replaced[..], &status, |_| Ok(())),
        Err(Error::Rejected(Failure::Integrity))
    ));
    assert!(matches!(
        snapshot.stage(
            &mut client,
            id,
            open(),
            &online(limits, max - 1),
            |_| Ok(())
        ),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    let info = client.info().unwrap();
    assert_eq!(info.usage.objects, 0);
    assert!(
        info.capacity.is_none(),
        "Share uploaders must not see the host disk statistics"
    );
    let paused = snapshot.stage(&mut client, id, open(), &status, |offset| {
        if offset == 0 {
            Ok(())
        } else {
            Err(io::Error::other("pause"))
        }
    });
    assert!(matches!(paused, Err(Error::Io(_))));
    assert!(!client.status(id).unwrap().ready);
    assert_eq!(
        client.info().unwrap().usage.reserved_bytes,
        snapshot.spec.bytes
    );
    assert!(matches!(
        client.begin(ObjectId::new_v4(), snapshot.spec),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    drop(client);
    worker.join().unwrap().unwrap();
    let store = Store::open(root.clone(), limits).unwrap();
    assert!(matches!(
        store.read(id, 0, 1),
        Err(Error::Rejected(Failure::Incomplete))
    ));
    let (mut client, worker) = connect(&root, limits, max);
    let mut progress = Vec::new();
    snapshot
        .stage(&mut client, id, open(), &status, |offset| {
            progress.push(offset);
            Ok(())
        })
        .unwrap();
    assert_eq!(progress, [u64::from(MAX_CHUNK), snapshot.spec.bytes]);
    let ready = client.commit(id).unwrap();
    assert!(ready.ready);
    assert_eq!(client.abort(id, snapshot.spec).unwrap(), Some(ready));
    assert_eq!(client.info().unwrap().usage.objects, 1);
    drop(client);
    worker.join().unwrap().unwrap();
    assert_eq!(
        fs::read(root.join(id.to_string()).join("object")).unwrap(),
        fs::read(path).unwrap()
    );
}

#[test]
fn share_rejects_drive_commands_and_never_exposes_committed_objects() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("share");
    let limits = Limits {
        bytes: 65536,
        objects: 1,
    };
    let id = ObjectId::new_v4();
    let bytes = b"test ciphertext";
    let spec = inspect(&bytes[..]).unwrap();
    let (mut client, task) = connect(&root, limits, 128);
    let mut oversize = spec;
    oversize.bytes = 128 + share_control::ENVELOPE_ALLOWANCE + 1;
    assert!(matches!(
        client.begin(id, oversize),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    client.begin(id, spec).unwrap();
    client.append(id, 0, b"wrong").unwrap();
    assert!(matches!(
        client.commit(id),
        Err(Error::Rejected(Failure::Incomplete))
    ));
    assert_eq!(client.abort(id, spec).unwrap(), None);
    assert_eq!(client.abort(id, spec).unwrap(), None);
    assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
    client.upload(id, spec, io::Cursor::new(bytes)).unwrap();
    drop(client);
    task.join().unwrap().unwrap();
    for op in ["list", "read", "remove", "layout", "drive"] {
        let (mut c, worker) = connect(&root, limits, 128);
        match op {
            "list" => assert!(c.list(None).is_err()),
            "read" => assert!(c.read(id, 0, &mut [0]).is_err()),
            "remove" => assert!(c.remove(id).is_err()),
            "layout" => assert!(c.layout().is_err()),
            "drive" => assert!(c.drive_page(None).is_err()),
            _ => unreachable!(),
        }
        drop(c);
        assert_eq!(
            worker.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
    assert!(Store::open(root, limits).unwrap().status(id).unwrap().ready);
}
