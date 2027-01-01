use super::*;

#[tokio::test]
async fn malformed_or_unnegotiated_delivery_acks_are_rejected_even_after_retirement() {
    for budget in [None, Some(65536)] {
        let (_client, server) = pair(Config {
            tcp_interactive_bytes: budget,
            ..Default::default()
        })
        .await;
        for data in [vec![], vec![0; 8], vec![1; 7], vec![1; 9]] {
            assert!(dispatch(
                wire::Frame {
                    kind: Kind::Delivered,
                    id: 999,
                    data
                },
                &server.inner
            )
            .is_err());
        }
        let data = [16384u32.to_be_bytes(), 1u32.to_be_bytes()].concat();
        let result = dispatch(
            wire::Frame {
                kind: Kind::Delivered,
                id: 999,
                data,
            },
            &server.inner,
        );
        assert_eq!(result.is_ok(), budget.is_some());
    }
}

#[tokio::test]
async fn heartbeat_measures_both_directions_without_creating_flows() {
    let (a, b) = tokio::io::duplex(8192);
    let (client, server) = tokio::join!(
        Endpoint::start(a, Role::Client, Config { heartbeat_initiator: true, ..Default::default() }),
        Endpoint::start(b, Role::Server, Config::default()),
    );
    let (client, server) = (client.unwrap(), server.unwrap());
    tokio::time::timeout(Duration::from_secs(3), async {
        while client.snapshot().diagnostics.heartbeat.acknowledged == 0 || server.snapshot().diagnostics.heartbeat.acknowledged == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    for endpoint in [&client, &server] {
        let snapshot = endpoint.snapshot();
        assert_eq!(snapshot.active, 0);
        assert_eq!(snapshot.bytes_tx, 0);
        assert_eq!(snapshot.protocol_errors, 0);
        assert!(snapshot.diagnostics.heartbeat.last_rtt_ms.is_some());
        assert!(snapshot.diagnostics.heartbeat.last_ack_age_ms.is_some());
        assert_eq!(snapshot.diagnostics.heartbeat.last_payload_age_ms, None);
        assert!(endpoint.publish_stats(true));
    }
    drop(client);
    tokio::time::timeout(Duration::from_secs(1), server.closed()).await.unwrap();
}

#[tokio::test]
async fn first_flow_interrupts_idle_heartbeat_even_if_it_closes_in_one_tick() {
    let (client, server) = pair(Config { heartbeat_initiator: true, ..Default::default() }).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while client.snapshot().diagnostics.heartbeat.acknowledged == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    // Allow the first post-ack sample to arm the longer wait.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let (flow, mut peer) = udp_flow(&client, &server).await;
    flow.sender().send(datagram(443, 100)).await.unwrap();
    assert!(peer.recv().await.unwrap().is_some());
    drop((flow, peer));
    tokio::time::timeout(Duration::from_secs(3), async {
        while client.snapshot().diagnostics.heartbeat.last_payload_age_ms.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    assert_eq!(client.snapshot().diagnostics.heartbeat.interval_ms, 5000);
    drop(client);
    tokio::time::timeout(Duration::from_secs(2), server.closed()).await.unwrap();
}

#[tokio::test]
async fn missing_heartbeat_ack_closes_a_live_but_unresponsive_transport() {
    let (a, mut b) = tokio::io::duplex(8192);
    let peer = tokio::spawn(async move {
        wire::handshake(&mut b, true, wire::Limits { flows: 1024,
            tcp: FlowWindow { bytes: 65536, slots: 64 }, udp: None }).await.unwrap();
        let ping = wire::read(&mut b).await.unwrap();
        assert_eq!(ping.kind, Kind::Ping);
        // The byte transport stays open; no matching Pong is ever sent.
        std::future::pending::<()>().await;
    });
    let client = Endpoint::start(a, Role::Client, Config { heartbeat_initiator: true, ..Default::default() }).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while client.snapshot().diagnostics.heartbeat.probes == 0 { tokio::task::yield_now().await; }
    }).await.unwrap();
    // Advance only the probe's monotonic start; no minute-long test sleep.
    client.inner.heartbeat.lock().unwrap().expire_for_test();
    tokio::time::timeout(Duration::from_secs(2), client.closed()).await.unwrap();
    assert!(client.error().unwrap().contains("heartbeat timed out"));
    assert_eq!(client.snapshot().diagnostics.heartbeat.timeouts, 1);
    peer.abort();
}

#[tokio::test]
async fn malformed_heartbeat_is_rejected_before_touching_flow_state() {
    let (client, server) = pair(Config::default()).await;
    for size in [0, 7, 9, 512] {
        assert!(dispatch(wire::Frame { kind: Kind::Ping, id: 0, data: vec![0; size] }, &server.inner).is_err());
    }
    assert!(dispatch(wire::Frame { kind: Kind::Pong, id: 1, data: vec![0; 8] }, &server.inner).is_err());
    dispatch(wire::Frame { kind: Kind::Pong, id: 0, data: vec![0; 8] }, &client.inner).unwrap();
    let stats = client.snapshot();
    assert_eq!(stats.active, 0);
    assert_eq!(stats.diagnostics.heartbeat.unexpected_pongs, 1);
    assert!(stats.diagnostics.heartbeat.last_rtt_ms.is_none());
}

#[tokio::test]
async fn aborted_open_does_not_wait_for_the_setup_timeout() {
    let (client, server) = pair(Config::default()).await;
    let opening = tokio::spawn(async move { client.open(FlowKind::Tcp, vec![]).await });
    drop(server.accept().await.unwrap());
    let result = tokio::time::timeout(Duration::from_secs(1), opening)
        .await
        .unwrap()
        .unwrap();
    assert!(result.is_err());
}

#[tokio::test]
async fn server_banner_waits_for_acceptance_even_with_a_busy_control_queue() {
    let (client, server) = pair(Config {
        max_flows: 4,
        ..Default::default()
    })
    .await;
    let opening = {
        let client = client.clone();
        tokio::spawn(async move { client.open(FlowKind::Tcp, vec![]).await })
    };
    let incoming = server.accept().await.unwrap().flow;
    for _ in 0..128 {
        assert!(server.publish_stats(false));
    }
    incoming.accept().unwrap();
    incoming
        .sender()
        .send(b"server banner".to_vec())
        .await
        .unwrap();
    let mut flow = tokio::time::timeout(Duration::from_secs(2), opening)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(&*flow.recv().await.unwrap().unwrap(), b"server banner");
    assert_eq!(client.snapshot().protocol_errors, 0);
}

#[tokio::test]
async fn slot_credit_is_returned_only_after_application_consumption() {
    let (client, server) = pair(Config {
        max_flows: 4,
        receive_slots: 4,
        ..Default::default()
    })
    .await;
    let opening = {
        let client = client.clone();
        tokio::spawn(async move { client.open(FlowKind::Tcp, vec![]).await.unwrap() })
    };
    let mut incoming = server.accept().await.unwrap().flow;
    incoming.accept().unwrap();
    let flow = opening.await.unwrap();
    let sender = flow.sender();
    for _ in 0..4 {
        sender.send(vec![1]).await.unwrap();
    }
    let pending = tokio::spawn(async move { sender.send(vec![2]).await });
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(!pending.is_finished());
    let packet = incoming.recv().await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(!pending.is_finished());
    drop(packet);
    tokio::time::timeout(Duration::from_secs(1), pending)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(server.snapshot().receive_queue_peak <= 4);
}

#[tokio::test]
async fn udp_overload_is_counted_and_does_not_retain_unbounded_packets() {
    let (client, server) = pair(Config {
        max_flows: 4,
        receive_slots: 4,
        ..Default::default()
    })
    .await;
    let opening = {
        let client = client.clone();
        tokio::spawn(async move { client.open(FlowKind::Udp, vec![]).await.unwrap() })
    };
    let mut incoming = server.accept().await.unwrap().flow;
    incoming.accept().unwrap();
    let flow = opening.await.unwrap();
    let sender = flow.sender();
    for _ in 0..4 {
        assert!(sender.try_send_datagram(vec![1]).unwrap());
    }
    assert!(!sender.try_send_datagram(vec![1]).unwrap());
    assert_eq!(client.snapshot().udp_drops, 1);
    assert_eq!(client.snapshot().diagnostics.udp_flow_credit, 1);
    assert_eq!(client.snapshot().diagnostics.udp_credit_slots, 1);
    assert!(!sender.try_send_datagram(vec![1]).unwrap());
    assert_eq!(client.snapshot().diagnostics.udp_credit_stall_events, 1);
    tokio::time::sleep(Duration::from_millis(20)).await;
    drop(incoming.recv().await.unwrap().unwrap());
    // A one-way datagram must regain credit even without a reply.
    tokio::time::timeout(Duration::from_secs(1), async {
        while sender.state.window.counts.lock().unwrap().slots == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("UDP credit was never flushed");
    assert!(sender.try_send_datagram(vec![3]).unwrap());
    assert!(client.snapshot().diagnostics.udp_credit_return.samples > 0);
    let stalled = client.snapshot().diagnostics;
    assert_eq!(stalled.udp_credit_stall.samples, 1);
    let event = stalled.last_udp_credit_stall.unwrap();
    assert_eq!(event.flow, flow.id());
    assert!(event.elapsed_ms >= 20);
    assert_eq!(event.credit_slots, 1);
    let diagnostics = server.snapshot().diagnostics;
    assert_eq!(diagnostics.udp_receive_hold.samples, 1);
    assert_eq!(diagnostics.udp_credit_queue.samples, 1);
}

#[tokio::test]
async fn udp_window_is_separate_and_byte_credit_exhaustion_is_reported() {
    let config = Config {
        max_flows: 4,
        udp_window: Some(FlowWindow {
            bytes: 131072,
            slots: 64,
        }),
        ..Default::default()
    };
    let (client, server) = pair(config).await;
    assert_eq!(client.inner.peer_limits.window(FlowKind::Tcp).bytes, 65536);
    let opening = {
        let client = client.clone();
        tokio::spawn(async move { client.open(FlowKind::Udp, vec![]).await.unwrap() })
    };
    let mut receiver = server.accept().await.unwrap().flow;
    receiver.accept().unwrap();
    let flow = opening.await.unwrap();
    let sender = flow.sender();
    for _ in 0..4 {
        assert!(sender.try_send_datagram(vec![7; 32768]).unwrap());
    }
    assert!(!sender.try_send_datagram(vec![7]).unwrap());
    let report = client.snapshot().diagnostics;
    assert_eq!(report.udp_tx_attempts, 5);
    assert_eq!(report.udp_credit_bytes, 1);
    assert_eq!(report.udp_credit_slots, 0);
    let received = receiver.recv().await.unwrap().unwrap();
    assert_eq!(received.len(), 32768);
    assert!(server.snapshot().diagnostics.udp_received > 0);
    assert_eq!(server.snapshot().protocol_errors, 0);
}

#[tokio::test]
async fn larger_udp_windows_do_not_reduce_the_advertised_flow_limit() {
    let (client, server) = pair(Config {
        max_flows: 4,
        udp_window: Some(UDP_WINDOW),
        ..Default::default()
    })
    .await;
    // The budget fits the flow limit in the largest window, so idle UDP
    // associations cannot starve later flows before the limit is reached.
    let mut flows = Vec::new();
    for kind in [FlowKind::Udp; 4] {
        let (opened, accepted) = tokio::join!(client.open(kind, vec![]), async {
            let flow = server.accept().await.unwrap().flow;
            flow.accept().unwrap();
            flow
        });
        flows.push((opened.unwrap(), accepted));
    }
    for endpoint in [&client, &server] {
        assert_eq!(endpoint.snapshot().receive_budget, 4 * UDP_WINDOW.bytes);
        assert_eq!(endpoint.inner.receive_bytes.available_permits(), 0);
        assert_eq!(endpoint.snapshot().rejected, 0);
    }
    // Only the flow limit itself refuses the next flow.
    assert_eq!(
        client.open(FlowKind::Tcp, vec![]).await.err().unwrap(),
        "Connection capacity reached"
    );
    drop(flows.pop());
    assert_eq!(
        client.inner.receive_bytes.available_permits(),
        UDP_WINDOW.bytes
    );
    let (opened, _) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    assert!(opened.is_ok());
    // A TCP flow still reserves only its own, smaller window.
    assert_eq!(
        client.inner.receive_bytes.available_permits(),
        UDP_WINDOW.bytes - 65536
    );
}

#[tokio::test]
async fn larger_windows_lower_the_announced_flow_limit_to_keep_the_hard_cap() {
    // 2048 flows x 1 MiB would be 2 GiB. The endpoint announces as many flows
    // as fit the 1 GiB session cap, so its limit stays reachable.
    let (client, server) = pair(Config {
        max_flows: 2048,
        receive_window: TCP_RECEIVE_WINDOW,
        udp_window: Some(FlowWindow {
            bytes: 256 * 1024,
            slots: UDP_FLOW_SLOT_LIMIT,
        }),
        ..Default::default()
    })
    .await;
    for endpoint in [&client, &server] {
        let snapshot = endpoint.snapshot();
        assert_eq!(snapshot.limit, 1024);
        assert_eq!(snapshot.receive_budget, 1024 * 1024 * 1024);
        assert_eq!(
            endpoint.inner.receive_slots.available_permits(),
            1024 * UDP_FLOW_SLOT_LIMIT
        );
    }
    // The baseline window still admits every requested flow.
    let (client, _server) = pair(Config {
        max_flows: 2048,
        ..Default::default()
    })
    .await;
    assert_eq!(client.snapshot().limit, 2048);
    assert_eq!(client.snapshot().receive_budget, 128 * 1024 * 1024);
}

#[tokio::test]
async fn a_tcp_flow_earns_a_larger_peer_window_from_the_baseline() {
    let (client, server) = pair(Config {
        max_flows: 4,
        receive_window: TCP_RECEIVE_WINDOW,
        ..Default::default()
    })
    .await;
    assert_eq!(
        client.inner.peer_limits.window(FlowKind::Tcp).bytes,
        TCP_RECEIVE_WINDOW
    );
    let (flow, mut receiver) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    let flow = flow.unwrap();
    let limit = |flow: &Flow| {
        flow.state
            .window
            .counts
            .lock()
            .unwrap()
            .sending
            .as_ref()
            .map(|sending| sending.limit)
    };
    let sender = flow.sender();
    // The peer granted 256 KiB, yet the flow starts within the 64 KiB baseline.
    assert_eq!(limit(&flow), Some(BASE_TCP_WINDOW));
    for _ in 0..BASE_TCP_WINDOW / TCP_CHUNK {
        sender.send(vec![1; TCP_CHUNK]).await.unwrap();
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(100), sender.send(vec![1; TCP_CHUNK]))
            .await
            .is_err(),
        "sent beyond the baseline before earning it"
    );
    // A consumer that keeps up returns credit at once: the limit doubles per window.
    let consumer = tokio::spawn(async move {
        let mut received = 0;
        while received < 64 * TCP_CHUNK {
            received += receiver.recv().await.unwrap().unwrap().len();
        }
        receiver
    });
    for _ in BASE_TCP_WINDOW / TCP_CHUNK..64 {
        sender.send(vec![1; TCP_CHUNK]).await.unwrap();
    }
    let _receiver = consumer.await.unwrap();
    // Consuming data only queues the peer's Credit frames. Its task finishing
    // does not mean the client's dispatch task has applied those frames yet.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let returned = {
            let counts = flow.state.window.counts.lock().unwrap();
            counts.bytes == flow.state.window.max.0 && counts.slots == flow.state.window.max.1
        };
        if returned { break; }
        assert!(Instant::now() < deadline, "peer credit was not fully returned");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(limit(&flow), Some(TCP_RECEIVE_WINDOW));
    assert_eq!(client.snapshot().protocol_errors, 0);
    assert_eq!(server.snapshot().protocol_errors, 0);

    // Against a baseline peer nothing is elastic and nothing changes.
    let (client, server) = pair(Config::default()).await;
    let (flow, _accepted) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    assert_eq!(limit(&flow.unwrap()), None);
}

#[tokio::test]
async fn asymmetric_udp_windows_limit_each_direction_and_size_each_session_budget() {
    let client_config = Config {
        max_flows: 4,
        udp_window: Some(FlowWindow {
            bytes: 192 * 1024,
            ..UDP_WINDOW
        }),
        ..Default::default()
    };
    let server_config = Config {
        udp_window: Some(UDP_WINDOW),
        ..client_config.clone()
    };
    let (a, b) = tokio::io::duplex(4096);
    let (client, server) = tokio::join!(
        Endpoint::start(a, Role::Client, client_config),
        Endpoint::start(b, Role::Server, server_config)
    );
    let (client, server) = (client.unwrap(), server.unwrap());
    let (client_udp, server_udp) = tokio::join!(client.open(FlowKind::Udp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    let client_udp = client_udp.unwrap();
    for (flow, packets) in [(&client_udp, 4), (&server_udp, 6)] {
        let sender = flow.sender();
        for _ in 0..packets {
            assert!(sender.try_send_datagram(vec![7; 32768]).unwrap());
        }
        assert!(!sender.try_send_datagram(vec![7; 32768]).unwrap());
    }
    let (client_tcp, server_tcp) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    let _tcp = (client_tcp.unwrap(), server_tcp);
    // Each side sizes its own budget for its own largest receive window.
    assert_eq!(client.snapshot().receive_budget, 4 * 192 * 1024);
    assert_eq!(server.snapshot().receive_budget, 4 * UDP_WINDOW.bytes);
    assert_eq!(
        client.inner.receive_bytes.available_permits(),
        4 * 192 * 1024 - 192 * 1024 - 65536
    );
    let (another, _peer) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    assert!(another.is_ok());
    assert_eq!(client.snapshot().rejected, 0);
    assert_eq!(client.snapshot().protocol_errors, 0);
    assert_eq!(server.snapshot().protocol_errors, 0);
}

#[tokio::test]
async fn extended_udp_slot_windows_fit_the_flow_limit_in_the_packet_budget() {
    let (client, server) = pair(Config {
        max_flows: 2,
        udp_window: Some(FlowWindow {
            bytes: 64 * 1024,
            slots: UDP_FLOW_SLOT_LIMIT,
        }),
        ..Default::default()
    })
    .await;
    let mut flows = Vec::new();
    for _ in 0..2 {
        let (udp, receiver) = tokio::join!(client.open(FlowKind::Udp, vec![]), async {
            let flow = server.accept().await.unwrap().flow;
            flow.accept().unwrap();
            flow
        });
        flows.push((udp.unwrap(), receiver));
    }
    assert_eq!(client.inner.receive_slots.available_permits(), 0);
    assert_eq!(client.snapshot().diagnostics.receive_slot_rejections, 0);
    assert_eq!(
        client.open(FlowKind::Udp, vec![]).await.err().unwrap(),
        "Connection capacity reached"
    );
    flows.pop();
    assert_eq!(
        client.inner.receive_slots.available_permits(),
        UDP_FLOW_SLOT_LIMIT
    );
    let (tcp, peer) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    let tcp = tcp.unwrap();
    assert_eq!(
        client.inner.receive_slots.available_permits(),
        UDP_FLOW_SLOT_LIMIT - 64
    );
    drop((flows, tcp, peer));
    assert_eq!(
        client.inner.receive_slots.available_permits(),
        2 * UDP_FLOW_SLOT_LIMIT
    );
}

#[tokio::test]
async fn tagged_probe_and_cancelled_setup_do_not_increment_tcp_errors() {
    let (client, server) = pair(Config {
        udp_window: Some(UDP_WINDOW),
        ..Default::default()
    })
    .await;
    let probe = {
        let client = client.clone();
        tokio::spawn(async move { client.probe_tcp(vec![1]).await })
    };
    let incoming = server.accept().await.unwrap().flow;
    incoming.record_tcp(TcpStage::Connect, Duration::ZERO, Err("unreachable"));
    incoming.reject("unreachable");
    assert!(probe.await.unwrap().is_err());
    for endpoint in [&client, &server] {
        let report = endpoint.snapshot().diagnostics;
        assert_eq!(report.tcp_errors, 0);
        assert_eq!(report.tcp_probes, 1);
        assert_eq!(report.tcp_probe_errors, 1);
        assert!(report.last_tcp.is_none());
    }
    let opening = {
        let client = client.clone();
        tokio::spawn(async move { client.open(FlowKind::Tcp, vec![1]).await })
    };
    drop(server.accept().await.unwrap().flow);
    assert!(opening.await.unwrap().is_err());
    let report = client.snapshot().diagnostics;
    assert_eq!(report.tcp_cancelled, 1);
    assert_eq!(report.tcp_errors, 0);
}

#[tokio::test]
async fn session_statistics_do_not_need_an_application_flow() {
    let (client, server) = pair(Config::default()).await;
    assert!(server.publish_stats(false));
    let deadline = Instant::now() + Duration::from_secs(3);
    while client.snapshot().peer.is_none() {
        assert!(Instant::now() < deadline, "peer statistics were not received");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let peer = client.snapshot().peer.unwrap();
    assert_eq!(peer.active, 0);
    assert_eq!(peer.limit, 1024);
    assert_eq!(peer.receive_budget, 64 * 1024 * 1024);
    assert!(peer.diagnostics.is_none());
    assert!(peer.sample_age_ms.is_some());
    // The local receipt clock determines freshness, even without remote metrics.
    client.inner.peer_stats.lock().unwrap().as_mut().unwrap().received_at =
        Some(Instant::now() - Duration::from_secs(20));
    assert!(client.snapshot().peer.unwrap().sample_age_ms.unwrap() >= 20_000);
    assert!(Frame {
        kind: Kind::Data,
        id: 0,
        data: vec![1]
    }
    .encode(&mut Vec::new())
    .is_err());
}

#[tokio::test]
async fn diagnostic_report_preserves_remote_error_and_drop_causes() {
    let (client, server) = pair(Config::default()).await;
    let opening = {
        let client = client.clone();
        tokio::spawn(async move { client.open(FlowKind::Tcp, vec![1]).await })
    };
    let incoming = server.accept().await.unwrap().flow;
    let id = incoming.id();
    incoming.record_tcp(
        TcpStage::Connect,
        Duration::from_millis(240),
        Err("refused"),
    );
    incoming
        .sender()
        .note_udp_failure(UdpFailure::Dns, "DNS timeout");
    incoming.reject("refused");
    assert_eq!(opening.await.unwrap().err().unwrap(), "refused");
    assert!(server.publish_stats(true));
    let peer = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(peer) = client.snapshot().peer {
                break peer;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(peer.udp_drops, 1);
    assert_eq!(peer.last_udp_error, "DNS timeout");
    let report = peer.diagnostics.unwrap();
    assert_eq!(report.udp_dns, 1);
    assert_eq!(report.tcp_errors, 1);
    let event = report.last_tcp.unwrap();
    assert_eq!(event.flow, id);
    assert_eq!(event.elapsed_ms, 240);
    assert_eq!(event.outcome, "refused");
    assert_eq!(client.snapshot().diagnostics.last_tcp.unwrap().flow, id);
}

async fn pair(config: Config) -> (Endpoint, Endpoint) {
    let (a, b) = tokio::io::duplex(4096);
    let (client, server) = tokio::join!(
        Endpoint::start(a, Role::Client, config.clone()),
        Endpoint::start(b, Role::Server, config)
    );
    (client.unwrap(), server.unwrap())
}
fn echo_server(endpoint: Endpoint) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                incoming=endpoint.accept()=>{
                    let Some(incoming)=incoming else {break};
                    tasks.spawn(async move {
                        let mut flow=incoming.flow;flow.accept().unwrap();
                        if incoming.target==b"slow" {
                            let mut closed=flow.state.closed.subscribe();
                            if !*closed.borrow(){let _=closed.changed().await;}
                            return;
                        }
                        let sender=flow.sender();
                        while let Ok(Some(packet))=flow.recv().await {sender.send(packet.to_vec()).await.unwrap();}
                        sender.eof().await.unwrap();flow.finish().await.unwrap();
                    });
                }
                Some(result)=tasks.join_next(),if !tasks.is_empty()=>{result.unwrap();}
            }
        }
    })
}

/// A SOCKS5 UDP datagram to 192.0.2.1 as carried in a flow.
fn datagram(port: u16, payload: usize) -> Vec<u8> {
    let mut data = vec![0, 0, 0, 1, 192, 0, 2, 1];
    data.extend_from_slice(&port.to_be_bytes());
    data.resize(10 + payload, 7);
    data
}

async fn udp_flow(client: &Endpoint, server: &Endpoint) -> (Flow, Flow) {
    let (flow, accepted) = tokio::join!(client.open(FlowKind::Udp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    (flow.unwrap(), accepted)
}

#[tokio::test]
async fn only_a_voice_like_run_on_one_flow_caps_tcp_and_dns_never_does() {
    let (client, server) = pair(Config {
        max_flows: 16,
        udp_window: Some(UDP_WINDOW),
        tcp_interactive_bytes: Some(96 * 1024),
        ..Default::default()
    })
    .await;
    let interactive = |endpoint: &Endpoint| endpoint.snapshot().diagnostics.tcp_flight.interactive;
    // Six lookups behind a TUN adapter: a query and an answer on each of six flows.
    let mut lookups = Vec::new();
    for _ in 0..6 {
        let (flow, mut accepted) = udp_flow(&client, &server).await;
        assert!(flow.sender().try_send_datagram(datagram(53, 40)).unwrap());
        let query = accepted.recv().await.unwrap().unwrap();
        assert!(accepted.sender().try_send_datagram(query.to_vec()).unwrap());
        lookups.push((flow, accepted));
    }
    // A resolver that shares one flow: twenty DNS datagrams in a burst.
    let (resolver, mut resolver_peer) = udp_flow(&client, &server).await;
    for _ in 0..20 {
        assert!(resolver.sender().try_send_datagram(datagram(53, 40)).unwrap());
        resolver_peer.recv().await.unwrap().unwrap();
    }
    // Large datagrams of a bulk UDP transfer do not count either.
    let (bulk, mut bulk_peer) = udp_flow(&client, &server).await;
    for _ in 0..20 {
        assert!(bulk.sender().try_send_datagram(datagram(443, 1200)).unwrap());
        bulk_peer.recv().await.unwrap().unwrap();
    }
    assert!(!interactive(&client) && !interactive(&server));
    // Short datagrams one way only, like a download's ACKs, are not a call.
    let (one_way, mut one_way_peer) = udp_flow(&client, &server).await;
    for _ in 0..20 {
        assert!(one_way.sender().try_send_datagram(datagram(443, 60)).unwrap());
        one_way_peer.recv().await.unwrap().unwrap();
    }
    assert!(!interactive(&client) && !interactive(&server));
    // A call: voice both ways, twelve short datagrams on one flow at each end.
    let (mut voice, mut voice_peer) = udp_flow(&client, &server).await;
    for index in 0..6 {
        assert_eq!(interactive(&client), false, "after {index} exchanges");
        assert!(voice.sender().try_send_datagram(datagram(50_000, 160)).unwrap());
        let sent = voice_peer.recv().await.unwrap().unwrap();
        assert!(voice_peer.sender().try_send_datagram(sent.to_vec()).unwrap());
        voice.recv().await.unwrap().unwrap();
    }
    assert!(interactive(&client) && interactive(&server));
    assert_eq!(
        server.snapshot().diagnostics.tcp_flight.effective_bytes,
        96 * 1024
    );
}

#[tokio::test]
async fn slow_receiver_does_not_block_an_independent_flow() {
    tokio::time::timeout(Duration::from_secs(5), async {
        for tcp_interactive_bytes in [None, Some(65536)] {
            let config = Config {
                max_flows: 8,
                outbound_bytes: 65536,
                tcp_interactive_bytes,
                ..Default::default()
            };
            let (client, server) = pair(config).await;
            client.inner.tcp_flight.activate(Instant::now());
            server.inner.tcp_flight.activate(Instant::now());
            let serving = echo_server(server.clone());
            let slow = client.open(FlowKind::Tcp, b"slow".to_vec()).await.unwrap();
            let sender = slow.sender();
            let flooding = tokio::spawn(async move {
                for _ in 0..100 {
                    sender.send(vec![7; TCP_CHUNK]).await?;
                }
                Ok::<_, String>(())
            });
            for _ in 0..100 {
                if server.snapshot().receive_queue_bytes == 65536 {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert!(!flooding.is_finished());
            let mut fast = client.open(FlowKind::Tcp, b"fast".to_vec()).await.unwrap();
            fast.sender().send(b"independent".to_vec()).await.unwrap();
            fast.sender().eof().await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(&*fast.recv().await.unwrap().unwrap(), b"independent");
            assert!(fast.recv().await.unwrap().is_none());
            fast.finish().await.unwrap();
            drop(slow);
            assert!(flooding.await.unwrap().is_err());
            assert!(server.snapshot().receive_queue_peak <= server.snapshot().receive_budget);
            client.shutdown();
            serving.await.unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn thousand_simultaneous_flows_have_isolated_data_bounded_memory_and_reusable_capacity() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let (client, server) = pair(Config::default()).await;
        let serving = echo_server(server.clone());
        let barrier = Arc::new(tokio::sync::Barrier::new(1025));
        let (start, gate) = watch::channel(false);
        let mut tasks = tokio::task::JoinSet::new();
        for index in 0u32..1024 {
            let endpoint = client.clone();
            let barrier = barrier.clone();
            let mut gate = gate.clone();
            tasks.spawn(async move {
                let mut flow = endpoint
                    .open(FlowKind::Tcp, index.to_be_bytes().to_vec())
                    .await
                    .unwrap();
                let id = flow.id();
                barrier.wait().await;
                while !*gate.borrow() {
                    gate.changed().await.unwrap();
                }
                let data = [index.to_be_bytes().as_slice(), b"payload"].concat();
                flow.sender().send(data.clone()).await.unwrap();
                flow.sender().eof().await.unwrap();
                assert_eq!(&*flow.recv().await.unwrap().unwrap(), data.as_slice());
                assert!(flow.recv().await.unwrap().is_none());
                flow.finish().await.unwrap();
                id
            });
        }
        barrier.wait().await;
        assert_eq!(client.snapshot().active, 1024);
        assert_eq!(server.snapshot().active, 1024);
        assert!(client
            .open(FlowKind::Tcp, b"over limit".to_vec())
            .await
            .is_err());
        start.send(true).unwrap();
        let mut ids = std::collections::HashSet::new();
        while let Some(result) = tasks.join_next().await {
            assert!(ids.insert(result.unwrap()));
        }
        assert_eq!(client.snapshot().active, 0);
        assert_eq!(client.snapshot().peak, 1024);
        let mut extra = client
            .open(FlowKind::Tcp, b"reused capacity".to_vec())
            .await
            .unwrap();
        assert!(!ids.contains(&extra.id()));
        extra.sender().eof().await.unwrap();
        assert!(extra.recv().await.unwrap().is_none());
        extra.finish().await.unwrap();
        for endpoint in [&client, &server] {
            let stats = endpoint.snapshot();
            assert!(stats.receive_queue_peak <= stats.receive_budget);
            assert!(stats.send_queue_peak <= stats.send_budget);
            assert_eq!(stats.protocol_errors, 0);
            assert!(stats.write_batches < stats.frames_tx);
        }
        client.shutdown();
        serving.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn tiny_transport_buffers_and_graceful_close_preserve_all_bytes() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let (a, b) = tokio::io::duplex(3);
        let (client, server) = tokio::join!(
            Endpoint::start(a, Role::Client, Config::default()),
            Endpoint::start(b, Role::Server, Config::default())
        );
        let (client, server) = (client.unwrap(), server.unwrap());
        let serving = echo_server(server.clone());
        let mut flow = client
            .open(FlowKind::Tcp, b"fragmented".to_vec())
            .await
            .unwrap();
        let data = vec![91; TCP_CHUNK];
        flow.sender().send(data.clone()).await.unwrap();
        flow.sender().eof().await.unwrap();
        assert_eq!(&*flow.recv().await.unwrap().unwrap(), data.as_slice());
        assert!(flow.recv().await.unwrap().is_none());
        flow.finish().await.unwrap();
        client.shutdown();
        serving.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn excessive_peer_data_is_rejected_before_exceeding_receive_budget() {
    use tokio::io::AsyncWriteExt;
    let (mut attacker, server_io) = tokio::io::duplex(131072);
    let server = tokio::spawn(Endpoint::start(server_io, Role::Server, Config::default()));
    wire::handshake(
        &mut attacker,
        false,
        wire::Limits {
            flows: 1024,
            tcp: FlowWindow {
                bytes: 65536,
                slots: 32,
            },
            udp: None,
        },
    )
    .await
    .unwrap();
    let server = server.await.unwrap().unwrap();
    let mut bytes = Vec::new();
    Frame {
        kind: Kind::OpenTcp,
        id: 1,
        data: b"target".to_vec(),
    }
    .encode(&mut bytes)
    .unwrap();
    attacker.write_all(&bytes).await.unwrap();
    let flow = server.accept().await.unwrap().flow;
    flow.accept().unwrap();
    assert_eq!(
        wire::read(&mut attacker).await.unwrap().kind,
        Kind::Accepted
    );
    bytes.clear();
    for _ in 0..5 {
        Frame {
            kind: Kind::Data,
            id: 1,
            data: vec![1; TCP_CHUNK],
        }
        .encode(&mut bytes)
        .unwrap();
    }
    attacker.write_all(&bytes).await.unwrap();
    for _ in 0..100 {
        if server.error().is_some() {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(server.error().unwrap().contains("credit"));
    assert_eq!(server.snapshot().protocol_errors, 1);
    assert_eq!(server.snapshot().receive_queue_peak, 65536);
    drop(flow);
}

#[tokio::test]
async fn late_close_subscriber_observes_cancel_without_another_event() {
    let (client, server) = pair(Config::default()).await;
    let opening = {
        let client = client.clone();
        tokio::spawn(async move { client.open(FlowKind::Tcp, vec![]).await.unwrap() })
    };
    let incoming = server.accept().await.unwrap().flow;
    incoming.accept().unwrap();
    let flow = opening.await.unwrap();
    let sender = incoming.sender();
    drop(incoming);
    assert!(sender.is_closed());
    tokio::time::timeout(Duration::from_secs(1), sender.closed())
        .await
        .unwrap();
    drop(flow);
    client.shutdown();
    tokio::time::timeout(Duration::from_secs(1), client.closed())
        .await
        .unwrap();
}

#[tokio::test]
async fn truncated_v3_frames_and_retired_protocols_are_rejected() {
    use tokio::io::AsyncWriteExt;
    for bytes in [
        vec![0],
        vec![0, 6, 5],
        vec![0, 6, 5, 0, 0, 0, 1],
        vec![0, 4, 5, 0, 0, 0, 1],
    ] {
        assert_eq!(
            wire::read(&mut bytes.as_slice()).await.unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
    for magic in [b"STUDP001", b"STUDP002"] {
        let (mut peer, mut client) = tokio::io::duplex(64);
        peer.write_all(magic).await.unwrap();
        assert!(wire::handshake(
            &mut client,
            false,
            wire::Limits {
                flows: 64,
                tcp: FlowWindow {
                    bytes: 65536,
                    slots: 32
                },
                udp: None,
            }
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("STMUX003"));
    }
}

#[tokio::test]
async fn abort_reclaims_blocked_relays_and_admission_in_both_directions() {
    use tokio::io::AsyncReadExt;
    for abort in [true, false] {
        let (client, server) = pair(Config {
            max_flows: 4,
            ..Default::default()
        })
        .await;
        for _ in 0..500 {
            let opening = {
                let client = client.clone();
                tokio::spawn(async move { client.open(FlowKind::Tcp, vec![]).await.unwrap() })
            };
            let mut incoming = server.accept().await.unwrap().flow;
            incoming.accept().unwrap();
            let flow = opening.await.unwrap();
            let (mut destination, mut blocked) = tokio::io::duplex(1);
            let mut task =
                tokio::spawn(
                    async move { relay(&mut incoming, &mut destination, |_, _| {}).await },
                );
            flow.sender().send(vec![7; TCP_CHUNK]).await.unwrap();
            // One byte has reached the non-reading destination: write_all is blocked.
            let mut byte = [0];
            blocked.read_exact(&mut byte).await.unwrap();
            assert_eq!(byte, [7]);
            if abort {
                drop(flow)
            } else {
                drop(blocked);
                drop(flow)
            }
            tokio::time::timeout(Duration::from_secs(1), &mut task)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err();
            for _ in 0..100 {
                if server.snapshot().active == 0 {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert_eq!(server.snapshot().active, 0);
            assert_eq!(server.snapshot().receive_queue_bytes, 0);
        }
        // Transport shutdown must also interrupt local socket reads/writes.
        let opening = {
            let client = client.clone();
            tokio::spawn(async move { client.open(FlowKind::Tcp, vec![]).await.unwrap() })
        };
        let mut incoming = server.accept().await.unwrap().flow;
        incoming.accept().unwrap();
        let flow = opening.await.unwrap();
        let (mut destination, _blocked) = tokio::io::duplex(1);
        let task =
            tokio::spawn(async move { relay(&mut incoming, &mut destination, |_, _| {}).await });
        flow.sender().send(vec![7; TCP_CHUNK]).await.unwrap();
        server.shutdown();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        drop(flow);
        client.shutdown();
    }
}

#[tokio::test]
async fn cancelled_relays_close_real_tcp_sockets_in_both_roles() {
    use tokio::{
        io::AsyncReadExt,
        net::{TcpListener, TcpStream},
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        for reverse in [false, true] {
            let (client, server) = pair(Config::default()).await;
            let (opening_side, accepting_side) = if reverse {
                (&server, &client)
            } else {
                (&client, &server)
            };
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            for cycle in 0..100 {
                let opening = {
                    let endpoint = opening_side.clone();
                    tokio::spawn(async move { endpoint.open(FlowKind::Tcp, vec![]).await.unwrap() })
                };
                let mut incoming = accepting_side.accept().await.unwrap().flow;
                incoming.accept().unwrap();
                let flow = opening.await.unwrap();
                let mut destination = TcpStream::connect(listener.local_addr().unwrap())
                    .await
                    .unwrap();
                let (mut receiver, _) = listener.accept().await.unwrap();
                let task =
                    tokio::spawn(
                        async move { relay(&mut incoming, &mut destination, |_, _| {}).await },
                    );
                flow.sender().send(vec![42]).await.unwrap();
                let mut byte = [0];
                receiver.read_exact(&mut byte).await.unwrap();
                assert_eq!(byte, [42]);
                // Both local TCP read and flow receive are now idle. The last cycle
                // also covers transport shutdown rather than an individual Abort.
                if cycle == 99 {
                    accepting_side.shutdown();
                }
                drop(flow);
                tokio::time::timeout(Duration::from_secs(1), task)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap_err();
                assert_eq!(receiver.read(&mut byte).await.unwrap(), 0);
                assert_eq!(accepting_side.snapshot().active, 0);
                assert_eq!(accepting_side.snapshot().receive_queue_bytes, 0);
            }
            client.shutdown();
            server.shutdown();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_probe_errors_do_not_mask_real_drops_or_replace_the_last_error() {
    let (client, server) = pair(Config { receive_slots: 4, ..Default::default() }).await;
    for probe in [false, true] {
        let c = client.clone();
        let opening = tokio::spawn(async move {
            if probe { c.probe_udp().await } else { c.open(FlowKind::Udp, vec![]).await }
        });
        let incoming = server.accept().await.unwrap().flow;
        incoming.accept().unwrap();
        let flow = opening.await.unwrap().unwrap();
        incoming.sender().note_udp_failure(UdpFailure::Send, if probe { "probe" } else { "traffic" });
        for _ in 0..4 {
            assert!(flow.sender().try_send_datagram(vec![1]).unwrap());
        }
        assert!(!flow.sender().try_send_datagram(vec![1]).unwrap());
        assert_eq!(server.snapshot().udp_drops, 1);
        assert_eq!(server.snapshot().diagnostics.udp_send, 1);
        assert_eq!(client.snapshot().udp_drops, 1);
        assert_eq!(client.snapshot().diagnostics.udp_flow_credit, 1);
        assert_eq!(client.snapshot().diagnostics.udp_credit_slots, 1);
        assert_eq!(client.snapshot().diagnostics.udp_tx_attempts, 5);
        assert_eq!(server.snapshot().diagnostics.udp_probe_errors, Some(u64::from(probe)));
        assert_eq!(client.snapshot().diagnostics.udp_probe_errors, Some(u64::from(probe)));
        assert_eq!(&*server.inner.udp_error.lock().unwrap(), "traffic");
    }
}

#[test]
fn legacy_diagnostics_do_not_claim_zero_probe_errors() {
    let report: Diagnostics = serde_json::from_str("{}").unwrap();
    assert!(report.udp_probe_errors.is_none());
    assert!(serde_json::to_value(report).unwrap().get("udp_probe_errors").is_none());
}

#[tokio::test]
async fn udp_write_hints_ignore_control_and_tcp() {
    let (client, server) = pair(Config::default()).await;
    assert!(client.inner.udp_writes.get().is_none());
    let mut hints = client.subscribe_udp_writes();
    for kind in [FlowKind::Tcp, FlowKind::Udp] {
        let (flow, mut peer) = tokio::join!(client.open(kind, vec![]), async {
            let flow = server.accept().await.unwrap().flow;
            flow.accept().unwrap();
            flow
        });
        let flow = flow.unwrap();
        assert!(!hints.has_changed().unwrap());
        if kind == FlowKind::Tcp {
            flow.sender().send(vec![1]).await.unwrap();
        } else {
            assert!(flow.sender().try_send_datagram(vec![1]).unwrap());
        }
        drop(peer.recv().await.unwrap().unwrap());
        assert_eq!(hints.has_changed().unwrap(), kind == FlowKind::Udp);
    }
    assert!(server.inner.udp_writes.get().is_none());
}

#[tokio::test]
async fn idle_server_batches_udp_credit_with_a_prompt_reply() {
    let (client, server) = pair(Config::default()).await;
    let (flow, mut peer) = tokio::join!(client.open(FlowKind::Udp, vec![]), async {
        let flow = server.accept().await.unwrap().flow;
        flow.accept().unwrap();
        flow
    });
    let mut flow = flow.unwrap();
    let before = server.snapshot();
    assert!(flow.sender().try_send_datagram(vec![1]).unwrap());
    drop(peer.recv().await.unwrap().unwrap());
    // Give the writer a turn with only the credit queued.
    tokio::task::yield_now().await;
    assert!(peer.sender().try_send_datagram(vec![2]).unwrap());
    assert_eq!(&*flow.recv().await.unwrap().unwrap(), &[2]);
    let after = server.snapshot();
    assert_eq!(after.frames_tx - before.frames_tx, 2);
    assert_eq!(after.write_batches - before.write_batches, 1);
    assert_eq!(client.snapshot().diagnostics.udp_credit_return.samples, 1);
}

#[tokio::test]
async fn credit_scratch_survives_interleaved_payloads_and_never_escapes_into_data() {
    let mut encoded = Vec::new();
    for (kind, byte) in [(Kind::Credit, 1), (Kind::Data, 2), (Kind::Delivered, 3)] {
        Frame { kind, id: 1, data: vec![byte; 8] }.encode(&mut encoded).unwrap();
    }
    let mut reader = encoded.as_slice();
    let mut scratch = vec![0; 8];
    let ptr = scratch.as_ptr();
    let first = wire::read_reusing(&mut reader, &mut scratch).await.unwrap();
    assert_eq!(first.data.as_ptr(), ptr);
    assert_eq!(first.data, [1; 8]);
    scratch = first.data;
    let payload = wire::read_reusing(&mut reader, &mut scratch).await.unwrap();
    assert_ne!(payload.data.as_ptr(), ptr);
    let last = wire::read_reusing(&mut reader, &mut scratch).await.unwrap();
    assert_eq!(last.data.as_ptr(), ptr);
    assert_eq!(last.data, [3; 8]);
    assert_eq!(payload.data, [2; 8]);
}

#[tokio::test]
async fn constrained_upload_resumes_full_reads_after_udp_expires() {
    use tokio::io::AsyncWriteExt;
    tokio::time::timeout(Duration::from_secs(5), async {
        let (client, server) = pair(Config {
            tcp_interactive_bytes: Some(96 * 1024),
            ..Config::default()
        }).await;
        let (flow, mut peer) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
            let flow = server.accept().await.unwrap().flow;
            flow.accept().unwrap();
            flow
        });
        let mut flow = flow.unwrap();
        let now = Instant::now();
        client.inner.tcp_flight.activate(now);
        let (mut app, mut socket) = tokio::io::duplex(TCP_CHUNK);
        let task = tokio::spawn(async move {
            relay(&mut flow, &mut socket, |_, _| {}).await
        });
        app.write_all(&vec![1; TCP_CHUNK]).await.unwrap();
        for _ in 0..2 {
            assert_eq!(&*peer.recv().await.unwrap().unwrap(), &vec![1; TCP_CHUNK / 2]);
        }
        client.inner.tcp_flight.tick(now + Duration::from_secs(60));
        // Complete any read that was already pending at the previous size.
        app.write_all(&[2]).await.unwrap();
        assert_eq!(&*peer.recv().await.unwrap().unwrap(), &[2]);
        app.write_all(&vec![3; TCP_CHUNK]).await.unwrap();
        assert_eq!(&*peer.recv().await.unwrap().unwrap(), &vec![3; TCP_CHUNK]);
        app.shutdown().await.unwrap();
        assert!(peer.recv().await.unwrap().is_none());
        peer.sender().eof().await.unwrap();
        task.await.unwrap().unwrap();
    }).await.unwrap();
}

#[test]
fn tight_window_writes_keep_the_tcp_header_with_the_payload() {
    let upload = TCP_CHUNK / 2 + wire::HEADER;
    let download = TCP_CHUNK + wire::HEADER;
    assert!(tcp_write_slice(false, upload) >= upload);
    assert!(tcp_write_slice(true, download) >= download);
    // A client read already in progress when the call started can be larger.
    assert_eq!(tcp_write_slice(false, download), WRITE_SLICE);
}

#[tokio::test]
async fn only_small_non_dns_datagrams_on_a_marked_endpoint_start_app_samples() {
    let (client, server) = pair(Config::default()).await;
    for (marked, port, size, sampled) in [
        (false, 7777, 96, false),
        (true, 53, 96, false),
        (true, 7777, 1200, false),
        (true, 7777, 96, true),
    ] {
        if marked {
            client.monitor_app_udp(Arc::default(), true);
        }
        let (flow, mut peer) = udp_flow(&client, &server).await;
        let data = datagram(port, size);
        assert!(flow.sender().try_send_datagram(data.clone()).unwrap());
        let held = peer.recv().await.unwrap().unwrap();
        assert_eq!(&*held, &data);
        // Keep the credit at the peer until the sample has been inspected.
        let mut counts = flow.state.window.counts.lock().unwrap();
        assert_eq!(counts.app_sample.credit(1).is_some(), sampled);
    }
}
