//! One local SOCKS entry and independent SSH route per marked app.
//! Desktop routes carry TCP and UDP for the life of the tunnel. Android's
//! UDP-only adapter keeps its on-demand lifecycle.
//! Listener order is stable across failures. Never shift a UID to its neighbour.
use super::*;
use std::sync::{
    atomic::{AtomicBool, AtomicU16},
    Mutex,
};
use std::time::Instant;

#[derive(Default)]
struct State {
    handle: Option<EmbeddedTunnelHandle>,
    retired: (u64, u64),
    error: Option<String>,
}
impl State {
    fn totals(&self) -> (u64, u64) {
        let (rx, tx) = self
            .handle
            .as_ref()
            .map(EmbeddedTunnelHandle::traffic_totals)
            .unwrap_or_default();
        (
            self.retired.0.saturating_add(rx),
            self.retired.1.saturating_add(tx),
        )
    }
}

pub const MAX_APP_SESSIONS: usize = 8;

#[derive(Default)]
struct Slot {
    // The local listener outlives each individual SSH and its fallback flows.
    #[cfg(any(windows, target_os = "macos"))]
    usage: Arc<app_usage::Counter>,
    persistent: bool,
    activity: Mutex<Option<Instant>>,
    worker: std::sync::OnceLock<thread::Thread>,
    changed: tokio::sync::Notify,
    port: AtomicU16,
    game: bool,
    queue: Arc<secret_tunnel_mux::AppQueue>,
    state: Mutex<State>,
    stopped: AtomicBool,
    endpoint: std::sync::Mutex<Option<(Endpoint, Arc<TrafficCounters>)>>,
}

#[derive(Clone)]
pub struct PriorityUdpRouter(Arc<Vec<Slot>>);

impl Default for PriorityUdpRouter {
    fn default() -> Self {
        Self::with_port(0)
    }
}

