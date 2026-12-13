//! Private Share control for Unix. The SSH bridge has no storage credentials.
//! The worker has a different OS identity and never opens a TCP listener.

use secret_tunnel_files::share_control::{Status, MAX_FILE, MAX_RESPONSE, PROTOCOL};
use secret_tunnel_files::{Limits, ShareStorage};
use serde::Deserialize;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

mod links;
pub(super) use links::manage;

const REQUEST: &[u8] = b"STSHARE1 STATUS\n";
const UPLOAD: &[u8; REQUEST.len()] = b"STSHARE1 UPLOAD\n";
const DEADLINE: Duration = Duration::from_secs(2);
const UPLOAD_IDLE: Duration = Duration::from_secs(60);
const SOCKET: &str = "control.sock";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bridge {
    socket_dir: PathBuf,
    worker_uid: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Worker {
    socket_dir: PathBuf,
    owner_uid: u32,
    max_file_bytes: u64,
    max_ttl_seconds: u32,
    #[serde(default)]
    upload: Option<Limits>,
    #[serde(default)]
    viewer_uid: Option<u32>,
}

struct UploadService {
    store: ShareStorage,
    lab_links: bool,
    slots: Arc<Semaphore>,
}

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn separate_role(peer: u32) -> bool {
    peer != 0
        && peer != u32::MAX
        && peer != uid()
        && uid() != 0
        && unsafe { libc::getuid() == uid() }
}

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Share requires separate unprivileged roles",
    )
}

fn check_directory(path: &Path, worker_uid: u32) -> io::Result<()> {
    if !path.is_absolute() || path.parent().is_none() {
        return Err(denied());
    }
    let entry = fs::symlink_metadata(path)?;
    if !entry.is_dir() || entry.uid() != worker_uid || entry.mode() & 0o027 != 0 {
        return Err(denied());
    }
    Ok(())
}

fn socket_error(error: io::Error) -> Status {
    match error.kind() {
        io::ErrorKind::PermissionDenied => Status::AccessDenied,
        io::ErrorKind::TimedOut => Status::TimedOut,
        _ => Status::Unavailable,
    }
}

async fn connect(config: &Bridge) -> Result<UnixStream, Status> {
    if !separate_role(config.worker_uid) {
        return Err(Status::AccessDenied);
    }
    check_directory(&config.socket_dir, config.worker_uid).map_err(socket_error)?;
    let path = config.socket_dir.join(SOCKET);
    let entry = fs::symlink_metadata(&path).map_err(socket_error)?;
    if !entry.file_type().is_socket()
        || entry.uid() != config.worker_uid
        || entry.mode() & 0o007 != 0
    {
        return Err(Status::AccessDenied);
    }
    let stream = UnixStream::connect(path).await.map_err(socket_error)?;
    // Verify the live peer as well, even after checking the socket on disk.
    if stream.peer_cred().map_err(socket_error)?.uid() != config.worker_uid {
        return Err(Status::AccessDenied);
    }
    Ok(stream)
}

async fn query(config: &Bridge) -> Result<Status, Status> {
    let mut stream = connect(config).await?;
    stream.write_all(REQUEST).await.map_err(socket_error)?;
    stream.shutdown().await.map_err(socket_error)?;
    let mut response = Vec::new();
    stream
        .take(MAX_RESPONSE as u64 + 1)
        .read_to_end(&mut response)
        .await
        .map_err(socket_error)?;
    match Status::parse(&response) {
        online @ Status::Online { .. } => Ok(online),
        _ => Err(Status::Incompatible),
    }
}

fn check(home: &Path) -> Status {
    let config: Bridge = match crate::files::read_policy(home, "share.json") {
        Ok(config) => config,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Status::Disabled,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Status::AccessDenied,
        Err(_) => return Status::InvalidConfig,
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Status::Unavailable;
    };
    runtime.block_on(async {
        timeout(DEADLINE, query(&config))
            .await
            .unwrap_or(Err(Status::TimedOut))
            .unwrap_or_else(|e| e)
    })
}

pub(super) fn status() -> io::Result<()> {
    let state = check(&crate::files::home()?);
    serde_json::to_writer(io::stdout().lock(), &state).map_err(io::Error::other)
}

pub(super) fn upload() -> io::Result<()> {
    let config: Bridge = crate::files::read_policy(&crate::files::home()?, "share.json")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        let mut stream = timeout(DEADLINE, connect(&config))
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?
            .map_err(|_| io::Error::other("Share worker unavailable"))?;
        stream.write_all(UPLOAD).await?;
        let (mut reader, mut writer) = stream.split();
        let send = async {
            tokio::io::copy(&mut tokio::io::stdin(), &mut writer).await?;
            writer.shutdown().await
        };
        let receive = async {
            let mut out = tokio::io::stdout();
            tokio::io::copy(&mut reader, &mut out).await?;
            out.flush().await
        };
        tokio::pin!(receive);
        tokio::select! {
            sent = send => { sent?; receive.await },
            received = &mut receive => received,
        }
    });
    // The SSH exec process must exit when the worker goes away even if a
    // blocking stdin read is still waiting for the owner's next chunk.
    runtime.shutdown_background();
    result
}

fn lease(dir: &Path) -> io::Result<File> {
    check_directory(dir, uid())?;
    // Refuse to replace a live worker or an unrelated file. Only a previous
    // worker's stale socket may be removed under the exclusive directory lock.
    let lease = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(dir)?;
    lease
        .try_lock()
        .map_err(|_| io::Error::other("Share worker lock unavailable"))?;
    Ok(lease)
}

