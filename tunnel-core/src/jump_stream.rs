//! A nested russh session flushes its packet writer before polling reads again.
//! Its parent may already be awaiting space in the inbound channel and cannot
//! consume that write. Drain only while blocked, retaining ciphertext in order.
use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

// Per jump, allocated lazily. Neither a stalled peer nor cancellation can leave
// an unbounded queue or a detached forwarding task.
const LIMIT: usize = 256 * 1024;

pub(super) struct JumpStream<S> {
    stream: S,
    ahead: VecDeque<u8>,
    end: Option<io::Result<()>>,
}

impl<S> JumpStream<S> {
    pub(super) fn new(stream: S) -> Self {
        Self {
            stream,
            ahead: VecDeque::new(),
            end: None,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for JumpStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if !self.ahead.is_empty() {
            let bytes = self.ahead.as_slices().0;
            let n = bytes.len().min(buf.remaining());
            buf.put_slice(&bytes[..n]);
            self.ahead.drain(..n);
            return Poll::Ready(Ok(()));
        }
        if let Some(end) = self.end.take() {
            return Poll::Ready(end);
        }
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for JumpStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(cx, buf);
        if result.is_ready() || self.end.is_some() || self.ahead.len() == LIMIT {
            return result;
        }
        // russh's single session task owns both halves and is now waiting on
        // flush_into. Never report a byte written until ChannelTx accepted it.
        let mut scratch = [0; 8192];
        let available = scratch.len().min(LIMIT - self.ahead.len());
        let mut read = ReadBuf::new(&mut scratch[..available]);
        match Pin::new(&mut self.stream).poll_read(cx, &mut read) {
            Poll::Ready(Ok(())) if !read.filled().is_empty() => {
                self.ahead.extend(read.filled());
                cx.waker().wake_by_ref();
            }
            Poll::Ready(end) => self.end = Some(end),
            Poll::Pending => {}
        }
        Poll::Pending
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
    use tokio::time::{timeout, Duration};

    async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
        mut stream: S,
        mut peer: tokio::io::DuplexStream,
    ) {
        let data: Vec<_> = (0..70001).map(|i| (i % 251) as u8).collect();
        let other: Vec<_> = data.iter().rev().copied().collect();
        let ((), ()) = tokio::join!(
            async {
                stream.write_all(&data).await.unwrap();
                stream.shutdown().await.unwrap();
                let mut out = Vec::new();
                stream.read_to_end(&mut out).await.unwrap();
                assert_eq!(out, other);
            },
            async {
                peer.write_all(&other).await.unwrap();
                peer.shutdown().await.unwrap();
                let mut out = Vec::new();
                peer.read_to_end(&mut out).await.unwrap();
                assert_eq!(out, data);
            }
        );
    }

    #[tokio::test]
    async fn nested_flush_makes_progress_under_bidirectional_pressure() {
        let (a, b) = duplex(1024);
        assert!(timeout(Duration::from_millis(50), exchange(a, b))
            .await
            .is_err());
        let (a, b) = duplex(1024);
        timeout(Duration::from_secs(3), exchange(JumpStream::new(a), b))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn cancelled_write_never_discards_prefetched_input() {
        let (a, mut b) = duplex(1024);
        let mut jump = JumpStream::new(a);
        let sender = tokio::spawn(async move {
            b.write_all(&vec![9; LIMIT + 4096]).await.unwrap();
            b.shutdown().await.unwrap();
        });
        let mut full = vec![7; 4096];
        assert!(timeout(Duration::from_millis(100), jump.write_all(&full))
            .await
            .is_err());
        assert!(jump.ahead.len() <= LIMIT);
        full.clear();
        timeout(Duration::from_secs(3), jump.read_to_end(&mut full))
            .await
            .unwrap()
            .unwrap();
        sender.await.unwrap();
        assert_eq!(full, vec![9; LIMIT + 4096]);
    }
}