impl PriorityUdpRouter {
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) fn usage(&self, index: usize) -> Arc<app_usage::Counter> {
        self.0[index].usage.clone()
    }

    pub(super) fn activity(&self, index: usize) {
        let slot = &self.0[index];
        if !slot.persistent {
            slot.touch();
        }
    }
    pub(super) async fn acquire(&self, index: usize) -> Option<(Endpoint, Arc<TrafficCounters>)> {
        let slot = &self.0[index];
        self.activity(index);
        let changed = slot.changed.notified();
        if let Some(route) = slot.endpoint.lock().unwrap().as_ref() {
            // A failed endpoint may still be awaiting retirement by the worker.
            return route.0.error().is_none().then(|| route.clone());
        }
        if slot.state.lock().unwrap().error.is_none() {
            // Bound the first request even for a black-holed route.
            let _ = tokio::time::timeout(Duration::from_secs(3), changed).await;
        }
        self.active(index)
    }

    // Polled alongside the main relay. Keep forwarding over the main SSH
    // until the peer actually accepts a replacement UDP flow.
    #[cfg(any(windows, target_os = "macos"))]
    pub(super) async fn recover_udp(
        &self,
        index: usize,
    ) -> ((Endpoint, Arc<TrafficCounters>), secret_tunnel_mux::Flow) {
        let mut delay = Duration::from_secs(1);
        loop {
            let changed = self.0[index].changed.notified();
            if let Some(route) = self.active(index) {
                if let Ok(flow) = route.0.open(FlowKind::Udp, Vec::new()).await {
                    return (route, flow);
                }
                tokio::select! {
                    _ = changed => {},
                    _ = tokio::time::sleep(delay) => {},
                }
                delay = (delay * 2).min(Duration::from_secs(15));
            } else {
                changed.await;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn mock_route(&self, index: usize, ep: Endpoint) {
        *self.0[index].endpoint.lock().unwrap() = Some((ep, Arc::new(TrafficCounters::default())));
        self.0[index].changed.notify_waiters();
    }
    #[cfg(test)]
    pub(super) fn demanded(&self, index: usize) -> bool {
        !self.0[index].remaining().is_zero()
    }

    pub fn with_port(port: u16) -> Self {
        Self::new(&[false], &[port]).unwrap()
    }

    pub fn new(games: &[bool], ports: &[u16]) -> Result<Self, String> {
        Self::build(games, ports, cfg!(any(windows, target_os = "macos")))
    }

    pub(super) fn build(games: &[bool], ports: &[u16], persistent: bool) -> Result<Self, String> {
        if games.is_empty() || games.len() > MAX_APP_SESSIONS {
            return Err(format!(
                "Выберите от 1 до {MAX_APP_SESSIONS} приложений для отдельных SSH."
            ));
        }
        let queue = Arc::new(secret_tunnel_mux::AppQueue::default());
        Ok(Self(Arc::new(
            games
                .iter()
                .enumerate()
                .map(|(i, &game)| Slot {
                    persistent,
                    game,
                    queue: queue.clone(),
                    port: AtomicU16::new(ports.get(i).copied().unwrap_or_default()),
                    ..Default::default()
                })
                .collect(),
        )))
    }

    pub(super) fn reserve(
        &self,
        main: &SocksReservation,
        startup: &StartupTrace,
    ) -> Result<Vec<SocksReservation>, String> {
        let ip = main
            .socket
            .as_ref()
            .unwrap()
            .local_addr()
            .map_err(|e| e.to_string())?
            .ip();
        self.0
            .iter()
            .map(|slot| {
                let port = slot.port.load(Ordering::Relaxed);
                let listener = reserve_socks((ip, port).into(), startup.socket(port, None, None))
                    .map_err(|e| format!("SOCKS приложения: {e}"))?;
                slot.port.store(
                    listener
                        .socket
                        .as_ref()
                        .unwrap()
                        .local_addr()
                        .map_err(|e| e.to_string())?
                        .port(),
                    Ordering::Relaxed,
                );
                Ok(listener)
            })
            .collect()
    }

    pub(super) fn manage_downloads(&self, transport: &Endpoint) {
        transport.manage_downloads(self.0[0].queue.clone());
    }

    pub fn attach(&self, handle: &EmbeddedTunnelHandle) {
        self.0[0].attach(handle);
    }

    pub(super) fn active(&self, index: usize) -> Option<(Endpoint, Arc<TrafficCounters>)> {
        self.0
            .get(index)?
            .endpoint
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(ep, _)| ep.error().is_none())
            .cloned()
    }

    pub fn start(
        &self,
        server: &EmbeddedServer,
        logs: Arc<std::sync::Mutex<Vec<String>>>,
        options: &EmbeddedOptions,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> AppSessions {
        let mut group = AppSessions {
            router: self.clone(),
            ports: vec![],
            workers: vec![],
        };
        let mut app = options.clone();
        app.priority_udp = None;
        app.on_exit = None;
        // Mobile removes decrypted key files as soon as the primary VPN starts.
        let mut keys = std::collections::HashMap::new();
        for hop in std::iter::once(server).chain(options.jumps.iter().map(|j| &j.server)) {
            if let Ok(key) = load_identity(hop) {
                keys.insert(hop.key_path.clone(), key);
            }
        }
        app.app_keys = Some(Arc::new(keys));
        for (index, slot) in self.0.iter().enumerate() {
            if cancelled() {
                break;
            }
            group.ports.push(slot.port.load(Ordering::Relaxed));
            let (router, server, logs, mut app) =
                (self.clone(), server.clone(), logs.clone(), app.clone());
            slot.tune(&mut app);
            group.workers.push(thread::spawn(move || {
                router.0[index].supervise(server, logs, app);
            }));
        }
        group
    }
}

const APP_IDLE: Duration = Duration::from_secs(60);

impl Slot {
    fn remaining(&self) -> Duration {
        if self.persistent {
            return Duration::MAX;
        }
        self.activity
            .lock()
            .unwrap()
            .map(|t| APP_IDLE.saturating_sub(t.elapsed()))
            .unwrap_or_default()
    }
    fn touch(&self) {
        let mut last = self.activity.lock().unwrap();
        let wake = last.is_none_or(|t| t.elapsed() >= APP_IDLE);
        *last = Some(Instant::now());
        if wake {
            if let Some(worker) = self.worker.get() {
                worker.unpark();
            }
        }
    }

    fn supervise(
        &self,
        server: EmbeddedServer,
        logs: Arc<Mutex<Vec<String>>>,
        mut options: EmbeddedOptions,
    ) {
        let _ = self.worker.set(thread::current());
        let stopped = || self.stopped.load(Ordering::Acquire);
        let mut delay = Duration::from_secs(1);
        while !stopped() {
            if self.remaining().is_zero() {
                self.state.lock().unwrap().error = None;
                delay = Duration::from_secs(1);
                thread::park();
                continue;
            }
            // Exit runs just before the terminal outcome is sent. Give each
            // attempt its own flag so a late callback cannot retire a successor.
            let exited = Arc::new(AtomicBool::new(false));
            let signal = exited.clone();
            let worker = thread::current();
            options.on_exit = Some(Arc::new(move |_| {
                signal.store(true, Ordering::Release);
                worker.unpark();
            }));
            let error = match start_priority_udp_transport(
                server.clone(),
                logs.clone(),
                options.clone(),
                &stopped,
            ) {
                Ok(handle) => {
                    let since = Instant::now();
                    self.attach(&handle);
                    {
                        let mut state = self.state.lock().unwrap();
                        state.handle = Some(handle);
                        state.error = None;
                    }
                    self.changed.notify_waiters();
                    while !stopped() && !exited.load(Ordering::Acquire) {
                        let remaining = self.remaining();
                        if remaining.is_zero() {
                            break;
                        }
                        if self.persistent {
                            // Only shutdown or a transport exit needs to wake us.
                            thread::park();
                        } else {
                            thread::park_timeout(remaining);
                        }
                    }
                    let idle = !exited.load(Ordering::Acquire);
                    *self.endpoint.lock().unwrap() = None;
                    let handle = {
                        let mut state = self.state.lock().unwrap();
                        if !idle {
                            state.error = Some("Соединение прервано".into());
                        }
                        state.retired = state.totals();
                        state.handle.take().unwrap()
                    };
                    self.changed.notify_waiters();
                    let reason = handle
                        .try_wait()
                        .unwrap_or_else(|| "Соединение прервано".into());
                    handle.stop();
                    if idle {
                        continue;
                    }
                    if since.elapsed() >= Duration::from_secs(30) {
                        delay = Duration::from_secs(1);
                    }
                    reason
                }
                Err(error) => error,
            };
            if stopped() {
                break;
            }
            self.state.lock().unwrap().error = Some(error);
            self.changed.notify_waiters();
            let retry = Instant::now() + delay;
            while !stopped() && Instant::now() < retry {
                thread::park_timeout(retry.saturating_duration_since(Instant::now()));
            }
            delay = (delay * 2).min(Duration::from_secs(15));
        }
    }

    fn attach(&self, handle: &EmbeddedTunnelHandle) {
        handle.transport.monitor_app_udp(self.queue.clone(), self.game);
        *self.endpoint.lock().unwrap() = Some((handle.transport.clone(), handle.counters.clone()));
    }

    fn tune(&self, app: &mut EmbeddedOptions) {
        // Preserve the full receive window for media bursts. Limit buffering
        // only on dedicated game sessions, including their intermediate hops.
        if self.game {
            app.ssh_tuning.channel_buffer_messages = app.ssh_tuning.channel_buffer_messages.min(8);
            app.ssh_tuning.channel_receive_window_bytes =
                app.ssh_tuning.channel_receive_window_bytes.min(1024 * 1024);
        }
    }
}

pub struct AppSessions {
    pub ports: Vec<u16>,
    router: PriorityUdpRouter,
    workers: Vec<thread::JoinHandle<()>>,
}
impl AppSessions {
    /// Application payload (including main-SSH fallback) and flow count,
    /// in listener order. Never add these to transport totals.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn listener_usage(&self) -> Vec<(u64, u64, u64)> {
        self.router.0.iter().map(|slot| slot.usage.totals()).collect()
    }

    pub fn connected(&self) -> usize {
        self.router
            .0
            .iter()
            .filter(|s| s.state.lock().unwrap().handle.is_some())
            .count()
    }
    pub fn with_active<T>(&self, f: impl FnOnce(&EmbeddedTunnelHandle) -> T) -> Option<T> {
        for slot in self.router.0.iter() {
            let state = slot.state.lock().unwrap();
            if let Some(h) = &state.handle {
                return Some(f(h));
            }
        }
        None
    }
    pub fn try_wait(&self) -> Option<String> {
        self.router
            .0
            .iter()
            .find_map(|s| s.state.lock().unwrap().error.clone())
    }
    pub fn app_bytes(&self) -> Vec<(u64, u64)> {
        self.router
            .0
            .iter()
            .map(|s| s.state.lock().unwrap().totals())
            .collect()
    }
    #[cfg(all(debug_assertions, feature = "dbd-qa"))]
    pub fn qa_sample(&self) {
        for (i, slot) in self.router.0.iter().enumerate() {
            let state = slot.state.lock().unwrap();
            let (rx, tx) = state.totals();
            let id = i as u64 + 1;
            secret_tunnel_mux::dbd_qa::record("slot", [
                id, slot.game as u64, state.handle.is_some() as u64,
                state.error.is_some() as u64, rx, tx,
            ]);
            if let Some(h) = &state.handle {
                secret_tunnel_mux::dbd_qa::sample(id, h.transport_stats());
            }
        }
    }
    pub fn traffic_totals(&self) -> (u64, u64) {
        self.router
            .0
            .iter()
            .map(|s| s.state.lock().unwrap().totals())
            .fold((0, 0), |(a, b), (x, y)| {
                (a.saturating_add(x), b.saturating_add(y))
            })
    }
    pub fn stop(self) {
        drop(self);
    }
}
impl Drop for AppSessions {
    fn drop(&mut self) {
        for slot in self.router.0.iter() {
            slot.stopped.store(true, Ordering::Release);
        }
        for worker in &self.workers {
            worker.thread().unpark();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

// Poll registered listeners without a permanent task per application.
pub(super) async fn accept(
    listeners: &[SocksListener],
    next: &mut usize,
) -> (
    std::io::Result<(TcpStream, std::net::SocketAddr, Option<SocksTrace>)>,
    Option<usize>,
) {
    use std::task::Poll;
    std::future::poll_fn(|cx| {
        for n in 0..listeners.len() {
            let i = (*next + n) % listeners.len();
            if let Poll::Ready(conn) = listeners[i].socket.as_ref().unwrap().poll_accept(cx) {
                *next = (i + 1) % listeners.len();
                return Poll::Ready((conn.map(|(stream, peer)| (stream, peer, None)), Some(i)));
            }
        }
        Poll::Pending
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn idle_listener_wakes_and_keeps_its_index() {
        let startup = StartupTrace::new(Default::default(), true);
        let listeners: Vec<_> = (0..2)
            .map(|_| {
                listen_socks(
                    reserve_socks(
                        "127.0.0.1:0".parse().unwrap(),
                        startup.socket(0, None, None),
                    )
                    .unwrap(),
                )
                .unwrap()
            })
            .collect();
        let mut next = 0;
        for i in [1, 1, 0] {
            let addr = listeners[i].local_addr().unwrap();
            let client = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(10)).await;
                TcpStream::connect(addr).await.unwrap()
            });
            let (conn, index) =
                tokio::time::timeout(Duration::from_secs(2), accept(&listeners, &mut next))
                    .await
                    .unwrap();
            assert_eq!(index, Some(i));
            assert_eq!(conn.unwrap().1, client.await.unwrap().local_addr().unwrap());
        }
    }

    #[tokio::test]
    async fn on_demand_failure_falls_back_without_waiting_and_activity_expires() {
        let router = PriorityUdpRouter::build(&[false], &[], false).unwrap();
        let slot = &router.0[0];
        slot.state.lock().unwrap().error = Some("offline".into());
        assert!(
            tokio::time::timeout(Duration::from_millis(100), router.acquire(0))
                .await
                .unwrap()
                .is_none()
        );
        assert!(router.demanded(0));
        *slot.activity.lock().unwrap() = Some(Instant::now() - APP_IDLE);
        assert!(!router.demanded(0));
        router.activity(0);
        assert!(router.demanded(0));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    async fn desktop_routes_are_demanded_before_traffic_and_after_idle_or_failure() {
        let router = PriorityUdpRouter::new(&[false, true], &[]).unwrap();
        for (i, slot) in router.0.iter().enumerate() {
            assert!(router.demanded(i));
            *slot.activity.lock().unwrap() = Some(Instant::now() - APP_IDLE);
            slot.state.lock().unwrap().error = Some("offline".into());
            assert!(router.acquire(i).await.is_none());
            assert!(router.demanded(i));
        }
    }

    #[test]
    fn one_listener_per_app_and_independent_tuning() {
        let router = PriorityUdpRouter::new(&[false, true], &[]).unwrap();
        let startup = StartupTrace::new(Default::default(), true);
        let main = reserve_socks(
            "127.0.0.1:0".parse().unwrap(),
            startup.socket(0, None, None),
        )
        .unwrap();
        let listeners = router.reserve(&main, &startup).unwrap();
        assert_ne!(listeners[0].trace.port, listeners[1].trace.port);
        let mut media = EmbeddedOptions::default();
        let mut game = media.clone();
        router.0[0].tune(&mut media);
        router.0[1].tune(&mut game);
        assert!(game.ssh_tuning.channel_buffer_messages < media.ssh_tuning.channel_buffer_messages);
        assert!(PriorityUdpRouter::new(&[false; MAX_APP_SESSIONS + 1], &[]).is_err());
    }
}
