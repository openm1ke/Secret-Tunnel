//! Desktop and Android compile the same SSH/SOCKS/UDP implementation.
pub use secret_tunnel_profile_transfer as profile_transfer;
pub use secret_tunnel_release_trust as release_trust;
pub mod profile_exchange;
#[path = "../../src-tauri/src/embedded_ssh.rs"]
pub mod embedded_ssh;
#[path = "../../src-tauri/src/server_monitor.rs"]
pub mod server_monitor;
pub mod monitor;
#[path = "../../src-tauri/src/ssh_terminal.rs"]
pub mod ssh_terminal;
pub mod terminal;
#[path = "../../src-tauri/src/udp_protocol.rs"]
pub mod udp_protocol;
#[path = "../../src-tauri/src/agent_update.rs"]
pub mod agent_update;
#[path = "../../src-tauri/src/connection_checks.rs"]
pub mod connection_checks;
#[path = "../../src-tauri/src/dns_policy.rs"]
pub mod dns_policy;

pub fn log_line(logs: &std::sync::Arc<std::sync::Mutex<Vec<String>>>, line: impl Into<String>) {
    if let Ok(mut logs) = logs.lock() {
        if logs.len() >= 300 {
            logs.remove(0);
        }
        logs.push(format!("[{}] {}", secret_tunnel_mux::unix_millis(), line.into()));
    }
}
pub use secret_tunnel_hosting_catalog as hosting_catalog;

#[path = "../../src-tauri/src/connection_observations.rs"]
pub mod connection_observations;

#[path = "../../session-control/src/failover.rs"]
pub mod failover;

#[path="../../src-tauri/src/drive_catalog.rs"]
pub mod drive_catalog;
#[path="../../src-tauri/src/drive_key_crypto.rs"]
mod drive_key_crypto;
pub mod drive;
