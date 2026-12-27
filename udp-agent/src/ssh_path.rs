//! Read only the kernel TCP_INFO for the transport named by sshd.
//! No socket enumeration, external commands, network traffic or privileges.
use std::net::IpAddr;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

const REQUEST: usize = 16 + 56; // nlmsghdr + inet_diag_req_v2
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const INET_DIAG_INFO: u16 = 2;

fn request(connection: &str) -> Option<[u8; REQUEST]> {
    let mut fields = connection.split_ascii_whitespace();
    let mut endpoint = || {
        let ip = fields.next()?.parse::<IpAddr>().ok()?;
        let port = fields.next()?.parse::<u16>().ok()?;
        (port != 0 && !ip.is_unspecified()).then_some((ip, port))
    };
    let (remote, peer) = endpoint()?;
    let (local, port) = endpoint()?;
    if fields.next().is_some() {
        return None;
    }
    let mut msg = [0; REQUEST];
    msg[..4].copy_from_slice(&(REQUEST as u32).to_ne_bytes());
    msg[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    msg[6..8].copy_from_slice(&1u16.to_ne_bytes()); // REQUEST, never DUMP
    msg[17] = 6;
    msg[18] = 1 << (INET_DIAG_INFO - 1);
    msg[20..24].copy_from_slice(&2u32.to_ne_bytes()); // TCP_ESTABLISHED
    msg[24..26].copy_from_slice(&port.to_be_bytes());
    msg[26..28].copy_from_slice(&peer.to_be_bytes());
    match (local, remote) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            msg[16] = 2;
            msg[28..32].copy_from_slice(&a.octets());
            msg[44..48].copy_from_slice(&b.octets());
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            msg[16] = 10;
            msg[28..44].copy_from_slice(&a.octets());
            msg[44..60].copy_from_slice(&b.octets());
        }
        _ => return None,
    }
    msg[64..].fill(0xff); // INET_DIAG_NOCOOKIE until the first response
    Some(msg)
}

fn info<'a>(msg: &mut [u8; REQUEST], packet: &'a [u8]) -> Option<&'a [u8]> {
    let len = u32::from_ne_bytes(packet.get(..4)?.try_into().ok()?) as usize;
    let reply = packet.get(..len)?;
    if len < 88
        || reply[4..6] != msg[4..6]
        || reply[8..12] != msg[8..12]
        || reply[16] != msg[16]
        || reply[17] != 1
        || reply[20..56] != msg[24..60]
        || (msg[64..] != [0xff; 8] && reply[60..68] != msg[64..])
    {
        return None;
    }
    // inet_diag_msg is 72 bytes. Every rtattr includes its four-byte header.
    let mut attrs = &reply[88..];
    while attrs.len() >= 4 {
        let size = u16::from_ne_bytes([attrs[0], attrs[1]]) as usize;
        let value = attrs.get(4..size)?;
        if u16::from_ne_bytes([attrs[2], attrs[3]]) == INET_DIAG_INFO {
            msg[64..].copy_from_slice(&reply[60..68]);
            return Some(value);
        }
        attrs = attrs.get((size + 3) & !3..)?;
    }
    None
}

#[cfg(target_os = "linux")]
pub(crate) struct Path {
    fd: OwnedFd,
    msg: [u8; REQUEST],
    seq: u32,
}

