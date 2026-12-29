use crate::{
    diagnostic_log::DiagnosticLog,
    policy::{AgentPolicy, EgressPolicy},
    udp_protocol::{self, PacketAddress},
};
use secret_tunnel_mux::{
    Config, DatagramBuffers, Endpoint, Flow, FlowKind, Role, TcpStage, UdpFailure,
};
use std::{
    collections::{HashMap, VecDeque},
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf, Stdin, Stdout},
    net::{TcpStream, UdpSocket},
    task::JoinSet,
};

struct Stdio {
    input: Stdin,
    output: Stdout,
    #[cfg(target_os = "linux")]
    pacing: Option<crate::channel_pacing::Writer>,
}
impl AsyncRead for Stdio {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.input).poll_read(cx, buf)
    }
}
impl AsyncWrite for Stdio {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        #[cfg(target_os = "linux")]
        {
            let this = self.as_mut().get_mut();
            if let Some(pacing) = &mut this.pacing {
                return pacing.write(&mut this.output, cx, buf);
            }
        }
        Pin::new(&mut self.output).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.output).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.output).poll_shutdown(cx)
    }
}

pub enum Mode {
    Basic,
    Diagnostics,
    FlowControl,
    UdpConfig,
    Qos,
}

pub fn run(mode: Mode, elastic_tcp: bool, syslog: bool, dns_config: bool) -> io::Result<()> {
    let policy = AgentPolicy::load()?;
    policy.restrict_process()?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let result = runtime.block_on(serve(mode, elastic_tcp, syslog, dns_config, policy));
    // Stdin reads run on a blocking worker. An expired handshake can leave one
    // waiting for input, so this short-lived agent exits without joining it.
    runtime.shutdown_background();
    result
}

async fn serve(mode: Mode, elastic_tcp: bool, syslog: bool, dns_config: bool, policy: AgentPolicy) -> io::Result<()> {
    let limit = policy.flow_limit();
    if limit < 32 {
        return Err(io::Error::other(
            "Not enough file descriptors for the agent",
        ));
    }
    let detailed = !matches!(mode, Mode::Basic);
    #[cfg(target_os = "linux")]
    let pacing = crate::channel_pacing::Writer::open();
    #[cfg(target_os = "linux")]
    let mut stale = crate::ssh_path::StalePath::default();
    #[cfg(target_os = "linux")]
    let pacing_stats = pacing.as_ref().map(|p| p.stats.clone());
    let mut stream = Stdio {
        #[cfg(target_os = "linux")]
        pacing,
        input: tokio::io::stdin(),
        output: tokio::io::stdout(),
    };
    let dns_policy=if dns_config {
        tokio::time::timeout(Duration::from_secs(5),secret_tunnel_mux::agent::read_dns_settings(&mut stream)).await
            .map_err(|_|io::Error::new(io::ErrorKind::TimedOut,"DNS configuration timed out"))??
    } else {secret_tunnel_mux::dns::DnsPolicy::default()};
    if dns_policy.domains == secret_tunnel_mux::dns::DomainDns::Selected
        && !policy.egress().allows(dns_policy.endpoint().ip()) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "The selected DNS resolver is blocked by the agent egress policy"));
    }
    let resolver=crate::dns::Resolver::new(dns_policy)?;
    let qos = if matches!(mode, Mode::Qos) {
        Some(
            tokio::time::timeout(
                Duration::from_secs(5),
                secret_tunnel_mux::agent::read_session_settings(&mut stream),
            )
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Session settings timed out"))??,
        )
    } else {
        None
    };
    let udp_window = match mode {
        Mode::Qos => qos.map(|settings| settings.udp_window),
        Mode::Basic | Mode::Diagnostics => None,
        Mode::FlowControl => Some(secret_tunnel_mux::UDP_WINDOW),
        Mode::UdpConfig => Some(
            tokio::time::timeout(
                Duration::from_secs(5),
                secret_tunnel_mux::agent::read_udp_window_request(&mut stream),
            )
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "UDP configuration timed out"))??,
        ),
    };
    let endpoint = Endpoint::start(
        stream,
        Role::Server,
        Config {
            max_flows: limit,
            // The agent's receive window bounds the upload rate of each connection.
            // Only a client that grows its sending gradually gets the larger one.
            receive_window: if elastic_tcp {
                secret_tunnel_mux::TCP_RECEIVE_WINDOW
            } else {
                secret_tunnel_mux::BASE_TCP_WINDOW
            },
            udp_window,
            outbound_bytes: policy.outbound_bytes(),
            tcp_interactive_bytes: qos.map(|settings| settings.tcp_interactive_bytes),
            ..Default::default()
        },
    )
    .await
    .map_err(io::Error::other)?;
    let buffers = DatagramBuffers::default();
    let mut tasks = JoinSet::new();
    let mut telemetry = tokio::time::interval(Duration::from_secs(5));
    let log = DiagnosticLog::new(detailed && syslog);
    let mut reported = None;
    let mut last_flow_error = None::<Instant>;
    let egress = Arc::new(policy.egress().clone());
    loop {
        tokio::select! {
            incoming=endpoint.accept()=>{
                let Some(incoming) = incoming else { break; };
                if tasks.len() >= limit {
                    while tasks.try_join_next().is_some() {}
                }
                if tasks.len() >= limit {
                    incoming.flow.reject("Agent worker limit reached");
                    continue;
                }
                let buffers = buffers.clone();
                let resolver = resolver.clone();
                let egress = egress.clone();
                tasks.spawn(async move {
                    match incoming.kind {
                        FlowKind::Tcp => tcp_with(incoming.flow, incoming.target, resolver, &egress).await,
                        FlowKind::Udp => udp(incoming.flow, buffers, resolver, egress).await,
                    }
                });
            }
            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                let error = match result {
                    Ok(Err(error)) if !secret_tunnel_mux::is_flow_cancellation(&error) => Some(error),
                    Err(error) => Some(error.to_string()),
                    _ => None,
                };
                // A stream of malformed opens must not fill SSH stderr.
                if let Some(error) = error.filter(|_| last_flow_error.is_none_or(|last| last.elapsed() >= Duration::from_secs(1))) {
                    last_flow_error = Some(Instant::now());
                    eprintln!("Multiplex flow: {error}");
                }
            }
            _=telemetry.tick()=>{
                let s = endpoint.snapshot();
                let d = &s.diagnostics;
                #[cfg(target_os = "linux")]
                if stale.expired(&d.heartbeat, s.send_queue_bytes != 0 || s.receive_queue_bytes != 0) {
                    eprintln!("Multiplex stopped: SSH acknowledgements and flushed heartbeat stalled");
                    endpoint.shutdown();
                    break;
                }
                let signature = (s.active, s.peak, s.bytes_tx, s.bytes_rx, s.udp_drops, s.rejected,
                    d.tcp_errors, d.tcp_slow, d.tx_queue.over_100_ms, d.rx_hold.over_100_ms,
                    d.write_batch.over_100_ms,
                    (d.tcp_cancelled, d.tcp_probes, d.udp_tx_attempts, d.udp_received, d.udp_probe_errors,
                     d.udp_credit_return.samples, d.heartbeat.probes, d.heartbeat.acknowledged,
                     d.heartbeat.timeouts, d.heartbeat.pending_ms.map(|ms|ms/5000)));
                if reported != Some(signature) {
                    if detailed { log.report(&s); }
                    #[cfg(target_os = "linux")]
                    let pacing = pacing_stats.as_ref().map(|p| *p.lock().unwrap());
                    #[cfg(not(target_os = "linux"))]
                    let pacing = None;
                    if endpoint.publish_stats_with_pacing(detailed, pacing) { reported = Some(signature); }
                }
            }
        }
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    if detailed {
        log.report(&endpoint.snapshot());
    }
    eprintln!("Multiplex stopped: {:?}", endpoint.snapshot());
    Ok(())
}

