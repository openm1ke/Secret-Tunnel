//! Real loopback SSH sessions with disposable fixture keys, no user server.
use super::*;
use russh::server::{self, Msg, Session};
use russh::{Channel, ChannelId};
use std::collections::HashMap;
use std::sync::Mutex;

#[path = "fault_lab.rs"]
pub(super) mod lab;

const UPLOAD_TEST_WINDOW: u32 = 64 * 1024;
const UPLOAD_TEST_STDOUT: usize = 2 * UPLOAD_TEST_WINDOW as usize;

#[derive(Clone, Copy)]
enum Mode {
    Current,
    DomainDns,
    DelayedSessionRelease,
    /// Like `Current`, and announces elastic TCP sending.
    ElasticTcp,
    LimitedUdpSlots,
    Relay(u16),
    RelayHang(u16),
    OldAgent,
    NetworkDrop,
    Missing,
    NoExecute,
    BadJson,
    NoUdp,
    Oversized,
    Hung,
    RejectAuth,
    RejectExec,
    Upload,
}
struct Handler {
    mode: Mode,
    key: ssh_key::PublicKey,
    channels: HashMap<ChannelId, Channel<Msg>>,
    commands: Arc<Mutex<Vec<String>>>,
    deferred_session_open: bool,
}
impl server::Handler for Handler {
    type Error = russh::Error;
    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth, Self::Error> {
        Ok(
            if user == "fixture" && key.public_key == &self.key && !matches!(self.mode, Mode::RejectAuth) {
                lab::mark("auth_verified");
                server::Auth::Accept
            } else {
                server::Auth::reject()
            },
        )
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.commands.lock().unwrap().is_empty() {
            lab::mark("server_open");
            lab::delay("open").await;
            lab::mark("server_confirm");
        }
        // Model a server allowing only one session channel at a time.
        if !self.channels.is_empty() {
            return Ok(());
        }
        if self.deferred_session_open {
            self.deferred_session_open = false;
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        }
        reply.accept().await;
        self.channels.insert(channel.id(), channel);
        Ok(())
    }
    async fn channel_close(&mut self, id: ChannelId, _: &mut Session) -> Result<(), Self::Error> {
        self.channels.remove(&id);
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        let (Mode::Relay(target) | Mode::RelayHang(target)) = self.mode else { return Ok(()) };
        if port != u32::from(target) || !host.ends_with(".invalid") {
            return Ok(());
        }
        if matches!(self.mode, Mode::RelayHang(_)) {
            // Hold the opening request without confirming or rejecting it.
            std::future::pending::<()>().await;
        }
        let Ok(mut socket) = tokio::net::TcpStream::connect(("127.0.0.1", target)).await else {
            return Ok(());
        };
        reply.accept().await;
        self.commands.lock().unwrap().push(format!("forward {host}:{port}"));
        let mut stream = channel.into_stream();
        tokio::spawn(async move { let _ = tokio::io::copy_bidirectional(&mut stream, &mut socket).await; });
        Ok(())
    }
    async fn exec_request(
        &mut self,
        id: ChannelId,
        command: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let command = std::str::from_utf8(command).unwrap();
        self.commands.lock().unwrap().push(command.into());
        if command == agent::QUERY_COMMAND {
            lab::mark("server_exec");
            lab::delay("exec").await;
        }
        if matches!(self.mode, Mode::RejectExec) {
            session.channel_failure(id)?;
            return Ok(());
        }
        session.channel_success(id)?;
        if matches!(self.mode, Mode::Upload) {
            assert_eq!(command, "fixture upload");
            let mut stream = self.channels.remove(&id).unwrap().into_stream();
            let handle = session.handle();
            tokio::spawn(async move {
                // Exceed the client's SSH window before consuming stdin.
                stream.write_all(&vec![b'x'; UPLOAD_TEST_STDOUT]).await.unwrap();
                let mut input = Vec::new();
                stream.read_to_end(&mut input).await.unwrap();
                assert_eq!(input, vec![0xa5; 1024 * 1024]);
                handle.extended_data(id, 1, b"fixture stderr".to_vec()).await.unwrap();
                handle.exit_status_request(id, 7).await.unwrap();
                handle.eof(id).await.unwrap();
                handle.close(id).await.unwrap();
            });
        } else if command == agent::QUERY_COMMAND {
            let (exit, stdout, stderr) = match self.mode {
                Mode::Missing => (200, vec![], vec![]),
                Mode::NoExecute => (201, vec![], vec![]),
                Mode::OldAgent => (
                    1,
                    vec![],
                    b"Error: Usage: secret-tunnel-agent [--multiplex]".to_vec(),
                ),
                Mode::BadJson => (0, b"welcome\n{}".to_vec(), vec![]),
                Mode::Oversized => (0, vec![b'x'; agent::OUTPUT_LIMIT + 1], vec![]),
                Mode::Hung => return Ok(()),
                _ => {
                    let mut caps = agent::Capabilities::current("0.1.0", 64);
                    caps.udp = !matches!(self.mode, Mode::NoUdp);
                    let current = matches!(self.mode, Mode::Current | Mode::DomainDns | Mode::ElasticTcp | Mode::DelayedSessionRelease);
                    caps.flow_control = current || matches!(self.mode, Mode::LimitedUdpSlots);
                    caps.udp_config = current;
                    caps.qos = current;
                    caps.domain_dns = matches!(self.mode,Mode::DomainDns);
                    caps.elastic_tcp = matches!(self.mode, Mode::ElasticTcp);
                    if matches!(self.mode, Mode::LimitedUdpSlots) {
                        caps.max_udp_slots = 128;
                    }
                    (0, serde_json::to_vec(&caps).unwrap(), vec![])
                }
            };
            lab::mark("server_reply");
            if !stdout.is_empty() {
                session.data(id, stdout)?;
            }
            if !stderr.is_empty() {
                session.extended_data(id, 1, stderr)?;
            }
            session.exit_status_request(id, exit)?;
            session.eof(id)?;
            session.close(id)?;
            // russh no longer calls handlers for an already closed channel.
            // Release the fixture's slot when the server itself closes it.
            self.channels.remove(&id);
            self.deferred_session_open = matches!(self.mode, Mode::DelayedSessionRelease);
        } else {
            let dns_config=command.ends_with(agent::DNS_CONFIG_FLAG);
            let command=command.strip_suffix(agent::DNS_CONFIG_FLAG).map(str::trim_end).unwrap_or(command);
            assert_eq!(dns_config,matches!(self.mode,Mode::DomainDns));
            // The elastic flag reaches only an agent that announced the capability.
            let flagged = command.strip_suffix(agent::ELASTIC_TCP_FLAG).map(str::trim_end);
            let elastic_tcp = flagged.is_some();
            assert_eq!(elastic_tcp, matches!(self.mode, Mode::ElasticTcp));
            let command = flagged.unwrap_or(command);
            let current = matches!(self.mode, Mode::Current | Mode::DomainDns | Mode::ElasticTcp | Mode::DelayedSessionRelease);
            let flow_control = current || matches!(self.mode, Mode::LimitedUdpSlots);
            let qos = current && command == agent::QOS_COMMAND;
            let configured = flow_control && command == agent::UDP_CONFIG_COMMAND;
            assert_eq!(
                command,
                if qos {
                    agent::QOS_COMMAND
                } else if configured {
                    agent::UDP_CONFIG_COMMAND
                } else if flow_control {
                    agent::FLOW_CONTROL_COMMAND
                } else {
                    agent::START_COMMAND
                },
                "No arbitrary remote commands"
            );
            if matches!(self.mode, Mode::NetworkDrop) {
                session.eof(id)?;
                session.close(id)?;
                self.channels.remove(&id);
            } else {
                let channel = self.channels.remove(&id).unwrap();
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    if dns_config {
                        let policy=agent::read_dns_settings(&mut stream).await.unwrap();
                        assert_eq!(policy.domains,crate::dns_policy::DomainDns::Selected);
                        assert_eq!(policy.resolver.to_string(),"9.9.9.9");
                    }
                    let settings = if qos {
                        Some(agent::read_session_settings(&mut stream).await.unwrap())
                    } else {
                        None
                    };
                    let udp_window = if let Some(settings) = settings {
                        Some(settings.udp_window)
                    } else if configured {
                        Some(agent::read_udp_window_request(&mut stream).await.unwrap())
                    } else {
                        flow_control.then_some(secret_tunnel_mux::UDP_WINDOW)
                    };
                    let endpoint = Endpoint::start(
                        stream,
                        Role::Server,
                        MuxConfig {
                            max_flows: 64,
                            receive_window: if elastic_tcp {
                                secret_tunnel_mux::TCP_RECEIVE_WINDOW
                            } else {
                                secret_tunnel_mux::BASE_TCP_WINDOW
                            },
                            udp_window,
                            tcp_interactive_bytes: settings
                                .map(|settings| settings.tcp_interactive_bytes),
                            ..Default::default()
                        },
                    )
                    .await
                    .unwrap();
                    lab::observe_endpoint(&endpoint);
                    while let Some(incoming) = endpoint.accept().await {
                        tokio::spawn(async move {
                            let mut flow = incoming.flow;
                            if incoming.target == b"fixture timeout" {
                                flow.reject("TCP connect timeout");
                                return;
                            }
                            if flow.accept().is_err() {
                                return;
                            }
                            loop {
                                match flow.recv().await {
                                    Ok(Some(data)) => {
                                        if flow.sender().send(data.to_vec()).await.is_err() {
                                            return;
                                        }
                                    }
                                    Ok(None) => break,
                                    Err(_) => return,
                                }
                            }
                            let _ = flow.sender().eof().await;
                            let _ = flow.finish().await;
                        });
                    }
                });
            }
        }
        Ok(())
    }
}
struct Fixture {
    server: EmbeddedServer,
    options: EmbeddedOptions,
    task: tokio::task::JoinHandle<()>,
    path: std::path::PathBuf,
    commands: Arc<Mutex<Vec<String>>>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}
