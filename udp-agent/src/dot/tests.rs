use super::*;
use hickory_resolver::proto::{
    op::{Query, ResponseCode},
    rr::{rdata::A, Name, RData, Record, RecordType},
};
use secret_tunnel_mux::{Config, DatagramBuffers, Endpoint, FlowKind, Role};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinSet,
};

struct Fixture {
    endpoint: SocketAddr,
    cert: rustls::pki_types::CertificateDer<'static>,
    connections: Arc<AtomicUsize>,
    queries: Arc<AtomicUsize>,
    job: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.job.abort();
    }
}
impl Fixture {
    async fn start(expired: bool, close_after_reply: bool) -> Self {
        Self::start_mode(expired, close_after_reply, false).await
    }
    async fn start_mode(expired: bool, close_after_reply: bool, reorder: bool) -> Self {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["dot.fixture.test".into()]).unwrap();
        if expired {
            params.not_before = rcgen::date_time_ymd(2000, 1, 1);
            params.not_after = rcgen::date_time_ymd(2001, 1, 1);
        }
        let cert = params.self_signed(&key).unwrap().der().clone();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let queries = Arc::new(AtomicUsize::new(0));
        let (c, q) = (connections.clone(), queries.clone());
        let job = tokio::spawn(async move {
            let mut jobs = JoinSet::new();
            loop {
                tokio::select! {
                    accepted=listener.accept()=>{
                        let Ok((socket,_))=accepted else{break};let acceptor=acceptor.clone();let(c,q)=(c.clone(),q.clone());
                        jobs.spawn(async move {
                            c.fetch_add(1,Ordering::SeqCst);
                            let Ok(stream)=acceptor.accept(socket).await else{return};
                            let (mut reader,writer)=tokio::io::split(stream);
                            let writer=Arc::new(tokio::sync::Mutex::new(writer));
                            let mut replies=JoinSet::new();
                            loop {
                                let Ok(length)=reader.read_u16().await else{break};let mut bytes=vec![0;length as usize];
                                if reader.read_exact(&mut bytes).await.is_err(){break}
                                q.fetch_add(1,Ordering::SeqCst);
                                let mut answer=Message::from_vec(&bytes).unwrap();answer.metadata.message_type=MessageType::Response;
                                answer.metadata.recursion_available=true;
                                let query=answer.queries[0].clone();
                                if query.name().to_ascii().starts_with("missing."){answer.metadata.response_code=ResponseCode::NXDomain;}
                                else if query.query_type()==RecordType::A {for _ in 0..if query.name().to_ascii().starts_with("large."){100}else{1} {answer.add_answer(Record::from_rdata(query.name().clone(),10,RData::A(A(Ipv4Addr::LOCALHOST))));}}
                                let slow=query.name().to_ascii().starts_with("slow.");
                                let answer=answer.to_vec().unwrap();
                                if reorder {
                                    let writer=writer.clone();
                                    replies.spawn(async move {
                                        if slow {tokio::time::sleep(Duration::from_millis(100)).await;}
                                        let mut stream=writer.lock().await;
                                        stream.write_u16(answer.len() as u16).await.unwrap();stream.write_all(&answer).await.unwrap();
                                    });
                                    while replies.try_join_next().is_some() {}
                                } else {
                                    let mut stream=writer.lock().await;
                                    if stream.write_u16(answer.len() as u16).await.is_err()||stream.write_all(&answer).await.is_err(){break}
                                    if close_after_reply {break}
                                }
                            }
                        });
                    },
                    Some(result)=jobs.join_next(),if !jobs.is_empty()=>{result.unwrap();}
                }
            }
        });
        Self {
            endpoint,
            cert,
            connections,
            queries,
            job,
        }
    }
    fn policy(&self) -> DnsPolicy {
        DnsPolicy {
            resolver: Ipv4Addr::LOCALHOST,
            domains: secret_tunnel_mux::dns::DomainDns::Selected,
            tls: Some(secret_tunnel_mux::dns::DnsTls {
                server_name: "dot.fixture.test".into(),
                port: self.endpoint.port(),
            }),
        }
    }
    fn tls(&self) -> TlsConfig {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.cert.clone()).unwrap();
        TlsConfig {
            config: rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
        }
    }
    fn client(&self) -> Client {
        Client::new(&self.policy(), self.tls()).unwrap()
    }
    fn resolver(&self) -> crate::dns::Resolver {
        crate::dns::Resolver::selected_with_tls(
            &self.policy(),
            self.policy().endpoint(),
            128,
            Some(self.tls()),
        )
        .unwrap()
    }
}
fn query(name: &str) -> Vec<u8> {
    let mut m = Message::query();
    m.metadata.id = 0x4242;
    m.add_query(Query::query(Name::from_ascii(name).unwrap(), RecordType::A));
    m.to_vec().unwrap()
}

