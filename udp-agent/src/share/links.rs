//! The owner may manage links over SSH. The separate viewer UID can only
//! present one bearer over read.sock. There is deliberately no network listener.
use super::{connect, denied, Bridge, UploadService, DEADLINE, REQUEST};
use secret_tunnel_files::share_control::{LinkCommand, LinkReply, MAX_RESPONSE};
use std::io;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

pub(super) const MANAGE: &[u8; REQUEST.len()] = b"STSHARE1 MANAGE\n";

fn parse<T: serde::de::DeserializeOwned>(data: &[u8]) -> io::Result<T> {
    if data.len() > MAX_RESPONSE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    serde_json::from_slice(data).map_err(|_| io::ErrorKind::InvalidData.into())
}

pub(in crate::share) async fn answer(
    mut stream: UnixStream,
    service: Arc<UploadService>,
) -> io::Result<()> {
    let mut body = Vec::new();
    timeout(
        DEADLINE,
        (&mut stream)
            .take(MAX_RESPONSE as u64 + 1)
            .read_to_end(&mut body),
    )
    .await??;
    let cmd: LinkCommand = parse(&body)?;
    let result = tokio::task::spawn_blocking(move || service.store.manage(cmd))
        .await
        .map_err(io::Error::other)?;
    timeout(DEADLINE, stream.write_all(&serde_json::to_vec(&result)?)).await??;
    stream.shutdown().await
}

pub(crate) fn manage() -> io::Result<()> {
    let config: Bridge = crate::files::read_policy(&crate::files::home()?, "share.json")?;
    let mut data = Vec::new();
    io::Read::read_to_end(
        &mut io::Read::take(io::stdin().lock(), MAX_RESPONSE as u64 + 1),
        &mut data,
    )?;
    let cmd: LinkCommand = parse(&data)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result: LinkReply = runtime.block_on(async {
        timeout(DEADLINE, async {
            let mut socket = connect(&config).await.map_err(|_| denied())?;
            socket.write_all(MANAGE).await?;
            socket.write_all(&serde_json::to_vec(&cmd)?).await?;
            socket.shutdown().await?;
            let mut raw = Vec::new();
            socket
                .take(MAX_RESPONSE as u64 + 1)
                .read_to_end(&mut raw)
                .await?;
            parse(&raw)
        })
        .await?
    })?;
    serde_json::to_writer(io::stdout().lock(), &result).map_err(io::Error::other)
}

async fn read_one(
    mut stream: UnixStream,
    viewer: u32,
    service: Arc<UploadService>,
) -> io::Result<()> {
    if stream.peer_cred()?.uid() != viewer {
        return Err(denied());
    }
    let mut token = [0; 64];
    timeout(DEADLINE, async {
        stream.read_exact(&mut token).await?;
        if stream.read(&mut [0]).await? != 0 {
            return Err(denied());
        }
        Ok::<(), io::Error>(())
    })
    .await??;
    let mut socket = stream.into_std()?;
    socket.set_nonblocking(false)?;
    socket.set_write_timeout(Some(Duration::from_secs(10)))?;
    tokio::task::spawn_blocking(move || {
        use std::io::{Read, Write};
        let (file, len) = service.store.redeem(&token).map_err(|_| denied())?;
        socket.write_all(&len.to_be_bytes())?;
        if io::copy(&mut file.take(len), &mut socket)? != len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    })
    .await
    .map_err(io::Error::other)?
}

pub(super) async fn readers(listener: UnixListener, viewer: u32, service: Arc<UploadService>) {
    // Separate admission from administration so a slow reader cannot prevent revocation.
    let permits = Arc::new(Semaphore::new(4));
    loop {
        let Ok(slot) = permits.clone().acquire_owned().await else {
            return;
        };
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let current = service.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let _ = read_one(stream, viewer, current).await;
        });
    }
}

pub(super) async fn collector(service: Arc<UploadService>) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let current = service.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || current.store.collect()).await,
            Ok(Ok(()))
        ) {
            eprintln!("Share cleanup failed");
        }
    }
}