async fn fixture(mode: Mode) -> Fixture {
    fixture_with_cipher(mode, None).await
}
async fn fixture_with_cipher(mode: Mode, cipher: Option<russh::cipher::Name>) -> Fixture {
    fixture_with_limits(mode, cipher, None).await
}
async fn fixture_with_limits(
    mode: Mode,
    cipher: Option<russh::cipher::Name>,
    limits: Option<russh::Limits>,
) -> Fixture {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Public fixed seeds are used only by this loopback fixture.
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut host_seed = [44; 32];
    host_seed[..8].copy_from_slice(&id.to_be_bytes());
    let host: ssh_key::PrivateKey = ssh_key::private::Ed25519Keypair::from_seed(&host_seed).into();
    let key: ssh_key::PrivateKey = ssh_key::private::Ed25519Keypair::from_seed(&[45; 32]).into();
    let path = std::env::temp_dir().join(format!(
        "st-preflight-{}-{}.key",
        std::process::id(),
        id
    ));
    std::fs::write(
        &path,
        key.to_openssh(ssh_key::LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let options = EmbeddedOptions {
        host_key_sha256: Some(
            host.public_key()
                .fingerprint(ssh_key::HashAlg::Sha256)
                .to_string(),
        ),
        ..Default::default()
    };
    let mut config = server::Config {
        keys: vec![host],
        auth_rejection_time: Duration::ZERO,
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    };
    if matches!(mode, Mode::Upload) {
        // Bound the writes queued before the server reads stdin. The upload
        // still exceeds this window and must progress alongside stdout.
        config.window_size = UPLOAD_TEST_WINDOW;
    }
    if let Some(cipher) = cipher {
        config.preferred.cipher = std::borrow::Cow::Owned(vec![cipher]);
    }
    if let Some(limits) = limits {
        config.limits = limits;
    }
    let config = Arc::new(config);
    let commands = Arc::new(Mutex::new(Vec::new()));
    let captured = commands.clone();
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let socket = lab::observe_socket(socket);
        // Exercise SSH/mux progress without the loopback fixture's Nagle /
        // delayed-ACK scheduling becoming part of the test deadline.
        socket.set_nodelay(true).unwrap();
        // Only one SSH connection is accepted for query + the real v3 channel.
        drop(listener);
        if let Ok(session) = server::run_stream(
            config,
            socket,
            Handler {
                mode,
                key: key.public_key().clone(),
                channels: HashMap::new(),
                commands: captured,
                deferred_session_open: false,
            },
        )
        .await
        {
            let _ = session.await;
        }
    });
    Fixture {
        server: EmbeddedServer {
            name: "fixture".into(),
            host: "127.0.0.1".into(),
            port,
            user: "fixture".into(),
            key_path: path.to_string_lossy().into_owned(),
            strict_host_key_checking: "yes".into(),
        },
        options,
        task,
        path,
        commands,
    }
}

