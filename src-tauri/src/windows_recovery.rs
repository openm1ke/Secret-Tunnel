use crate::{connection_checks::Checks, Phase, TunnelRuntime};
use serde::Serialize;
use std::{
    net::{IpAddr, SocketAddr},
    ptr,
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    NetworkManagement::IpHelper::{GetBestInterfaceEx, GetBestRoute2, MIB_IPFORWARD_ROW2},
    Networking::WinSock::{
        AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR_IN,
        SOCKADDR_IN6, SOCKADDR_IN6_0, SOCKADDR_INET,
    },
    System::{SystemInformation::GetTickCount64, WindowsProgramming::QueryUnbiasedInterruptTime},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Cause {
    Resume,
    RouteChanged,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    WaitingSsh,
    Checking,
    Confirmed,
    UdpUnconfirmed,
    Unconfirmed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub(crate) struct Status {
    cause: Cause,
    stage: Stage,
}

#[derive(Default)]
pub(crate) struct Monitor {
    generation: u64,
    sampled_at: Option<Instant>,
    sleep_ms: Option<u64>,
    path: Option<(SocketAddr, Option<Route>)>,
    recovery: Option<Recovery>,
    handoff: Option<Handoff>,
}

// A route change alone does not mean the existing SSH session is unusable.
// Only act on sustained, unanswered mux traffic on that same runtime.
struct Handoff {
    owner: Arc<Checks>,
    expires: Instant,
    progress: Progress,
}

#[derive(Default)]
struct Progress {
    frames: Option<(u64, u64)>,
    waiting: Option<Pending>,
}

struct Pending {
    since: Instant,
    flight: u32,
    retrans: u64,
    loss_samples: u8,
}

struct TcpSample {
    flight: Option<u32>,
    retrans: Option<u64>,
    rtt: Duration,
}

impl Progress {
    fn stalled(&mut self, now: Instant, tx: u64, rx: u64, tcp: TcpSample) -> bool {
        let Some((sent, received)) = self.frames.replace((tx, rx)) else {
            return false;
        };
        // A mux write need not produce a reply. Positive TCP evidence is
        // required for an early retry. Missing data leaves normal recovery on.
        let (Some(flight), Some(retrans)) = (tcp.flight, tcp.retrans) else {
            self.waiting = None;
            return false;
        };
        if flight == 0 {
            self.waiting = None;
            return false;
        }
        // ACKs can drain part of a busy upload without a single incoming mux
        // frame. Do not carry losses across progress or counter resets.
        if rx != received || self.waiting.as_ref().is_some_and(|p| {
            flight < p.flight || retrans < p.retrans
        }) {
            self.waiting = None;
        }
        if tx > sent {
            self.waiting.get_or_insert(Pending {
                since: now,
                flight,
                retrans,
                loss_samples: 0,
            });
        }
        let Some(pending) = &mut self.waiting else { return false };
        if retrans > pending.retrans {
            pending.loss_samples = pending.loss_samples.saturating_add(1);
        }
        pending.retrans = retrans;
        pending.flight = flight;
        // A short outage can cause retransmissions on an otherwise healthy
        // socket. Allow several round trips on slower paths before retiring it.
        let grace = Duration::from_secs(3).max(tcp.rtt.saturating_mul(4));
        pending.loss_samples >= 2 && now.duration_since(pending.since) >= grace
    }
}

struct Recovery {
    status: Status,
    next_probe: Instant,
    owner: Option<Arc<Checks>>,
    probing: bool,
    attempts: u8,
}

impl Monitor {
    pub(crate) fn update(
        &mut self,
        generation: u64,
        phase: Phase,
        runtime: Option<&TunnelRuntime>,
        reconnect: bool,
    ) -> (Option<Status>, bool) {
        if self.generation != generation {
            *self = Self { generation, ..Self::default() };
        }
        let now = Instant::now();
        let mut retry_now = false;
        if self.sampled_at.is_none_or(|last| now.duration_since(last) >= Duration::from_millis(500)) {
            self.sampled_at = Some(now);
            let resumed = sleep_elapsed_ms()
                .and_then(|current| self.sleep_ms.replace(current).map(|previous| resumed(previous, current)))
                .unwrap_or(false);
            let peer = runtime.and_then(|session| session.handle.first_peer());
            let peer = peer.or_else(|| self.path.map(|(peer, _)| peer));
            let changed = peer
                .map(|peer| {
                    let route = best_route(peer);
                    path_changed(self.path.replace((peer, route)), peer, route)
                })
                .unwrap_or(false);
            if resumed || changed {
                self.handoff = runtime
                    .filter(|_| {
                        reconnect && changed && phase == Phase::Running
                            && self.path.is_some_and(|(_, route)| route.is_some())
                    })
                    .map(|runtime| Handoff {
                        owner: Arc::clone(&runtime.checks),
                        expires: now + Duration::from_secs(30),
                        progress: Progress::default(),
                    });
                let cause = if resumed || self.recovery.as_ref().is_some_and(|r| {
                    r.status.cause == Cause::Resume && matches!(r.status.stage, Stage::WaitingSsh | Stage::Checking)
                }) {
                    Cause::Resume
                } else {
                    Cause::RouteChanged
                };
                self.recovery = Some(Recovery {
                    status: Status { cause, stage: Stage::WaitingSsh },
                    next_probe: now + Duration::from_millis(750),
                    owner: None,
                    probing: false,
                    attempts: 0,
                });
            }
            if let Some(handoff) = &mut self.handoff {
                if let Some(runtime) = runtime.filter(|r| {
                    reconnect && now < handoff.expires && Arc::ptr_eq(&r.checks, &handoff.owner)
                }) {
                    let stats = runtime.handle.transport_stats();
                    let tcp = runtime.handle.ssh_stats().outer_tcp;
                    let tcp_rtt = Duration::from_micros(tcp.rtt_us.unwrap_or_default().into());
                    let mux_rtt = Duration::from_millis(
                        stats.diagnostics.heartbeat.smoothed_rtt_ms.unwrap_or_default(),
                    );
                    let sample = TcpSample {
                        flight: tcp.bytes_in_flight,
                        retrans: tcp.bytes_retransmitted,
                        rtt: tcp_rtt.max(mux_rtt),
                    };
                    if handoff.progress.stalled(now, stats.frames_tx, stats.frames_rx, sample) {
                        retry_now = true;
                        self.handoff = None;
                    }
                } else {
                    self.handoff = None;
                }
            }
        }
        let status = self.recovery.as_mut().map(|recovery| {
            recovery.advance(now, phase, runtime);
            recovery.status
        });
        (status, retry_now)
    }
}

impl Recovery {
    fn advance(&mut self, now: Instant, phase: Phase, runtime: Option<&TunnelRuntime>) {
        let Some(runtime) = runtime.filter(|_| phase == Phase::Running) else {
            self.owner = None;
            self.probing = false;
            self.attempts = 0;
            self.status.stage = if phase == Phase::Failed { Stage::Unconfirmed } else { Stage::WaitingSsh };
            return;
        };
        if !self.owner.as_ref().is_some_and(|owner| Arc::ptr_eq(owner, &runtime.checks)) {
            self.owner = Some(Arc::clone(&runtime.checks));
            self.attempts = 0;
            self.probing = false;
            self.status.stage = Stage::Checking;
        }
        if self.probing {
            let Some(result) = runtime.checks.recovery_result(true) else {
                return;
            };
            self.probing = false;
            self.next_probe = now + Duration::from_secs(2);
            self.status.stage = match result {
                crate::connection_checks::RecoveryResult::Confirmed => Stage::Confirmed,
                crate::connection_checks::RecoveryResult::UdpUnconfirmed => Stage::UdpUnconfirmed,
                crate::connection_checks::RecoveryResult::Failed if self.attempts < 3 => Stage::Checking,
                crate::connection_checks::RecoveryResult::Failed => Stage::Unconfirmed,
            };
        }
        if self.status.stage == Stage::Checking && now >= self.next_probe {
            match runtime.check_connection() {
                Ok(true) => {
                    self.attempts += 1;
                    self.probing = true;
                }
                // Wait for a check that was already running, then start a fresh one.
                Ok(false) => {}
                Err(_) => self.status.stage = Stage::Unconfirmed,
            }
        }
    }
}

fn resumed(previous_ms: u64, current_ms: u64) -> bool {
    current_ms.saturating_sub(previous_ms) >= 500
}

fn sleep_elapsed_ms() -> Option<u64> {
    let mut awake_100ns = 0;
    // Both counters use the boot clock. Only the biased counter includes sleep.
    if unsafe { QueryUnbiasedInterruptTime(&mut awake_100ns) } == 0 {
        return None;
    }
    Some(unsafe { GetTickCount64() }.saturating_sub(awake_100ns / 10_000))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Route {
    interface: u32,
    gateway: Option<IpAddr>,
    source: Option<IpAddr>,
}

fn path_changed(
    previous: Option<(SocketAddr, Option<Route>)>,
    peer: SocketAddr,
    route: Option<Route>,
) -> bool {
    previous.is_some_and(|(previous_peer, previous_route)| previous_peer == peer && previous_route != route)
}

fn best_route(peer: SocketAddr) -> Option<Route> {
    let (route, source) = best_route_row(peer)?;
    Some(Route { interface: route.InterfaceIndex, gateway: address_ip(&route.NextHop), source: address_ip(&source) })
}

pub(crate) fn socket_address(peer: SocketAddr) -> SOCKADDR_INET {
    match peer {
        SocketAddr::V4(peer) => SOCKADDR_INET {
            Ipv4: SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(peer.ip().octets()) } },
                ..SOCKADDR_IN::default()
            },
        },
        SocketAddr::V6(peer) => SOCKADDR_INET {
            Ipv6: SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_addr: IN6_ADDR { u: IN6_ADDR_0 { Byte: peer.ip().octets() } },
                Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: peer.scope_id() },
                ..SOCKADDR_IN6::default()
            },
        },
    }
}

