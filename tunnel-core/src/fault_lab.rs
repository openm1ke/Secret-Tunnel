//! One isolated libtest process per attempt. Never included in a client build.
use super::*;
#[path = "lab_io.rs"]
pub(crate) mod lab_io;
use std::sync::OnceLock;
use std::time::Instant;

struct Run {
    epoch: Instant,
    fault: String,
    delay_ms: u64,
}

static SOCKET: OnceLock<std::net::TcpStream> = OnceLock::new();
static AGENT: OnceLock<Endpoint> = OnceLock::new();

pub(super) fn observe_socket(socket: TcpStream) -> TcpStream {
    if !RUN.get().is_some_and(|run| run.fault == "ssh_drop") {
        return socket;
    }
    let raw = socket.into_std().unwrap();
    assert!(SOCKET.set(raw.try_clone().unwrap()).is_ok());
    TcpStream::from_std(raw).unwrap()
}

pub(super) fn observe_endpoint(endpoint: &Endpoint) {
    if RUN.get().is_some_and(|run| run.fault == "agent_drop") {
        assert!(AGENT.set(endpoint.clone()).is_ok());
    }
}

fn interrupt(handle: &EmbeddedTunnelHandle) {
    match RUN.get().unwrap().fault.as_str() {
        "ssh_drop" => {
            mark("ssh_drop");
            SOCKET
                .get()
                .unwrap()
                .shutdown(std::net::Shutdown::Both)
                .unwrap();
        }
        "agent_drop" => {
            mark("agent_drop");
            AGENT.get().unwrap().shutdown();
        }
        _ => return,
    }
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if let Some(error) = handle.try_wait_typed() {
            mark(&format!("termination_{:?}", error.code));
            mark("disconnect_detected");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    mark("disconnect_missed");
}

static RUN: OnceLock<Run> = OnceLock::new();

pub(crate) fn mark(phase: &str) {
    if let Some(run) = RUN.get() {
        println!("STLAB {} {phase}", run.epoch.elapsed().as_micros());
    }
}

pub(super) async fn delay(stage: &str) {
    if let Some(run) = RUN.get() {
        if stage == run.fault {
            tokio::time::sleep(Duration::from_millis(run.delay_ms)).await;
        }
    }
}

#[tokio::test]
#[ignore = "scripts/fault_lab/run.py supplies a disposable pinned loopback peer"]
async fn measured_startup() {
    let get = |key| std::env::var(key).unwrap();
    let mode = get("ST_LAB_MODE");
    let fixture = if mode == "pinned_peer" {
        None
    } else {
        Some(
            fixture(if mode == "reject" {
                Mode::RejectAuth
            } else {
                Mode::Current
            })
            .await,
        )
    };
    let (server, mut options) = match &fixture {
        Some(f) => (f.server.clone(), f.options.clone()),
        None => (
            EmbeddedServer {
                host: "127.0.0.1".into(),
                user: get("ST_LAB_USER"),
                key_path: get("ST_LAB_KEY"),
                port: get("ST_LAB_PORT").parse().unwrap(),
                strict_host_key_checking: "yes".into(),
                name: "disposable".into(),
            },
            EmbeddedOptions {
                host_key_sha256: Some(get("ST_LAB_PIN")),
                ..Default::default()
            },
        ),
    };
    options.probe_ipv6 = false;
    let proxy = EmbeddedProxy {
        host: "127.0.0.1".into(),
        port: get("ST_LAB_SOCKS").parse().unwrap(),
    };
    assert!(RUN
        .set(Run {
            epoch: Instant::now(),
            fault: mode,
            delay_ms: get("ST_LAB_DELAY").parse().unwrap()
        })
        .is_ok());
    mark("start");
    let result = tokio::task::spawn_blocking(move || {
        start_typed_cancellable(
            server,
            proxy,
            Arc::new(Mutex::new(Vec::new())),
            options,
            &|| false,
        )
    })
    .await
    .unwrap();
    match result {
        Err(err) => mark(&format!("failed_{:?}", err.code)),
        Ok(handle) => {
            mark("socks_ready");
            // Keep the fixture runtime alive during the independent data probe.
            tokio::task::spawn_blocking(move || {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line).unwrap();
                interrupt(&handle);
                handle.stop();
            })
            .await
            .unwrap();
            mark("stopped");
        }
    }
}

