//! Synthetic sender for share-viewer/tests/interop.mjs. stdout is a private pipe.
use age::secrecy::ExposeSecret;
use secret_tunnel_files::{crypto, inspect, share, ObjectId};
use std::io::{IsTerminal, Write};
use std::time::{SystemTime, UNIX_EPOCH};

// Exercise the real file-stdio catalog and storage protocol without requiring
// an SSH account. No Drive service or sender stays alive during the GET.
#[cfg(unix)]
fn round_trip(
    id: ObjectId,
    cipher: Vec<u8>,
    sealed: Vec<u8>,
) -> Result<(Vec<u8>, Vec<u8>), Box<dyn std::error::Error>> {
    use secret_tunnel_files::{Client, Limits, Store};
    use std::{io::Cursor, os::unix::net::UnixStream};

    let tmp = tempfile::tempdir()?;
    let spec = inspect(&cipher[..])?;
    let store = Store::open(
        tmp.path().join("drive"),
        Limits {
            bytes: spec.bytes + sealed.len() as u64,
            objects: 1,
        },
    )?;
    let (client, server) = UnixStream::pair()?;
    let worker = std::thread::spawn(move || store.serve(server.try_clone()?, server));
    let mut client = Client::new(client.try_clone()?, client);
    client.upload_with_progress(id, spec, Cursor::new(cipher), &sealed, |_| Ok(()))?;
    let page = client.drive_page(None)?;
    assert_eq!(page.catalog.files[0].id, id);
    let path = tmp.path().join("snapshot.age");
    client.download(id, spec, &path)?;
    drop(client);
    worker.join().expect("Drive worker")?;
    Ok((
        std::fs::read(path)?,
        page.metadata.into_iter().next().ok_or("metadata")?,
    ))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::io::stdout().is_terminal() {
        return Err("Use the browser interop harness".into());
    }
    let mut args = std::env::args_os().skip(1);
    let path = std::path::PathBuf::from(args.next().ok_or("missing output")?);
    let size: usize = args
        .next()
        .ok_or("missing size")?
        .to_str()
        .ok_or("size")?
        .parse()?;
    if size as u64 > share::MAX_FILE {
        return Err("over test limit".into());
    }
    let data: Vec<u8> = (0..size).map(|i| (i ^ (i >> 8)) as u8).collect();
    let mut input = tempfile::tempfile()?;
    input.write_all(&data)?;
    let owner = crypto::pq::Identity::generate();
    let recipient = owner.to_public();
    let cipher = age::encrypt(&recipient, &data)?;
    let id = ObjectId::new_v4();
    let meta = crypto::DriveMetadata::from_file(
        id,
        inspect(&cipher[..])?,
        "Поездка в горы.zip".into(),
        &mut input,
        None,
    )?;
    let sealed = meta.seal(&recipient)?;
    #[cfg(unix)]
    let (cipher, sealed) = round_trip(id, cipher, sealed)?;
    let reopened = crypto::DriveMetadata::open(id, &sealed, &owner)?;
    let share = share::prepare(&cipher[..], &reopened, &owner, &path)?;
    let expires = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 3600;
    serde_json::to_writer(
        std::io::stdout().lock(),
        &serde_json::json!({
            "fragment": share.fragment(expires).expose_secret(),
            "hash": share.token_hash,
            "original": inspect(&data[..])?.sha256,
            "expires": expires,
        }),
    )?;
    Ok(())
}