#[tokio::test]
async fn discovery_waits_for_openssh_session_slot_to_be_released() {
    let fixture = fixture(Mode::DelayedSessionRelease).await;
    let session = connect_ssh(
        &fixture.server,
        (&*fixture.server.host, fixture.server.port),
        fixture.options.clone(),
    ).await.unwrap();
    let (transport, _) = start_agent_transport(&session, 64, None, None, false).await.unwrap();
    let mut flow = transport.open(FlowKind::Tcp, vec![]).await.unwrap();
    flow.sender().send(b"after session slot release".to_vec()).await.unwrap();
    assert_eq!(&*flow.recv().await.unwrap().unwrap(), b"after session slot release");
    assert_eq!(*fixture.commands.lock().unwrap(), [agent::QUERY_COMMAND, agent::FLOW_CONTROL_COMMAND]);
    transport.shutdown();
    let _ = session.disconnect(russh::Disconnect::ByApplication, "", "English").await;
}

#[tokio::test]
async fn repeated_ssh_rekeys_and_flow_churn_leave_capacity_and_credit_reusable() {
    let completed_cycles = AtomicU64::new(0);
    // The full 100 MiB / hundreds-of-rekeys workload is CPU-heavy in an
    // unoptimized build on shared Intel runners. Keep the workload intact and
    // bound the whole operation, with progress in a timeout diagnostic.
    let result = tokio::time::timeout(Duration::from_secs(180), async {
        // Exercise the hourly/byte-triggered transition without an hour-long wait.
        let fixture = fixture_with_limits(
            Mode::ElasticTcp,
            None,
            Some(russh::Limits::new(
                256 * 1024,
                256 * 1024,
                Duration::from_secs(2),
            )),
        )
        .await;
        let session = connect_ssh(
            &fixture.server,
            (&*fixture.server.host, fixture.server.port),
            fixture.options.clone(),
        )
        .await
        .unwrap();
        let (transport, _) = start_agent_transport_qos(
            &session,
            64,
            Some(secret_tunnel_mux::UDP_WINDOW),
            None,
            false,
            Some(96 * 1024),
            secret_tunnel_mux::TCP_RECEIVE_WINDOW,
            DnsPolicy::default(),
        )
        .await
        .unwrap();
        let mut udp = transport.open(FlowKind::Udp, vec![]).await.unwrap();
        for cycle in 0..100u8 {
            if cycle % 5 == 0 {
                session.rekey_soon().await.unwrap();
            }
            let mut tasks = tokio::task::JoinSet::new();
            for _ in 0..8 {
                let transport = transport.clone();
                tasks.spawn(async move {
                    let mut flow = transport.open(FlowKind::Tcp, vec![]).await.unwrap();
                    let sender = flow.sender();
                    let upload = tokio::spawn(async move {
                        for _ in 0..8 {
                            sender
                                .send(vec![cycle; secret_tunnel_mux::TCP_CHUNK])
                                .await
                                .unwrap();
                        }
                        sender.eof().await.unwrap();
                    });
                    let mut bytes = 0;
                    while let Some(packet) = flow.recv().await.unwrap() {
                        assert!(packet.iter().all(|byte| *byte == cycle));
                        bytes += packet.len();
                    }
                    upload.await.unwrap();
                    assert_eq!(bytes, 8 * secret_tunnel_mux::TCP_CHUNK);
                    flow.finish().await.unwrap();
                });
            }
            udp.sender().send(vec![cycle; 1200]).await.unwrap();
            assert_eq!(&*udp.recv().await.unwrap().unwrap(), vec![cycle; 1200]);
            while let Some(result) = tasks.join_next().await {
                result.unwrap();
            }
            assert_eq!(transport.snapshot().active, 1);
            assert_eq!(transport.snapshot().protocol_errors, 0);
            completed_cycles.store(u64::from(cycle) + 1, Ordering::Relaxed);
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            while transport.snapshot().diagnostics.tcp_flight.held_bytes != 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(transport.snapshot().receive_queue_bytes, 0);
        transport.shutdown();
        let _ = session
            .disconnect(russh::Disconnect::ByApplication, "", "English")
            .await;
    })
    .await;
    assert!(
        result.is_ok(),
        "SSH rekey/churn timed out after {}/100 cycles",
        completed_cycles.load(Ordering::Relaxed)
    );
}

#[tokio::test]
async fn remote_command_drains_output_during_upload_and_returns_exit_status() {
    let fixture = fixture(Mode::Upload).await;
    let mut options = fixture.options.clone();
    options.ssh_tuning.channel_receive_window_bytes = UPLOAD_TEST_WINDOW;
    let (status, stdout, stderr) = run_on_server(
        fixture.server.clone(),
        options,
        "fixture upload",
        vec![0xa5; 1024 * 1024],
        Duration::from_secs(5),
    ).await.unwrap();
    assert_eq!(status, 7);
    assert_eq!(stdout, "x".repeat(64 * 1024));
    assert_eq!(stderr, "fixture stderr");
}

#[tokio::test]
async fn route_timeout_identifies_a_stalled_forwarding_request() {
    let exit = fixture(Mode::Current).await;
    let relay = fixture(Mode::RelayHang(exit.server.port)).await;
    let mut target = exit.server.clone();
    target.host = "exit.invalid".into();
    target.name = "Exit".into();
    let mut options = exit.options.clone();
    options.jumps.push(EmbeddedJump { server: relay.server.clone(), host_key_sha256: relay.options.host_key_sha256.clone() });
    let error = connect_route_with_limit(&target, options, Duration::from_secs(3), None).await.err().unwrap();
    assert!(error.contains("SSH-звено 2/2 (Exit)") && error.contains("открытие direct-tcpip"), "{error}");
    assert!(exit.commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn route_timeout_identifies_nested_handshake_and_keeps_attempt_trace() {
    let exit = fixture(Mode::Current).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let blackhole = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let _ = socket.read_to_end(&mut bytes).await;
    });
    let relay = fixture(Mode::Relay(port)).await;
    let mut target = exit.server.clone();
    target.host = "exit.invalid".into(); target.name = "Exit".into(); target.port = port;
    let mut options = exit.options.clone();
    options.jumps.push(EmbeddedJump { server: relay.server.clone(), host_key_sha256: relay.options.host_key_sha256.clone() });
    let logs = Arc::new(Mutex::new(Vec::new()));
    let trace = SocksTrace { logs: logs.clone(), started: std::time::Instant::now(), attempt: 71, role: "main", port: Some(1080), peer_port: None, connection: None };
    let error = connect_route_with_limit(&target, options, Duration::from_secs(3), Some(trace)).await.err().unwrap();
    assert!(error.contains("SSH-звено 2/2 (Exit)") && error.contains("SSH-handshake через промежуточный сервер"), "{error}");
    let events = logs.lock().unwrap().iter().map(|line|serde_json::from_str::<serde_json::Value>(line.split_once("SSH startup ").unwrap().1).unwrap()).collect::<Vec<_>>();
    let forward = events.iter().position(|event|event["stage"]=="route_direct_tcpip").unwrap();
    let handshake = events.iter().position(|event|event["stage"]=="route_handshake").unwrap();
    assert!(forward < handshake);
    assert_eq!(events[handshake]["hop"], 2); assert_eq!(events[handshake]["hops"], 2);
    assert_eq!(events[handshake]["attempt"], 71);
    assert!(!logs.lock().unwrap().join("\n").contains("exit.invalid"), "route trace must not publish addresses");
    assert!(exit.commands.lock().unwrap().is_empty());
    blackhole.abort();
}

#[tokio::test]
async fn ssh_chain_forwards_only_ssh_and_runs_tcp_udp_at_the_destination() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut exit = fixture(Mode::Current).await;
        let mut middle = fixture(Mode::Relay(exit.server.port)).await;
        let mut first = fixture(Mode::Relay(middle.server.port)).await;
        first.server.name = "Entry one".into();middle.server.name = "Entry two".into();exit.server.name = "Exit".into();
        exit.server.host = "exit.invalid".into();
        middle.server.host = "middle.invalid".into();
        exit.options.jumps = [&first, &middle].map(|fixture| EmbeddedJump {
            server: fixture.server.clone(),
            host_key_sha256: fixture.options.host_key_sha256.clone(),
        }).into();
        let route = connect_route(&exit.server, exit.options.clone()).await.unwrap();
        let metadata = serde_json::to_value(route.security.snapshot()).unwrap();
        assert_eq!(metadata["hops"].as_array().unwrap().iter().map(|hop|hop["name"].as_str().unwrap()).collect::<Vec<_>>(),["Entry one","Entry two","Exit"]);
        assert_eq!(metadata["bootstrap_dns"], false, "only the numeric first hop is resolved locally");
        for hop in metadata["hops"].as_array().unwrap() {
            assert_eq!(hop["trust"], "pinned");
            assert!(!hop["algorithms"]["kex"].as_str().unwrap().is_empty());
            assert_eq!(hop["algorithms"]["cipher"], "chacha20-poly1305@openssh.com");
            assert_eq!(hop["algorithms"]["host_key"], "ssh-ed25519");
        }
        assert!(!metadata.to_string().contains("shared_secret"));
        let (transport, _) = start_agent_transport(&route.destination, 64, None, None, false).await.unwrap();
        for kind in [FlowKind::Tcp, FlowKind::Udp] {
            let mut flow = transport.open(kind, vec![]).await.unwrap();
            flow.sender().send(b"through both jumps".to_vec()).await.unwrap();
            assert_eq!(&*flow.recv().await.unwrap().unwrap(), b"through both jumps");
        }
        assert_eq!(*first.commands.lock().unwrap(), [format!("forward middle.invalid:{}", middle.server.port)]);
        assert_eq!(*middle.commands.lock().unwrap(), [format!("forward exit.invalid:{}", exit.server.port)]);
        assert_eq!(*exit.commands.lock().unwrap(), [agent::QUERY_COMMAND, agent::FLOW_CONTROL_COMMAND]);
        transport.shutdown();
        route.disconnect().await;
    }).await.unwrap();
}