// Exercise the real session reducer and Core in a disposable Linux network
// namespace. The lab owns the polling loop, not an installed GUI or VPN.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "scripts/fault_lab/recovery.py creates isolated peers and keys"]
fn recovery_worker() {
    use crate::desktop_recovery::DesktopRetry;
    use crate::failover::Failover;
    use secret_tunnel_session_control::PolicyController;

    let get = |key| std::env::var(key).unwrap();
    let mode = get("ST_LAB_CASE");
    assert!(RUN
        .set(Run {
            epoch: Instant::now(),
            fault: mode.clone(),
            delay_ms: 0
        })
        .is_ok());
    let control = Arc::new(PolicyController::<(), DesktopRetry>::default());
    let policy = std::env::var("ST_LAB_POLICY").unwrap_or_default();
    let candidate = policy == "candidate";
    let mut preflight = policy == "preflight";
    let (cancel, mut cancelled) = tokio::sync::oneshot::channel();
    let (signal, changed) = std::sync::mpsc::sync_channel(1);
    let hops = std::env::var("ST_LAB_HOPS").map_or(3, |v| v.parse::<usize>().unwrap());
    assert!((1..=3).contains(&hops));
    let mut routes = Failover::new(matches!(
        mode.as_str(),
        "backup" | "blackhole_backup" | "bad_backup" | "soak"
    ));
    assert!(control.request(()));
    let stop = control.clone();
    std::thread::spawn(move || {
        let mut line = String::new();
        // The lab injects one confirmed address replacement. A burst of
        // notifications must not invalidate a second transport.
        let mut armed = policy == "signal";
        while let Ok(n) = std::io::stdin().read_line(&mut line) {
            if n == 0 || line.trim() != "address_changed" {
                break;
            }
            if armed {
                let _ = signal.try_send(());
                armed = false;
            }
            line.clear();
        }
        stop.cancel();
        let _ = cancel.send(());
        mark("stop_requested");
    });
    let server = |host: &str, port| EmbeddedServer {
        name: "lab".into(),
        host: host.into(),
        port,
        user: get("ST_LAB_USER"),
        key_path: get("ST_LAB_KEY"),
        strict_host_key_checking: "yes".into(),
    };
    let elapsed = || RUN.get().unwrap().epoch.elapsed().as_millis() as u64;
    let pause = Duration::from_millis(10);
    while control.snapshot().plan.is_some() {
        let Some(attempt) = control.attempt(Instant::now()) else {
            std::thread::sleep(pause);
            continue;
        };
        let gen = attempt.generation;
        mark(if routes.backup {
            "attempt_backup"
        } else {
            "attempt_primary"
        });
        let mut options = EmbeddedOptions {
            host_key_sha256: Some(get(if routes.backup {
                "ST_LAB_BACKUP"
            } else {
                "ST_LAB_PRIMARY"
            })),
            probe_ipv6: false,
            ..Default::default()
        };
        options.dns.resolver = std::net::Ipv4Addr::LOCALHOST;
        options.ssh_tuning.cipher = match std::env::var("ST_LAB_CIPHER").as_deref() {
            Ok("chacha") => CipherPolicy::Chacha20Poly1305,
            Ok("aes") => CipherPolicy::Aes128Gcm,
            _ => CipherPolicy::Auto,
        };
        if let Ok(depth) = std::env::var("ST_LAB_DEPTH") {
            options.ssh_tuning.channel_buffer_messages = depth.parse().unwrap();
        }
        if let Ok(window) = std::env::var("ST_LAB_WINDOW") {
            options.ssh_tuning.tcp_receive_window_bytes = window.parse().unwrap();
        }
        if let Ok(limit) = std::env::var("ST_LAB_LIMIT") {
            options.max_connections = limit.parse().unwrap();
        }
        if !routes.backup {
            for (port, pin) in [(32101, "ST_LAB_ENTRY"), (32102, "ST_LAB_JUMP")]
                .into_iter()
                .take(hops - 1)
            {
                options.jumps.push(EmbeddedJump {
                    server: server("127.0.0.1", port),
                    host_key_sha256: Some(get(pin)),
                });
            }
        }
        let target = if routes.backup {
            "198.51.100.2"
        } else {
            "192.0.2.2"
        };
        let result = start_typed_cancellable(
            server(target, 32103),
            EmbeddedProxy {
                host: "127.0.0.1".into(),
                port: std::env::var("ST_LAB_PORT").map_or(32100, |v| v.parse().unwrap()),
            },
            Arc::new(Mutex::new(Vec::new())),
            options,
            &|| !control.current(gen),
        );
        let error = match result {
            Err(error) => error,
            Ok(handle) => {
                if !control.publish(gen, || mark("socks_ready")) {
                    handle.stop();
                    break;
                }
                let mut sample = Instant::now();
                let failure = loop {
                    if !control.current(gen) {
                        break None;
                    }
                    if let Some(error) = handle.try_wait_typed() {
                        let stage = match error.message.as_str() {
                            "Transport write failed or timed out" => "write_failed",
                            s if s.starts_with("Transport read:") => "read_failed",
                            _ => "other_failure",
                        };
                        mark(stage);
                        break Some(error);
                    }
                    if mode == "readdress" && changed.try_recv().is_ok() {
                        mark("address_invalidated");
                        break Some(StartupCode::NetworkUnavailable.into());
                    }
                    if Instant::now() >= sample {
                        sample = Instant::now() + Duration::from_millis(250);
                        let stats = handle.transport_stats();
                        let d = stats.diagnostics;
                        let h = d.heartbeat;
                        println!(
                            "STMETRIC {}",
                            serde_json::json!({
                                "channel_pacing":stats.peer.as_ref().and_then(|p| p.diagnostics.as_ref()?.channel_pacing),
                                "io":lab_io::sample(),"tcp":handle.ssh_stats().outer_tcp,"active":stats.active, "peak":stats.peak, "limit":stats.limit,
                                "rejected":stats.rejected, "frames_tx":stats.frames_tx,
                                "frames_rx":stats.frames_rx,"write_batches":stats.write_batches,
                                "tx_peak":stats.send_queue_peak, "rx_peak":stats.receive_queue_peak,
                                "tx_queue_ms":d.tx_queue.max_ms,"udp_stalls":d.udp_credit_stall_events,
                                "tcp_window":stats.tcp_receive_window, "ack":h.acknowledged,
                                "pending_ms":h.pending_ms,"probe":h.probes,"rtt":h.last_rtt_ms
                            })
                        );
                        // Counterfactual only. Never change the negotiated heartbeat
                        // or apply an experimental deadline in an installed client.
                        if candidate && stalled(&h) {
                            mark("watchdog");
                            break Some(StartupCode::TransportHeartbeatTimeout.into());
                        }
                    }
                    control.healthy(gen, Instant::now());
                    routes.healthy(elapsed());
                    std::thread::sleep(pause);
                };
                mark("retired");
                handle.stop();
                let Some(error) = failure else { break };
                error
            }
        };
        if !control.current(gen) {
            break;
        }
        mark(&format!("detected_{:?}", error.code));
        let retry = error.code.retryable();
        // Only in the isolated worker. Retire the existing owner first and
        // require an authenticated, pinned probe without an agent or listener.
        if preflight && routes.enabled && !routes.backup && retry {
            preflight = false;
            mark("preflight_start");
            let rejected = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let options = EmbeddedOptions {
                host_key_rejected: Some(rejected.clone()),
                host_key_sha256: Some(get("ST_LAB_BACKUP")),
                ..Default::default()
            };
            let backup = server("198.51.100.2", 32103);
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let verified = rt.block_on(async {
                tokio::select! {
                    biased;
                    _ = &mut cancelled => None,
                    result = tokio::time::timeout(Duration::from_secs(2), async {
                        let route = connect_route(&backup, options).await?;
                        route.disconnect().await;
                        Ok::<_, String>(())
                    }) => Some(result),
                }
            });
            if !control.current(gen) {
                break;
            }
            if !matches!(verified, Some(Ok(Ok(())))) {
                if rejected.load(std::sync::atomic::Ordering::Relaxed) {
                    mark("preflight_key_rejected");
                }
                mark("preflight_denied");
                control.failed(gen, "reserve not verified".into(), None, Instant::now());
                mark("terminal");
                break;
            }
            mark("preflight_verified");
            routes.backup = true;
            mark("failover");
        } else {
            let switch = if hops > 1 && !routes.backup && error.code == StartupCode::TransportHeartbeatTimeout {
                routes.chain_heartbeat_timeout(elapsed())
            } else {
                routes.failed(retry, elapsed())
            };
            if switch { mark("failover"); }
        }
        control.failed(
            gen,
            error.message,
            retry.then_some(Duration::from_secs(1)),
            Instant::now(),
        );
        mark(if retry { "retry_scheduled" } else { "terminal" });
    }
    control.stopped();
    mark("stopped");
}

