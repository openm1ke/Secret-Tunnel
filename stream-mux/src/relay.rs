use crate::{Flow, Result, TCP_CHUNK};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Clone, Copy)]
pub enum Direction {
    Upload,
    Download,
}

/// Preserve TCP half-close and release receive credit only after the local
/// socket accepts the bytes. A blocked socket never blocks the shared reader.
pub async fn relay<S, F>(flow: &mut Flow, stream: &mut S, counted: F) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Fn(Direction, usize) + Sync,
{
    let sender = flow.sender();
    // More frequent delivery receipts keep a small upload window moving
    // without reducing the amount of TCP data allowed in flight.
    let budget = flow
        .state
        .inner
        .upgrade()
        .filter(|inner| !inner.remote_odd && inner.tcp_flight.enabled())
        .map(|inner| inner.tcp_flight.clone());
    let (mut read, mut write) = tokio::io::split(stream);
    let upload = async {
        let mut buffer = Vec::with_capacity(TCP_CHUNK);
        loop {
            let chunk = if budget.as_ref().is_some_and(|b| b.tight_window()) {
                TCP_CHUNK / 2
            } else {
                TCP_CHUNK
            };
            // A call can end with a smaller buffer still in the relay.
            buffer.reserve(chunk);
            let count = (&mut read)
                .take(chunk as u64)
                .read_buf(&mut buffer)
                .await
                .map_err(|e| format!("socket read: {e}"))?;
            if count == 0 {
                sender.eof().await?;
                return Ok::<_, String>(());
            }
            // A short read must not pin 16 KiB against a tiny byte reservation.
            if count == chunk {
                sender.send(buffer).await?;
                buffer = Vec::with_capacity(chunk);
            } else {
                sender.send(buffer.clone()).await?;
                buffer.clear();
            }
            counted(Direction::Upload, count);
        }
    };
    let downloads = flow
        .state
        .inner
        .upgrade()
        .and_then(|inner| inner.app_queue.get().cloned());
    let download = async {
        // Leave short transfers and the start of each connection alone.
        let mut warmup = 128 * 1024usize;
        while let Some(packet) = flow.recv().await? {
            write
                .write_all(&packet)
                .await
                .map_err(|e| format!("socket write: {e}"))?;
            counted(Direction::Download, packet.len());
            if let Some(queue) = &downloads {
                if warmup > 0 {
                    warmup = warmup.saturating_sub(packet.len());
                } else {
                    let wait = queue.pace(std::time::Instant::now(), packet.len());
                    if !wait.is_zero() {
                        #[cfg(all(debug_assertions, feature = "dbd-qa"))]
                        let before = std::time::Instant::now();
                        tokio::time::sleep(wait).await;
                        #[cfg(all(debug_assertions, feature = "dbd-qa"))]
                        crate::dbd_qa::record("wait", [wait.as_micros() as u64, before.elapsed().as_micros() as u64, packet.len() as u64, 0, 0, 0]);
                    }
                }
            }
            // Drop/credit happens after write_all, never upon wire receipt.
            drop(packet);
        }
        write
            .shutdown()
            .await
            .map_err(|e| format!("socket shutdown: {e}"))
    };
    // Cancellation must interrupt local socket IO too, not only Flow::recv.
    // Dropping the joined futures releases a Received packet held by write_all.
    tokio::select! {
        biased;
        _ = sender.closed() => return Err("Flow cancelled".into()),
        result = async { tokio::try_join!(upload, download) } => { result?; }
    }
    flow.finish().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Endpoint, FlowKind, Role};
    use std::time::Duration;
    use tokio::io::duplex;

    #[tokio::test]
    async fn alternating_reads_return_all_credits_and_keep_reverse_half_open() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (a, b) = duplex(4096);
            let (client, server) = tokio::join!(
                Endpoint::start(a, Role::Client, Config::default()),
                Endpoint::start(b, Role::Server, Config::default())
            );
            let (client, server) = (client.unwrap(), server.unwrap());
            let (left, mut right) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
                let f = server.accept().await.unwrap().flow;
                f.accept().unwrap();
                f
            });
            let mut left = left.unwrap();
            let (mut app, mut socket) = duplex(TCP_CHUNK);
            let task = tokio::spawn(async move { relay(&mut left, &mut socket, |_, _| {}).await });
            for (i, n) in [TCP_CHUNK, 3, TCP_CHUNK, 1, TCP_CHUNK - 1, TCP_CHUNK]
                .into_iter()
                .enumerate()
            {
                let data = vec![i as u8; n];
                app.write_all(&data).await.unwrap();
                assert_eq!(&*right.recv().await.unwrap().unwrap(), &data);
            }
            app.shutdown().await.unwrap();
            assert!(right.recv().await.unwrap().is_none());
            right.sender().send(b"ok".to_vec()).await.unwrap();
            right.sender().eof().await.unwrap();
            let mut response = Vec::new();
            app.read_to_end(&mut response).await.unwrap();
            assert_eq!(response, b"ok");
            task.await.unwrap().unwrap();
            assert_eq!(client.snapshot().send_queue_bytes, 0);
        })
        .await
        .unwrap();
    }
}