#[tokio::test]
async fn a_wrong_jump_fingerprint_prevents_the_forwarding_request() {
    let exit = fixture(Mode::Current).await;
    let relay = fixture(Mode::Relay(exit.server.port)).await;
    let mut options = exit.options.clone();
    options.jumps.push(EmbeddedJump {
        server: relay.server.clone(),
        host_key_sha256: exit.options.host_key_sha256.clone(),
    });
    let error = connect_route(&exit.server, options).await.err().unwrap();
    assert!(error.contains("SSH-звено 1") && error.contains("host key"), "{error}");
    assert!(relay.commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn encrypted_keys_authenticate_each_ssh_hop_and_carry_tcp_udp() {
    let _test = identity::TEST_UNLOCK.lock().unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut exit = fixture(Mode::Current).await;
        let relay = fixture(Mode::Relay(exit.server.port)).await;
        let mut fingerprint = String::new();
        for (index, fixture) in [&relay, &exit].iter().enumerate() {
            let key = identity::load(&fixture.path).unwrap();
            fingerprint = key.public_key().fingerprint(ssh_key::HashAlg::Sha256).to_string();
            let encrypted = key.encrypt_with(ssh_key::Cipher::Aes256Ctr,
                ssh_key::Kdf::Bcrypt { rounds: 1, salt: vec![index as u8;16] }, index as u32,
                "network fixture phrase").unwrap();
            std::fs::write(&fixture.path, encrypted.to_openssh(ssh_key::LineEnding::LF).unwrap().as_bytes()).unwrap();
            assert!(identity::load(&fixture.path).is_err());
            identity::unlock(&fixture.path, "network fixture phrase").unwrap();
        }
        struct Forget(String);
        impl Drop for Forget { fn drop(&mut self) { let _ = identity::forget(&self.0); } }
        let _forget = Forget(fingerprint);
        exit.server.host = "encrypted-exit.invalid".into();
        exit.options.jumps.push(EmbeddedJump {
            server: relay.server.clone(), host_key_sha256: relay.options.host_key_sha256.clone(),
        });
        let route = connect_route(&exit.server, exit.options.clone()).await.unwrap();
        let (transport, _) = start_agent_transport(&route.destination, 64, None, None, false).await.unwrap();
        for kind in [FlowKind::Tcp, FlowKind::Udp] {
            let mut flow = transport.open(kind, vec![]).await.unwrap();
            flow.sender().send(b"encrypted identity over SSH".to_vec()).await.unwrap();
            assert_eq!(&*flow.recv().await.unwrap().unwrap(), b"encrypted identity over SSH");
        }
        identity::forget(&_forget.0).unwrap();
        assert!(identity::load(&exit.path).is_err());
        // Forgetting cached credentials does not tear down an authenticated SSH.
        let mut flow = transport.open(FlowKind::Udp, vec![]).await.unwrap();
        flow.sender().send(b"still connected".to_vec()).await.unwrap();
        assert_eq!(&*flow.recv().await.unwrap().unwrap(), b"still connected");
        transport.shutdown(); route.disconnect().await;
    }).await.unwrap();
}

