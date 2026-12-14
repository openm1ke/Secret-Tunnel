use super::*;
use hickory_resolver::proto::{
    op::{Message, MessageType, OpCode, ResponseCode},
    rr::{
        rdata::{A, AAAA, CNAME, SOA},
        Name, RData, Record, RecordType,
    },
};
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
    task::JoinHandle,
};

struct Fixture {
    endpoint: SocketAddr,
    queries: Arc<AtomicUsize>,
    tcp: Arc<AtomicUsize>,
    failure: Arc<AtomicUsize>,
    jobs: Vec<JoinHandle<()>>,
    gate: Arc<Semaphore>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for job in &self.jobs {
            job.abort();
        }
    }
}
fn answer(query: &[u8], tcp: bool, failure: usize) -> Vec<u8> {
    let input = Message::from_vec(query).unwrap();
    let q = input.queries[0].clone();
    let name = q.name().to_ascii();
    let mut reply = Message::new(input.metadata.id, MessageType::Response, OpCode::Query);
    reply.metadata.recursion_desired = true;
    reply.metadata.recursion_available = true;
    reply.metadata.authoritative = true;
    reply.add_query(q.clone());
    if name.starts_with("truncated.") && !tcp {
        reply.metadata.truncation = true;
        return reply.to_vec().unwrap();
    }
    if failure == 1 || name.starts_with("servfail.") {
        reply.metadata.response_code = ResponseCode::ServFail;
        return reply.to_vec().unwrap();
    }
    if name.starts_with("missing.")
        || name.starts_with("nodata.")
        || (name.contains(".v4only.") && q.query_type() == RecordType::AAAA)
    {
        if name.starts_with("missing.") {
            reply.metadata.response_code = ResponseCode::NXDomain;
        }
        reply.add_authority(Record::from_rdata(
            Name::from_ascii("fixture.test.").unwrap(),
            1,
            RData::SOA(SOA::new(
                Name::from_ascii("ns.fixture.test.").unwrap(),
                Name::from_ascii("hostmaster.fixture.test.").unwrap(),
                1,
                60,
                60,
                60,
                1,
            )),
        ));
        return reply.to_vec().unwrap();
    }
    let ttl = if name.starts_with("zero.") {
        0
    } else if name.starts_with("short.") || name.starts_with("alias.") {
        1
    } else {
        60
    };
    let mut owner = q.name().clone();
    if name.starts_with("alias.") {
        owner = Name::from_ascii("target.fixture.test.").unwrap();
        reply.add_answer(Record::from_rdata(
            q.name().clone(),
            1,
            RData::CNAME(CNAME(owner.clone())),
        ));
    }
    match q.query_type() {
        RecordType::A => {
            reply.add_answer(Record::from_rdata(
                owner,
                ttl,
                RData::A(A(if name.starts_with("blocked.") {
                    Ipv4Addr::UNSPECIFIED
                } else {
                    Ipv4Addr::LOCALHOST
                })),
            ));
        }
        RecordType::AAAA => {
            reply.add_answer(Record::from_rdata(
                owner,
                ttl,
                RData::AAAA(AAAA(if name.starts_with("blocked.") {
                    Ipv6Addr::UNSPECIFIED
                } else if name.starts_with("mapped-blocked.") {
                    Ipv4Addr::UNSPECIFIED.to_ipv6_mapped()
                } else {
                    Ipv6Addr::LOCALHOST
                })),
            ));
        }
        _ => {}
    }
    reply.to_vec().unwrap()
}
impl Fixture {
    async fn start(delay: Duration) -> Self {
        // Windows reserves TCP and UDP port ranges independently. A free UDP
        // port may be forbidden for TCP, or claimed before the second bind.
        let deadline = Instant::now() + Duration::from_secs(5);
        let (udp, endpoint, listener) = loop {
            let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let endpoint = udp.local_addr().unwrap();
            match TcpListener::bind(endpoint).await {
                Ok(listener) => break (Arc::new(udp), endpoint, listener),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                    ) && Instant::now() < deadline =>
                {
                    drop(udp);
                    tokio::task::yield_now().await;
                }
                Err(error) => panic!("Cannot reserve paired DNS UDP/TCP fixture: {error}"),
            }
        };
        let queries = Arc::new(AtomicUsize::new(0));
        let tcp = Arc::new(AtomicUsize::new(0));
        let failure = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Semaphore::new(1));
        let reply_gate = gate.clone();
        let count = queries.clone();
        let bad = failure.clone();
        let udp_job = tokio::spawn(async move {
            let mut workers = tokio::task::JoinSet::new();
            let mut buf = [0u8; 4096];
            loop {
                tokio::select! {
                    received=udp.recv_from(&mut buf)=>{
                        let (len,peer)=match received {
                            Ok(packet)=>packet,
                            // A reply to a client which already closed its UDP socket
                            // can surface as an ICMP reset on the next Windows receive.
                            #[cfg(windows)]
                            Err(error) if error.raw_os_error()==Some(10054)=>continue,
                            Err(error)=>panic!("DNS fixture UDP receive failed: {error}"),
                        };
                        count.fetch_add(1,Ordering::SeqCst);
                        let bytes=answer(&buf[..len],false,bad.load(Ordering::SeqCst));let udp=udp.clone();let gate=reply_gate.clone();
                        workers.spawn(async move{drop(gate.acquire_owned().await.unwrap());tokio::time::sleep(delay).await;let _=udp.send_to(&bytes,peer).await;});
                    }
                    Some(_)=workers.join_next(),if !workers.is_empty()=>{}
                }
            }
        });
        let count = tcp.clone();
        let bad = failure.clone();
        let tcp_job = tokio::spawn(async move {
            let mut workers = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted=listener.accept()=>{
                        let (mut socket,_)=accepted.unwrap();let bad=bad.clone();let count=count.clone();
                        workers.spawn(async move {while let Ok(len)=socket.read_u16().await {
                            let mut query=vec![0;len as usize];if socket.read_exact(&mut query).await.is_err(){break;}
                            count.fetch_add(1,Ordering::SeqCst);let reply=answer(&query,true,bad.load(Ordering::SeqCst));
                            tokio::time::sleep(delay).await;
                            if socket.write_u16(reply.len() as u16).await.is_err()||socket.write_all(&reply).await.is_err(){break;}
                        }});
                    }
                    Some(_)=workers.join_next(),if !workers.is_empty()=>{}
                }
            }
        });
        Self {
            endpoint,
            queries,
            tcp,
            failure,
            jobs: vec![udp_job, tcp_job],
            gate,
        }
    }
    fn count(&self) -> usize {
        self.queries.load(Ordering::SeqCst) + self.tcp.load(Ordering::SeqCst)
    }
    fn resolver(&self, cache: u64) -> Resolver {
        Resolver::selected(self.endpoint, cache).unwrap()
    }
}
#[tokio::test]
async fn chosen_dns_answers_a_aaaa_cname_and_tcp_fallback_without_system_lookup() {
    let dns = Fixture::start(Duration::ZERO).await;
    let resolver = dns.resolver(128);
    for host in [
        "address.fixture.test",
        "alias.fixture.test",
        "truncated.fixture.test",
    ] {
        let addresses = resolver.lookup(host, 4567).await.unwrap();
        assert!(addresses
            .iter()
            .any(|a| a.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST) && a.port() == 4567));
        assert!(addresses
            .iter()
            .any(|a| a.ip() == IpAddr::V6(Ipv6Addr::LOCALHOST)));
    }
    assert!(
        dns.tcp.load(Ordering::SeqCst) >= 2,
        "TC must retry A/AAAA over TCP"
    );
}
#[tokio::test]
async fn cache_never_extends_zero_short_cname_or_negative_ttl_and_does_not_cache_servfail() {
    let dns = Fixture::start(Duration::ZERO).await;
    let resolver = dns.resolver(128);
    for host in [
        "short.fixture.test",
        "alias.fixture.test",
        "zero.fixture.test",
        "missing.fixture.test",
        "nodata.fixture.test",
    ] {
        let first = resolver.lookup(host, 80).await;
        let before = dns.count();
        let second = resolver.lookup(host, 81).await;
        assert_eq!(first.is_ok(), second.is_ok());
        if !host.starts_with("zero.") {
            assert_eq!(dns.count(), before, "fresh TTL cache: {host}");
        } else {
            assert!(dns.count() > before, "TTL=0 must be requeried");
        }
        let before = dns.count();
        tokio::time::sleep(Duration::from_millis(1150)).await;
        let _ = resolver.lookup(host, 82).await;
        assert!(dns.count() > before, "expired TTL: {host}");
    }
    let _ = resolver.lookup("servfail.fixture.test", 80).await;
    let before = dns.count();
    let _ = resolver.lookup("servfail.fixture.test", 80).await;
    assert!(
        dns.count() > before,
        "SERVFAIL cannot be a negative cache answer"
    );
}
#[tokio::test]
async fn concurrent_queries_share_work_and_capacity_recovers_after_errors() {
    let dns = Fixture::start(Duration::from_millis(20)).await;
    let resolver = dns.resolver(128);
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..128 {
        let resolver = resolver.clone();
        tasks.spawn(async move { resolver.lookup("burst.fixture.test", 80).await.unwrap() });
    }
    while let Some(done) = tasks.join_next().await {
        assert!(!done.unwrap().is_empty());
    }
    assert_eq!(
        dns.count(),
        2,
        "one A and one AAAA, not 128 independent lookups"
    );
    dns.failure.store(1, Ordering::SeqCst);
    assert!(resolver.lookup("recover.fixture.test", 80).await.is_err());
    dns.failure.store(0, Ordering::SeqCst);
    assert!(resolver.lookup("recover.fixture.test", 80).await.is_ok());
    assert_eq!(resolver.0.permits.available_permits(), MAX_LOOKUPS);
}
#[tokio::test]
async fn timeout_never_resolves_through_system_and_new_work_can_resume() {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let endpoint = socket.local_addr().unwrap();
    let resolver = Resolver::selected(endpoint, 128).unwrap();
    assert!(resolver.lookup("localhost", 80).await.is_ok()); // RFC 6761 loopback, not /etc/hosts.
    let started = Instant::now();
    assert!(resolver.lookup("example.com", 80).await.is_err());
    assert!(started.elapsed() < Duration::from_secs(8));
    assert_eq!(resolver.0.permits.available_permits(), MAX_LOOKUPS);
}
#[tokio::test]
async fn measure_cold_and_repeated_queries_against_a_controlled_upstream() {
    let dns = Fixture::start(Duration::from_millis(20)).await;
    fn percentiles(mut samples: Vec<f64>) -> (f64, f64) {
        samples.sort_by(f64::total_cmp);
        (
            samples[samples.len() / 2],
            samples[(samples.len() * 95 / 100).min(samples.len() - 1)],
        )
    }
    for cache in [0, 128] {
        let resolver = dns.resolver(cache);
        let initial = dns.count();
        let start = Instant::now();
        resolver.lookup("measure.fixture.test", 80).await.unwrap();
        let cold = start.elapsed().as_secs_f64() * 1000.;
        let after_cold = dns.count();
        let mut times = Vec::new();
        for _ in 0..32 {
            let start = Instant::now();
            resolver.lookup("measure.fixture.test", 443).await.unwrap();
            times.push(start.elapsed().as_secs_f64() * 1000.);
        }
        let (p50, p95) = percentiles(times);
        let queries = dns.count() - initial;
        if cache == 128 {
            assert_eq!(dns.count(), after_cold);
        } else {
            assert!(queries >= 66);
        }
        println!("DNS_MEASURE cache={cache} cold_ms={cold:.3} repeat_p50_ms={p50:.3} repeat_p95_ms={p95:.3} upstream_queries={queries}");
    }
}

