//! Strict, bounded DNS-over-TLS; the exchange multiplexes IDs on a reused connection.
use hickory_resolver::{
    config::{ConnectionConfig, ResolverOpts},
    net::{
        runtime::TokioRuntimeProvider,
        xfer::{DnsExchange, DnsHandle, FirstAnswer},
        NetError,
    },
    proto::op::{DnsRequest, DnsRequestOptions, Message, MessageType, OpCode},
    ConnectionProvider, PoolContext, TlsConfig,
};
use secret_tunnel_mux::dns::DnsPolicy;
use std::{
    io,
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, Semaphore};

const LIMIT: usize = 64;
const TIMEOUT: Duration = Duration::from_secs(3);
struct State {
    generation: u64,
    connection: Option<DnsExchange<TokioRuntimeProvider>>,
    retry_at: Option<Instant>,
    error: String,
}
struct Inner {
    // The provider owns its background JoinSet; dropping it closes the exchange.
    provider: TokioRuntimeProvider,
    ip: IpAddr,
    config: ConnectionConfig,
    context: PoolContext,
    state: Mutex<State>,
    permits: Arc<Semaphore>,
}
#[derive(Clone)]
pub(crate) struct Client(Arc<Inner>);
impl Client {
    pub(crate) fn new(policy: &DnsPolicy, tls: TlsConfig) -> io::Result<Self> {
        policy.validate().map_err(io::Error::other)?;
        let dot = policy
            .tls
            .as_ref()
            .ok_or_else(|| io::Error::other("DoT not configured"))?;
        let mut config = ConnectionConfig::tls(Arc::from(dot.server_name.as_str()));
        config.port = dot.port;
        let mut options = ResolverOpts::default();
        options.timeout = Duration::from_secs(2);
        options.max_active_requests = LIMIT;
        Ok(Self(Arc::new(Inner {
            provider: TokioRuntimeProvider::default(),
            ip: policy.resolver.into(),
            config,
            context: PoolContext::new(options, tls),
            state: Mutex::new(State {
                generation: 0,
                connection: None,
                retry_at: None,
                error: String::new(),
            }),
            permits: Arc::new(Semaphore::new(LIMIT)),
        })))
    }
    async fn connection(&self) -> io::Result<(u64, DnsExchange<TokioRuntimeProvider>)> {
        let mut state = self.0.state.lock().await;
        if let Some(connection) = &state.connection {
            return Ok((state.generation, connection.clone()));
        }
        if state.retry_at.is_some_and(|at| at > Instant::now()) {
            return Err(io::Error::other(state.error.clone()));
        }
        let future = self
            .0
            .provider
            .new_connection(self.0.ip, &self.0.config, &self.0.context)
            .map_err(io::Error::other)?;
        match future.await {
            Ok(connection) => {
                state.generation = state.generation.wrapping_add(1);
                state.connection = Some(connection.clone());
                state.retry_at = None;
                Ok((state.generation, connection))
            }
            Err(error) => {
                state.error = format!("DoT TLS: {error}");
                state.retry_at = Some(Instant::now() + Duration::from_secs(1));
                Err(io::Error::other(state.error.clone()))
            }
        }
    }
    pub(crate) async fn exchange_udp(&self, packet: &[u8]) -> io::Result<Vec<u8>> {
        let query = Message::from_vec(packet).map_err(io::Error::other)?;
        let limit = query
            .edns
            .as_ref()
            .map(|edns| edns.max_payload() as usize)
            .unwrap_or(512)
            .clamp(512, 65507 - 262);
        let response = self.exchange(packet).await?;
        if response.len() <= limit {
            return Ok(response);
        }
        // TLS resolvers can send more than a UDP client advertised. Return TC so
        // that the client retries via captured TCP/53, which also uses strict TLS.
        let mut truncated = Message::from_vec(&response).map_err(io::Error::other)?;
        truncated.metadata.truncation = true;
        truncated.metadata.authentic_data = false;
        truncated.answers.clear();
        truncated.authorities.clear();
        truncated.additionals.clear();
        truncated.signature = None;
        if let Some(edns) = truncated.edns.take() {
            let mut minimal = hickory_resolver::proto::op::Edns::new();
            minimal
                .set_max_payload(limit as u16)
                .set_rcode_high(edns.rcode_high())
                .set_version(edns.version());
            truncated.edns = Some(minimal);
        }
        let bytes = truncated.to_vec().map_err(io::Error::other)?;
        if bytes.len() > limit {
            return Err(io::Error::other("DoT truncated response exceeds UDP limit"));
        }
        Ok(bytes)
    }
    pub(crate) async fn exchange(&self, packet: &[u8]) -> io::Result<Vec<u8>> {
        let _permit = self
            .0
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| io::Error::other("DoT request capacity reached"))?;
        if packet.len() > u16::MAX as usize {
            return Err(io::Error::other("DNS message too large"));
        }
        let message = Message::from_vec(packet).map_err(io::Error::other)?;
        // Signed wire messages cannot be reserialized or have their ID changed.
        // They are rejected explicitly; they never fall back to plaintext.
        if message.metadata.message_type != MessageType::Query
            || message.metadata.op_code != OpCode::Query
            || message.queries.len() != 1
            || message.signature.is_some()
            || message
                .additionals
                .iter()
                .any(|r| r.record_type() == hickory_resolver::proto::rr::RecordType::SIG)
        {
            return Err(io::Error::other(
                "DoT supports ordinary unsigned DNS queries only",
            ));
        }
        let id = message.metadata.id.to_be_bytes();
        let request = DnsRequest::new(message, DnsRequestOptions::default());
        tokio::time::timeout(TIMEOUT, async {
            for attempt in 0..2 {
                let (generation, connection) = self.connection().await?;
                match connection.send(request.clone()).first_answer().await {
                    Ok(response) => {
                        let mut bytes = response.into_buffer();
                        if bytes.len() < 12 {
                            return Err(io::Error::other("Invalid DoT response"));
                        }
                        bytes[..2].copy_from_slice(&id);
                        return Ok(bytes);
                    }
                    Err(error) => {
                        let broken = matches!(
                            error,
                            NetError::ConnectionClosed | NetError::NoConnections | NetError::Io(_)
                        );
                        if broken {
                            let mut state = self.0.state.lock().await;
                            // A late failure from a retired stream cannot evict its replacement.
                            if state.generation == generation {
                                state.connection = None;
                            }
                        }
                        if !broken || attempt == 1 {
                            return Err(io::Error::other(format!("DoT: {error}")));
                        }
                    }
                }
            }
            unreachable!()
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "DoT timeout"))?
    }
}

#[cfg(test)]
mod tests;