#[tokio::test]
async fn forced_cipher_and_small_queue_apply_to_every_ssh_hop() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut exit = fixture_with_cipher(Mode::Current, Some(russh::cipher::AES_128_GCM)).await;
        let relay = fixture_with_cipher(Mode::Relay(exit.server.port), Some(russh::cipher::AES_128_GCM)).await;
        exit.server.host = "aes-exit.invalid".into();
        exit.options.ssh_tuning = SshTuning {
            cipher: CipherPolicy::Aes128Gcm,
            channel_buffer_messages: 8,
            channel_receive_window_bytes: 1024 * 1024,
            tcp_interactive_bytes: None,
            ..Default::default()
        };
        exit.options.jumps.push(EmbeddedJump {
            server: relay.server.clone(),
            host_key_sha256: relay.options.host_key_sha256.clone(),
        });
        let route = connect_route(&exit.server, exit.options.clone())
            .await
            .unwrap();
        let observed = serde_json::to_value(route.security.snapshot()).unwrap();
        for hop in observed["hops"].as_array().unwrap() {
            assert_eq!(hop["algorithms"]["cipher"], "aes128-gcm@openssh.com");
        }
        let stats = route.outer_tcp.snapshot();
        assert!(stats.connected);
        #[cfg(any(target_os="linux",target_os="android",windows))]
        assert!(stats.rtt_us.is_some(),"{stats:?}");
        let (transport, _) = start_agent_transport(&route.destination,64,None,None,false).await.unwrap();
        let mut udp=transport.open(FlowKind::Udp,vec![]).await.unwrap();
        assert!(udp.sender().try_send_datagram(b"AES chain".to_vec()).unwrap());
        assert_eq!(&*udp.recv().await.unwrap().unwrap(), b"AES chain");
        transport.shutdown();route.disconnect().await;
    }).await.unwrap();
}

