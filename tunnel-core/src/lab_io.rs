//! Byte counts only. No raw SSH data, keys, remote strings or socket addresses.
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Default)]
struct Stage {
    rx: AtomicU64,
    tx: AtomicU64,
    delivered: AtomicU64,
    blocked: AtomicU64,
}
static STAGES: std::sync::LazyLock<[Stage; 4]> = std::sync::LazyLock::new(Default::default);

fn now() -> u64 {
    super::RUN
        .get()
        .map_or(0, |run| run.epoch.elapsed().as_millis() as u64 + 1)
}

pub(crate) fn delivered(port: u16, bytes: usize) {
    let idx = match port {
        32101 => 1,
        32102 => 2,
        32103 => 3,
        _ => return,
    };
    STAGES[idx].delivered.fetch_add(bytes as u64, Relaxed);
}

#[cfg(target_os = "linux")]
pub(crate) fn sample() -> Vec<serde_json::Value> {
    STAGES
        .iter()
        .map(|stage| {
            let blocked = stage.blocked.load(Relaxed);
            serde_json::json!({
                "rx": stage.rx.load(Relaxed),
                "tx": stage.tx.load(Relaxed),
                "delivered": stage.delivered.load(Relaxed),
                "pending_write_ms": (blocked != 0).then(|| now().saturating_sub(blocked)),
            })
        })
        .collect()
}

pub(crate) struct Meter<S> {
    inner: S,
    index: usize,
    delay: bool,
    resume: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<S> Meter<S> {
    pub(crate) fn new(inner: S, index: usize) -> Self {
        Self {
            inner,
            index,
            delay: index == 1 && std::env::var("ST_LAB_PAUSE_RX").as_deref() == Ok("1"),
            resume: None,
        }
    }
}
impl<S: AsyncRead + Unpin> AsyncRead for Meter<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        // An explicitly scheduled pause in just one consumer, never in the
        // executor, external TCP peer or the SSH session's write path.
        if self.delay && STAGES[self.index].rx.load(Relaxed) >= 128 * 1024 {
            self.delay = false;
            super::mark("reader_pause");
            self.resume = Some(Box::pin(tokio::time::sleep(
                std::time::Duration::from_millis(100),
            )));
        }
        if let Some(resume) = self.resume.as_mut() {
            std::task::ready!(resume.as_mut().poll(cx));
            self.resume = None;
            super::mark("reader_resumed");
        }
        let start = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        STAGES[self.index]
            .rx
            .fetch_add((buf.filled().len() - start) as u64, Relaxed);
        result
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for Meter<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        let s = &STAGES[self.index];
        match &result {
            Poll::Pending => {
                let _ = s.blocked.compare_exchange(0, now(), Relaxed, Relaxed);
            }
            Poll::Ready(value) => {
                s.blocked.store(0, Relaxed);
                if let Ok(n) = value {
                    s.tx.fetch_add(*n as u64, Relaxed);
                }
            }
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