#[cfg(target_os = "linux")]
fn stalled(h: &secret_tunnel_mux::HeartbeatSnapshot) -> bool {
    let Some((rtt, jitter)) = h.smoothed_rtt_ms.zip(h.jitter_ms) else {
        return false;
    };
    let budget = rtt
        .saturating_add(jitter.saturating_mul(4))
        .saturating_mul(8)
        .clamp(12_000, h.timeout_ms.max(12_000));
    h.active && h.acknowledged > 0 && h.pending_ms.is_some_and(|age| age >= budget)
}

#[cfg(target_os = "linux")]
#[test]
fn watchdog_requires_matching_history_and_respects_jitter() {
    let mut h = secret_tunnel_mux::HeartbeatSnapshot {
        active: true,
        timeout_ms: 60_000,
        pending_ms: Some(12_000),
        smoothed_rtt_ms: Some(20),
        jitter_ms: Some(10),
        ..Default::default()
    };
    assert!(!stalled(&h));
    h.acknowledged = 1;
    assert!(stalled(&h));
    h.jitter_ms = Some(900);
    assert!(!stalled(&h));
    h.pending_ms = None;
    assert!(!stalled(&h));
}

#[cfg(target_os = "linux")]
#[path = "../examples/core_ssh/key.rs"]
mod fixture_key;

#[cfg(target_os = "linux")]
#[test]
#[ignore = "only inside a dedicated guest working directory"]
fn fixture_keys() {
    for name in ["identity", "ENTRY", "JUMP", "PRIMARY", "BACKUP"] {
        let pin = fixture_key::fixture(name, &[]).unwrap();
        println!("STKEY {name} {pin}");
    }
}