#[tokio::test]
async fn actual_tcp_and_udp_flows_share_resolver_and_udp_does_not_keep_stale_thirty_second_names() {
    use secret_tunnel_mux::{Config, DatagramBuffers, Endpoint, FlowKind, Role};
    let dns = Fixture::start(Duration::ZERO).await;
    let resolver = dns.resolver(128);
    let (a, b) = tokio::io::duplex(65536);
    let (client, server) = tokio::join!(
        Endpoint::start(a, Role::Client, Config::default()),
        Endpoint::start(b, Role::Server, Config::default())
    );
    let (client, server) = (client.unwrap(), server.unwrap());
    let owner = server.clone();
    let worker = tokio::spawn(async move {
        let mut jobs = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                incoming=server.accept()=>{
                    let Some(incoming)=incoming else {break};let resolver=resolver.clone();
                    jobs.spawn(async move{let result=match incoming.kind {
                        FlowKind::Tcp=>crate::multiplex::tcp_with(incoming.flow,incoming.target,resolver,&Default::default()).await,
                        FlowKind::Udp=>crate::multiplex::udp(incoming.flow,DatagramBuffers::default(),resolver,Arc::default()).await,
                    }; if let Err(error)=result {assert!(secret_tunnel_mux::is_flow_cancellation(&error),"{error}");}});
                }
                Some(done)=jobs.join_next(),if !jobs.is_empty()=>{done.unwrap();}
            }
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tcp_port = listener.local_addr().unwrap().port();
    let echo = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut data = [0; 5];
        socket.read_exact(&mut data).await.unwrap();
        socket.write_all(&data).await.unwrap();
    });
    let domain = "short.v4only.fixture.test";
    fn target(host: &str, port: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0, 0, 0, 3, host.len() as u8];
        out.extend_from_slice(host.as_bytes());
        out.extend_from_slice(&port.to_be_bytes());
        out.extend_from_slice(payload);
        out
    }
    let mut tcp = client
        .open(FlowKind::Tcp, target(domain, tcp_port, &[]))
        .await
        .unwrap();
    tcp.sender().send(b"hello".to_vec()).await.unwrap();
    let reply = tcp.recv().await.unwrap().unwrap();
    assert_eq!(&*reply, b"hello");
    drop(reply);
    drop(tcp);
    echo.await.unwrap();
    let queries = dns.count();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let echo = tokio::spawn(async move {
        let mut buf = [0; 32];
        for _ in 0..2 {
            let (n, peer) = socket.recv_from(&mut buf).await.unwrap();
            socket.send_to(&buf[..n], peer).await.unwrap();
        }
    });
    let mut udp = client.open(FlowKind::Udp, vec![]).await.unwrap();
    for round in 0..2 {
        if round == 1 {
            tokio::time::sleep(Duration::from_millis(1150)).await;
        }
        assert!(udp
            .sender()
            .try_send_datagram(target(domain, port, b"dns ttl"))
            .unwrap());
        let reply = tokio::time::timeout(Duration::from_secs(5), udp.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            crate::udp_protocol::parse_packet(&reply).unwrap().payload,
            b"dns ttl"
        );
        if round == 0 {
            assert_eq!(
                dns.count(),
                queries,
                "TCP and UDP must share cached answers"
            );
        } else {
            assert!(
                dns.count() > queries,
                "UDP kept an expired name in its old 30-second cache"
            );
        }
    }
    echo.await.unwrap();
    drop(udp);
    client.shutdown();
    owner.shutdown();
    worker.abort();
}
#[tokio::test]
async fn distinct_query_capacity_is_bounded_and_released_after_a_burst() {
    let dns = Fixture::start(Duration::from_millis(50)).await;
    let resolver = dns.resolver(128);
    let hold = dns.gate.clone().acquire_owned().await.unwrap();
    let mut tasks = tokio::task::JoinSet::new();
    for n in 0..MAX_LOOKUPS + 16 {
        let resolver = resolver.clone();
        tasks.spawn(async move {
            resolver
                .lookup(&format!("distinct{n}.fixture.test"), 80)
                .await
        });
    }
    for _ in 0..16 {
        let done = tokio::time::timeout(Duration::from_secs(3), tasks.join_next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(done.unwrap_err().to_string().contains("capacity"));
    }
    assert_eq!(resolver.0.permits.available_permits(), 0);
    drop(hold);
    let (mut passed, mut rejected) = (0, 16);
    while let Some(done) = tasks.join_next().await {
        match done.unwrap() {
            Ok(_) => passed += 1,
            Err(e) => {
                assert!(e.to_string().contains("capacity"));
                rejected += 1;
            }
        }
    }
    assert_eq!(passed, MAX_LOOKUPS);
    assert_eq!(rejected, 16);
    assert_eq!(resolver.0.permits.available_permits(), MAX_LOOKUPS);
    assert!(resolver
        .lookup("after-burst.fixture.test", 80)
        .await
        .is_ok());
}

#[tokio::test]
async fn a_slow_waiter_cannot_turn_a_completed_zero_ttl_query_into_a_cache_entry() {
    let dns = Fixture::start(Duration::ZERO).await;
    let resolver = dns.resolver(128);
    let hold = dns.gate.clone().acquire_owned().await.unwrap();
    let mut leader = Box::pin(resolver.lookup("zero.fixture.test", 80));
    assert!(futures_util::poll!(leader.as_mut()).is_pending());
    let mut slow_waiter = Box::pin(resolver.lookup("zero.fixture.test", 81));
    assert!(futures_util::poll!(slow_waiter.as_mut()).is_pending());
    drop(hold);
    leader.await.unwrap();
    let before = dns.count();
    // The waiter deliberately stays unpolled, retaining its Shared result.
    resolver.lookup("zero.fixture.test", 82).await.unwrap();
    assert!(
        dns.count() > before,
        "a completed coalesced result extended TTL=0"
    );
    assert!(!slow_waiter.await.unwrap().is_empty());
}

#[tokio::test]
async fn filtering_dns_sinkholes_never_become_local_vps_connections() {
    let dns = Fixture::start(Duration::ZERO).await;
    let resolver = dns.resolver(128);
    for name in ["blocked.fixture.test", "mapped-blocked.fixture.test"] {
        let error = resolver.lookup(name, 443).await.unwrap_err();
        assert!(
            error.to_string().contains("DNS blocked destination"),
            "{error}"
        );
    }
    assert!(resolver.lookup("address.fixture.test", 443).await.is_ok());
}

#[cfg(windows)]
#[tokio::test]
async fn fixture_keeps_serving_after_udp_clients_close_before_the_reply() {
    use hickory_resolver::proto::op::Query;
    let dns = Fixture::start(Duration::ZERO).await;
    let mut query = Message::new(73, MessageType::Query, OpCode::Query);
    query.add_query(Query::query(
        Name::from_ascii("closed-client.fixture.test.").unwrap(),
        RecordType::A,
    ));
    let packet = query.to_vec().unwrap();
    let resolver = dns.resolver(0);
    for n in 0..8 {
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.send_to(&packet, dns.endpoint).await.unwrap();
        drop(client);
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert!(resolver
            .lookup(&format!("live{n}.fixture.test"), 443)
            .await
            .is_ok());
        assert!(
            !dns.jobs[0].is_finished(),
            "DNS fixture died after a client closed"
        );
    }
}
