//! Executes production redirect lifecycle without starting Tauri or an SSH engine.
//! WinDivert routing and DNS guard are real. The fixture never launches TUN,
//! records app usage or loads the SSH engine.
extern crate self as secret_tunnel_core;

// Only the serialized capture error is needed by RedirectStatus.
pub mod session_api {
    #[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum ErrorCode {
        OsCaptureFailed,
    }
}

mod embedded_ssh {
    pub mod app_usage {
        pub fn note_shared_route(_: &str, _: Option<u16>) {}
    }
}

#[cfg(windows)]
mod windows_tun {
    use std::net::{IpAddr, SocketAddr};

    // No constructible session and no simulated success on this path.
    pub enum Session {}
    impl Session {
        pub fn start(_: SocketAddr, _: SocketAddr, _: IpAddr) -> Result<Self, String> {
            Err("TUN is outside the WinDivert DNS fixture".into())
        }
        pub fn is_finished(&self) -> bool { match *self {} }
        pub fn finish(self) -> Result<(), String> { match self {} }
    }
}
#[path = "../../../../src-tauri/src/app_redirect.rs"]
mod app_redirect;
#[path = "../../../../src-tauri/src/windows_dns_guard.rs"]
mod windows_dns_guard;
use std::{io::{self, BufRead, Write}, path::PathBuf, sync::{Arc, Mutex}};

mod connection_observations {
    pub struct Journal;
    pub struct Scope;
    impl Journal { pub fn current_scope(&self) -> Scope { Scope } }
    impl Scope {
        pub fn interceptor(&self, _: &str) {}
        pub fn rule_line(&self, _: &str, _: &[serde_json::Value]) {}
    }
}
fn background_command(path: &str) -> std::process::Command { std::process::Command::new(path) }
fn log_line(logs: &Arc<Mutex<Vec<String>>>, value: impl Into<String>) {
    if let Ok(mut lines) = logs.lock() { lines.push(value.into()); }
}
fn attach_log_reader(_: &str, reader: impl io::Read + Send + 'static, logs: Arc<Mutex<Vec<String>>>) {
    std::thread::spawn(move || {
        for line in io::BufReader::new(reader).lines().map_while(Result::ok) { log_line(&logs, line); }
    });
}
fn status(state: &mut app_redirect::RedirectState) {
    println!("ST_DNS_RUNTIME {}", serde_json::to_string(&state.status()).unwrap());
    io::stdout().flush().unwrap();
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref()==Some("--probe") {
        let name=std::env::args().nth(2).ok_or("probe name")?;
        let mut question=Vec::new();
        for label in name.trim_end_matches('.').split('.') {
            if label.is_empty() || label.len()>63 {return Err("Invalid probe name".into());}
            question.push(label.len() as u8);question.extend_from_slice(label.as_bytes());
        }
        question.extend_from_slice(&[0,0,1,0,1]);
        let mut packet=vec![0x3e,0,1,0,0,1,0,0,0,0,0,0];packet.extend_from_slice(&question);
        let socket=std::net::UdpSocket::bind("0.0.0.0:0")?;
        socket.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
        socket.send_to(&packet,"203.0.113.54:53")?;
        let mut reply=[0;4096];let (length,peer)=socket.recv_from(&mut reply)?;
        if peer!="203.0.113.54:53".parse()? || length<12+question.len()
            || reply[..2]!=packet[..2] || reply[12..12+question.len()]!=question
            || reply[..length].get(length.saturating_sub(4)..)!=Some(&[203,0,113,77]) {
            return Err("Probe did not get a matching DNS answer".into());
        }
        println!("PROBE_OK");return Ok(());
    }
    let component=PathBuf::from(std::env::args_os().nth(1).ok_or("component")?);
    let profile=PathBuf::from(std::env::args_os().nth(2).ok_or("profile")?);
    let value=serde_json::from_slice(&std::fs::read(&profile)?)?;
    let logs=Arc::new(Mutex::new(Vec::new()));
    let mut state=app_redirect::RedirectState::default();
    state.start(&component.join("ProxyBridge_CLI.exe"), &profile, &value, logs.clone(), false, None)?;
    status(&mut state);
    for line in io::stdin().lock().lines() {
        let line=line?;
        let result=match line.as_str() {
            "on" => state.apply_system_dns_setting(true).map(|_|()),
            "off" => state.apply_system_dns_setting(false).map(|_|()),
            "status" => Ok(()),
            // Same retirement operation as the desktop session loop. SOCKS
            // availability is controlled independently by the test harness.
            "tunnel-stop" => {state.stop_if_unprotected();Ok(())},
            "stop" => {state.stop();status(&mut state);break;},
            _ => Err("Unknown fixture command".into()),
        };
        if let Err(error)=result { println!("ST_DNS_RUNTIME_ERROR {error}"); }
        status(&mut state);
    }
    Ok(())
}