#[tokio::test]
async fn many_same_ids_reuse_tls_and_negative_answers_remain_dns_responses() {
    let fixture = Fixture::start(false, false).await;
    let client = fixture.client();
    let mut jobs = JoinSet::new();
    let started = Instant::now();
    for index in 0..64 {
        let client = client.clone();
        jobs.spawn(async move {
            let name = format!("q{index}.fixture.test.");
            let response = client.exchange(&query(&name)).await.unwrap();
            assert_eq!(&response[..2], &0x4242u16.to_be_bytes());
            assert_eq!(
                Message::from_vec(&response).unwrap().queries[0]
                    .name()
                    .to_ascii(),
                name
            );
        });
    }
    while let Some(done) = jobs.join_next().await {
        done.unwrap();
    }
    let response = client
        .exchange(&query("missing.fixture.test."))
        .await
        .unwrap();
    assert_eq!(
        Message::from_vec(&response).unwrap().metadata.response_code,
        ResponseCode::NXDomain
    );
    assert_eq!(fixture.connections.load(Ordering::SeqCst), 1);
    println!(
        "DoT queries=65 connections=1 elapsed_ms={}",
        started.elapsed().as_millis()
    );
}

#[tokio::test]
async fn wrong_name_untrusted_and_expired_certificates_never_receive_a_query() {
    for mode in 0..3 {
        let fixture = Fixture::start(mode == 2, false).await;
        let mut policy = fixture.policy();
        if mode == 0 {
            policy.tls.as_mut().unwrap().server_name = "wrong.fixture.test".into();
        }
        let tls = if mode == 1 {
            TlsConfig::new().unwrap()
        } else {
            fixture.tls()
        };
        assert!(Client::new(&policy, tls)
            .unwrap()
            .exchange(&query("query.fixture.test."))
            .await
            .is_err());
        assert_eq!(fixture.queries.load(Ordering::SeqCst), 0);
        let resolver = crate::dns::Resolver::selected_with_tls(
            &policy,
            policy.endpoint(),
            128,
            Some(if mode == 1 {
                TlsConfig::new().unwrap()
            } else {
                fixture.tls()
            }),
        )
        .unwrap();
        // A public name must not fall back to the system resolver on TLS failure.
        // localhost is synthesized by DNS libraries per RFC 6761.
        assert!(resolver.lookup("example.com", 443).await.is_err());
        assert_eq!(fixture.queries.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn a_closed_connection_is_replaced_without_open_dns() {
    let fixture = Fixture::start(false, true).await;
    let client = fixture.client();
    for _ in 0..3 {
        client
            .exchange(&query("again.fixture.test."))
            .await
            .unwrap();
    }
    assert_eq!(fixture.queries.load(Ordering::SeqCst), 3);
    assert!(fixture.connections.load(Ordering::SeqCst) >= 3);
}

#[tokio::test]
async fn actual_mux_tcp_and_udp_dns_use_tls_and_restore_wire_ids() {
    let fixture = Fixture::start(false, false).await;
    let resolver = fixture.resolver();
    let (a, b) = tokio::io::duplex(65536);
    let (client, server) = tokio::join!(
        Endpoint::start(a, Role::Client, Config::default()),
        Endpoint::start(b, Role::Server, Config::default())
    );
    let (client, server) = (client.unwrap(), server.unwrap());
    let owner = server.clone();
    let worker = tokio::spawn(async move {
        let mut jobs = JoinSet::new();
        loop {
            tokio::select! {
                incoming=server.accept()=>{let Some(incoming)=incoming else{break};let resolver=resolver.clone();jobs.spawn(async move {
                    match incoming.kind {FlowKind::Tcp=>crate::multiplex::tcp_with(incoming.flow,incoming.target,resolver,&Default::default()).await,
                        FlowKind::Udp=>crate::multiplex::udp(incoming.flow,DatagramBuffers::default(),resolver,Arc::default()).await}
                });},
                Some(_)=jobs.join_next(),if !jobs.is_empty()=>{}
            }
        }
    });
    let dns = query("wire.fixture.test.");
    let target: SocketAddr = "127.0.0.1:53".parse().unwrap();
    let mut udp = client.open(FlowKind::Udp, vec![]).await.unwrap();
    udp.sender()
        .send(crate::udp_protocol::encode_packet(target, &dns).unwrap())
        .await
        .unwrap();
    let received = tokio::time::timeout(TIMEOUT, udp.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let packet = crate::udp_protocol::parse_packet(&received).unwrap();
    assert_eq!(&packet.payload[..2], &dns[..2]);
    assert_eq!(
        packet.address,
        crate::udp_protocol::PacketAddress::Socket(target)
    );
    drop(received);
    let mut tcp = client
        .open(
            FlowKind::Tcp,
            crate::udp_protocol::encode_packet(target, &[]).unwrap(),
        )
        .await
        .unwrap();
    let mut framed = (dns.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(&dns);
    // Length prefix and body can arrive in separate mux frames.
    tcp.sender().send(framed[..1].to_vec()).await.unwrap();
    tcp.sender().send(framed[1..].to_vec()).await.unwrap();
    let received = tokio::time::timeout(TIMEOUT, tcp.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(&received[2..4], &dns[..2]);
    assert_eq!(fixture.connections.load(Ordering::SeqCst), 1);
    assert_eq!(
        fixture
            .resolver()
            .lookup("lookup.fixture.test", 443)
            .await
            .unwrap()[0]
            .ip(),
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    );
    client.shutdown();
    owner.shutdown();
    worker.abort();
}

#[tokio::test]
async fn out_of_order_answers_and_cancelled_queries_do_not_mix_reused_ids() {
    let fixture = Fixture::start_mode(false, false, true).await;
    let client = fixture.client();
    let slow = client.clone();
    let job = tokio::spawn(async move { slow.exchange(&query("slow.fixture.test.")).await });
    // Observe receipt so cancellation/reordering is independent of scheduler speed.
    tokio::time::timeout(TIMEOUT, async {
        while fixture.queries.load(Ordering::SeqCst) < 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let answer = client.exchange(&query("fast.fixture.test.")).await.unwrap();
    assert_eq!(
        Message::from_vec(&answer).unwrap().queries[0]
            .name()
            .to_ascii(),
        "fast.fixture.test."
    );
    assert!(!job.is_finished());
    job.abort();
    let _ = job.await;
    tokio::time::sleep(Duration::from_millis(110)).await;
    let answer = client
        .exchange(&query("after.fixture.test."))
        .await
        .unwrap();
    assert_eq!(
        Message::from_vec(&answer).unwrap().queries[0]
            .name()
            .to_ascii(),
        "after.fixture.test."
    );
    assert_eq!(fixture.connections.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn large_tls_answers_signal_udp_truncation_and_remain_complete_over_tcp() {
    let fixture = Fixture::start(false, false).await;
    let client = fixture.client();
    let query = query("large.fixture.test.");
    let full = client.exchange(&query).await.unwrap();
    assert!(full.len() > 512);
    let udp = client.exchange_udp(&query).await.unwrap();
    assert!(udp.len() <= 512);
    let truncated = Message::from_vec(&udp).unwrap();
    assert!(truncated.metadata.truncation);
    assert!(truncated.answers.is_empty());
    assert_eq!(&udp[..2], &query[..2]);
    assert_eq!(
        truncated.queries,
        Message::from_vec(&query).unwrap().queries
    );
    assert_eq!(Message::from_vec(&full).unwrap().answers.len(), 100);
}