#[tokio::test]
async fn discovery_and_tcp_udp_data_use_one_authenticated_ssh_connection() {
    tokio::time::timeout(Duration::from_secs(10), async {
        for (udp_receive_window, agent_udp_receive_window) in [
            (None, None),
            (Some(FlowWindow {
                bytes: 192 * 1024,
                slots: 192,
            }), None),
            (Some(FlowWindow {
                bytes: 256 * 1024,
                slots: 192,
            }), Some(FlowWindow {
                bytes: 192 * 1024,
                slots: 160,
            })),
        ] {
            let mode = Mode::Current;
            let fixture = fixture(mode).await;
            let session = connect_ssh(
                &fixture.server,
                (&*fixture.server.host, fixture.server.port),
                fixture.options.clone(),
            )
            .await
            .unwrap();
            let (transport, report) = start_agent_transport(
                &session,
                64,
                udp_receive_window,
                agent_udp_receive_window,
                false,
            ).await.unwrap();
            assert_eq!(report.protocols, vec![3]);
            assert!(report.flow_control);
            let window = udp_receive_window.unwrap_or(secret_tunnel_mux::UDP_WINDOW);
            let diagnostics = transport.snapshot().diagnostics;
            assert_eq!(diagnostics.udp_window_bytes, window.bytes);
            assert_eq!(diagnostics.udp_window_slots, window.slots);
            assert_eq!(
                transport.snapshot().peer_udp_window,
                Some(agent_udp_receive_window.unwrap_or(secret_tunnel_mux::UDP_WINDOW))
            );
            for kind in [FlowKind::Tcp, FlowKind::Udp] {
                let mut flow = transport.open(kind, vec![]).await.unwrap();
                flow.sender()
                    .send(b"payload after discovery".to_vec())
                    .await
                    .unwrap();
                let packet = flow.recv().await.unwrap().unwrap();
                assert_eq!(&*packet, b"payload after discovery");
                drop(packet);
                if kind == FlowKind::Tcp {
                    flow.sender().eof().await.unwrap();
                    assert!(flow.recv().await.unwrap().is_none());
                    flow.finish().await.unwrap();
                }
            }
            let error = transport.open(FlowKind::Tcp, b"fixture timeout".to_vec()).await
                .err().expect("Expected the remote rejection");
            assert_eq!(error, "TCP connect timeout");
            assert_eq!(transport.snapshot().diagnostics.last_tcp.unwrap().outcome, error);
            transport.shutdown();
            let _ = session
                .disconnect(russh::Disconnect::ByApplication, "", "English")
                .await;
            assert_eq!(
                *fixture.commands.lock().unwrap(),
                [agent::QUERY_COMMAND, if agent_udp_receive_window.is_some() {
                    agent::UDP_CONFIG_COMMAND
                } else {
                    agent::FLOW_CONTROL_COMMAND
                }]
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn automatic_udp_window_uses_agent_limit_but_manual_window_requires_exact_slots() {
    let window = FlowWindow {
        bytes: 256 * 1024,
        slots: 192,
    };
    for automatic in [true, false] {
        let fixture = fixture(Mode::LimitedUdpSlots).await;
        let session = connect_ssh(
            &fixture.server,
            (&*fixture.server.host, fixture.server.port),
            fixture.options.clone(),
        )
        .await
        .unwrap();
        let result = start_agent_transport(&session, 64, Some(window), None, automatic).await;
        if automatic {
            let (transport, _) = result.unwrap();
            let snapshot = transport.snapshot();
            assert_eq!(snapshot.diagnostics.udp_window_bytes, window.bytes);
            assert_eq!(snapshot.diagnostics.udp_window_slots, 128);
            assert_eq!(snapshot.peer_udp_window, Some(secret_tunnel_mux::UDP_WINDOW));
            transport.shutdown();
        } else {
            assert!(result.err().unwrap().starts_with("AGENT_INCOMPATIBLE:"));
            assert_eq!(*fixture.commands.lock().unwrap(), [agent::QUERY_COMMAND]);
        }
    }
}

#[tokio::test]
async fn agent_failures_are_distinct_and_do_not_start_the_data_channel() {
    tokio::time::timeout(Duration::from_secs(10), async {
        for (mode, code) in [
            (Mode::Missing, "AGENT_MISSING:"),
            (Mode::NoExecute, "AGENT_NOT_EXECUTABLE:"),
            (Mode::BadJson, "AGENT_INVALID_RESPONSE:"),
            (Mode::NoUdp, "AGENT_INCOMPATIBLE:"),
            (Mode::Oversized, "AGENT_INVALID_RESPONSE:"),
            (Mode::OldAgent, "AGENT_INCOMPATIBLE:"),
        ] {
            let fixture = fixture(mode).await;
            let session = connect_ssh(
                &fixture.server,
                (&*fixture.server.host, fixture.server.port),
                fixture.options.clone(),
            )
            .await
            .unwrap();
            let result = start_agent_transport(&session, 64, None, None, false).await;
            let error = result.err().expect("Incompatible agent accepted");
            assert!(error.starts_with(code), "{error}");
            assert_eq!(fixture.commands.lock().unwrap().len(), 1);
            let _ = session
                .disconnect(russh::Disconnect::ByApplication, "", "English")
                .await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test]
async fn failed_authentication_never_runs_agent_commands() {
    let fixture = fixture(Mode::RejectAuth).await;
    let error = connect_ssh(
        &fixture.server,
        (&*fixture.server.host, fixture.server.port),
        fixture.options.clone(),
    )
    .await
    .err()
    .expect("Authentication accepted");
    assert!(error.contains("authentication failed"), "{error}");
    assert!(fixture.commands.lock().unwrap().is_empty());
}
#[tokio::test]
async fn hung_discovery_has_a_deadline() {
    let fixture = fixture(Mode::Hung).await;
    let session = connect_ssh(
        &fixture.server,
        (&*fixture.server.host, fixture.server.port),
        fixture.options.clone(),
    )
    .await
    .unwrap();
    let error = tokio::time::timeout(Duration::from_secs(6), discover_agent(&session))
        .await
        .unwrap()
        .unwrap_err();
    assert!(error.starts_with("AGENT_CHECK_TIMEOUT:"));
    let _ = session
        .disconnect(russh::Disconnect::ByApplication, "", "English")
        .await;
}

#[tokio::test]
async fn network_failure_during_handshake_is_not_an_agent_upgrade_error() {
    let fixture = fixture(Mode::NetworkDrop).await;
    let session = connect_ssh(
        &fixture.server,
        (&*fixture.server.host, fixture.server.port),
        fixture.options.clone(),
    )
    .await
    .unwrap();
    let error = start_agent_transport(&session, 64, None, None, false)
        .await
        .err()
        .expect("Closed channel accepted");
    assert!(error.starts_with("AGENT_START_FAILED:"), "{error}");
    let _ = session
        .disconnect(russh::Disconnect::ByApplication, "", "English")
        .await;
}

#[tokio::test]
async fn stop_interrupts_discovery_and_releases_the_reserved_socks_port() {
    use std::sync::atomic::AtomicBool;
    let fixture = fixture(Mode::Hung).await;
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    let cancelled = Arc::new(AtomicBool::new(false));
    let signal = cancelled.clone();
    let server = fixture.server.clone();
    let options = fixture.options.clone();
    let worker = tokio::task::spawn_blocking(move || {
        start_with_options_cancellable(
            server,
            EmbeddedProxy {
                host: "127.0.0.1".into(),
                port,
            },
            Arc::new(Mutex::new(Vec::new())),
            options,
            &|| signal.load(Ordering::SeqCst),
        )
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while fixture.commands.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap();
    let reserved = TcpListener::bind(("127.0.0.1", port)).is_err();
    let connected_before_ready = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127,0,0,1],port)),Duration::from_millis(100)
    ).is_ok();
    cancelled.store(true, Ordering::SeqCst);
    let error = tokio::time::timeout(Duration::from_secs(2), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    assert!(reserved,"Startup must reserve its port against other listeners");
    assert!(!connected_before_ready,"SOCKS accepted TCP while agent discovery was still stuck");
    assert!(
        TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "Cancelled startup retained the SOCKS port"
    );
}

#[tokio::test]
async fn changed_host_pin_never_runs_agent_commands() {
    let fixture = fixture(Mode::Current).await;
    let mut options = fixture.options.clone();
    options.host_key_sha256 = Some("SHA256:wrong".into());
    assert!(connect_ssh(
        &fixture.server,
        (&*fixture.server.host, fixture.server.port),
        options
    )
    .await
    .is_err());
    assert!(fixture.commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn ready_socks_greets_and_relays_first_udp_after_repeated_rebind() {
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    for _ in 0..3 {
        let fixture = fixture(Mode::Current).await;
        let server = fixture.server.clone();
        let options = fixture.options.clone();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let worker_logs = logs.clone();
        let handle = tokio::task::spawn_blocking(move || {
            start_with_options(
                server,
                EmbeddedProxy {
                    host: "127.0.0.1".into(),
                    port,
                },
                worker_logs,
                options,
            )
        })
        .await
        .unwrap()
        .unwrap();
        let observed = serde_json::to_value(handle.ssh_security()).unwrap();
        assert_eq!(observed["hops"][0]["trust"], "pinned");
        assert!(observed["hops"][0]["algorithms"]["cipher"].is_string());
        let mut control = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        control.write_all(&[5, 1, 0]).await.unwrap();
        let mut greeting = [0; 2];
        tokio::time::timeout(Duration::from_secs(2), control.read_exact(&mut greeting))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(greeting, [5, 0]);
        control
            .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0; 10];
        tokio::time::timeout(Duration::from_secs(2), control.read_exact(&mut reply))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&reply[..4], &[5, 0, 0, 1]);
        let relay = std::net::SocketAddr::from((
            [reply[4], reply[5], reply[6], reply[7]],
            u16::from_be_bytes([reply[8], reply[9]]),
        ));
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let packet = udp_protocol::encode_packet(
            "203.0.113.53:53454".parse().unwrap(),
            b"first reply after readiness",
        )
        .unwrap();
        socket.send_to(&packet, relay).await.unwrap();
        let mut received = [0u8; 256];
        let (count, _) =
            tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut received))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(&received[..count], packet.as_slice());
        assert!(logs
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("\"stage\":\"socks_ready\"")));
        // A retained endpoint must see the explicit shutdown, even before
        // the last external owner drops it. Runtime teardown alone cannot do this.
        let retained = handle.transport.clone();
        tokio::task::spawn_blocking(move || handle.stop())
            .await
            .unwrap();
        assert_eq!(retained.error().as_deref(), Some("Multiplex transport stopped"));
        let events = logs
            .lock()
            .unwrap()
            .iter()
            .filter_map(|line| {
                let (_, payload) = line.split_once("SSH startup ")?;
                serde_json::from_str::<serde_json::Value>(payload).ok()
            })
            .filter(|event| event["port"].as_u64() == Some(port as u64))
            .collect::<Vec<_>>();
        let stages = [
            "bind_start",
            "bound",
            "listening",
            "accepted",
            "greeting_sent",
            "socket_released",
        ];
        let positions = stages.map(|stage| {
            events
                .iter()
                .position(|event| event["stage"] == stage)
                .unwrap()
        });
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{events:?}"
        );
        assert_eq!(
            events[positions[3]]["peer_port"].as_u64(),
            Some(control.local_addr().unwrap().port() as u64)
        );
        assert_eq!(
            events[positions[3]]["connection"],
            events[positions[4]]["connection"]
        );
        assert!(events
            .iter()
            .all(|event| event["attempt"] == events[0]["attempt"]));
        let mut byte = [0];
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), control.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    }
}

#[tokio::test]
async fn negotiated_qos_budgets_keep_tcp_streaming_with_short_udp_active() {
    tokio::time::timeout(Duration::from_secs(15), async {
        for budget in [65536, 262144] {
            let fixture = fixture(Mode::Current).await;
            let session = connect_ssh(
                &fixture.server,
                (&*fixture.server.host, fixture.server.port),
                fixture.options.clone(),
            )
            .await
            .unwrap();
            let (transport, caps) = start_agent_transport_qos(
                &session,
                64,
                Some(FlowWindow {
                    bytes: 262144,
                    slots: 192,
                }),
                None,
                false,
                Some(budget),
                secret_tunnel_mux::TCP_RECEIVE_WINDOW,
            DnsPolicy::default(),
            )
            .await
            .unwrap();
            assert!(caps.qos);
            let mut udp = transport.open(FlowKind::Udp, vec![]).await.unwrap();
            for _ in 0..8 {
                udp.sender().send(vec![1; 160]).await.unwrap();
                drop(udp.recv().await.unwrap().unwrap());
            }
            assert!(transport.snapshot().diagnostics.tcp_flight.interactive);
            assert_eq!(
                transport.snapshot().diagnostics.tcp_flight.configured_bytes,
                Some(budget)
            );
            let mut tcp = transport.open(FlowKind::Tcp, vec![]).await.unwrap();
            let sender = tcp.sender();
            let sending = tokio::spawn(async move {
                for _ in 0..16 {
                    sender.send(vec![42; 16384]).await.unwrap();
                }
                sender.eof().await.unwrap();
            });
            let mut received = 0;
            while let Some(packet) = tcp.recv().await.unwrap() {
                assert!(packet.iter().all(|byte| *byte == 42));
                received += packet.len();
            }
            sending.await.unwrap();
            assert_eq!(received, 262144);
            tcp.finish().await.unwrap();
            assert_eq!(transport.snapshot().diagnostics.tcp_flight.held_bytes, 0);
            transport.shutdown();
            let _ = session
                .disconnect(russh::Disconnect::ByApplication, "", "English")
                .await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn elastic_tcp_windows_need_an_agent_that_announces_them() {
    use secret_tunnel_mux::{BASE_TCP_WINDOW, TCP_RECEIVE_WINDOW};
    tokio::time::timeout(Duration::from_secs(10), async {
        for (mode, window) in [(Mode::ElasticTcp, TCP_RECEIVE_WINDOW), (Mode::Current, BASE_TCP_WINDOW)] {
            let elastic = window == TCP_RECEIVE_WINDOW;
            let fixture = fixture(mode).await;
            let session = connect_ssh(
                &fixture.server,
                (&*fixture.server.host, fixture.server.port),
                fixture.options.clone(),
            )
            .await
            .unwrap();
            let (transport, report) = start_agent_transport(&session, 64, None, None, false)
                .await
                .unwrap();
            assert_eq!(report.elastic_tcp, elastic);
            // Both directions agree: a larger window is never announced to, or
            // by, an end that would fill it at once.
            let snapshot = transport.snapshot();
            assert_eq!(snapshot.tcp_receive_window, window);
            assert_eq!(snapshot.peer_tcp_window, window);
            assert_eq!(
                *fixture.commands.lock().unwrap(),
                [
                    agent::QUERY_COMMAND.to_owned(),
                    agent::command(agent::FLOW_CONTROL_COMMAND, elastic)
                ]
            );
            // More than one window of TCP still round-trips intact through SSH.
            let mut flow = transport.open(FlowKind::Tcp, vec![]).await.unwrap();
            let sender = flow.sender();
            let total = 3 * TCP_RECEIVE_WINDOW;
            let upload = tokio::spawn(async move {
                for index in 0..total / secret_tunnel_mux::TCP_CHUNK {
                    sender
                        .send(vec![index as u8; secret_tunnel_mux::TCP_CHUNK])
                        .await
                        .unwrap();
                }
            });
            let mut received = 0;
            while received < total {
                let packet = flow.recv().await.unwrap().unwrap();
                assert!(packet.iter().all(|byte| *byte == packet[0]));
                received += packet.len();
            }
            upload.await.unwrap();
            assert_eq!(transport.snapshot().protocol_errors, 0);
            transport.shutdown();
            let _ = session
                .disconnect(russh::Disconnect::ByApplication, "", "English")
                .await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn chosen_domain_dns_requires_capability_and_is_sent_before_qos() {
    for mode in [Mode::Current,Mode::DomainDns] {
        let fixture=fixture(mode).await;
        let session=connect_ssh(&fixture.server,(&*fixture.server.host,fixture.server.port),fixture.options.clone()).await.unwrap();
        let dns=DnsPolicy {resolver:"9.9.9.9".parse().unwrap(),domains:crate::dns_policy::DomainDns::Selected,..Default::default()};
        let result=start_agent_transport_qos(&session,64,None,None,false,Some(65536),secret_tunnel_mux::TCP_RECEIVE_WINDOW,dns).await;
        if matches!(mode,Mode::Current) {
            let error=result.err().expect("old agent silently accepted chosen DNS");
            assert!(error.starts_with("AGENT_INCOMPATIBLE:"));
            assert_eq!(fixture.commands.lock().unwrap().len(),1,"no data channel before capability validation");
        } else {
            let (transport,caps)=result.unwrap();assert!(caps.domain_dns);
            transport.shutdown();
            assert!(fixture.commands.lock().unwrap().last().unwrap().ends_with(agent::DNS_CONFIG_FLAG));
        }
        session.disconnect(russh::Disconnect::ByApplication,"done","").await.unwrap();
    }
}

#[tokio::test]
async fn dot_rejects_an_agent_without_tls_before_opening_a_data_channel() {
    let fixture=fixture(Mode::DomainDns).await;
    let session=connect_ssh(&fixture.server,(&*fixture.server.host,fixture.server.port),fixture.options.clone()).await.unwrap();
    let dns=DnsPolicy {domains:crate::dns_policy::DomainDns::Selected,tls:Some(secret_tunnel_mux::dns::DnsTls {server_name:"one.one.one.one".into(),port:853}),..Default::default()};
    let result=start_agent_transport_qos(&session,64,None,None,false,Some(65536),secret_tunnel_mux::TCP_RECEIVE_WINDOW,dns).await;
    assert!(result.err().unwrap().starts_with("AGENT_INCOMPATIBLE:"));
    assert_eq!(fixture.commands.lock().unwrap().len(),1);
    session.disconnect(russh::Disconnect::ByApplication,"done","").await.unwrap();
}


#[tokio::test]
async fn typed_startup_keeps_real_ssh_failures_across_worker_boundary() {
    for (mode,wrong_pin,missing_key,code) in [
        (Mode::RejectAuth,false,false,StartupCode::SshAuthentication),
        (Mode::RejectExec,false,false,StartupCode::AgentExecFailed),
        (Mode::Hung,false,false,StartupCode::AgentResponseTimeout),
        (Mode::Current,true,false,StartupCode::HostKeyRejected),
        (Mode::Current,false,true,StartupCode::KeyUnavailable),
        (Mode::Missing,false,false,StartupCode::AgentIncompatible),
        (Mode::BadJson,false,false,StartupCode::AgentIncompatible),
        (Mode::NetworkDrop,false,false,StartupCode::StmuxHandshakeFailed),
    ] {
        let fixture=fixture(mode).await;let mut server=fixture.server.clone();let mut options=fixture.options.clone();
        options.probe_ipv6=false;options.ssh_tuning.tcp_interactive_bytes=None;
        if wrong_pin {options.host_key_sha256=Some("SHA256:wrong".into());}
        if missing_key {server.key_path.push_str(".missing");}
        let error=tokio::task::spawn_blocking(move||start_typed_cancellable(server,EmbeddedProxy{host:"127.0.0.1".into(),port:0},Arc::new(Mutex::new(Vec::new())),options,&||false).err().expect("startup accepted invalid peer"))
            .await.unwrap();
        assert_eq!(error.code,code,"{error}");
        if wrong_pin || missing_key || matches!(mode,Mode::RejectAuth){assert!(fixture.commands.lock().unwrap().is_empty());}
    }
}

#[tokio::test]
async fn typed_startup_cancellation_and_bind_failures_are_distinct() {
    let fixture=fixture(Mode::Current).await;
    let server=fixture.server.clone();let options=fixture.options.clone();
    let error=tokio::task::spawn_blocking(move||start_typed_cancellable(server,EmbeddedProxy{host:"127.0.0.1".into(),port:0},Arc::new(Mutex::new(Vec::new())),options,&||true).err().unwrap()).await.unwrap();
    assert_eq!(error.code,StartupCode::Cancelled);
    let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();let port=listener.local_addr().unwrap().port();
    let error=start_typed_cancellable(fixture.server.clone(),EmbeddedProxy{host:"127.0.0.1".into(),port},Arc::new(Mutex::new(Vec::new())),fixture.options.clone(),&||false).err().unwrap();
    assert_eq!(error.code,StartupCode::Busy);
}


#[tokio::test]
async fn terminal_frames_preserve_auth_and_host_pin_failures_without_agent_commands() {
    use crate::ssh_terminal::{self,Action,Size,TerminalPhase};
    for (mode,wrong_pin,code) in [(Mode::RejectAuth,false,StartupCode::SshAuthentication),(Mode::Current,true,StartupCode::HostKeyRejected)] {
        let fixture=fixture(mode).await;let mut options=fixture.options.clone();
        if wrong_pin {options.host_key_sha256=Some(ssh_key::PrivateKey::from(ssh_key::private::Ed25519Keypair::from_seed(&[99;32])).public_key().fingerprint(ssh_key::HashAlg::Sha256).to_string());}
        let id=format!("{:032x}",(u128::from(fixture.server.port)<<64)+u128::from(std::process::id()));
        let first=ssh_terminal::start_typed(id.clone(),fixture.server.clone(),options,Size{cols:80,rows:24}).unwrap();
        assert!(matches!(first.phase,TerminalPhase::Connecting|TerminalPhase::Failed));
        let deadline=tokio::time::Instant::now()+Duration::from_secs(5);
        loop {
            let frame=ssh_terminal::action_typed(Action::Status{id:id.clone()}).unwrap();
            if frame.phase==TerminalPhase::Failed {assert_eq!(frame.failure,Some(code));break;}
            assert!(tokio::time::Instant::now()<deadline);tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ssh_terminal::close(&id);assert!(fixture.commands.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn tcp_refusal_and_ssh_handshake_are_distinct() {
    let fixture = fixture(Mode::Current).await;
    let mut server = fixture.server.clone();
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    server.port = socket.local_addr().unwrap().port();
    let close = tokio::spawn(async move { drop(socket.accept().await.unwrap()); });
    for expected in [StartupCode::SshHandshakeFailed, StartupCode::TcpConnectFailed] {
        let error = connect_route_startup(&server, fixture.options.clone(), Some(Duration::from_secs(3)), None)
            .await.err().unwrap();
        assert_eq!(error.code, expected);
        assert!(error.code.retryable());
    }
    close.await.unwrap();
}

#[tokio::test]
async fn udp_ack_hint_targets_only_an_inner_forwarded_session() {
    tokio::time::timeout(Duration::from_secs(10), async {
        for count in 0..=2 {
            let mut exit = fixture(Mode::Current).await;
            let mut middle = fixture(Mode::Relay(exit.server.port)).await;
            let first = fixture(Mode::Relay(middle.server.port)).await;
            if count > 0 {
                exit.server.host = "udp-exit.invalid".into();
            }
            if count == 2 {
                middle.server.host = "udp-middle.invalid".into();
            }
            for hop in [&first, &middle].into_iter().skip(2 - count) {
                exit.options.jumps.push(EmbeddedJump {
                    server: hop.server.clone(),
                    host_key_sha256: hop.options.host_key_sha256.clone(),
                });
            }
            let route = connect_route(&exit.server, exit.options.clone()).await.unwrap();
            assert_eq!(route.udp_ack_hop, (count == 2).then_some(1));
            route.disconnect().await;
        }
    })
    .await
    .unwrap();
}
