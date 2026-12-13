#![cfg(unix)]

use secret_tunnel_files::{inspect, Client, Error, Failure, Limits, ObjectId, Store, MAX_CHUNK};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::os::unix::net::UnixStream;
use std::sync::Barrier;
use tempfile::tempdir;

#[test]
fn local_sealed_publication_reuses_blocks_and_honors_the_fixed_limit() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempdir().unwrap();
    let root = dir.path().join("store");
    let src = dir.path().join("sealed");
    let data = b"immutable ciphertext";
    let spec = inspect(data.as_slice()).unwrap();
    let store = Store::open(
        root.clone(),
        Limits {
            bytes: spec.bytes + 1,
            objects: 4,
        },
    )
    .unwrap();
    let id = ObjectId::new_v4();
    fs::write(&src, b"wrong").unwrap();
    assert!(matches!(
        store.import_sealed(id, spec, b"m", &src),
        Err(Error::Rejected(Failure::Integrity))
    ));
    fs::write(&src, data).unwrap();
    for _ in 0..2 {
        assert!(store.import_sealed(id, spec, b"m", &src).unwrap().ready);
    }
    let dst = root.join(id.to_string()).join("object");
    assert_eq!(
        fs::metadata(&src).unwrap().ino(),
        fs::metadata(dst).unwrap().ino()
    );
    assert!(matches!(
        store.import_sealed(ObjectId::new_v4(), spec, b"", &src),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    fs::remove_file(src).unwrap();
    assert_eq!(store.read(id, 0, data.len() as u32).unwrap(), data);
    assert_eq!(store.info().unwrap().usage.reserved_bytes, spec.bytes + 1);
}

#[test]
fn oversized_reservations_cannot_wrap_or_consume_the_host_floor() {
    let dir = tempdir().unwrap();
    let store = Store::open(
        dir.path().join("store"),
        Limits {
            bytes: 42,
            objects: 4,
        },
    )
    .unwrap()
    .with_host_reserve(true);
    let info = store.info().unwrap();
    let cap = info.capacity.unwrap();
    assert!(cap.adaptive);
    assert_eq!(cap.fixed_bytes, 42);
    assert!(cap.available_bytes <= cap.free_bytes.saturating_sub(cap.reserve_bytes));
    let mut spec = inspect(&b"x"[..]).unwrap();
    spec.bytes = cap.free_bytes.saturating_add(1 << 40);
    assert!(matches!(
        store.begin(ObjectId::new_v4(), spec),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    assert_eq!(store.info().unwrap().usage.objects, 0);
}

#[test]
fn crash_tail_is_discarded_and_an_identical_retry_is_idempotent() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("store");
    let limits = Limits {
        bytes: 64,
        objects: 4,
    };
    let id = ObjectId::new_v4();
    let data = b"hello world";
    let spec = inspect(data.as_slice()).unwrap();
    {
        let store = Store::open(root.clone(), limits).unwrap();
        assert_eq!(store.begin(id, spec).unwrap().offset, 0);
        assert_eq!(store.append(id, 0, &data[..5]).unwrap().offset, 5);
        assert!(matches!(
            store.read(id, 0, 1),
            Err(Error::Rejected(Failure::Incomplete))
        ));
    }

    // Model termination after writing the data and before committing its offset.
    OpenOptions::new()
        .append(true)
        .open(root.join(id.to_string()).join("pending"))
        .unwrap()
        .write_all(b"unacknowledged")
        .unwrap();

    let store = Store::open(root, limits).unwrap();
    assert_eq!(store.begin(id, spec).unwrap().offset, 5);
    assert_eq!(store.append(id, 0, &data[..5]).unwrap().offset, 5);
    assert!(matches!(
        store.append(id, 0, b"wrong"),
        Err(Error::Rejected(Failure::Conflict))
    ));
    assert_eq!(store.append(id, 5, &data[5..]).unwrap().offset, 11);
    assert!(store.commit(id).unwrap().ready);
    assert!(store.commit(id).unwrap().ready);
    assert_eq!(store.read(id, 0, 42).unwrap(), data);
    store.remove(id).unwrap();
    store.remove(id).unwrap();
    assert_eq!(store.info().unwrap().usage.reserved_bytes, 0);
}

#[test]
fn competing_uploads_cannot_exceed_the_reserved_quota() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("store");
    let limits = Limits {
        bytes: 7,
        objects: 3,
    };
    let spec = inspect(b"seven??".as_slice()).unwrap();
    let first = Store::open(root.clone(), limits).unwrap();
    let second = Store::open(root, limits).unwrap();
    let barrier = Barrier::new(2);

    std::thread::scope(|scope| {
        let upload = |store: &Store| {
            barrier.wait();
            store.begin(ObjectId::new_v4(), spec)
        };
        let first = &first;
        let attempt = scope.spawn(move || upload(first));
        let local = upload(&second);
        let remote = attempt.join().unwrap();
        assert_eq!(usize::from(local.is_ok()) + usize::from(remote.is_ok()), 1);
        assert!(matches!(
            local.and(remote),
            Err(Error::Rejected(Failure::QuotaExceeded))
        ));
    });
    let usage = first.info().unwrap().usage;
    assert_eq!(usage.objects, 1);
    assert_eq!(usage.reserved_bytes, spec.bytes);
}

#[test]
fn incomplete_and_corrupt_objects_cannot_be_committed() {
    let dir = tempdir().unwrap();
    let store = Store::open(
        dir.path().join("store"),
        Limits {
            bytes: 64,
            objects: 1,
        },
    )
    .unwrap();
    let id = ObjectId::new_v4();
    let spec = inspect(b"correct".as_slice()).unwrap();
    store.begin(id, spec).unwrap();
    assert!(matches!(
        store.begin(ObjectId::new_v4(), spec),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    assert!(matches!(
        store.commit(id),
        Err(Error::Rejected(Failure::Incomplete))
    ));
    store.append(id, 0, b"damaged").unwrap();
    assert!(matches!(
        store.commit(id),
        Err(Error::Rejected(Failure::Integrity))
    ));
    assert!(!store.status(id).unwrap().ready);
    store.remove(id).unwrap();
    assert_eq!(store.info().unwrap().usage.objects, 0);
}

#[test]
fn a_control_frame_cannot_allocate_an_unbounded_buffer() {
    let dir = tempdir().unwrap();
    let store = Store::open(
        dir.path().join("store"),
        Limits {
            bytes: 64,
            objects: 4,
        },
    )
    .unwrap();
    let invalid = u32::MAX.to_be_bytes();
    let mut reply = Vec::new();
    assert!(store.serve(invalid.as_slice(), &mut reply).is_err());
    assert!(reply.is_empty());
    assert_eq!(store.info().unwrap().usage.objects, 0);
}

#[test]
fn client_transfers_multiple_chunks_and_preserves_a_preexisting_file() {
    let dir = tempdir().unwrap();
    let store = Store::open(
        dir.path().join("store"),
        Limits {
            bytes: 8 * u64::from(MAX_CHUNK),
            objects: 8,
        },
    )
    .unwrap();
    let data = vec![47; (2 * MAX_CHUNK + 89) as usize];
    let spec = inspect(data.as_slice()).unwrap();
    let id = ObjectId::new_v4();
    let destination = dir.path().join("received");
    let (client, server) = UnixStream::pair().unwrap();
    for stream in [&client, &server] {
        let timeout = Some(std::time::Duration::from_secs(10));
        stream.set_read_timeout(timeout).unwrap();
        stream.set_write_timeout(timeout).unwrap();
    }
    let worker = std::thread::spawn(move || {
        store.serve(server.try_clone().unwrap(), server).unwrap();
    });
    use secret_tunnel_files::bandwidth::Direction;
    let mut client =
        Client::new(client.try_clone().unwrap(), client).with_pacing(|direction, remaining| {
            remaining.min(if direction == Direction::Upload {
                4096
            } else {
                32768
            })
        });
    client.upload(id, spec, Cursor::new(&data)).unwrap();
    client.download(id, spec, &destination).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), data);
    fs::write(&destination, b"keep").unwrap();
    assert!(client.download(id, spec, &destination).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"keep");
    drop(client);
    worker.join().unwrap();
}

#[test]
fn catalog_paginates_committed_objects_and_excludes_partial_uploads() {
    use secret_tunnel_files::CATALOG_PAGE_SIZE;
    let dir = tempdir().unwrap();
    let limits = Limits {
        bytes: 1024,
        objects: 64,
    };
    let store = Store::open(dir.path().join("store"), limits).unwrap();
    let spec = inspect(b"x".as_slice()).unwrap();
    let mut ids = Vec::new();
    for _ in 0..=CATALOG_PAGE_SIZE {
        let id = ObjectId::new_v4();
        store.begin(id, spec).unwrap();
        store.append(id, 0, b"x").unwrap();
        store.commit(id).unwrap();
        ids.push(id);
    }
    let partial = ObjectId::new_v4();
    store.begin(partial, spec).unwrap();
    ids.sort();
    let first = store.list(None).unwrap();
    assert!(first.files.iter().all(|file| file.uploaded_at.is_some()));
    assert_eq!(
        first.files.iter().map(|file| file.id).collect::<Vec<_>>(),
        ids[..CATALOG_PAGE_SIZE]
    );
    let second = store.list(first.next).unwrap();
    assert_eq!(second.files.len(), 1);
    assert_eq!(second.files[0].id, ids[CATALOG_PAGE_SIZE]);
    assert!(second.next.is_none());
    store.remove(second.files[0].id).unwrap();
    assert!(store.list(first.next).unwrap().files.is_empty());
}

#[test]
fn purge_checks_revision_and_recovers_before_next_read() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("store");
    let limits = Limits {
        bytes: 48,
        objects: 4,
    };
    let store = Store::open(root.clone(), limits).unwrap();
    let (client, server) = UnixStream::pair().unwrap();
    let worker = std::thread::spawn(move || {
        store.serve(server.try_clone().unwrap(), server).unwrap();
    });
    let mut client = Client::new(client.try_clone().unwrap(), client);
    assert!(client.info().unwrap().recycle);
    let ids = [ObjectId::new_v4(), ObjectId::new_v4()];
    let bytes = b"abcdef";
    let spec = inspect(bytes.as_slice()).unwrap();
    for id in ids {
        client.upload(id, spec, Cursor::new(bytes)).unwrap();
    }
    let empty = inspect(&[][..]).unwrap();
    client.save_layout(empty, b"trash").unwrap();
    let revision = inspect(&b"trash"[..]).unwrap();
    assert!(matches!(
        client.purge(empty, &ids, &[]),
        Err(Error::Rejected(Failure::Conflict))
    ));
    assert!(matches!(
        client.purge(revision, &ids, &[0; 49]),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    assert!(client.purge(revision, &[ids[0], ids[0]], &[]).is_err());
    assert_eq!(client.list(None).unwrap().files.len(), 2);
    let pending = ObjectId::new_v4();
    client.begin(pending, spec).unwrap();
    assert!(matches!(
        client.purge(revision, &[ids[0], pending], &[]),
        Err(Error::Rejected(Failure::Incomplete))
    ));
    client.abort(pending, spec).unwrap();
    client.purge(revision, &ids, b"after").unwrap();
    assert_eq!(client.info().unwrap().usage.reserved_bytes, 5);
    assert!(client.list(None).unwrap().files.is_empty());

    // Simulate process death after the first object directory disappeared.
    client.upload(ids[1], spec, Cursor::new(bytes)).unwrap();
    let mut body = 2u32.to_be_bytes().to_vec();
    for id in ids {
        body.extend_from_slice(id.as_bytes());
    }
    let mut intent = inspect(body.as_slice()).unwrap().sha256.to_vec();
    intent.extend_from_slice(&body);
    fs::write(root.join(".purge"), &intent).unwrap();
    assert!(client.layout().unwrap().is_empty());
    assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
    drop(client);
    worker.join().unwrap();
    assert!(!root.join(".purge").exists());
    assert!(Store::open(root.clone(), limits)
        .unwrap()
        .list(None)
        .unwrap()
        .files
        .is_empty());
    intent[0] ^= 1;
    fs::write(root.join(".purge"), intent).unwrap();
    assert!(Store::open(root, limits).is_err());
}

#[test]
fn layout_persists_counts_against_quota_and_rejects_stale_writes() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("store");
    let limits = Limits {
        bytes: 32,
        objects: 4,
    };
    let start = || {
        let store = Store::open(root.clone(), limits).unwrap();
        let (client, server) = UnixStream::pair().unwrap();
        let worker = std::thread::spawn(move || {
            store.serve(server.try_clone().unwrap(), server).unwrap();
        });
        (Client::new(client.try_clone().unwrap(), client), worker)
    };
    let (mut client, worker) = start();
    assert!(client.info().unwrap().folders);
    let empty = inspect(client.layout().unwrap().as_slice()).unwrap();
    let layout = b"encrypted directory";
    client.save_layout(empty, layout).unwrap();
    client.save_layout(empty, layout).unwrap();
    assert_eq!(
        client.info().unwrap().usage.reserved_bytes,
        layout.len() as u64
    );
    drop(client);
    worker.join().unwrap();

    let (mut client, worker) = start();
    assert_eq!(client.layout().unwrap(), layout);
    let version = inspect(layout.as_slice()).unwrap();
    assert!(matches!(
        client.save_layout(empty, b"stale"),
        Err(Error::Rejected(Failure::Conflict))
    ));
    assert!(matches!(
        client.save_layout(version, &[7; 33]),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    assert!(matches!(
        client.begin(ObjectId::new_v4(), version),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    assert_eq!(client.layout().unwrap(), layout);
    client.save_layout(version, &[]).unwrap();
    assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
    drop(client);
    worker.join().unwrap();
}

#[test]
fn drive_resumes_from_ack_and_abort_cannot_remove_a_committed_file() {
    let dir = tempdir().unwrap();
    let data = vec![12; MAX_CHUNK as usize + 17];
    let spec = inspect(data.as_slice()).unwrap();
    let metadata = b"sealed metadata";
    let limits = Limits {
        bytes: spec.bytes + metadata.len() as u64,
        objects: 4,
    };
    let store = Store::open(dir.path().join("store"), limits).unwrap();
    let id = ObjectId::new_v4();
    let (client, server) = UnixStream::pair().unwrap();
    let worker = std::thread::spawn(move || {
        store.serve(server.try_clone().unwrap(), server).unwrap();
    });
    let mut client = Client::new(client.try_clone().unwrap(), client);
    assert!(client.info().unwrap().drive);
    let pause = |offset| {
        if offset == 0 {
            Ok(())
        } else {
            Err(std::io::ErrorKind::Interrupted.into())
        }
    };
    let result = client.upload_with_progress(id, spec, Cursor::new(&data), metadata, pause);
    assert!(matches!(result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::Interrupted));
    assert_eq!(client.info().unwrap().usage.reserved_bytes, limits.bytes);
    assert!(client.drive_page(None).unwrap().catalog.files.is_empty());
    assert!(matches!(
        client.begin(ObjectId::new_v4(), spec),
        Err(Error::Rejected(Failure::QuotaExceeded))
    ));
    assert!(matches!(
        client.upload_with_progress(id, spec, Cursor::new(&data), b"other", pause),
        Err(Error::Rejected(Failure::Conflict))
    ));
    let wrong = inspect(b"wrong".as_slice()).unwrap();
    assert!(matches!(
        client.abort(id, wrong),
        Err(Error::Rejected(Failure::Conflict))
    ));
    let mut offsets = Vec::new();
    client
        .upload_with_progress(id, spec, Cursor::new(&data), metadata, |offset| {
            offsets.push(offset);
            Ok(())
        })
        .unwrap();
    assert_eq!(offsets, [u64::from(MAX_CHUNK), spec.bytes]);
    assert!(client.abort(id, spec).unwrap().unwrap().ready);
    let page = client.drive_page(None).unwrap();
    assert_eq!(page.catalog.files[0].id, id);
    assert_eq!(page.metadata, [metadata]);
    client.remove(id).unwrap();
    assert!(client
        .upload_with_progress(id, spec, Cursor::new(&data), metadata, pause)
        .is_err());
    assert!(client.abort(id, spec).unwrap().is_none());
    assert!(client.abort(id, spec).unwrap().is_none());
    assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
    drop(client);
    worker.join().unwrap();
}
