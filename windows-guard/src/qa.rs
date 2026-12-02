//! Headless entry points compiled only into isolated QA builds.
pub fn run_cli(args: Vec<String>, manifest: &str) -> bool {
    use crate as guard;
    use std::{
        io::{Read, Write},
        net::{SocketAddr, TcpStream, UdpSocket},
        path::Path,
        time::Duration,
    };
    if !args.first().is_some_and(|s| {
        [
            "--install",
            "--uninstall",
            "--status",
            "--stop",
            "--request",
            "--probe",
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
