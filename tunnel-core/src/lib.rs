//! Shared SSH/SOCKS/UDP and file engine. Desktop and mobile use one library.
pub use secret_tunnel_profile_transfer as profile_transfer;
pub use secret_tunnel_release_trust as release_trust;
pub mod profile_exchange;
pub mod embedded_ssh;
pub mod server_monitor;
pub mod monitor;
pub mod ssh_terminal;
pub mod terminal;
pub use secret_tunnel_mux::udp_protocol;
pub mod agent_update;
pub mod connection_checks;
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

pub mod connection_observations;

pub use secret_tunnel_session_control::failover;

pub mod drive_catalog;
#[doc(hidden)]
pub mod drive_key_crypto;
pub mod drive;

pub mod session_api;

pub mod recovery_policy;

pub mod desktop_recovery;
pub mod server_api;
pub mod diagnostics;
