use crate::ssh_path::Path;
use secret_tunnel_mux::{tcp_pacing::Pacing, ChannelPacing};
use std::{
    future::Future,
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncWrite, Stdout},
    time::Sleep,
};

pub(crate) struct Writer {
    path: Option<Path>,
    policy: Pacing,
    sample_at: Instant,
    next: Instant,
    timer: Pin<Box<Sleep>>,
    rate: u64,
    pub stats: Arc<Mutex<ChannelPacing>>,
}

impl Writer {
    pub fn open() -> Option<Self> {
        let mut path = Path::open()?;
        let policy = Pacing::from_channel(path.sample(&mut [0; 1024])?)?;
        let now = Instant::now();
        Some(Self {
            path: Some(path),
            policy,
            sample_at: now + Duration::from_millis(50),
            next: now,
            timer: Box::pin(tokio::time::sleep(Duration::ZERO)),
            rate: 0,
            stats: Arc::new(Mutex::new(ChannelPacing {
                samples: 1,
                ..Default::default()
            })),
        })
    }

    pub fn write(
        &mut self,
        output: &mut Stdout,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let now = Instant::now();
        if self.path.is_some() && now >= self.sample_at {
            self.sample_at = now + Duration::from_millis(50);
            let mut data = [0; 1024];
            let rate = self
                .path
                .as_mut()
                .and_then(|p| p.sample(&mut data))
                .and_then(|info| self.policy.channel_rate(now, info));
            // An unsupported kernel or missing telemetry must not block SSH.
            if rate.is_none() {
                self.path = None;
            }
            self.rate = rate.unwrap_or(0);
            let mut stats = self.stats.lock().unwrap();
            stats.samples += u64::from(rate.is_some());
            stats.active = self.rate > 0;
        }
        if self.rate == 0 || buf.is_empty() {
            return Pin::new(output).poll_write(cx, buf);
        }
        // Meter one small burst at a time. Never accumulate credit while idle
        // or charge a pending/partial write for bytes not accepted by stdout.
        if self.next > now {
            self.timer.as_mut().reset(self.next.into());
            std::task::ready!(self.timer.as_mut().poll(cx));
        }
        let n = std::task::ready!(Pin::new(output).poll_write(cx, &buf[..buf.len().min(1200)]))?;
        self.next = now + Duration::from_nanos(n as u64 * 1_000_000_000 / self.rate);
        self.stats.lock().unwrap().limited_bytes += n as u64;
        Poll::Ready(Ok(n))
    }
}
