//! Limit bursts on a previously fast connection during a reordering episode.
//! No timer task, extra socket, route change, or action on idle tunnels.
use super::TcpSnapshot;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use libc::SO_MAX_PACING_RATE;
// Android NDK asm-generic/socket.h. libc only exports this on Linux.
#[cfg(target_os = "android")]
const SO_MAX_PACING_RATE: libc::c_int = 47;

#[cfg(any(target_os = "linux", target_os = "android"))]
const SAMPLE: Duration = Duration::from_millis(50);
const HOLD: Duration = Duration::from_secs(10);
// Bytes/sec, not bits/sec. The kernel still controls cwnd and loss recovery.
#[cfg(any(target_os = "linux", target_os = "android"))]
const BURST_LIMIT: u64 = 600_000;

#[derive(Default)]
pub(super) struct Pacing {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    sampled: Option<Instant>,
    reordered: u32,
    last_pressure: Option<Instant>,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    original: Option<u64>,
}

impl Pacing {
    fn needed(&mut self, now: Instant, tcp: &TcpSnapshot) -> bool {
        let Some((rtt, min)) = tcp.rtt_us.zip(tcp.min_rtt_us) else {
            self.last_pressure = None;
            return false;
        };
        let recent = tcp.reordered.is_some_and(|count| {
            let previous = std::mem::replace(&mut self.reordered, count);
            count > previous
        });
        // Neither loss alone, a high but stable RTT, nor historical reordering
        // justifies limiting a socket. Release on recovery or a quiet interval.
        if min == 0 || rtt < 12_000 || rtt < min.saturating_mul(8) {
            self.last_pressure = None;
        } else if recent && tcp.congestion_window_bytes.is_some_and(|n| n <= 32 * 1024) {
            self.last_pressure = Some(now);
        }
        self.last_pressure
            .is_some_and(|at| now.duration_since(at) < HOLD)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(super) fn observe(&mut self, fd: super::Socket) {
        let now = Instant::now();
        if self
            .sampled
            .is_some_and(|at| now.duration_since(at) < SAMPLE)
        {
            return;
        }
        self.sampled = Some(now);
        match (
            self.needed(now, &super::platform_snapshot(fd)),
            self.original,
        ) {
            (true, None) => {
                let mut rate = 0u64;
                let mut len = 8;
                // SAFETY: the calling stream owns fd for this entire call. Older
                // kernels may return a 32-bit value. Leave those sockets alone.
                if unsafe {
                    libc::getsockopt(
                        fd,
                        libc::SOL_SOCKET,
                        SO_MAX_PACING_RATE,
                        (&mut rate as *mut u64).cast(),
                        &mut len,
                    )
                } == 0
                    && len == 8
                    && rate > BURST_LIMIT
                    && set_rate(fd, BURST_LIMIT)
                {
                    self.original = Some(rate);
                }
            }
            (false, Some(rate)) if set_rate(fd, rate) => self.original = None,
            _ => {}
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_rate(fd: super::Socket, rate: u64) -> bool {
    // SAFETY: fd is borrowed during poll_write and rate lives through the call.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            SO_MAX_PACING_RATE,
            (&rate as *const u64).cast(),
            8,
        ) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressure() -> TcpSnapshot {
        TcpSnapshot {
            rtt_us: Some(30_000),
            min_rtt_us: Some(200),
            congestion_window_bytes: Some(4_344),
            reordered: Some(8),
            ..Default::default()
        }
    }

    #[test]
    fn reordering_requires_both_a_delay_jump_and_small_window() {
        for snapshot in [
            TcpSnapshot {
                reordered: None,
                ..pressure()
            },
            TcpSnapshot {
                reordered: Some(0),
                total_retransmits: Some(100),
                ..pressure()
            },
            TcpSnapshot {
                min_rtt_us: Some(22_000),
                ..pressure()
            },
            TcpSnapshot {
                rtt_us: Some(5_000),
                ..pressure()
            },
            TcpSnapshot {
                congestion_window_bytes: Some(128_000),
                ..pressure()
            },
        ] {
            assert!(!Pacing::default().needed(Instant::now(), &snapshot));
        }
    }

    #[test]
    fn old_reordering_cannot_pin_the_cap_or_reactivate_it() {
        let start = Instant::now();
        let mut pacing = Pacing::default();
        let mut tcp = pressure();
        assert!(pacing.needed(start, &tcp));
        assert!(pacing.needed(start + HOLD / 2, &tcp));
        assert!(!pacing.needed(start + HOLD, &tcp));
        tcp.reordered = Some(9);
        assert!(pacing.needed(start + HOLD, &tcp));
        assert!(!pacing.needed(
            start + HOLD,
            &TcpSnapshot {
                rtt_us: Some(400),
                ..tcp.clone()
            }
        ));
        assert!(!pacing.needed(start + HOLD, &tcp));
    }
}