#[cfg(test)]
async fn resolve(target: PacketAddress<'_>) -> io::Result<Vec<SocketAddr>> {
    match target {
        PacketAddress::Socket(address) => Ok(vec![address]),
        PacketAddress::Domain(host, port) => tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::lookup_host((host, port)),
        )
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "DNS timeout"))?
        .map(|addresses| addresses.take(8).collect()),
    }
}
fn tcp_target(target: &[u8]) -> io::Result<PacketAddress<'_>> {
    let parsed = udp_protocol::parse_packet(target)?;
    if !parsed.payload.is_empty() {
        return Err(io::Error::other("Invalid TCP target"));
    }
    Ok(parsed.address)
}

async fn resolve_tcp(target: PacketAddress<'_>, resolver: &crate::dns::Resolver) -> io::Result<Vec<SocketAddr>> {
    match target {
        PacketAddress::Socket(address) => Ok(vec![address]),
        PacketAddress::Domain(host, port) => resolver.lookup(host, port).await,
    }
}

async fn connect(mut addresses: Vec<SocketAddr>) -> io::Result<TcpStream> {
    // Numeric targets and single-answer lookups need neither a race nor a
    // fallback timer. The caller still owns cancellation and the deadline.
    if let [address] = addresses.as_slice() {
        let stream = TcpStream::connect(*address).await?;
        stream.set_nodelay(true)?;
        return Ok(stream);
    }
    if let Some(first) = addresses.first() {
        if let Some(other) = addresses
            .iter()
            .position(|next| next.is_ipv4() != first.is_ipv4())
        {
            addresses.swap(1, other);
        }
    }
    let mut remaining: VecDeque<_> = addresses.into();
    let mut attempts = JoinSet::new();
    if let Some(address) = remaining.pop_front() {
        attempts.spawn(TcpStream::connect(address));
    }
    let fallback = tokio::time::sleep(Duration::from_millis(200));
    tokio::pin!(fallback);
    let mut last = io::Error::other("No destination address");
    while !attempts.is_empty() {
        let result = tokio::select! {
            result = attempts.join_next() => result.unwrap(),
            _ = &mut fallback, if attempts.len() < 2 && !remaining.is_empty() => {
                attempts.spawn(TcpStream::connect(remaining.pop_front().unwrap()));
                continue;
            }
        };
        match result {
            Ok(Ok(stream)) => {
                attempts.abort_all();
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Ok(Err(error)) => last = error,
            Err(error) => last = io::Error::other(error),
        }
        if let Some(address) = remaining.pop_front() {
            attempts.spawn(TcpStream::connect(address));
        }
    }
    Err(last)
}
pub(crate) async fn tcp_with(mut flow: Flow, target: Vec<u8>, resolver: crate::dns::Resolver, egress: &EgressPolicy) -> secret_tunnel_mux::Result<()> {
    // Validate the entire target before selecting the DNS-over-TLS path.
    let destination = match tcp_target(&target) {
        Ok(address) => address,
        Err(error) => {
            flow.record_tcp(TcpStage::Dns, Duration::ZERO, Err(&error.to_string()));
            flow.reject("Invalid TCP target");
            return Ok(());
        }
    };
    if destination.port() == 53 {
        if let Some(dot) = resolver.dot() { return tcp_dns(flow, dot).await; }
    }
    let sender = flow.sender();
    let deadline = tokio::time::Instant::now() + secret_tunnel_mux::TCP_DESTINATION_TIMEOUT;
    let dns_started = Instant::now();
    let addresses = tokio::select! {
        addresses = resolve_tcp(destination, &resolver) => addresses,
        _ = sender.closed() => {
            flow.record_tcp(TcpStage::Dns, dns_started.elapsed(), Err("Flow cancelled"));
            return Ok(());
        },
    };
    let mut addresses = match addresses {
        Ok(addresses) => {
            flow.record_tcp(TcpStage::Dns, dns_started.elapsed(), Ok(()));
            addresses
        }
        Err(error) => {
            let error = format!("TCP resolve: {error}");
            flow.record_tcp(TcpStage::Dns, dns_started.elapsed(), Err(&error));
            flow.reject(&error);
            return Ok(());
        }
    };
    addresses.retain(|address| egress.allows(address.ip()));
    if addresses.is_empty() {
        let error = "TCP destination blocked by agent egress policy";
        flow.record_tcp(TcpStage::Connect, Duration::ZERO, Err(error));
        flow.reject(error);
        return Ok(());
    }
    let connect_started = Instant::now();
    let result = tokio::select! {
        result = tokio::time::timeout_at(deadline, connect(addresses)) => match result {
            Ok(result) => result.map_err(|error| format!("TCP connect: {error}")),
            Err(_) => Err("TCP connect timeout".into()),
        },
        _ = sender.closed() => {
            flow.record_tcp(TcpStage::Connect, connect_started.elapsed(), Err("Flow cancelled"));
            return Ok(());
        },
    };
    let mut stream = match result {
        Ok(stream) => {
            flow.record_tcp(TcpStage::Connect, connect_started.elapsed(), Ok(()));
            stream
        }
        Err(error) => {
            flow.record_tcp(TcpStage::Connect, connect_started.elapsed(), Err(&error));
            flow.reject(&error);
            return Ok(());
        }
    };
    flow.accept()?;
    let relay_started = Instant::now();
    let result = secret_tunnel_mux::relay(&mut flow, &mut stream, |_, _| {}).await;
    if let Err(error) = &result {
        flow.record_tcp(TcpStage::Relay, relay_started.elapsed(), Err(error));
    }
    result
}

async fn tcp_dns(mut flow: Flow, dot: crate::dot::Client) -> secret_tunnel_mux::Result<()> {
    flow.accept()?;
    let sender = flow.sender();
    let mut buffer = Vec::new();
    loop {
        while buffer.len() >= 2 {
            let length = u16::from_be_bytes([buffer[0], buffer[1]]) as usize;
            if length < 12 { return Err("Invalid DNS TCP frame".into()); }
            if buffer.len() < length + 2 { break; }
            let query = buffer[2..length+2].to_vec();
            buffer.drain(..length+2);
            let response = tokio::select! {
                response=dot.exchange(&query)=>response.map_err(|e|e.to_string())?,
                _=sender.closed()=>return Ok(()),
            };
            let mut framed = (response.len() as u16).to_be_bytes().to_vec();
            framed.extend_from_slice(&response);
            sender.send(framed).await?;
        }
        let packet = tokio::time::timeout(Duration::from_secs(120),flow.recv()).await.map_err(|_|"DNS TCP idle timeout")??;
        let Some(packet) = packet else { return if buffer.is_empty(){Ok(())}else{Err("Incomplete DNS TCP frame".into())}; };
        // One partial maximum-size DNS message plus one mux frame. Credit is
        // returned before waiting for a resolver response.
        if buffer.len()+packet.len()>2*(u16::MAX as usize+2) { return Err("DNS TCP buffer limit".into()); }
        buffer.extend_from_slice(&packet);
    }
}

type Allowed = Arc<Mutex<HashMap<SocketAddr, Instant>>>;
type Lookup = Pin<Box<dyn std::future::Future<Output = io::Result<Vec<SocketAddr>>> + Send>>;
/// Resolves a UDP destination name; injectable so tests can model a slow DNS.
pub(crate) type Resolver = Arc<dyn Fn(String, u16) -> Lookup + Send + Sync>;

#[cfg(test)]
pub(crate) fn system_resolver() -> Resolver {
    Arc::new(|host, port| Box::pin(async move { resolve(PacketAddress::Domain(&host, port)).await }))
}

/// Name lookups of one association that may run at once.
const DNS_PARALLEL: usize = 4;
/// Datagrams and payload bytes that may wait for names in one association.
/// Each one also keeps its receive credit until sent or dropped.
const DNS_PENDING_PACKETS: usize = 32;
const DNS_PENDING_BYTES: usize = 64 * 1024;
/// Resolved names are reused within an association for this long.
const DNS_CACHE: Duration = Duration::from_secs(30);
const DNS_CACHE_ENTRIES: usize = 128;

/// Sockets and peer filter of one SOCKS UDP association on the exit server.
struct Relay {
    sender: secret_tunnel_mux::Sender,
    egress: Arc<EgressPolicy>,
    buffers: DatagramBuffers,
    allowed: Allowed,
    activity: Arc<Mutex<Instant>>,
    v4: Option<Arc<UdpSocket>>,
    v6: Option<Arc<UdpSocket>>,
    readers: JoinSet<io::Result<()>>,
}

impl Relay {
    /// Send `payload` to the first usable address; failures are counted.
    async fn send(&mut self, addresses: &[SocketAddr], payload: &[u8]) {
        // Keep the successful datagram path free of error-string allocations.
        let mut send_error = None;
        for &destination in addresses {
            if !self.egress.allows(destination.ip()) {
                continue;
            }
            let slot = if destination.is_ipv4() { &mut self.v4 } else { &mut self.v6 };
            if slot.is_none() {
                let bind = if destination.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
                let socket = match UdpSocket::bind(bind).await {
                    Ok(socket) => Arc::new(socket),
                    Err(error) => {
                        send_error = Some(error.to_string());
                        continue;
                    }
                };
                let receive = socket.clone();
                let buffers = self.buffers.clone();
                let allowed = self.allowed.clone();
                let sender = self.sender.clone();
                let activity = self.activity.clone();
                self.readers.spawn(async move {
                    let mut processed=0u32;
                    loop {
                        let packet = tokio::select! {
                            result = buffers.recv_with(&receive, |payload, source| {
                                let known = allowed.lock().unwrap().get_mut(&source).is_some_and(|last| {
                                    if last.elapsed() >= Duration::from_secs(120) {
                                        return false;
                                    }
                                    *last = Instant::now();
                                    true
                                });
                                if !known {
                                    return None;
                                }
                                *activity.lock().unwrap() = Instant::now();
                                udp_protocol::encode_packet(source, payload).ok()
                            }) => result?,
                            _ = sender.closed() => return Ok(()),
                        };
                        let Some(packet) = packet else { continue };
                        sender.try_send_datagram(packet).map_err(io::Error::other)?;
                        processed+=1;if processed%32==0{tokio::task::yield_now().await;}
                    }
                });
                *slot = Some(socket);
            }
            {
                let mut destinations = self.allowed.lock().unwrap();
                if !destinations.contains_key(&destination) && destinations.len() >= 256 {
                    destinations.retain(|_, last| last.elapsed() < Duration::from_secs(120));
                    if destinations.len() >= 256 {
                        send_error = Some("UDP destination capacity reached".into());
                        continue;
                    }
                }
                destinations.insert(destination, Instant::now());
            }
            match secret_tunnel_mux::send_datagram(&self.sender, slot.as_ref().unwrap(), payload, destination).await {
                Ok(_) => return,
                Err(_) if self.sender.is_closed() => return,
                Err(error) => send_error = Some(error.to_string()),
            }
        }
        self.sender.note_udp_failure(
            UdpFailure::Send,
            send_error.as_deref().unwrap_or("UDP destination blocked by agent egress policy"),
        );
    }
}

pub(crate) async fn udp(flow: Flow, buffers: DatagramBuffers, resolver: crate::dns::Resolver, egress: Arc<EgressPolicy>) -> secret_tunnel_mux::Result<()> {
    let cache= !resolver.selected_mode();
    let dot=resolver.dot();
    let lookup: Resolver=Arc::new(move |host,port| {let resolver=resolver.clone();Box::pin(async move {resolver.lookup(&host,port).await})});
    udp_with_cache(flow,buffers,lookup,cache,dot,egress).await
}

/// Relay one association. Datagrams to an IP address go out at once; those to
/// a name wait for their own lookup in a bounded queue, so a slow resolver no
/// longer holds back unrelated datagrams of the association. Nothing queued
/// is sent once the flow has been closed or aborted.
#[cfg(test)]
pub(crate) async fn udp_with(
    flow: Flow,
    buffers: DatagramBuffers,
    resolver: Resolver,
) -> secret_tunnel_mux::Result<()> {
    udp_with_cache(flow,buffers,resolver,true,None,Arc::default()).await
}
async fn udp_with_cache(flow:Flow,buffers:DatagramBuffers,resolver:Resolver,cache_names:bool,dot:Option<crate::dot::Client>,egress:Arc<EgressPolicy>)->secret_tunnel_mux::Result<()> {
    flow.accept()?;
    let sender = flow.sender();
    let activity = Arc::new(Mutex::new(Instant::now()));
    let relay = Relay {
        sender: sender.clone(),
        egress,
        buffers,
        allowed: Default::default(),
        activity: activity.clone(),
        v4: None,
        v6: None,
        readers: JoinSet::new(),
    };
    udp_association(flow, relay, resolver, cache_names, dot).await
}

async fn udp_association(
    mut flow: Flow,
    mut relay: Relay,
    resolver: Resolver,
    cache_names: bool,
    dot: Option<crate::dot::Client>,
) -> secret_tunnel_mux::Result<()> {
    let sender = flow.sender();
    let activity = relay.activity.clone();
    let mut cleanup = tokio::time::interval(Duration::from_secs(30));
    let mut cache: HashMap<(String, u16), (Vec<SocketAddr>, Instant)> = HashMap::new();
    let mut pending: HashMap<(String, u16), VecDeque<secret_tunnel_mux::Received>> = HashMap::new();
    let (mut pending_packets, mut pending_bytes) = (0usize, 0usize);
    let mut lookups: JoinSet<((String, u16), io::Result<Vec<SocketAddr>>)> = JoinSet::new();
    let mut dns_queries = JoinSet::new();
    loop {
        tokio::select! {
            Some(result) = dns_queries.join_next(), if !dns_queries.is_empty() => {
                match result {
                    Ok(Ok(response)) if !sender.is_closed() => {
                        if let Err(error)=sender.try_send_datagram(response) {sender.note_udp_failure(UdpFailure::Dns,&error.to_string());}
                    }
                    Ok(Err(error)) => sender.note_udp_failure(UdpFailure::Dns,&format!("DNS over TLS: {error}")),
                    _ => {}
                }
            }
            Some(result) = relay.readers.join_next(), if !relay.readers.is_empty() => {
                if !sender.is_closed() {
                    let reason = match result {
                        Ok(Err(error)) => format!("UDP receive: {error}"),
                        Err(error) => format!("UDP receiver task: {error}"),
                        Ok(Ok(())) => "UDP receiver stopped unexpectedly".into(),
                    };
                    sender.note_udp_failure(UdpFailure::Receive, &reason);
                }
                // Keeping the socket after its reader exits creates a write-only
                // association. Outgoing retries reset the idle timer forever.
                // Abort this flow so the SOCKS adapter can open a fresh mapping.
                break;
            }
            packet = flow.recv() => {
                let Ok(Some(packet)) = packet else { break };
                *activity.lock().unwrap() = Instant::now();
                let parsed = udp_protocol::parse_packet(&packet).map_err(|e| e.to_string())?;
                if parsed.address.port()==53 {
                    if let Some(dot)=&dot {
                        if dns_queries.len()>=8 {sender.note_udp_failure(UdpFailure::Dns,"DNS over TLS queue full");continue;}
                        let dot=dot.clone();let query=parsed.payload.to_vec();
                        let mut response=packet[..packet.len()-parsed.payload.len()].to_vec();
                        dns_queries.spawn(async move {
                            response.extend_from_slice(&dot.exchange_udp(&query).await?);
                            Ok::<_,io::Error>(response)
                        });
                        continue;
                    }
                }
                let key = match parsed.address {
                    PacketAddress::Socket(address) => {
                        relay.send(&[address], parsed.payload).await;
                        continue;
                    }
                    PacketAddress::Domain(host, port) => (host.to_owned(), port),
                };
                if let Some((addresses, _)) = cache.get(&key).filter(|(_, at)| at.elapsed() < DNS_CACHE) {
                    relay.send(addresses, parsed.payload).await;
                    continue;
                }
                let waiting = pending.contains_key(&key);
                if pending_packets >= DNS_PENDING_PACKETS
                    || pending_bytes + packet.len() > DNS_PENDING_BYTES
                    || (!waiting && lookups.len() >= DNS_PARALLEL)
                {
                    sender.note_udp_failure(UdpFailure::Dns, "UDP DNS: lookup queue full");
                    continue;
                }
                if !waiting {
                    let (host, port) = key.clone();
                    let lookup = resolver(host, port);
                    let name = key.clone();
                    lookups.spawn(async move { (name, lookup.await) });
                }
                pending_packets += 1;
                pending_bytes += packet.len();
                pending.entry(key).or_default().push_back(packet);
            }
            Some(done) = lookups.join_next(), if !lookups.is_empty() => {
                let Ok((key, result)) = done else { continue };
                let queued = pending.remove(&key).unwrap_or_default();
                pending_packets -= queued.len();
                pending_bytes -= queued.iter().map(|packet| packet.len()).sum::<usize>();
                match result {
                    Ok(addresses) => {
                        if cache_names {
                            cache.retain(|_,(_,at)|at.elapsed()<DNS_CACHE);
                            if cache.len()>=DNS_CACHE_ENTRIES {
                                if let Some(oldest)=cache.iter().min_by_key(|(_,(_,at))|*at).map(|(key,_)|key.clone()) {cache.remove(&oldest);}
                            }
                            cache.insert(key, (addresses.clone(), Instant::now()));
                        }
                        for packet in queued {
                            // A delayed answer must not send after Abort/Close.
                            if sender.is_closed() {
                                break;
                            }
                            if let Ok(parsed) = udp_protocol::parse_packet(&packet) {
                                relay.send(&addresses, parsed.payload).await;
                            }
                        }
                    }
                    Err(error) => {
                        for _ in queued {
                            sender.note_udp_failure(UdpFailure::Dns, &format!("UDP DNS: {error}"));
                        }
                    }
                }
            }
            _ = cleanup.tick() => {
                cache.retain(|_, (_, at)| at.elapsed() < DNS_CACHE);
                if activity.lock().unwrap().elapsed() > Duration::from_secs(120) {
                    break;
                }
            }
        }
    }
    dns_queries.abort_all();
    lookups.abort_all();
    relay.readers.abort_all();
    Ok(())
}

#[cfg(test)]
mod dns_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn tcp_target_rejects_trailing_data_before_dns_dispatch() {
        for port in [53, 443] {
            let addr = SocketAddr::from(([192, 0, 2, 1], port));
            let mut raw = udp_protocol::encode_packet(addr, &[]).unwrap();
            assert_eq!(tcp_target(&raw).unwrap(), PacketAddress::Socket(addr));
            raw.push(0);
            assert!(tcp_target(&raw).is_err());
        }
    }

    #[tokio::test]
    async fn single_destination_still_requires_egress_approval() {
        let (a, b) = tokio::io::duplex(65536);
        let (client, server) = tokio::join!(
            Endpoint::start(a, Role::Client, Config::default()),
            Endpoint::start(b, Role::Server, Config::default())
        );
        let (client, server) = (client.unwrap(), server.unwrap());
        let policy: EgressPolicy = serde_json::from_str(r#"{"public_only":true}"#).unwrap();
        let resolver = crate::dns::Resolver::new(Default::default()).unwrap();
        let target = udp_protocol::encode_packet(([127, 0, 0, 1], 443).into(), &[]).unwrap();
        let (opened, result) = tokio::join!(client.open(FlowKind::Tcp, target), async {
            let request = server.accept().await.unwrap();
            tcp_with(request.flow, request.target, resolver, &policy).await
        });
        result.unwrap();
        assert!(opened.err().unwrap().contains("blocked by agent egress policy"));
    }

    #[tokio::test]
    async fn blocked_ipv6_probes_and_ordinary_datagrams_follow_the_same_policy() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (a, b) = tokio::io::duplex(65536);
            let (client, server) = tokio::join!(
                Endpoint::start(a, Role::Client, Config::default()),
                Endpoint::start(b, Role::Server, Config::default())
            );
            let (client, server) = (client.unwrap(), server.unwrap());
            for (probe, expected) in [(true, 0), (false, 1)] {
                let receiver = server.clone();
                let worker = tokio::spawn(async move {
                    let flow = receiver.accept().await.unwrap().flow;
                    let policy = serde_json::from_str(r#"{"public_only":true}"#).unwrap();
                    udp_with_cache(flow, DatagramBuffers::default(), system_resolver(),
                        true, None, Arc::new(policy)).await
                });
                let flow = if probe {
                    client.probe_udp().await
                } else {
                    client.open(FlowKind::Udp, vec![]).await
                }.unwrap();
                // Use the very same destination for both flows. A special
                // address or port must never suppress real application losses.
                let data = udp_protocol::encode_packet("[::1]:53".parse().unwrap(), b"test").unwrap();
                flow.sender().send(data).await.unwrap();
                loop {
                    let s = server.snapshot();
                    if s.diagnostics.udp_probe_errors == Some(1) && s.udp_drops == expected { break; }
                    tokio::task::yield_now().await;
                }
                assert!(server.publish_stats(true));
                loop {
                    if let Some(peer) = client.snapshot().peer {
                        if peer.udp_drops == expected {
                            let metrics = peer.diagnostics.unwrap();
                            assert_eq!(metrics.udp_probe_errors, Some(1));
                            assert_eq!(metrics.udp_send, expected);
                            assert_eq!(peer.last_udp_error.is_empty(), probe);
                            break;
                        }
                    }
                    tokio::task::yield_now().await;
                }
                drop(flow);
                worker.await.unwrap().unwrap();
            }
        }).await.expect("missing diagnostic or unexpected delivery");
    }

    #[tokio::test]
    async fn single_address_preserves_nodelay_and_empty_list_fails() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stream = connect(vec![addr]).await.unwrap();
        assert_eq!(stream.peer_addr().unwrap(), addr);
        assert!(stream.nodelay().unwrap());
        assert!(connect(Vec::new()).await.is_err());
    }

    #[tokio::test]
    async fn a_failed_udp_reader_retires_its_flow_and_capacity_can_be_reused() {
        tokio::time::timeout(Duration::from_secs(3), async {
            let (a, b) = tokio::io::duplex(65536);
            let config = Config {
                max_flows: 1,
                ..Default::default()
            };
            let (client, server) = tokio::join!(
                Endpoint::start(a, Role::Client, config.clone()),
                Endpoint::start(b, Role::Server, config),
            );
            let (client, server) = (client.unwrap(), server.unwrap());
            for failed in [true, false] {
                let (opened, accepted) = tokio::join!(client.open(FlowKind::Udp, vec![]), async {
                    let flow = server.accept().await.unwrap().flow;
                    flow.accept().unwrap();
                    flow
                });
                let mut flow = opened.unwrap();
                let mut readers = JoinSet::new();
                readers.spawn(async move {
                    if failed {
                        Err(io::Error::new(
                            io::ErrorKind::ConnectionReset,
                            "injected UDP receive failure",
                        ))
                    } else {
                        Ok(())
                    }
                });
                let relay = Relay {
                    sender: accepted.sender(),
                    egress: Arc::default(),
                    buffers: DatagramBuffers::default(),
                    allowed: Default::default(),
                    activity: Arc::new(Mutex::new(Instant::now())),
                    v4: None,
                    v6: None,
                    readers,
                };
                let worker = tokio::spawn(udp_association(accepted, relay, system_resolver(),true,None));
                // A dead receive task must not leave a write-only association
                // alive until its idle timer, which outgoing QUIC keeps resetting.
                assert!(
                    tokio::time::timeout(Duration::from_millis(500), flow.recv())
                        .await
                        .expect("UDP flow stayed open after its receiver exited")
                        .is_err()
                );
                worker.await.unwrap().unwrap();
                drop(flow);
                assert_eq!(server.snapshot().active, 0);
                assert_eq!(client.snapshot().active, 0);
                assert!(client.error().is_none());
            }
            assert_eq!(server.snapshot().diagnostics.udp_receive, 2);
            assert_eq!(server.snapshot().udp_drops, 0);
            let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let destination = echo.local_addr().unwrap();
            // client.open waits for the acknowledgement sent inside udp_with.
            let receiver = server.clone();
            let worker = tokio::spawn(async move {
                let flow = receiver.accept().await.unwrap().flow;
                udp_with(flow, DatagramBuffers::default(), system_resolver()).await
            });
            let mut flow = client.open(FlowKind::Udp, vec![]).await.unwrap();
            flow.sender()
                .send(udp_protocol::encode_packet(destination, b"recovered").unwrap())
                .await
                .unwrap();
            let mut data = [0; 64];
            let (length, peer) = echo.recv_from(&mut data).await.unwrap();
            echo.send_to(&data[..length], peer).await.unwrap();
            assert!(flow.recv().await.unwrap().unwrap().ends_with(b"recovered"));
            drop(flow);
            worker.await.unwrap().unwrap();
            assert_eq!(server.snapshot().active, 0);
            assert_eq!(server.snapshot().diagnostics.udp_receive, 2);
        })
        .await
        .unwrap();
    }

    /// Agent side of one association with a resolver that answers `name`
    /// after `delay`, plus a loopback UDP echo that counts what reaches it.
    struct Bench {
        client: Endpoint,
        echo: SocketAddr,
        echoed: Arc<AtomicUsize>,
        lookups: Arc<AtomicUsize>,
    }

    async fn bench(delay: Duration) -> Bench {
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo.local_addr().unwrap();
        let echoed = Arc::new(AtomicUsize::new(0));
        let count = echoed.clone();
        tokio::spawn(async move {
            let mut buffer = [0u8; 2048];
            while let Ok((size, peer)) = echo.recv_from(&mut buffer).await {
                count.fetch_add(1, Ordering::SeqCst);
                let _ = echo.send_to(&buffer[..size], peer).await;
            }
        });
        let lookups = Arc::new(AtomicUsize::new(0));
        let counted = lookups.clone();
        let resolver: Resolver = Arc::new(move |_host, port| {
            counted.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                tokio::time::sleep(delay).await;
                Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
            })
        });
        let (a, b) = tokio::io::duplex(1 << 16);
        let config = Config { max_flows: 8, udp_window: Some(secret_tunnel_mux::UDP_WINDOW), ..Default::default() };
        let (client, server) = tokio::join!(
            Endpoint::start(a, Role::Client, config.clone()),
            Endpoint::start(b, Role::Server, config)
        );
        let server = server.unwrap();
        tokio::spawn(async move {
            while let Some(incoming) = server.accept().await {
                let resolver = resolver.clone();
                tokio::spawn(udp_with(incoming.flow, DatagramBuffers::default(), resolver));
            }
        });
        Bench { client: client.unwrap(), echo: echo_address, echoed, lookups }
    }

    fn to_name(name: &str, port: u16, payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![0, 0, 0, 3, name.len() as u8];
        packet.extend_from_slice(name.as_bytes());
        packet.extend_from_slice(&port.to_be_bytes());
        packet.extend_from_slice(payload);
        packet
    }

    #[tokio::test]
    async fn udp_reply_is_framed_only_for_a_known_source() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let bench = bench(Duration::ZERO).await;
            let target = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let addr = target.local_addr().unwrap();
            let mut flow = bench.client.open(FlowKind::Udp, vec![]).await.unwrap();
            flow.sender().send(udp_protocol::encode_packet(addr, b"request").unwrap()).await.unwrap();
            let mut data = [0; 32];
            let (_, peer) = target.recv_from(&mut data).await.unwrap();
            other.send_to(b"unexpected", peer).await.unwrap();
            for reply in [b"answer".as_slice(), b"x"] {
                target.send_to(reply, peer).await.unwrap();
                let frame = flow.recv().await.unwrap().unwrap();
                assert_eq!(&*frame, udp_protocol::encode_packet(addr, reply).unwrap());
            }
        }).await.unwrap();
    }

    #[tokio::test]
    async fn a_slow_lookup_does_not_hold_back_datagrams_to_an_address() {
        let bench = bench(Duration::from_millis(1200)).await;
        let mut flow = bench.client.open(FlowKind::Udp, vec![]).await.unwrap();
        let sender = flow.sender();
        let started = Instant::now();
        assert!(sender.try_send_datagram(to_name("slow.test", bench.echo.port(), b"by name")).unwrap());
        assert!(sender
            .try_send_datagram(udp_protocol::encode_packet(bench.echo, b"by address").unwrap())
            .unwrap());
        let first = flow.recv().await.unwrap().unwrap();
        assert!(first.ends_with(b"by address"), "the address datagram came first");
        assert!(started.elapsed() < Duration::from_millis(300), "waited {:?}", started.elapsed());
        drop(first);
        // The named datagram follows after its own lookup, and a second one to
        // the same name reuses the cached answer instead of looking it up again.
        let second = flow.recv().await.unwrap().unwrap();
        assert!(second.ends_with(b"by name"));
        drop(second);
        assert!(sender.try_send_datagram(to_name("slow.test", bench.echo.port(), b"cached")).unwrap());
        let third = tokio::time::timeout(Duration::from_millis(300), flow.recv()).await.unwrap().unwrap().unwrap();
        assert!(third.ends_with(b"cached"));
        assert_eq!(bench.lookups.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_datagram_waiting_for_its_name_is_not_sent_after_the_flow_closes() {
        let bench = bench(Duration::from_millis(400)).await;
        let flow = bench.client.open(FlowKind::Udp, vec![]).await.unwrap();
        assert!(flow
            .sender()
            .try_send_datagram(to_name("slow.test", bench.echo.port(), b"late"))
            .unwrap());
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(flow); // Abort while the lookup is still running.
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(bench.lookups.load(Ordering::SeqCst), 1);
        assert_eq!(bench.echoed.load(Ordering::SeqCst), 0, "a datagram left after Abort");
    }

    #[tokio::test]
    async fn the_name_queue_is_bounded() {
        let bench = bench(Duration::from_secs(5)).await;
        let flow = bench.client.open(FlowKind::Udp, vec![]).await.unwrap();
        let sender = flow.sender();
        for index in 0..(DNS_PARALLEL + 2) {
            let name = format!("name{index}.test");
            assert!(sender.try_send_datagram(to_name(&name, bench.echo.port(), b"x")).unwrap());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(bench.lookups.load(Ordering::SeqCst), DNS_PARALLEL);
    }
    #[tokio::test]
    async fn legacy_system_name_cache_evicts_old_entries_without_wedging_the_udp_flow() {
        tokio::time::timeout(Duration::from_secs(15),async {
            let bench=bench(Duration::ZERO).await;
            let mut flow=bench.client.open(FlowKind::Udp,vec![]).await.unwrap();
            for index in 0..DNS_CACHE_ENTRIES {
                assert!(flow.sender().try_send_datagram(to_name(&format!("name{index}.test"),bench.echo.port(),b"fill")).unwrap());
                assert!(flow.recv().await.unwrap().unwrap().ends_with(b"fill"));
            }
            assert_eq!(bench.lookups.load(Ordering::SeqCst),DNS_CACHE_ENTRIES);
            for (name,expected) in [("name0.test".to_owned(),DNS_CACHE_ENTRIES),(format!("name{DNS_CACHE_ENTRIES}.test"),DNS_CACHE_ENTRIES+1),("name0.test".to_owned(),DNS_CACHE_ENTRIES+2)] {
                assert!(flow.sender().try_send_datagram(to_name(&name,bench.echo.port(),b"reuse")).unwrap());
                assert!(flow.recv().await.unwrap().unwrap().ends_with(b"reuse"));
                assert_eq!(bench.lookups.load(Ordering::SeqCst),expected);
            }
        }).await.unwrap();
    }

}
