//! Limit bursts on a previously fast connection during a reordering episode.
//! No timer task, extra socket, route change, or action on idle tunnels.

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
const BURST_LIMIT: u64 = 600_000;

#[derive(Default)]
pub struct Pacing {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    sampled: Option<Instant>,
    reordered: u32,
    last_pressure: Option<Instant>,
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

    // Never raise an administrator's existing ceiling or undo a subsequent
    // external change. A failed syscall leaves ownership unchanged for retry.
    fn apply(&mut self, needed: bool, current: u64, mut set: impl FnMut(u64) -> bool) {
        if self.original.is_some() && current != BURST_LIMIT {
            self.original = None;
            self.last_pressure = None;
            return;
        }
        match (needed, self.original) {
            (true, None) if current > BURST_LIMIT && set(BURST_LIMIT) => {
                self.original = Some(current)
            }
            (false, Some(original)) if set(original) => self.original = None,
            _ => {}
        }
    }

    /// Seed the counter before starting a channel on an established connection.
    /// Reordering during authentication is not evidence of current pressure.
    pub fn from_channel(info: &[u8]) -> Option<Self> {
        let tcp = TcpSnapshot::decode(info)?;
        (info[0] == 1).then_some(Self {
            reordered: tcp.reordered?,
            ..Default::default()
        })
    }

    /// For an SSH exec channel that can inspect but cannot own the outer
    /// socket. Never stack channel pacing on an equal or tighter kernel cap.
    pub fn channel_rate(&mut self, now: Instant, info: &[u8]) -> Option<u64> {
        let tcp = TcpSnapshot::decode(info)?;
        if info[0] != 1 {
            return None;
        }
        Some(if self.needed(now, &tcp) && tcp.max_rate > BURST_LIMIT {
            BURST_LIMIT
        } else {
            0
        })
    }

    /// One instance per connected TCP socket. False means it has closed.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn observe(&mut self, socket: std::os::fd::BorrowedFd<'_>) -> std::io::Result<bool> {
        use std::os::fd::AsRawFd;
        let now = Instant::now();
        if self
            .sampled
            .is_some_and(|at| now.duration_since(at) < SAMPLE)
        {
            return Ok(true);
        }
        self.sampled = Some(now);
        let mut buf = [0u8; 256];
        let mut len = buf.len() as libc::socklen_t;
        // SAFETY: socket is borrowed for both calls, and len bounds the writable buffer.
        if unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::IPPROTO_TCP,
                libc::TCP_INFO,
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let info = &buf[..(len as usize).min(buf.len())];
        if info.first() != Some(&1) {
            return Ok(false);
        }
        let Some(tcp) = TcpSnapshot::decode(info) else {
            return Err(std::io::ErrorKind::Unsupported.into());
        };
        let needed = self.needed(now, &tcp);
        let mut result = Ok(true);
        self.apply(needed, tcp.max_rate, |rate| {
            // SAFETY: the option consumes one native unsigned 64-bit rate.
            if unsafe {
                libc::setsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    SO_MAX_PACING_RATE,
                    (&rate as *const u64).cast(),
                    8,
                )
            } != 0
            {
                result = Err(std::io::Error::last_os_error());
                return false;
            }
            true
        });
        result
    }
}

#[derive(Default, Clone)]
struct TcpSnapshot {
    rtt_us: Option<u32>,
    min_rtt_us: Option<u32>,
    congestion_window_bytes: Option<u64>,
    reordered: Option<u32>,
    max_rate: u64,
}

impl TcpSnapshot {
    // All required fields must be present. Older Android kernels truncate TCP_INFO.
    fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes = bytes.get(..224)?;
        let word = |i: usize| u32::from_ne_bytes(bytes[i..i + 4].try_into().unwrap());
        Some(Self {
            rtt_us: Some(word(68)),
            min_rtt_us: Some(word(148)),
            congestion_window_bytes: Some(u64::from(word(16)) * u64::from(word(80))),
            reordered: Some(word(220)),
            max_rate: u64::from_ne_bytes(bytes[112..120].try_into().unwrap()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_kernel_info_never_triggers_a_cap() {
        assert!(TcpSnapshot::decode(&[0; 223]).is_none());
        let mut bytes = [0u8; 224];
        let external_limit = 5_000_000_000u64;
        bytes[112..120].copy_from_slice(&external_limit.to_ne_bytes());
        bytes[220..].copy_from_slice(&17u32.to_ne_bytes());
        let snapshot = TcpSnapshot::decode(&bytes).unwrap();
        assert_eq!(snapshot.reordered, Some(17));
        assert_eq!(snapshot.max_rate, external_limit);
    }

    #[test]
    fn channel_requires_new_pressure_and_respects_kernel_limits() {
        let mut bytes = [0; 224];
        bytes[0] = 1;
        for (offset, value) in [(16, 1448u32), (68, 30_000), (80, 3), (148, 200), (220, 9)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
        }
        bytes[112..120].copy_from_slice(&u64::MAX.to_ne_bytes());
        let start = Instant::now();
        let mut policy = Pacing::from_channel(&bytes).unwrap();
        assert_eq!(policy.channel_rate(start, &bytes), Some(0));
        bytes[220..].copy_from_slice(&10u32.to_ne_bytes());
        assert_eq!(policy.channel_rate(start, &bytes), Some(BURST_LIMIT));
        bytes[112..120].copy_from_slice(&400_000u64.to_ne_bytes());
        assert_eq!(policy.channel_rate(start, &bytes), Some(0));
        bytes[112..120].copy_from_slice(&u64::MAX.to_ne_bytes());
        assert_eq!(policy.channel_rate(start + HOLD, &bytes), Some(0));
        assert!(Pacing::from_channel(&bytes[..100]).is_none());
        bytes[0] = 7;
        assert!(policy.channel_rate(start + HOLD, &bytes).is_none());
    }

    #[test]
    fn keep_lower_limits_and_retry_failed_restoration() {
        let mut state = Pacing::default();
        state.apply(true, 400000, |_| panic!());
        state.apply(true, 900000, |rate| rate == BURST_LIMIT);
        assert_eq!(state.original, Some(900000));
        state.apply(false, BURST_LIMIT, |_| false);
        assert_eq!(state.original, Some(900000));
        state.apply(false, BURST_LIMIT, |rate| rate == 900000);
        assert_eq!(state.original, None);
        state.apply(true, u64::MAX, |_| true);
        state.apply(false, 200000, |_| panic!());
        assert_eq!(state.original, None);
    }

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
