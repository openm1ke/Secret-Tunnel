//! Isolated TCP/UDP measurement through the shared embedded SSH engine.
use secret_tunnel_core::embedded_ssh::*;
use serde::Deserialize;
use serde_json::json;
use std::io::Read;
use std::sync::{Arc, Mutex};

#[derive(Deserialize)]
struct Server {
    name: String,
    host: String,
    port: u16,
    user: String,
    key_path: String,
    host_key_sha256: String,
}
impl Server {
    fn endpoint(&self) -> EmbeddedServer {
        EmbeddedServer {
            name: self.name.clone(),
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            key_path: self.key_path.clone(),
            strict_host_key_checking: "yes".into(),
        }
    }
}
#[derive(Deserialize)]
struct Probe {
    server: Server,
    #[serde(default)]
    jumps: Vec<Server>,
    #[serde(default)]
    ssh_tuning: SshTuning,
    udp_receive_window: Option<FlowWindow>,
    #[serde(default)]
    dual: bool,
    #[serde(default)]
    app_udp_games: Vec<bool>,
    /// Match the desktop first-hop setting. Never change host routing globally.
    #[serde(default)]
    bind_physical_interface: bool,
    socks_port: u16,
    seconds: u64,
}
fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: check_route CONFIG.json");
    let config: Probe =
        serde_json::from_slice(&std::fs::read(path).expect("read config")).expect("probe config");
    assert!((1..=600).contains(&config.seconds));
    config.ssh_tuning.validate().unwrap();
    let logs = Arc::new(Mutex::new(Vec::new()));
    #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
    assert!(!config.dual && config.app_udp_games.is_empty(), "priority UDP unavailable on this target");
    #[cfg(not(target_os = "macos"))]
    assert!(
        !config.bind_physical_interface,
        "physical interface selection requires macOS"
    );
    let options = EmbeddedOptions {
        bind_physical_interface: config.bind_physical_interface,
        host_key_sha256: Some(config.server.host_key_sha256.clone()),
        jumps: config
            .jumps
            .iter()
            .map(|hop| EmbeddedJump {
                server: hop.endpoint(),
                host_key_sha256: Some(hop.host_key_sha256.clone()),
            })
            .collect(),
        ssh_tuning: config.ssh_tuning,
        udp_receive_window: config.udp_receive_window,
        #[cfg(any(target_os = "macos", target_os = "android", windows))]
        priority_udp: if config.app_udp_games.is_empty() {
            config.dual.then(PriorityUdpRouter::default)
        } else {
            Some(PriorityUdpRouter::new(&config.app_udp_games, &[]).unwrap())
        },
        ..Default::default()
    };
    let tunnel = start_with_options(
        config.server.endpoint(),
        EmbeddedProxy {
            host: "127.0.0.1".into(),
            port: config.socks_port,
        },
        logs.clone(),
        options.clone(),
    )
    .expect("SSH startup");
    #[cfg(target_os = "macos")]
    if config.bind_physical_interface {
        assert!(tunnel.ssh_stats().physical_bound, "first SSH socket did not bind to the physical interface");
    } else {
        eprintln!("Using the system route for SSH. It may include another VPN.");
    }
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let priority = options.priority_udp.clone().map(|router| {
        let group = router.start(&config.server.endpoint(), logs.clone(), &options, &||false);
        assert!(group.error.is_none(), "app SSH startup failed");
        group
    });
    #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
    let priority: Option<EmbeddedTunnelHandle> = None;
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let udp_port = if config.dual {
        tunnel.priority_udp_port().expect("priority SOCKS")
    } else {
        config.socks_port
    };
    #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
    let udp_port = config.socks_port;
    #[cfg(any(target_os = "macos", target_os = "android", windows))]
    let ports = priority.as_ref().map(|g|g.ports.clone()).unwrap_or_default();
    #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
    let ports = Vec::<u16>::new();
    println!(
        "READY {}",
        json!({"physical_requested":config.bind_physical_interface, "jumps":config.jumps.len(),
          "udp_port":udp_port,"app_ports":ports,"ssh":tunnel.ssh_stats(),"agent":tunnel.agent_summary()})
    );
    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    let _keepalive = if std::env::args().any(|arg| arg == "--interactive") {
        std::thread::spawn(move || {
            let _ = std::io::stdin().read(&mut [0u8; 1]);
            let _ = stop_tx.send(());
        });
        None
    } else {
        Some(stop_tx)
    };
    for _ in 0..config.seconds {
        if stop_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .is_ok()
        {
            break;
        }
        assert!(tunnel.try_wait().is_none(), "tunnel stopped");
        let priority_bytes = priority.as_ref().map(|handle| {
            assert!(handle.try_wait().is_none(), "priority transport stopped");
            handle.traffic_totals()
        });
        #[cfg(any(target_os = "macos", target_os = "android", windows))]
        let app_bytes = priority.as_ref().map(|g|g.handles.iter().map(EmbeddedTunnelHandle::traffic_totals).collect::<Vec<_>>()).unwrap_or_default();
        #[cfg(not(any(target_os = "macos", target_os = "android", windows)))]
        let app_bytes = Vec::<(u64,u64)>::new();
        let stats = tunnel.transport_stats();
        println!(
            "SAMPLE {}",
            json!({"priority_bytes":priority_bytes,"app_bytes":app_bytes,"ssh":tunnel.ssh_stats(),"client":stats.diagnostics,
            "server":stats.peer.as_ref().and_then(|p|p.diagnostics.clone()),"send_queue_bytes":stats.send_queue_bytes,
            "receive_queue_bytes":stats.receive_queue_bytes,"udp_drops":stats.udp_drops,
            "send_queue_peak":stats.send_queue_peak,"receive_queue_peak":stats.receive_queue_peak,
            "server_send_queue_peak":stats.peer.as_ref().map(|p|p.send_queue_peak),
            "server_receive_queue_peak":stats.peer.as_ref().map(|p|p.receive_queue_peak),
            "server_udp_drops":stats.peer.as_ref().map(|p|p.udp_drops)})
        );
    }
    tunnel.stop();
    if let Some(handle) = priority {
        handle.stop();
    }
}
