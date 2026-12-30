//! Exercise the extension independently of the SSH tunnel. The only added rule
//! matches this application and one TEST-NET-1 endpoint. Never forward a flow.
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

const TARGET: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);
const BUDGET: Duration = Duration::from_millis(900);

pub(super) struct Probe {
    listener: TcpListener,
    port: u16,
}

impl Probe {
    pub fn install(profile: &mut Value) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let configs = profile["proxyConfigs"]
            .as_array_mut()
            .ok_or("Нет списка прокси")?;
        configs.push(json!({"id":"st-capture","name":"Capture","type":"socks5",
            "host":"127.0.0.1","port":port,"sendDomain":false}));
        let rules = profile["proxyRules"]
            .as_array_mut()
            .ok_or("Нет правил перехвата")?;
        rules.insert(
            0,
            json!({"processNames":"dev.secrettunnel.desktop;secret-tunnel",
            "targetHosts":TARGET.to_string(),"targetPorts":port.to_string(),
            "protocol":"TCP","action":"st-capture","enabled":true}),
        );
        Ok(Self { listener, port })
    }

    fn request(&self, mut stream: TcpStream) -> io::Result<bool> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_millis(250)))?;
        stream.set_write_timeout(Some(Duration::from_millis(250)))?;
        let mut greeting = [0; 3];
        stream.read_exact(&mut greeting)?;
        if greeting != [5, 1, 0] {
            return Ok(false);
        }
        stream.write_all(&[5, 0])?;
        let mut request = [0; 10];
        stream.read_exact(&mut request)?;
        Ok(request[..4] == [5, 1, 0, 1]
            && request[4..8] == TARGET.octets()
            && request[8..] == self.port.to_be_bytes())
    }

    pub fn check(&self) -> Option<bool> {
        let target = SocketAddr::from((TARGET, self.port));
        // A UDP connect only asks the kernel for a route. No datagram is sent.
        let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        route.connect(target).ok()?;
        let local = route.local_addr().ok()?;
        let start = Instant::now();
        // Keep the initiating socket open until the provider's SOCKS request
        // arrives. No application bytes are written to the target.
        let client = std::thread::Builder::new()
            .spawn(move || TcpStream::connect_timeout(&target, BUDGET))
            .ok()?;
        let mut fd = libc::pollfd {
            fd: self.listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let success = loop {
            let left = BUDGET.saturating_sub(start.elapsed()).as_millis() as i32;
            if left == 0 {
                break false;
            }
            let n = unsafe { libc::poll(&mut fd, 1, left) };
            if n < 0 {
                return None;
            }
            if n == 0 {
                break false;
            }
            let (stream, _) = self.listener.accept().ok()?;
            if self.request(stream).unwrap_or(false) {
                break true;
            }
        };
        drop(client);
        if !success {
            route.connect(target).ok()?;
            if route.local_addr().ok()?.ip() != local.ip() {
                return None;
            }
        }
        Some(success)
    }
}

#[derive(Default)]
pub(super) struct Health {
    misses: u8,
    repaired: bool,
}

impl Health {
    pub fn delay(&self, result: Option<bool>) -> Duration {
        // A persistent failure should not keep waking the machine every two seconds.
        Duration::from_secs(match result {
            Some(true) => 60,
            None => 15,
            Some(false) if self.repaired => 60,
            Some(false) => 2,
        })
    }

    pub fn observe(&mut self, result: Option<bool>) -> bool {
        match result {
            Some(true) => *self = Self::default(),
            None => self.misses = 0,
            Some(false) => {
                self.misses = self.misses.saturating_add(1);
                if self.misses >= 3 && !self.repaired {
                    self.repaired = true;
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_consecutive_routable_failures_request_one_repair() {
        let mut health = Health::default();
        for r in [
            Some(false),
            Some(false),
            None,
            Some(false),
            Some(false),
            Some(true),
        ] {
            assert!(!health.observe(r));
        }
        for _ in 0..2 {
            for i in 1..=6 {
                assert_eq!(health.observe(Some(false)), i == 3);
            }
            assert!(!health.observe(Some(true)));
        }
    }

    #[test]
    fn health_rule_precedes_bypass_without_altering_application_rules() {
        let mut profile =
            super::super::profile(&["org.example.Chat".into()], &[], "127.0.0.1", 1080, true)
                .unwrap();
        let original = profile.clone();
        let probe = Probe::install(&mut profile).unwrap();
        assert_eq!(
            profile["proxyRules"][0]["targetPorts"],
            probe.port.to_string()
        );
        assert_eq!(profile["proxyRules"][0]["targetHosts"], "192.0.2.1");
        assert_eq!(
            &profile["proxyRules"].as_array().unwrap()[1..],
            original["proxyRules"].as_array().unwrap()
        );
        assert_eq!(profile["proxyConfigs"][0], original["proxyConfigs"][0]);
    }
}