fn listen(dir: &Path, name: &str) -> io::Result<UnixListener> {
    let path = dir.join(name);
    match fs::symlink_metadata(&path) {
        Ok(entry) if entry.file_type().is_socket() && entry.uid() == uid() => {
            fs::remove_file(&path)?
        }
        Ok(_) => return Err(denied()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(path, Permissions::from_mode(0o660))?;
    Ok(listener)
}

async fn answer(
    mut stream: UnixStream,
    owner_uid: u32,
    response: &[u8],
    upload: Option<Arc<UploadService>>,
) -> io::Result<()> {
    if stream.peer_cred()?.uid() != owner_uid {
        return Err(denied());
    }
    let mut request = [0; REQUEST.len()];
    timeout(DEADLINE, stream.read_exact(&mut request)).await??;
    if &request == links::MANAGE {
        return links::answer(stream, upload.filter(|s| s.lab_links).ok_or_else(denied)?).await;
    }
    if &request == UPLOAD {
        let upload = upload.ok_or_else(denied)?;
        let permit = upload
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| io::ErrorKind::WouldBlock)?;
        let socket = stream.into_std()?;
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(UPLOAD_IDLE))?;
        socket.set_write_timeout(Some(UPLOAD_IDLE))?;
        return tokio::task::spawn_blocking(move || {
            let _slot = permit;
            upload.store.serve(&socket, &socket)
        })
        .await
        .map_err(io::Error::other)?;
    }
    if request != REQUEST || timeout(DEADLINE, stream.read(&mut [0])).await?? != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    timeout(DEADLINE, async {
        stream.write_all(response).await?;
        stream.shutdown().await
    })
    .await?
}

pub(super) fn worker() -> io::Result<()> {
    let home = crate::files::home()?;
    let config: Worker = crate::files::read_policy(&home, "share-worker.json")?;
    if !separate_role(config.owner_uid)
        || config.viewer_uid.is_some_and(|viewer| {
            config.upload.is_none() || !separate_role(viewer) || viewer == config.owner_uid
        })
    {
        return Err(denied());
    }
    if !(1..=MAX_FILE).contains(&config.max_file_bytes) || config.max_ttl_seconds == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid Share limits",
        ));
    }
    // Take ownership before opening storage or running recovery. No second
    // worker should collect objects while another process is already serving.
    let _lease = lease(&config.socket_dir)?;
    unsafe {
        libc::umask(0o077);
    }
    let upload = match config.upload {
        Some(limits) => Some(Arc::new(UploadService {
            store: ShareStorage::open(
                home.join(".local/share/secret-tunnel/share-v1"),
                limits,
                config.max_file_bytes,
                config.max_ttl_seconds,
            )
            .map_err(|_| io::Error::other("Share storage unavailable"))?
            .with_host_reserve(),
            lab_links: config.viewer_uid.is_some(),
            slots: Arc::new(Semaphore::new(3)),
        })),
        None => None,
    };
    let response = serde_json::to_vec(&Status::Online {
        share_protocol: PROTOCOL,
        worker_version: env!("CARGO_PKG_VERSION").to_owned(),
        max_file_bytes: config.max_file_bytes,
        max_ttl_seconds: config.max_ttl_seconds,
        upload: config.upload,
        lab_links: config.viewer_uid.is_some(),
        public_https: false,
        can_publish: false,
    })?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let listener = listen(&config.socket_dir, SOCKET)?;
            if let Some(service) = upload.clone() {
                if let Some(viewer) = config.viewer_uid {
                    let reader = listen(&config.socket_dir, "read.sock")?;
                    tokio::spawn(links::readers(reader, viewer, service.clone()));
                }
                tokio::spawn(links::collector(service));
            }
            let permits = Arc::new(Semaphore::new(8));
            let response = Arc::new(response);
            loop {
                let permit = permits
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(io::Error::other)?;
                let (stream, _) = listener.accept().await?;
                let reply = response.clone();
                let upload = upload.clone();
                tokio::spawn(async move {
                    let _ = answer(stream, config.owner_uid, &reply, upload).await;
                    drop(permit);
                });
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn private_directory_rejects_wrong_owner_links_and_group_writes() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("ctl");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, Permissions::from_mode(0o750)).unwrap();
        assert!(check_directory(&dir, uid()).is_ok());
        assert!(check_directory(&dir, uid() + 1).is_err());
        let alias = root.path().join("alias");
        symlink(&dir, &alias).unwrap();
        assert!(check_directory(&alias, uid()).is_err());
        fs::set_permissions(&dir, Permissions::from_mode(0o770)).unwrap();
        assert!(check_directory(&dir, uid()).is_err());
    }

    #[tokio::test]
    async fn private_socket_only_accepts_one_status_request_from_the_owner() {
        for (request, allowed) in [
            (REQUEST, true),
            (b"STSHARE1 PUBLISH\n".as_slice(), false),
            (b"STSHARE1 STATUS\nextra".as_slice(), false),
            (b"STSHARE2 STATUS\n".as_slice(), false),
        ] {
            let (mut client, peer) = UnixStream::pair().unwrap();
            client.write_all(request).await.unwrap();
            client.shutdown().await.unwrap();
            let result = answer(peer, uid(), b"reply", None).await;
            let mut received = Vec::new();
            let read = client.read_to_end(&mut received).await;
            if allowed {
                result.unwrap();
                read.unwrap();
                assert_eq!(received, b"reply");
            } else {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
                // Linux can reset a Unix socket closed with unread input.
                // Neither a clean EOF nor a reset may deliver a partial reply.
                if let Err(error) = read {
                    assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
                }
                assert!(received.is_empty());
            }
        }
        let (_client, peer) = UnixStream::pair().unwrap();
        assert_eq!(
            answer(peer, uid() + 1, b"private", None)
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
