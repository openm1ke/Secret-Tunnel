//! Executes production redirect lifecycle without starting Tauri or an SSH engine.
//! The only stubs are logging/observation sinks; packet routing and guard are real.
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
            "stop" => {state.stop();status(&mut state);break;},
            _ => Err("Unknown fixture command".into()),
        };
        if let Err(error)=result { println!("ST_DNS_RUNTIME_ERROR {error}"); }
        status(&mut state);
    }
    Ok(())
}
