use serde::Serialize;
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

#[derive(Serialize)]
pub(crate) struct Probe {
    pub connected: bool,
    pub ready: bool,
    pub stage: &'static str,
    pub os_error: Option<i32>,
    pub error_kind: Option<String>,
    pub detail: Option<String>,
}
fn failed(connected: bool, stage: &'static str, error: io::Error) -> Probe {
    Probe {
        connected,
        ready: false,
        stage,
        os_error: error.raw_os_error(),
        error_kind: Some(format!("{:?}", error.kind())),
        detail: Some(error.to_string()),
    }
}
pub(crate) fn probe(endpoint: SocketAddr, timeout: Duration) -> Probe {
    let mut socket = match TcpStream::connect_timeout(&endpoint, timeout) {
        Ok(socket) => socket,
        Err(error) => return failed(false, "connect", error),
    };
    if let Err(error) = socket
        .set_read_timeout(Some(timeout))
        .and_then(|_| socket.set_write_timeout(Some(timeout)))
    {
        return failed(true, "timeouts", error);
    }
    if let Err(error) = socket.write_all(&[5, 1, 0]) {
        return failed(true, "greeting_write", error);
    }
    let mut reply = [0; 2];
    if let Err(error) = socket.read_exact(&mut reply) {
        return failed(true, "greeting_read", error);
    }
    if reply != [5, 0] {
        return failed(
            true,
            "greeting_reply",
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unexpected SOCKS5 reply {:02x?}", reply),
            ),
        );
    }
    Probe {
        connected: true,
        ready: true,
        stage: "ready",
        os_error: None,
        error_kind: None,
        detail: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_listening_port_is_distinct_from_a_ready_socks_server() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (mut peer, _) = server.accept().unwrap();
            let mut greeting = [0; 3];
            peer.read_exact(&mut greeting).unwrap();
            std::thread::sleep(Duration::from_millis(150));
        });
        let result = probe(address, Duration::from_millis(40));
        assert!(result.connected && !result.ready);
        assert_eq!(result.stage, "greeting_read");
        assert!(result.error_kind.is_some());
        worker.join().unwrap();
    }
    #[test]
    fn a_complete_greeting_is_required_for_readiness() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (mut peer, _) = server.accept().unwrap();
            let mut greeting = [0; 3];
            peer.read_exact(&mut greeting).unwrap();
            assert_eq!(greeting, [5, 1, 0]);
            peer.write_all(&[5, 0]).unwrap();
        });
        assert!(probe(address, Duration::from_secs(2)).ready);
        worker.join().unwrap();
    }
}