#[cfg(target_os = "linux")]
impl Path {
    pub fn open() -> Option<Self> {
        let msg = request(&std::env::var("SSH_CONNECTION").ok()?)?;
        // SAFETY: socket returns a new descriptor, transferred to OwnedFd once.
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                libc::NETLINK_SOCK_DIAG,
            )
        };
        if fd < 0 {
            return None;
        }
        Some(Self {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
            msg,
            seq: 0,
        })
    }

    pub fn sample<'a>(&mut self, buf: &'a mut [u8]) -> Option<&'a [u8]> {
        self.seq = self.seq.wrapping_add(1);
        self.msg[8..12].copy_from_slice(&self.seq.to_ne_bytes());
        let fd = self.fd.as_raw_fd();
        // SAFETY: both buffers and the sockaddr are live for these synchronous
        // calls. A zero port ID targets the kernel. Reject userspace replies.
        unsafe {
            let mut addr: libc::sockaddr_nl = std::mem::zeroed();
            addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            let size = std::mem::size_of_val(&addr) as libc::socklen_t;
            if libc::sendto(
                fd,
                self.msg.as_ptr().cast(),
                REQUEST,
                0,
                (&raw const addr).cast(),
                size,
            ) != REQUEST as isize
            {
                return None;
            }
            let mut len = size;
            let n = libc::recvfrom(
                fd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                libc::MSG_TRUNC,
                (&raw mut addr).cast(),
                &mut len,
            );
            if n <= 0
                || len != size
                || addr.nl_pid != 0
                || addr.nl_family != libc::AF_NETLINK as libc::sa_family_t
            {
                return None;
            }
            info(&mut self.msg, buf.get(..n as usize)?)
        }
    }
}

// Do not shorten normal heartbeat deadlines on mobile sleep, slow paths or
// multi-hop links with a responsive last hop. Require independent TCP evidence
// of sustained loss on the same socket across two five-second telemetry ticks.
#[derive(Default)]
pub(crate) struct StalePath {
    #[cfg(target_os = "linux")]
    path: Option<Path>,
    previous: Option<(std::time::Instant, u64, u64, u64)>,
}

impl StalePath {
    #[cfg(target_os = "linux")]
    pub fn expired(&mut self, hb: &secret_tunnel_mux::HeartbeatSnapshot, busy: bool) -> bool {
        if busy || !Self::candidate(hb) {
            self.previous = None;
            self.path = None;
            return false;
        }
        let mut buf = [0; 1024];
        if self.path.is_none() {
            self.path = Path::open();
        }
        let sample = self.path.as_mut().and_then(|path| path.sample(&mut buf));
        self.observe(hb, sample, std::time::Instant::now())
    }

    fn candidate(hb: &secret_tunnel_mux::HeartbeatSnapshot) -> bool {
        hb.acknowledged > 0
            && hb.flushed_age_ms.is_some_and(|age| age >= 30_000)
            && hb.last_payload_age_ms.is_none_or(|age| age >= 30_000)
            && hb.timeout_ms == 60_000
            && hb.last_rtt_ms.is_some_and(|ms| ms < 4_000)
    }

