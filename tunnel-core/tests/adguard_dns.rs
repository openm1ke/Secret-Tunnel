//! Opt-in live DNS checks; endpoints and credentials are supplied privately.
use secret_tunnel_core::embedded_ssh::{
    self as ssh, EmbeddedJump, EmbeddedOptions, EmbeddedProxy, EmbeddedServer,
};
use serde::Deserialize;
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Deserialize)]
struct Profile {
    name: String,
    host: String,
    port: u16,
    user: String,
    key_path: String,
    host_key_sha256: Option<String>,
}
impl Profile {
    fn server(&self) -> EmbeddedServer {
        EmbeddedServer {
            name: self.name.clone(),
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            key_path: self.key_path.clone(),
            strict_host_key_checking: "yes".into(),
        }
    }
}
#[derive(Deserialize)]
struct Route {
    target: Profile,
    #[serde(default)]
    jumps: Vec<Profile>,
}
fn connect(port: u16) -> TcpStream {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    s.set_write_timeout(Some(Duration::from_secs(8))).unwrap();
    s.write_all(&[5, 1, 0]).unwrap();
    let mut greeting = [0; 2];
    s.read_exact(&mut greeting).unwrap();
    assert_eq!(greeting, [5, 0]);
    s
}
fn reply(s: &mut TcpStream) -> Result<(u8, Vec<u8>), String> {
    let mut header = [0; 4];
    s.read_exact(&mut header).map_err(|e| e.to_string())?;
    if header[0] != 5 || header[2] != 0 {
        return Err("invalid SOCKS header".into());
    }
    let count = match header[3] {
        1 => 4,
        4 => 16,
        _ => return Err("unexpected SOCKS bind address".into()),
    };
    let mut address = vec![0; count + 2];
    s.read_exact(&mut address).map_err(|e| e.to_string())?;
    Ok((header[1], address))
}
fn question(name: &str) -> Vec<u8> {
    let mut q = vec![0x51, 0x93, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    q
}
fn skip_name(bytes: &[u8], pos: &mut usize) -> Result<(), String> {
    loop {
        let n = *bytes.get(*pos).ok_or("truncated DNS name")?;
        *pos += 1;
        if n == 0 {
            return Ok(());
        }
        if n & 0xc0 == 0xc0 {
            if bytes.get(*pos).is_none() {
                return Err("truncated pointer".into());
            }
            *pos += 1;
            return Ok(());
        }
        if n > 63 {
            return Err("invalid DNS label".into());
        }
        *pos += n as usize;
        if *pos > bytes.len() {
            return Err("truncated label".into());
        }
    }
}
fn answers(bytes: &[u8], q: &[u8]) -> Result<(u8, Vec<IpAddr>), String> {
    if bytes.len() < q.len()
        || bytes[..2] != q[..2]
        || bytes[2] & 0x80 == 0
        || bytes[2] & 2 != 0
        || bytes[4..6] != [0, 1]
        || bytes[12..q.len()] != q[12..]
    {
        return Err("invalid DNS reply or question".into());
    }
    let rcode = bytes[3] & 15;
    if rcode != 0 && rcode != 3 {
        return Err(format!("DNS rcode {rcode}"));
    }
    let mut pos = q.len();
    let mut addresses = vec![];
    for _ in 0..u16::from_be_bytes([bytes[6], bytes[7]]) {
        skip_name(bytes, &mut pos)?;
        let h = bytes.get(pos..pos + 10).ok_or("truncated RR")?;
        pos += 10;
        let len = u16::from_be_bytes([h[8], h[9]]) as usize;
        let data = bytes.get(pos..pos + len).ok_or("truncated RDATA")?;
        pos += len;
        if h[..4] == [0, 1, 0, 1] && len == 4 {
            addresses.push(IpAddr::V4(Ipv4Addr::new(
                data[0], data[1], data[2], data[3],
            )));
        }
    }
    Ok((rcode, addresses))
}
fn dns(port: u16, tcp: bool, name: &str) -> (u8, Vec<IpAddr>) {
    let q = question(name);
    let data = if tcp {
        let mut s = connect(port);
        s.write_all(&[5, 1, 0, 1, 94, 140, 14, 14, 0, 53]).unwrap();
        assert_eq!(reply(&mut s).unwrap().0, 0);
        s.write_all(&(q.len() as u16).to_be_bytes()).unwrap();
        s.write_all(&q).unwrap();
        let mut len = [0; 2];
        s.read_exact(&mut len).unwrap();
        let mut b = vec![0; u16::from_be_bytes(len) as usize];
        s.read_exact(&mut b).unwrap();
        b
    } else {
        let mut control = connect(port);
        control.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        let (code, a) = reply(&mut control).unwrap();
        assert_eq!(code, 0);
        assert_eq!(a.len(), 6);
        let relay =
            std::net::SocketAddrV4::new(Ipv4Addr::LOCALHOST, u16::from_be_bytes([a[4], a[5]]));
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        socket.connect(relay).unwrap();
        let mut p = vec![0, 0, 0, 1, 94, 140, 14, 14, 0, 53];
        p.extend_from_slice(&q);
        socket.send(&p).unwrap();
        let mut b = [0; 4096];
        let n = socket.recv(&mut b).unwrap();
        assert!(n >= 10);
        assert_eq!(&b[..10], &[0, 0, 0, 1, 94, 140, 14, 14, 0, 53]);
        b[10..n].to_vec()
    };
    answers(&data, &q).unwrap()
}
fn domain_connect(port: u16, host: &str) -> bool {
    let mut s = connect(port);
    let mut p = vec![5, 1, 0, 3, host.len() as u8];
    p.extend_from_slice(host.as_bytes());
    p.extend_from_slice(&443u16.to_be_bytes());
    s.write_all(&p).unwrap();
    reply(&mut s).is_ok_and(|r| r.0 == 0)
}
#[test]
#[ignore = "Requires ST_ADGUARD_QA with a private SSH route; no configuration is changed"]
fn adguard_dot_filters_tcp_udp_and_socks_domains_over_a_real_route() {
    let route: Route =
        serde_json::from_slice(&std::fs::read(std::env::var("ST_ADGUARD_QA").unwrap()).unwrap())
            .unwrap();
    let policy=serde_json::from_str(r#"{"resolver":"94.140.14.14","domains":"selected","tls":{"server_name":"dns.adguard-dns.com","port":853}}"#).unwrap();
    let options = EmbeddedOptions {
        dns: policy,
        host_key_sha256: route.target.host_key_sha256.clone(),
        jumps: route
            .jumps
            .iter()
            .map(|p| EmbeddedJump {
                server: p.server(),
                host_key_sha256: p.host_key_sha256.clone(),
            })
            .collect(),
        bind_physical_interface: !route
            .jumps
            .first()
            .unwrap_or(&route.target)
            .host
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        ..Default::default()
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let logs = Arc::new(Mutex::new(Vec::new()));
    let handle = ssh::start_with_options(
        route.target.server(),
        EmbeddedProxy {
            host: "127.0.0.1".into(),
            port,
        },
        logs,
        options.clone(),
    )
    .unwrap();
    let result = std::panic::catch_unwind(|| {
        for tcp in [false, true] {
            let (rcode, ips) = dns(port, tcp, "example.com");
            assert_eq!(rcode, 0);
            assert!(ips.iter().any(|ip| !ip.is_unspecified()));
            let (rcode, ips) = dns(port, tcp, "doubleclick.net");
            assert!(
                rcode == 3 || (!ips.is_empty() && ips.iter().all(IpAddr::is_unspecified)),
                "advertising domain was not blocked: rcode={rcode}"
            );
            println!(
                "PASS: DNS {} allowed example.com and blocked doubleclick.net",
                if tcp { "TCP" } else { "UDP" }
            );
        }
        assert!(domain_connect(port, "example.com"));
        assert!(!domain_connect(port, "doubleclick.net"));
        println!("PASS: selected SOCKS domain DNS allows content and rejects advertising domain");
    });
    handle.stop();
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
    let mut wrong = options;
    wrong.dns.tls.as_mut().unwrap().server_name = "wrong.example".into();
    assert!(
        ssh::diagnose_server_with_options(route.target.server(), wrong, true).is_err(),
        "wrong TLS name was accepted"
    );
    println!("PASS: wrong TLS name fails the DNS preflight; local SOCKS cleaned up");
}
