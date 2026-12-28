//! Small, independent SOCKS probes. These exercise the proxy, not OS interception.
use crate::udp_protocol::{self, PacketAddress};
use crate::dns_policy::DnsPolicy;
use serde::Serialize;
use crate::session_api::{ApiError, ErrorCode};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(3);
const TCP4: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(std::net::Ipv4Addr::new(1, 1, 1, 1)),
    443,
);
const TCP6: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V6(std::net::Ipv6Addr::new(
        0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111,
    )),
    443,
);
const TCP4_BACKUP: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(std::net::Ipv4Addr::new(9,9,9,9)), 443);
#[cfg(test)]
const DNS: SocketAddr = SocketAddr::new(TCP4.ip(), 53);
const QUESTION: &[u8] = b"\x07example\x03com\x00\x00\x01\x00\x01";

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Passed { ms: u64 },
    Failed { detail: String },
    Unsupported,
    Unverified { detail:String },
}

impl Outcome {
    fn from_result(started: Instant, result: io::Result<()>) -> Self {
        match result {
            Ok(()) => Self::Passed {
                ms: started.elapsed().as_millis() as u64,
            },
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                Self::Failed {
                    detail: "Нет ответа за 3 с".into(),
                }
            }
            Err(error) => Self::Failed {
                detail: error.to_string(),
            },
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct Report {
    tcp: Outcome,
    udp: Outcome,
    dns: Outcome,
    ipv6: Outcome,
    checked_at: u64,
    dns_resolver: String,
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct Snapshot {
    running: bool,
    report: Option<Report>,
}

impl Snapshot {
    /// Keep a timestamp for freshness; an unsupported test has no verdict.
    pub fn probes(&self) -> Option<crate::diagnostics::Probes> {
        use crate::diagnostics::{Evidence, Probes};
        let report = self.report.as_ref()?;
        let evidence = |outcome: &Outcome| match outcome {
            Outcome::Passed { .. } => Evidence::Confirmed,
            Outcome::Failed { .. } => Evidence::Failed,
            Outcome::Unsupported | Outcome::Unverified { .. } => Evidence::Unknown,
        };
        Some(Probes {
            checked_at: report.checked_at,
            tcp: evidence(&report.tcp),
            udp: evidence(&report.udp),
            dns: evidence(&report.dns),
            ipv6: evidence(&report.ipv6),
            dns_resolver: report.dns_resolver.clone(),
        })
    }
}

#[derive(Default)]
pub struct Checks(Mutex<Snapshot>);

#[cfg(windows)]
pub enum RecoveryResult {
    Confirmed,
    UdpUnconfirmed,
    Failed,
}

impl Checks {
    #[cfg(windows)]
    pub fn recovery_result(&self, supports_udp: bool) -> Option<RecoveryResult> {
        let snapshot = self.0.lock().unwrap();
        let report = snapshot.report.as_ref()?;
        if !matches!(report.tcp, Outcome::Passed { .. }) {
            return Some(RecoveryResult::Failed);
        }
        if !supports_udp {
            return Some(RecoveryResult::Confirmed);
        }
        Some(match (&report.dns, &report.udp) {
            (Outcome::Passed { .. }, Outcome::Passed { .. }) => RecoveryResult::Confirmed,
            (Outcome::Passed { .. }, Outcome::Unverified { .. }) => RecoveryResult::UdpUnconfirmed,
            _ => RecoveryResult::Failed,
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        self.0.lock().unwrap().clone()
    }

    pub fn start(self: &Arc<Self>, proxy: SocketAddr, supports_udp: bool) -> io::Result<bool> {
        self.start_with_dns(proxy, supports_udp, DnsPolicy::default())
    }

    pub fn start_with_dns(self: &Arc<Self>, proxy: SocketAddr, supports_udp: bool, dns: DnsPolicy) -> io::Result<bool> {
        dns.validate().map_err(|error| invalid(&error))?;
        if !proxy.ip().is_loopback() {
            return Err(invalid("Проверка доступна только для локального прокси"));
        }
        let mut snapshot = self.0.lock().unwrap();
        if snapshot.running {
            return Ok(false);
        }
        let checks = Arc::clone(self);
        let worker = std::thread::Builder::new().name("connection-checks".into());
        worker.spawn(move || {
            let dns_resolver = dns.resolver.to_string();
            let (tcp, ipv6, (udp, dns)) = std::thread::scope(|scope| {
                let tcp = scope.spawn(|| check_tcp_any(proxy, &[TCP4, TCP4_BACKUP]));
                let ipv6 = scope.spawn(|| check_tcp(proxy, TCP6));
                let datagrams = if supports_udp {
                    check_policy_dns(proxy, &dns)
                } else {
                    (Outcome::Unsupported, Outcome::Unsupported)
                };
                (tcp.join().unwrap(), ipv6.join().unwrap(), datagrams)
            });
            *checks.0.lock().unwrap() = Snapshot {
                running: false,
                report: Some(Report {
                    tcp,
                    udp,
                    dns,
                    ipv6,
                    checked_at: epoch().as_secs(),
                    dns_resolver,
                }),
            };
        })?;
        *snapshot = Snapshot {
            running: true,
            report: None,
        };
        Ok(true)
    }
}

/// Failover validates the exit path, not merely a listening SSH port. IPv6 is optional.
pub fn verify_route(proxy: SocketAddr, supports_udp: bool) -> Result<(), String> {
    verify_route_with_dns(proxy, supports_udp, DnsPolicy::default())
}

pub fn verify_route_with_dns(proxy: SocketAddr, supports_udp: bool, dns: DnsPolicy) -> Result<(), String> {
    verify_route_typed(proxy, supports_udp, dns).map_err(|error| error.message)
}

fn route_error(name: &str, detail: &str) -> ApiError {
    let code = if name == "DNS" { ErrorCode::DnsFailed } else { ErrorCode::RecoveryFailed };
    ApiError::new(code, format!("ROUTE_DATA_FAILED: {name}: {detail}"))
}

pub fn verify_route_typed(proxy: SocketAddr, supports_udp: bool, dns: DnsPolicy) -> Result<(), ApiError> {
    dns.validate().map_err(|e| ApiError::new(ErrorCode::InvalidRequest, e))?;
    let (tcp, udp) = std::thread::scope(|scope| {
        let tcp = scope.spawn(|| check_tcp_any(proxy, &[TCP4, TCP4_BACKUP]));
        let udp = if supports_udp { Some(check_policy_dns(proxy, &dns)) } else { None };
        (tcp.join().unwrap(), udp)
    });
    let mut checks = vec![("TCP", tcp)];
    if let Some((udp, dns)) = udp { checks.extend([("UDP", udp), ("DNS", dns)]); }
    for (name, outcome) in checks {
        if let Outcome::Failed { detail } = outcome { return Err(route_error(name, &detail)); }
    }
    Ok(())
}
impl Checks {
    /// A report is counted once; polling an old failed report is not another failure.
    pub fn route_result(&self, cursor: &mut u64, supports_udp: bool) -> Option<Result<(), ApiError>> {
        let state = self.0.lock().unwrap();
        let report = state.report.as_ref()?;
        if report.checked_at <= *cursor { return None; }
        *cursor = report.checked_at;
        let mut outcomes = vec![("TCP", &report.tcp)];
        if supports_udp { outcomes.extend([("UDP", &report.udp), ("DNS", &report.dns)]); }
        for (name, result) in outcomes {
            if let Outcome::Failed { detail } = result { return Some(Err(route_error(name, &detail))); }
        }
        Some(Ok(()))
    }
}

fn epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|time| !time.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Истекло время проверки"))
}

fn read_exact(stream: &mut TcpStream, mut data: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !data.is_empty() {
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let count = stream.read(data)?;
        if count == 0 {
            return Err(invalid("Локальный прокси закрыл соединение"));
        }
        data = &mut data[count..];
    }
    Ok(())
}

// Identify only our own in-flight SOCKS handshakes. A destination address,
// request payload or time window could also match a real application flow.
type SocketPair = (SocketAddr, SocketAddr);
static CHECKS: std::sync::LazyLock<Mutex<std::collections::HashSet<SocketPair>>> =
    std::sync::LazyLock::new(Default::default);

struct ProbeSocket(SocketPair);

impl ProbeSocket {
    fn register(stream: &TcpStream) -> io::Result<Self> {
        let pair = (stream.local_addr()?, stream.peer_addr()?);
        CHECKS.lock().unwrap().insert(pair);
        Ok(Self(pair))
    }
}

impl Drop for ProbeSocket {
    fn drop(&mut self) {
        CHECKS.lock().unwrap().remove(&self.0);
    }
}

pub(crate) fn is_probe(client: SocketAddr, proxy: SocketAddr) -> bool {
    CHECKS.lock().unwrap().contains(&(client, proxy))
}

fn socks_request(
    proxy: SocketAddr,
    command: u8,
    target: SocketAddr,
    deadline: Instant,
) -> io::Result<(TcpStream, SocketAddr)> {
    let mut stream = TcpStream::connect_timeout(&proxy, remaining(deadline)?)?;
    let _probe = ProbeSocket::register(&stream)?;
    stream.set_write_timeout(Some(remaining(deadline)?))?;
    stream.write_all(&[5, 1, 0])?;
    let mut method = [0; 2];
    read_exact(&mut stream, &mut method, deadline)?;
    if method != [5, 0] {
        return Err(invalid("Локальный прокси отклонил SOCKS5"));
    }
    let mut request = udp_protocol::encode_packet(target, &[])?;
    request[..3].copy_from_slice(&[5, command, 0]);
    stream.set_write_timeout(Some(remaining(deadline)?))?;
    stream.write_all(&request)?;
    let mut head = [0; 4];
    read_exact(&mut stream, &mut head, deadline)?;
    if head[0] != 5 || head[2] != 0 {
        return Err(invalid("Некорректный ответ SOCKS5"));
    }
    if head[1] == 8 && command == 1 && target.is_ipv6() {
        return Err(io::Error::from(io::ErrorKind::Unsupported));
    }
    if head[1] != 0 {
        return Err(io::Error::other(format!(
            "Прокси отклонил запрос (код SOCKS5 {})",
            head[1]
        )));
    }
    let mut ip = proxy.ip();
    match head[3] {
        1 => {
            let mut bytes = [0; 4];
            read_exact(&mut stream, &mut bytes, deadline)?;
            ip = bytes.into();
        }
        4 => {
            let mut bytes = [0; 16];
            read_exact(&mut stream, &mut bytes, deadline)?;
            ip = bytes.into();
        }
        3 if command == 1 => {
            let mut length = [0; 1];
            read_exact(&mut stream, &mut length, deadline)?;
            read_exact(&mut stream, &mut [0; 255][..length[0] as usize], deadline)?;
        }
        _ => return Err(invalid("Неожиданный адрес в ответе SOCKS5")),
    }
    let mut port = [0; 2];
    read_exact(&mut stream, &mut port, deadline)?;
    Ok((
        stream,
        SocketAddr::new(
            if ip.is_unspecified() { proxy.ip() } else { ip },
            u16::from_be_bytes(port),
        ),
    ))
}

// A single operator's TCP outage is not evidence that the whole exit is dead.
// Both bounded SOCKS requests stay inside the tunnel and run concurrently.
fn check_tcp_any(proxy: SocketAddr, targets: &[SocketAddr]) -> Outcome {
    let results = std::thread::scope(|scope| {
        let pending: Vec<_> = targets.iter().map(|&target| scope.spawn(move || check_tcp(proxy,target))).collect();
        pending.into_iter().map(|task| task.join().unwrap()).collect::<Vec<_>>()
    });
    if let Some(ms) = results.iter().filter_map(|outcome| match outcome { Outcome::Passed {ms} => Some(*ms), _=>None }).min() {
        Outcome::Passed {ms}
    } else {
        Outcome::Failed {detail:"Не удалось открыть TCP через туннель к независимым проверочным адресам".into()}
    }
}

fn check_tcp(proxy: SocketAddr, target: SocketAddr) -> Outcome {
    let started = Instant::now();
    match socks_request(proxy, 1, target, started + TIMEOUT) {
        Err(err) if target.is_ipv6() && err.kind() == io::ErrorKind::Unsupported => Outcome::Unsupported,
        result => Outcome::from_result(started, result.map(drop)),
    }
}

// A DNS reply in DoT mode tests TLS/TCP at the exit, never UDP egress.
fn check_policy_dns(proxy: SocketAddr, policy: &DnsPolicy) -> (Outcome, Outcome) {
    if policy.tls.is_none() { return check_dns(proxy, policy.endpoint()); }
    std::thread::scope(|scope| {
        let dns = scope.spawn(|| check_dns(proxy, policy.endpoint()).1);
        let started = Instant::now();
        let target = "162.159.200.1:123".parse().unwrap();
        let query = ntp_probe_query(rand::random());
        let udp = match udp_reply(proxy, target, &query, started + TIMEOUT, |reply| ntp_probe_succeeded(reply, &query)) {
            Ok(_)=>Outcome::from_result(started,Ok(())),
            // UDP/123 can be filtered independently of voice/QUIC. A missed NTP
            // reply is not enough to fail an otherwise working TLS/TCP route.
            Err(_)=>Outcome::Unverified { detail:"Проверочный UDP/NTP не ответил. Это не доказывает недоступность UDP других приложений.".into() }
        };
        (udp, dns.join().unwrap())
    })
}

/// Connectivity only; timestamps are random cookies, never used to set a clock.
pub fn ntp_probe_query(nonce: [u8; 8]) -> Vec<u8> {
    let mut packet = vec![0; 48]; packet[0] = 0x23;
    packet[40..48].copy_from_slice(&nonce); packet
}
pub fn ntp_probe_succeeded(reply: &[u8], query: &[u8]) -> bool {
    reply.len() >= 48 && query.len() == 48 && reply[0] & 7 == 4
        && matches!((reply[0] >> 3) & 7, 3 | 4) && reply[0] >> 6 != 3
        && (1..=15).contains(&reply[1]) && reply[24..32] == query[40..48]
}

fn check_dns(proxy: SocketAddr, resolver: SocketAddr) -> (Outcome, Outcome) {
    let started = Instant::now();
    match dns_reply(proxy, resolver, started + TIMEOUT) {
        Ok(has_answer) => {
            let udp = Outcome::from_result(started, Ok(()));
            let dns = if has_answer {
                udp.clone()
            } else {
                Outcome::Failed {
                    detail: "Резолвер ответил, но не вернул IPv4-адрес".into(),
                }
            };
            (udp, dns)
        }
        Err(error) => {
            let failure = Outcome::from_result(started, Err(error));
            (failure.clone(), failure)
        }
    }
}

fn dns_reply(proxy: SocketAddr, resolver: SocketAddr, deadline: Instant) -> io::Result<bool> {
    let id = (epoch().subsec_nanos() as u16).to_be_bytes();
    let query = dns_probe_query(id);
    let reply = udp_reply(proxy, resolver, &query, deadline, |reply| dns_probe_matches(reply, &query))?;
    Ok(dns_probe_succeeded(&reply, &query))
}

fn udp_reply(proxy: SocketAddr, target: SocketAddr, query: &[u8], deadline: Instant,
    matches: impl Fn(&[u8]) -> bool) -> io::Result<Vec<u8>> {
    let unspecified = SocketAddr::new(if proxy.is_ipv4() { "0.0.0.0".parse().unwrap() } else { "::".parse().unwrap() }, 0);
    let (_control, relay) = socks_request(proxy, 3, unspecified, deadline)?;
    if !relay.ip().is_loopback() || relay.port() == 0 {
        return Err(invalid("Прокси вернул некорректный адрес UDP"));
    }
    let socket = UdpSocket::bind(SocketAddr::new(relay.ip(), 0))?;
    socket.connect(relay)?;
    socket.set_write_timeout(Some(remaining(deadline)?))?;
    socket.send(&udp_protocol::encode_packet(target, query)?)?;
    let mut buffer = [0; 4096];
    loop {
        socket.set_read_timeout(Some(remaining(deadline)?))?;
        let size = socket.recv(&mut buffer)?;
        let Ok(packet) = udp_protocol::parse_packet(&buffer[..size]) else { continue; };
        if packet.address == PacketAddress::Socket(target) && matches(packet.payload) {
            return Ok(packet.payload.to_vec());
        }
    }
}

pub fn dns_probe_query(id: [u8; 2]) -> Vec<u8> {
    let mut query = Vec::from(id);
    query.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    query.extend_from_slice(QUESTION);
    query
}

pub fn dns_probe_matches(reply: &[u8], query: &[u8]) -> bool {
    reply.len() >= 12
        && reply.get(..2) == query.get(..2)
        && reply[2] & 0xf8 == 0x80
        && reply[4..6] == [0, 1]
        && reply.get(12..12 + QUESTION.len())
            .is_some_and(|question| question.eq_ignore_ascii_case(QUESTION))
}

pub fn dns_probe_succeeded(reply: &[u8], query: &[u8]) -> bool {
    dns_probe_matches(reply, query)
        && reply[2] & 2 == 0 && reply[3] & 15 == 0 && has_ipv4_answer(reply)
}

// Skip each answer's name (uncompressed or a compression pointer). The probe
// asks an A-only question and does not need to resolve the pointer itself.
fn has_ipv4_answer(reply: &[u8]) -> bool {
    let mut offset = 12 + QUESTION.len();
    for _ in 0..u16::from_be_bytes([reply[6], reply[7]]) {
        loop {
            match reply.get(offset).copied() {
                Some(0) => {
                    offset += 1;
                    break;
                }
                Some(byte) if byte & 0xc0 == 0xc0 => {
                    offset += 2;
                    break;
                }
                Some(byte) if byte < 64 => offset += 1 + byte as usize,
                _ => return false,
            }
        }
        let Some(record) = reply.get(offset..offset + 10) else {
            return false;
        };
        let size = u16::from_be_bytes([record[8], record[9]]) as usize;
        offset += 10;
        if offset + size > reply.len() {
            return false;
        }
        if record[..4] == [0, 1, 0, 1] && size == 4 {
            return true;
        }
        offset += size;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn route_reports_count_once_and_optional_ipv6_does_not_trigger_failover() {
        let checks=Checks::default();let mut cursor=0;
        let make=|at,tcp| Snapshot {running:false,report:Some(Report {tcp,udp:Outcome::Passed{ms:1},dns:Outcome::Passed{ms:1},ipv6:Outcome::Failed{detail:"no IPv6".into()},checked_at:at,dns_resolver:"1.1.1.1".into()})};
        *checks.0.lock().unwrap()=make(1,Outcome::Failed{detail:"TCP timeout".into()});
        assert_eq!(checks.route_result(&mut cursor,true).unwrap().unwrap_err().code,ErrorCode::RecoveryFailed);
        assert!(checks.route_result(&mut cursor,true).is_none());
        *checks.0.lock().unwrap()=make(2,Outcome::Passed{ms:1});
        assert!(checks.route_result(&mut cursor,true).unwrap().is_ok());
        let mut failed = make(3,Outcome::Passed{ms:1});
        failed.report.as_mut().unwrap().dns=Outcome::Failed{detail:"TCP timeout".into()};
        *checks.0.lock().unwrap()=failed;
        assert_eq!(checks.route_result(&mut cursor,true).unwrap().unwrap_err().code,ErrorCode::DnsFailed);
    }
    #[test]
    fn a_single_unreachable_tcp_operator_does_not_fail_the_route() {
        let proxy=TcpListener::bind("127.0.0.1:0").unwrap();
        let address=proxy.local_addr().unwrap();
        let targets=["203.0.113.1:443".parse().unwrap(),"198.51.100.1:443".parse().unwrap()];
        std::thread::scope(|scope| {
            let server=scope.spawn(|| {
                let mut seen=Vec::new();
                for _ in 0..2 {
                    let (mut client,_)=proxy.accept().unwrap();
                    client.set_read_timeout(Some(TIMEOUT)).unwrap();
                    let mut greeting=[0;3];client.read_exact(&mut greeting).unwrap();
                    client.write_all(&[5,0]).unwrap();
                    let mut request=[0;10];client.read_exact(&mut request).unwrap();
                    let destination=SocketAddr::from(([request[4],request[5],request[6],request[7]],u16::from_be_bytes([request[8],request[9]])));
                    seen.push(destination);
                    let reply=if destination==targets[0] {5} else {0};
                    client.write_all(&[5,reply,0,1,0,0,0,0,0,0]).unwrap();
                }
                seen.sort();let mut expected=targets.to_vec();expected.sort();assert_eq!(seen,expected);
            });
            assert!(matches!(check_tcp_any(address,&targets),Outcome::Passed {..}));
            server.join().unwrap();
        });
    }
    #[test]
    fn invalid_dns_cannot_launch_a_probe_or_fall_back_to_system_dns() {
        let checks=Arc::new(Checks::default());
        let bad=DnsPolicy {resolver:"0.0.0.0".parse().unwrap(),..Default::default()};
        assert!(checks.start_with_dns("127.0.0.1:1".parse().unwrap(),true,bad).is_err());
        assert!(!checks.snapshot().running);
    }

    #[test]
    fn udp_delivery_does_not_mean_dns_resolution_succeeded() {
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = proxy.local_addr().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let (mut control, _) = proxy.accept().unwrap();
                control.set_read_timeout(Some(TIMEOUT)).unwrap();
                let mut greeting = [0; 3];
                control.read_exact(&mut greeting).unwrap();
                assert_eq!(greeting, [5, 1, 0]);
                control.write_all(&[5, 0]).unwrap();
                let mut request = [0; 10];
                control.read_exact(&mut request).unwrap();
                assert_eq!(request, [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
                let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
                relay.set_read_timeout(Some(TIMEOUT)).unwrap();
                let mut response =
                    udp_protocol::encode_packet(relay.local_addr().unwrap(), &[]).unwrap();
                response[0] = 5;
                control.write_all(&response).unwrap();
                let mut query = [0; 512];
                let (size, sender) = relay.recv_from(&mut query).unwrap();
                // A legitimate NXDOMAIN traverses UDP, but provides no address.
                query[12] = 0x81;
                query[13] = 0x83;
                query[10] ^= 1;
                relay.send_to(&query[..size], sender).unwrap(); // Ignore a different ID.
                query[10] ^= 1;
                relay.send_to(&query[..size], sender).unwrap();
            });
            let (udp, dns) = check_dns(addr, DNS);
            assert!(matches!(udp, Outcome::Passed { .. }));
            assert!(matches!(dns, Outcome::Failed { .. }));
        });
    }

    #[test]
    fn a_truncated_dns_answer_cannot_pass() {
        let mut reply = vec![0, 0, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
        reply.extend_from_slice(QUESTION);
        reply.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 1, 2, 3]);
        assert!(!has_ipv4_answer(&reply));
        reply.push(4);
        assert!(has_ipv4_answer(&reply));
    }
}

#[cfg(test)]
mod ntp_tests {
    use super::*;
    #[test] fn ntp_requires_matching_cookie_and_server_response() {
        let query=ntp_probe_query([42;8]); let mut reply=vec![0;48]; reply[0]=0x24; reply[1]=2;
        reply[24..32].copy_from_slice(&query[40..48]); assert!(ntp_probe_succeeded(&reply,&query));
        reply[24]^=1; assert!(!ntp_probe_succeeded(&reply,&query)); reply[24]^=1;
        reply[1]=0; assert!(!ntp_probe_succeeded(&reply,&query)); reply[1]=2;
        reply[0]=0xe4; assert!(!ntp_probe_succeeded(&reply,&query));
        assert!(!ntp_probe_succeeded(&query,&query));
    }
}

#[cfg(test)]
mod probe_identity_tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn only_ipv6_address_type_rejection_means_unsupported() {
        for (target, code, unsupported) in [(TCP6, 8, true), (TCP6, 1, false), (TCP4, 8, false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let proxy = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, client) = listener.accept().unwrap();
                stream.read_exact(&mut [0; 3]).unwrap();
                assert!(is_probe(client, proxy));
                assert!(!is_probe(proxy, client));
                stream.write_all(&[5, 0]).unwrap();
                stream.read_exact(&mut vec![0; if target.is_ipv6() { 22 } else { 10 }]).unwrap();
                stream.write_all(&[5, code, 0, 1]).unwrap();
                client
            });
            let result = check_tcp(proxy, target);
            assert!(!is_probe(server.join().unwrap(), proxy));
            assert_eq!(matches!(result, Outcome::Unsupported), unsupported);
            assert_eq!(matches!(result, Outcome::Failed { .. }), !unsupported);
        }
    }
}