    fn observe(
        &mut self,
        hb: &secret_tunnel_mux::HeartbeatSnapshot,
        info: Option<&[u8]>,
        now: std::time::Instant,
    ) -> bool {
        let old = self.previous.take();
        // Linux UAPI tcp_info. Require ESTABLISHED, outstanding bytes, repeated
        // RTOs, no recent inbound data/ACK, and no movement of either counter.
        let Some(tcp) = info.filter(|v| v.len() >= 136) else {
            return false;
        };
        let word = |n| u32::from_ne_bytes(tcp[n..n + 4].try_into().unwrap());
        if !Self::candidate(hb)
            || tcp[0] != 1
            || tcp[2] < 3
            || word(24) == 0
            || word(52) < 30_000
            || word(56) < 30_000
        {
            return false;
        }
        let ack = u64::from_ne_bytes(tcp[120..128].try_into().unwrap());
        let rx = u64::from_ne_bytes(tcp[128..136].try_into().unwrap());
        self.previous = Some((now, hb.probes, ack, rx));
        old.is_some_and(|(at, probe, sent, received)| {
            (4_000..=7_000).contains(&now.saturating_duration_since(at).as_millis())
                && (probe, sent, received) == (hb.probes, ack, rx)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_repeated_transport_stall_retires_the_agent() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let later = now + Duration::from_secs(5);
        let hb = secret_tunnel_mux::HeartbeatSnapshot {
            acknowledged: 2,
            probes: 3,
            flushed_age_ms: Some(31_000),
            last_rtt_ms: Some(90),
            timeout_ms: 60_000,
            ..Default::default()
        };
        let mut tcp = [0u8; 136];
        tcp[0] = 1;
        tcp[2] = 4;
        tcp[24..28].copy_from_slice(&1u32.to_ne_bytes());
        for n in [52, 56] {
            tcp[n..n + 4].copy_from_slice(&33_000u32.to_ne_bytes());
        }
        let first = || {
            let mut path = StalePath::default();
            assert!(!path.observe(&hb, Some(&tcp), now));
            path
        };
        assert!(first().observe(&hb, Some(&tcp), later));
        for n in [0, 2, 24, 52, 56, 120, 128] {
            let mut changed = tcp;
            if n < 120 {
                changed[n..n + 4].fill(0);
            } else {
                changed[n] = 1;
            }
            assert!(!first().observe(&hb, Some(&changed), later));
        }
        for change in 0..6 {
            let mut other = hb.clone();
            match change {
                0 => other.acknowledged = 0,
                1 => other.flushed_age_ms = None,
                2 => other.flushed_age_ms = Some(24_000),
                3 => other.last_payload_age_ms = Some(100),
                4 => other.probes += 1,
                _ => other.timeout_ms = 80_000,
            }
            assert!(!first().observe(&other, Some(&tcp), later));
        }
        assert!(!first().observe(&hb, Some(&tcp), later + Duration::from_secs(5)));
        let mut path = first();
        assert!(!path.observe(&hb, Some(&tcp[..135]), later));
        assert!(!path.observe(&hb, Some(&tcp), later + Duration::from_secs(5)));
    }

    #[test]
    fn exact_tuple_and_cookie_only() {
        let mut msg = request("192.0.2.1 40000 192.0.2.2 22").unwrap();
        assert_eq!(&msg[24..28], &[0, 22, 156, 64]);
        assert_eq!(&msg[28..32], &[192, 0, 2, 2]);
        assert_eq!(&msg[44..48], &[192, 0, 2, 1]);
        assert_eq!(&msg[6..8], &1u16.to_ne_bytes());
        let mut reply = vec![0u8; 316];
        reply[0..4].copy_from_slice(&316u32.to_ne_bytes());
        reply[4..6].copy_from_slice(&msg[4..6]);
        reply[16] = 2;
        reply[17] = 1;
        reply[20..56].copy_from_slice(&msg[24..60]);
        reply[88..90].copy_from_slice(&228u16.to_ne_bytes());
        reply[90..92].copy_from_slice(&2u16.to_ne_bytes());
        for len in 0..316 {
            assert!(info(&mut msg, &reply[..len]).is_none());
        }
        assert_eq!(info(&mut msg, &reply).unwrap().len(), 224);
        for at in [4, 8, 16, 17, 20, 36, 60, 90] {
            reply[at] ^= 1;
            assert!(info(&mut msg, &reply).is_none());
            reply[at] ^= 1;
        }
        for size in [0u16, 3, 229] {
            reply[88..90].copy_from_slice(&size.to_ne_bytes());
            assert!(info(&mut msg, &reply).is_none());
        }
    }

    #[test]
    fn require_matching_families_and_nonzero_ports() {
        assert_eq!(request("2001:db8::1 50000 2001:db8::2 22").unwrap()[16], 10);
        for v in [
            "",
            "::1 123 192.0.2.1 22",
            "::1 123 :: 22",
            "::1 0 ::1 22",
            "::1 1 ::1 22 extra",
            "localhost 123 localhost 22",
        ] {
            assert!(request(v).is_none());
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[tokio::test]
#[ignore = "requires an authenticated SSH exec session on a supported Linux server"]
async fn current_ssh_session() {
    let mut path = Path::open().expect("missing SSH connection or socket diagnostics");
    let mut bytes = [0; 1024];
    let mut policy = secret_tunnel_mux::tcp_pacing::Pacing::default();
    for _ in 0..3 {
        let info = path.sample(&mut bytes).expect("no matching kernel record");
        assert!(policy
            .channel_rate(std::time::Instant::now(), info)
            .is_some());
        tokio::time::sleep(std::time::Duration::from_millis(55)).await;
    }
}
