//! One local UDP-only SOCKS entry and independent SSH route per marked app.
//! Listener order is stable across failures. Never shift a UID to its neighbour.
use super::*;
use std::sync::atomic::AtomicU16;

pub const MAX_APP_SESSIONS: usize = 8;

#[derive(Default)]
struct Slot {
    port: AtomicU16,
    game: bool,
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
    pub fn with_port(port: u16) -> Self {
        Self::new(&[false], &[port]).unwrap()
    }

    pub fn new(games: &[bool], ports: &[u16]) -> Result<Self, String> {
        if games.is_empty() || games.len() > MAX_APP_SESSIONS {
            return Err(format!(
                "Выберите от 1 до {MAX_APP_SESSIONS} приложений для отдельных SSH."
            ));
        }
        Ok(Self(Arc::new(
            games
                .iter()
                .enumerate()
                .map(|(i, &game)| Slot {
                    game,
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
                    .map_err(|e| format!("SOCKS UDP приложения: {e}"))?;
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
        let mut group = AppSessions::default();
        // Keep the fan-out below typical SSH unauthenticated connection limits.
        for batch in self.0.chunks(3) {
            if cancelled() {
                break;
            }
            std::thread::scope(|scope| {
                let jobs = batch
                    .iter()
                    .map(|slot| {
                        let logs = logs.clone();
                        scope.spawn(move || {
                            let mut app = options.clone();
                            app.on_exit = None;
                            app.priority_udp = None;
                            slot.tune(&mut app);
                            start_priority_udp_transport(server.clone(), logs, app, cancelled)
                        })
                    })
                    .collect::<Vec<_>>();
                for (slot, job) in batch.iter().zip(jobs) {
                    group.ports.push(slot.port.load(Ordering::Relaxed));
                    match job
                        .join()
                        .unwrap_or_else(|_| Err("Ошибка запуска SSH приложения".into()))
                    {
                        Ok(handle) => {
                            slot.attach(&handle);
                            group.handles.push(handle);
                        }
                        Err(e) => {
                            super::super::log_line(
                                &logs,
                                format!("UDP приложения через основной SSH: {e}"),
                            );
                            group.error.get_or_insert(e);
                        }
                    }
                }
            });
        }
        group
    }
}

impl Slot {
    fn attach(&self, handle: &EmbeddedTunnelHandle) {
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

#[derive(Default)]
pub struct AppSessions {
    pub ports: Vec<u16>,
    pub handles: Vec<EmbeddedTunnelHandle>,
    pub error: Option<String>,
}

impl AppSessions {
    pub fn connected(&self) -> usize {
        self.handles
            .iter()
            .filter(|h| h.try_wait().is_none())
            .count()
    }
    pub fn try_wait(&self) -> Option<String> {
        self.error
            .clone()
            .or_else(|| self.handles.iter().find_map(EmbeddedTunnelHandle::try_wait))
    }
    pub fn traffic_totals(&self) -> (u64, u64) {
        self.handles
            .iter()
            .map(EmbeddedTunnelHandle::traffic_totals)
            .fold((0, 0), |(a, b), (x, y)| {
                (a.saturating_add(x), b.saturating_add(y))
            })
    }
    pub fn stop(self) {
        for h in &self.handles {
            let _ = h.stop_tx.send(true);
        }
        for h in self.handles {
            h.stop();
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
