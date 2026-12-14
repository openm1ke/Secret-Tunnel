//! One bounded resolver per SSH exit session, shared by its TCP and UDP flows.
use futures_util::{
    future::{BoxFuture, WeakShared},
    FutureExt,
};
use hickory_resolver::{
    config::{LookupIpStrategy, NameServerConfig, ResolveHosts, ResolverConfig},
    net::runtime::TokioRuntimeProvider,
    TokioResolver,
};
use secret_tunnel_mux::dns::{DnsPolicy, DomainDns};
use std::{
    collections::HashMap,
    io,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Semaphore;

pub(crate) const LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_LOOKUPS: usize = 64;
const CACHE_ENTRIES: u64 = 128;
type Answer = Result<Vec<IpAddr>, String>;
type Query = BoxFuture<'static, Answer>;

#[derive(Clone)]
enum Backend {
    System,
    Selected(TokioResolver),
}
struct Inner {
    backend: Backend,
    permits: Arc<Semaphore>,
    // Weak entries coalesce live queries, never extend a DNS TTL or retain errors.
    pending: Mutex<HashMap<String, WeakShared<Query>>>,
    dot: Option<crate::dot::Client>,
}
#[derive(Clone)]
pub(crate) struct Resolver(Arc<Inner>);
impl Resolver {
    pub(crate) fn new(policy: DnsPolicy) -> io::Result<Self> {
        policy.validate().map_err(io::Error::other)?;
        match policy.domains {
            DomainDns::System => Ok(Self::with_backend(Backend::System)),
            DomainDns::Selected => Self::selected_policy(&policy, CACHE_ENTRIES),
        }
    }
    fn with_backend(backend: Backend) -> Self {
        Self(Arc::new(Inner {
            backend,
            permits: Arc::new(Semaphore::new(MAX_LOOKUPS)),
            pending: Mutex::new(HashMap::new()),
            dot: None,
        }))
    }
    #[cfg(test)]
    fn selected(endpoint: SocketAddr, cache: u64) -> io::Result<Self> {
        Self::selected_at(&DnsPolicy::default(), endpoint, cache)
    }
    fn selected_policy(policy: &DnsPolicy, cache: u64) -> io::Result<Self> {
        Self::selected_at(policy, policy.endpoint(), cache)
    }
    fn selected_at(policy: &DnsPolicy, endpoint: SocketAddr, cache: u64) -> io::Result<Self> {
        let tls = if policy.tls.is_some() {
            Some(hickory_resolver::TlsConfig::new().map_err(io::Error::other)?)
        } else {
            None
        };
        Self::selected_with_tls(policy, endpoint, cache, tls)
    }
    pub(crate) fn selected_with_tls(
        policy: &DnsPolicy,
        endpoint: SocketAddr,
        cache: u64,
        tls: Option<hickory_resolver::TlsConfig>,
    ) -> io::Result<Self> {
        let mut server = match &policy.tls {
            Some(tls) => NameServerConfig::tls(endpoint.ip(), Arc::from(tls.server_name.as_str())),
            None => NameServerConfig::udp_and_tcp(endpoint.ip()),
        };
        for connection in &mut server.connections {
            connection.port = policy
                .tls
                .as_ref()
                .map(|tls| tls.port)
                .unwrap_or(endpoint.port());
        }
        let mut builder = TokioResolver::builder_with_config(
            ResolverConfig::from_name_servers(vec![server]),
            TokioRuntimeProvider::default(),
        );
        let opts = builder.options_mut();
        opts.timeout = Duration::from_secs(2);
        opts.attempts = 1;
        opts.cache_size = cache;
        opts.positive_min_ttl = None;
        opts.negative_min_ttl = None;
        opts.positive_max_ttl = Some(Duration::from_secs(300));
        opts.negative_max_ttl = Some(Duration::from_secs(30));
        opts.use_hosts_file = ResolveHosts::Never;
        opts.ip_strategy = LookupIpStrategy::Ipv4AndIpv6;
        opts.num_concurrent_reqs = 1;
        opts.max_active_requests = MAX_LOOKUPS * 2;
        let dot = match tls {
            Some(tls) => {
                builder = builder.with_tls_config(tls.config.clone());
                Some(crate::dot::Client::new(policy, tls)?)
            }
            None => None,
        };
        let resolver = builder.build().map_err(io::Error::other)?;
        let mut result = Self::with_backend(Backend::Selected(resolver));
        Arc::get_mut(&mut result.0).unwrap().dot = dot;
        Ok(result)
    }
    pub(crate) fn dot(&self) -> Option<crate::dot::Client> {
        self.0.dot.clone()
    }
    pub(crate) fn selected_mode(&self) -> bool {
        matches!(self.0.backend, Backend::Selected(_))
    }
    pub(crate) async fn lookup(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        if host.is_empty()
            || host.strip_suffix('.').unwrap_or(host).len() > 253
            || host
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid DNS name",
            ));
        }
        // System lookup keeps its search/hosts semantics; selected DNS never reads
        // resolv.conf or adds local search suffixes. The two backends never fall back.
        let key = if self.selected_mode() {
            format!(
                "{}.",
                host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
            )
        } else {
            host.to_owned()
        };
        let query = {
            let mut pending = self.0.pending.lock().unwrap();
            pending.retain(|_, weak| weak.upgrade().is_some_and(|query| query.peek().is_none()));
            if let Some(query) = pending
                .get(&key)
                .and_then(WeakShared::upgrade)
                .filter(|query| query.peek().is_none())
            {
                query
            } else {
                if pending.len() >= MAX_LOOKUPS {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "DNS lookup capacity reached",
                    ));
                }
                let backend = self.0.backend.clone();
                let permits = self.0.permits.clone();
                let name = key.clone();
                let query = async move {
                    let permit = permits
                        .try_acquire_owned()
                        .map_err(|_| "DNS lookup capacity reached".to_owned())?;
                    let result = tokio::time::timeout(LOOKUP_TIMEOUT, async move {
                        match backend {
                            Backend::Selected(resolver) => {
                                let _permit = permit;
                                let answer = resolver
                                    .lookup_ip(name)
                                    .await
                                    .map_err(|e| format!("Selected DNS: {e}"))?;
                                Ok(answer.iter().take(8).collect::<Vec<_>>())
                            }
                            Backend::System => {
                                // Cancellation of the caller must not release capacity
                                // while getaddrinfo is still running on a blocking worker.
                                tokio::task::spawn_blocking(move || {
                                    let _permit = permit;
                                    (name.as_str(), 0)
                                        .to_socket_addrs()
                                        .map(|all| all.map(|a| a.ip()).take(8).collect::<Vec<_>>())
                                        .map_err(|e| format!("System DNS: {e}"))
                                })
                                .await
                                .map_err(|e| e.to_string())?
                            }
                        }
                    })
                    .await
                    .map_err(|_| "DNS timeout".to_owned())??;
                    // Filtering resolvers use unspecified addresses as sinkholes.
                    // Connecting to them can reach a service on the VPS itself.
                    if result.iter().any(|ip| {
                        ip.is_unspecified() || matches!(ip, IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some_and(|v4|v4.is_unspecified()))
                    }) {
                        Err("DNS blocked destination (unspecified address)".into())
                    } else if result.is_empty() {
                        Err("DNS returned no addresses".into())
                    } else {
                        Ok(result)
                    }
                }
                .boxed()
                .shared();
                pending.insert(key, query.downgrade().unwrap());
                query
            }
        };
        query
            .await
            .map(|ips| {
                ips.into_iter()
                    .map(|ip| SocketAddr::new(ip, port))
                    .collect()
            })
            .map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests;
