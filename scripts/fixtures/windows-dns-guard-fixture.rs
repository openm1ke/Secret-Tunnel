//! Standalone supervisor using the production loader and guard ownership.
#[path = "../../src-tauri/src/windows_dns_guard.rs"]
mod windows_dns_guard;
use std::io::{self, Write};

fn main() {
    let directory = std::env::args_os().nth(1).expect("component directory");
    let guard = windows_dns_guard::DnsGuard::open(std::path::Path::new(&directory))
        .unwrap_or_else(|error| { eprintln!("{error}"); std::process::exit(1) });
    println!("DNS_GUARD_READY");
    io::stdout().flush().unwrap();
    let mut command = String::new();
    io::stdin().read_line(&mut command).unwrap();
    drop(guard);
    println!("DNS_GUARD_RELEASED");
}
