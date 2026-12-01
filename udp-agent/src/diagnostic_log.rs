use secret_tunnel_mux::Snapshot;

#[derive(Default)]
pub struct DiagnosticLog {
    enabled: bool,
    #[cfg(unix)]
    socket: Option<std::os::unix::net::UnixDatagram>,
}

impl DiagnosticLog {
    pub fn new(enabled: bool) -> Self {
        let mut log = Self {
            enabled,
            ..Self::default()
        };
        #[cfg(unix)]
        if enabled {
            log.socket = std::os::unix::net::UnixDatagram::unbound()
                .and_then(|socket| {
                    socket.set_nonblocking(true)?;
                    socket.connect("/dev/log")?;
                    Ok(socket)
                })
                .ok();
        }
        log
    }

    pub fn report(&self, status: &Snapshot) {
        if !self.enabled {
            return;
        }
        let payload = serde_json::json!({
            "active": status.active,
            "udp_drops": status.udp_drops,
            "send_queue_bytes": status.send_queue_bytes,
            "receive_queue_bytes": status.receive_queue_bytes,
            "metrics": status.diagnostics,
        });
        #[cfg(unix)]
        if let Some(socket) = &self.socket {
            let line = format!("<14>secret-tunnel-agent[{}]: {payload}", std::process::id());
            let _ = socket.send(line.as_bytes());
            return;
        }
        eprintln!("secret-tunnel-agent: {payload}");
    }
}

#[cfg(all(test,unix))]
mod tests {
    use super::*;
    #[test]
    fn detailed_ssh_telemetry_does_not_implicitly_enable_system_logging() {
        let (sender,receiver)=std::os::unix::net::UnixDatagram::pair().unwrap();
        receiver.set_nonblocking(true).unwrap();
        let mut log=DiagnosticLog {enabled:false,socket:Some(sender)};
        log.report(&Snapshot::default());
        let mut buf=[0;16000];assert!(receiver.recv(&mut buf).is_err());
        log.enabled=true;log.report(&Snapshot::default());
        let n=receiver.recv(&mut buf).unwrap();assert!(n>0);
        println!("default diagnostic payload: {n} bytes; 5 s logging: {} bytes/day/process",n*17280);
    }
}
