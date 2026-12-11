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
    ) -> Option<Status> {
        if self.generation != generation {
            *self = Self { generation, ..Self::default() };
        }
        let now = Instant::now();
        if self.sampled_at.is_none_or(|last| now.duration_since(last) >= Duration::from_millis(500)) {
            self.sampled_at = Some(now);
            let resumed = sleep_elapsed_ms()
                .and_then(|current| self.sleep_ms.replace(current).map(|previous| resumed(previous, current)))
                .unwrap_or(false);
            #[cfg(feature = "embedded-ssh")]
            let peer = runtime.and_then(|session| match &session.handle {
                crate::TunnelHandle::Embedded(handle) => handle.first_peer(),
                _ => None,
            });
            #[cfg(not(feature = "embedded-ssh"))]
            let peer = None;
            let peer = peer.or_else(|| self.path.map(|(peer, _)| peer));
            let changed = peer
                .map(|peer| {
                    let route = best_route(peer);
                    path_changed(self.path.replace((peer, route)), peer, route)
                })
                .unwrap_or(false);
            if resumed || changed {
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
        }
        let recovery = self.recovery.as_mut()?;
        recovery.advance(now, phase, runtime);
        Some(recovery.status)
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
            let Some(result) = runtime.checks.recovery_result(runtime.ssh_engine() == "embedded") else {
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