pub(crate) fn best_route_row(peer: SocketAddr) -> Option<(MIB_IPFORWARD_ROW2, SOCKADDR_INET)> {
    let address = socket_address(peer);
    let mut interface = 0;
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    // Windows requires an interface index for GetBestRoute2. Resolve it for the
    // actual first hop so changes to unrelated interfaces do not trigger probes.
    unsafe {
        if GetBestInterfaceEx(ptr::from_ref(&address).cast(), &mut interface) != 0
            || GetBestRoute2(ptr::null(), interface, ptr::null(), &address, 0, &mut route, &mut source) != 0
        {
            return None;
        }
    }
    Some((route, source))
}

fn address_ip(address: &SOCKADDR_INET) -> Option<IpAddr> {
    // The address family identifies the member initialized by IP Helper.
    unsafe {
        match address.si_family {
            AF_INET => Some(address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes().into()),
            AF_INET6 => Some(address.Ipv6.sin6_addr.u.Byte.into()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tcp(flight: u32, retrans: u64) -> TcpSample {
        TcpSample {
            flight: Some(flight),
            retrans: Some(retrans),
            rtt: Duration::from_millis(70),
        }
    }

    #[test]
    fn route_handoff_requires_unanswered_traffic_and_resets_on_reply() {
        let mut p = Progress::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        assert!(!p.stalled(t, 5, 6, tcp(0, 0)));
        assert!(!p.stalled(at(3000), 5, 6, tcp(0, 0)));
        assert!(!p.stalled(at(3500), 6, 6, tcp(80, 0)));
        assert!(!p.stalled(at(5000), 6, 7, tcp(80, 80)));
        assert!(!p.stalled(at(5500), 7, 7, tcp(80, 80)));
        assert!(!p.stalled(at(8499), 8, 7, tcp(80, 160)));
        assert!(p.stalled(at(8500), 8, 7, tcp(80, 240)));
    }

    #[test]
    fn acknowledged_uploads_and_old_losses_do_not_retire_ssh() {
        let mut p = Progress::default();
        let t = Instant::now();
        for i in 0..15 {
            let flight = if i % 4 == 0 { 0 } else { 800 };
            assert!(!p.stalled(t + Duration::from_secs(i), i, 0, tcp(flight, 600)));
        }
        let missing = TcpSample { flight: None, retrans: None, rtt: Duration::ZERO };
        assert!(!p.stalled(t + Duration::from_secs(16), 16, 0, missing));
        assert!(!p.stalled(t + Duration::from_secs(18), 17, 0, tcp(0, 1600)));
    }

    #[test]
    fn busy_upload_can_drain_partially_and_recover_from_a_single_loss() {
        let mut p = Progress::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        assert!(!p.stalled(t, 0, 0, tcp(0, 0)));
        assert!(!p.stalled(at(500), 1, 0, tcp(800, 0)));
        assert!(!p.stalled(at(1000), 2, 0, tcp(900, 80)));
        assert!(!p.stalled(at(3500), 3, 0, tcp(950, 80)));
        assert!(!p.stalled(at(4000), 4, 0, tcp(400, 160)));
        assert!(!p.stalled(at(4500), 5, 0, tcp(700, 240)));
        assert!(!p.stalled(at(5000), 6, 0, tcp(750, 320)));
        assert!(!p.stalled(at(7000), 7, 0, tcp(350, 320)));
    }

    #[test]
    fn slow_path_gets_four_round_trips_and_inbound_progress_cancels_retry() {
        let mut p = Progress::default();
        let t = Instant::now();
        let slow = |loss| TcpSample { rtt: Duration::from_millis(1200), ..tcp(90, loss) };
        assert!(!p.stalled(t, 0, 0, slow(0)));
        assert!(!p.stalled(t + Duration::from_millis(500), 1, 0, slow(0)));
        assert!(!p.stalled(t + Duration::from_secs(2), 2, 0, slow(90)));
        assert!(!p.stalled(t + Duration::from_secs(5), 2, 0, slow(180)));
        assert!(!p.stalled(t + Duration::from_secs(6), 2, 1, slow(180)));
        assert!(!p.stalled(t + Duration::from_secs(12), 2, 1, slow(270)));
    }

    #[test]
    fn sleep_detection_ignores_clock_resolution_and_reset() {
        assert!(!resumed(1_000, 1_030));
        assert!(!resumed(1_000, 0));
        assert!(resumed(1_000, 8_000));
    }

    #[test]
    fn route_change_tracks_interface_source_loss_and_return_for_same_peer() {
        let peer = "192.0.2.10:22".parse().unwrap();
        let other_peer = "192.0.2.11:22".parse().unwrap();
        let old = Route { interface: 7, gateway: None, source: Some("192.0.2.20".parse().unwrap()) };
        let next = Route { source: Some("192.0.2.21".parse().unwrap()), ..old };
        assert!(!path_changed(None, peer, Some(old)));
        assert!(!path_changed(Some((peer, Some(old))), peer, Some(old)));
        assert!(!path_changed(Some((peer, Some(old))), other_peer, Some(next)));
        assert!(path_changed(Some((peer, Some(old))), peer, Some(next)));
        assert!(path_changed(Some((peer, Some(old))), peer, Some(Route { interface: 8, ..old })));
        assert!(path_changed(Some((peer, Some(old))), peer, None));
        assert!(path_changed(Some((peer, None)), peer, Some(old)));
    }

    #[test]
    fn windows_ip_helper_finds_local_ipv4_route() {
        assert!(best_route("127.0.0.1:22".parse().unwrap()).is_some());
    }
}
