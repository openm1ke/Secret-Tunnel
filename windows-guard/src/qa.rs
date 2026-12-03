//! Headless entry points compiled only into isolated QA builds.
pub fn run_cli(args: Vec<String>, manifest: &str) -> bool {
    use crate as guard;
    use std::{
        io::{Read, Write},
        net::{SocketAddr, TcpStream, UdpSocket},
        path::Path,
        time::Duration,
    };
    if let Some(result) = guard::control_cli(&args) {
        match result {
            Ok(status) => println!("{}", serde_json::to_string(&status).unwrap()),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return true;
    }
    if !args.first().is_some_and(|s| {
        [
            "--install",
            "--uninstall",
            "--status",
            "--stop",
            "--request",
            "--probe",
            "--multi-probe",
            "--traffic-probe",
            "--watch-socks",
            "--windows-guard-service",
        ]
        .contains(&s.as_str())
    }) {
        return false;
    }
    let result = (|| -> Result<(), String> {
        match args.first().map(String::as_str) {
            Some("--windows-guard-service") => guard::run_service(manifest),
            Some("--install") => guard::install(
                Path::new(args.get(1).ok_or("component required")?),
                manifest,
            ),
            Some("--uninstall") => guard::uninstall(),
            Some("--stop") => guard::release(),
            Some("--status") => {
                let status = guard::request(&guard::Request::Status {})?;
                println!("{}", serde_json::to_string(&status).unwrap());
                Ok(())
            }
            Some("--request") => {
                let profile = serde_json::from_slice(
                    &std::fs::read(args.get(1).ok_or("profile required")?)
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                let status = guard::request(&guard::Request::Start { profile })?;
                println!("{}", serde_json::to_string(&status).unwrap());
                Ok(())
            }
            Some("--watch-socks") => {
                let endpoint: SocketAddr = args
                    .get(1)
                    .ok_or("loopback SOCKS endpoint required")?
                    .parse()
                    .map_err(|_| "numeric endpoint required")?;
                if !endpoint.ip().is_loopback() || endpoint.port() < 1024 {
                    return Err("Use the configured loopback SOCKS endpoint".into());
                }
                let seconds = args
                    .get(2)
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(30)
                    .clamp(1, 45);
                let began = std::time::Instant::now();
                let limit = Duration::from_secs(seconds);
                let mut attempts = 0;
                while began.elapsed() < limit {
                    let timeout = (limit - began.elapsed().min(limit))
                        .min(Duration::from_millis(300))
                        .max(Duration::from_millis(1));
                    let sample = crate::socks_probe::probe(endpoint, timeout);
                    attempts += 1;
                    println!(
                        "{}",
                        serde_json::json!({"type":"socks_probe","elapsed_ms":began.elapsed().as_millis(),"sample":sample})
                    );
                    std::io::stdout().flush().map_err(|e| e.to_string())?;
                    if sample.ready {
                        println!(
                            "{}",
                            serde_json::json!({"type":"socks_summary","ready":true,"attempts":attempts,"elapsed_ms":began.elapsed().as_millis()})
                        );
                        return Ok(());
                    }
                    std::thread::sleep(
                        (limit - began.elapsed().min(limit)).min(Duration::from_millis(100)),
                    );
                }
                println!(
                    "{}",
                    serde_json::json!({"type":"socks_summary","ready":false,"attempts":attempts,"elapsed_ms":began.elapsed().as_millis()})
                );
                Err("SOCKS5 greeting was not ready before the observation deadline".into())
            }
            Some("--traffic-probe") => {
                let address: SocketAddr = args
                    .get(1)
                    .map(String::as_str)
                    .unwrap_or("203.0.113.53:53454")
                    .parse()
                    .map_err(|_| "numeric endpoint required")?;
                let duration = args
                    .get(2)
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(12000)
                    .clamp(100, 20000);
                let prefix = args
                    .get(3)
                    .map(|token| format!("{token}|"))
                    .unwrap_or_default();
                let socket = UdpSocket::bind(if address.is_ipv6() {
                    "[::]:0"
                } else {
                    "0.0.0.0:0"
                })
                .map_err(|e| e.to_string())?;
                socket.set_nonblocking(true).map_err(|e| e.to_string())?;
                let began = std::time::Instant::now();
                let mut next = Duration::ZERO;
                let mut last = Duration::ZERO;
                let mut gap = Duration::ZERO;
                let mut sent = 0;
                let mut received = 0;
                let mut wrong = 0;
                let mut duplicates = 0;
                let mut tokens = std::collections::HashSet::new();
                let mut answered = std::collections::HashSet::new();
                while began.elapsed() < Duration::from_millis(duration) {
                    let now = began.elapsed();
                    if now >= next {
                        let token =
                            format!("{prefix}guard-probe;pid={};seq={sent}", std::process::id());
                        socket
                            .send_to(token.as_bytes(), address)
                            .map_err(|e| e.to_string())?;
                        tokens.insert(token.into_bytes());
                        sent += 1;
                        next = now + Duration::from_millis(50);
                        if sent == 1 {
                            println!("TRAFFIC_STARTED");
                            std::io::stdout().flush().map_err(|e| e.to_string())?;
                        }
                    }
                    let mut bytes = [0u8; 256];
                    while let Ok((n, peer)) = socket.recv_from(&mut bytes) {
                        if peer != address || !tokens.contains(&bytes[..n]) {
                            wrong += 1;
                        } else if answered.insert(bytes[..n].to_vec()) {
                            received += 1;
                            let now = began.elapsed();
                            gap = gap.max(now - last);
                            last = now;
                        } else {
                            duplicates += 1;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                gap = gap.max(began.elapsed() - last);
                println!(
                    "{}",
                    serde_json::json!({"sent":sent,"received":received,"duplicates":duplicates,"wrong_receiver":wrong,"max_reply_gap_ms":gap.as_millis(),"last_reply_ms":last.as_millis()})
                );
                if received == 0 || wrong != 0 {
                    return Err("Continuous UDP did not recover its own replies".into());
                }
                Ok(())
            }
            Some("--multi-probe") => {
                let address: SocketAddr = args
                    .get(1)
                    .map(String::as_str)
                    .unwrap_or("203.0.113.53:53454")
                    .parse()
                    .map_err(|_| "numeric endpoint required")?;
                let prefix = args
                    .get(2)
                    .map(|token| format!("{token}|"))
                    .unwrap_or_default();
                let sockets = (0..16)
                    .map(|_| {
                        let socket = UdpSocket::bind(if address.is_ipv6() {
                            "[::]:0"
                        } else {
                            "0.0.0.0:0"
                        })
                        .map_err(|e| e.to_string())?;
                        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
                        Ok(socket)
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                for round in 0..4 {
                    for (client, socket) in sockets.iter().enumerate() {
                        socket
                            .send_to(
                                format!("{prefix}client={client};round={round}").as_bytes(),
                                address,
                            )
                            .map_err(|e| e.to_string())?;
                    }
                }
                let deadline = std::time::Instant::now() + Duration::from_secs(8);
                let mut received = std::collections::HashSet::new();
                let mut wrong = 0;
                while std::time::Instant::now() < deadline && received.len() < 64 {
                    for (client, socket) in sockets.iter().enumerate() {
                        let mut bytes = [0u8; 256];
                        while let Ok((n, peer)) = socket.recv_from(&mut bytes) {
                            let token = String::from_utf8_lossy(&bytes[..n]);
                            if peer != address
                                || !token.starts_with(&format!("{prefix}client={client};round="))
                            {
                                wrong += 1;
                            } else {
                                received.insert((client, token.to_string()));
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                println!(
                    "{}",
                    serde_json::json!({"clients":16,"sent":64,"received":received.len(),"wrong_receiver":wrong})
                );
                if received.len() != 64 || wrong != 0 {
                    return Err("Concurrent UDP lost flow identity".into());
                }
                Ok(())
            }
            Some("--probe") => {
                let port: u16 = args
                    .get(2)
                    .ok_or("port required")?
                    .parse()
                    .map_err(|_| "invalid port")?;
                let token = args.get(3).ok_or("token required")?.as_bytes();
                let address: SocketAddr = format!("203.0.113.53:{port}").parse().unwrap();
                let send_only = args.get(4).is_some_and(|s| s == "send");
                if args.get(1).is_some_and(|s| s == "tcp") {
                    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))
                        .map_err(|e| e.to_string())?;
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .map_err(|e| e.to_string())?;
                    stream.write_all(token).map_err(|e| e.to_string())?;
                    if !send_only {
                        let mut answer = vec![0; token.len()];
                        stream.read_exact(&mut answer).map_err(|e| e.to_string())?;
                        if answer != token {
                            return Err("wrong TCP recipient".into());
                        }
                    }
                } else {
                    let local = args.get(5).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
                    let stream =
                        UdpSocket::bind(format!("0.0.0.0:{local}")).map_err(|e| e.to_string())?;
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .map_err(|e| e.to_string())?;
                    stream.send_to(token, address).map_err(|e| e.to_string())?;
                    if send_only {
                        let hold = args
                            .get(6)
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(250)
                            .min(5000);
                        std::thread::sleep(Duration::from_millis(hold));
                    }
                    if !send_only {
                        let mut answer = vec![0; 65535];
                        let (n, peer) = stream.recv_from(&mut answer).map_err(|e| e.to_string())?;
                        if answer[..n] != *token || peer != address {
                            return Err("wrong UDP recipient".into());
                        }
                    }
                }
                println!("PROBE_OK");
                Ok(())
            }
            _ => Err("unknown fixture command".into()),
        }
    })();
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
    true
}
