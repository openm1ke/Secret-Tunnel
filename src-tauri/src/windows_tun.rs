use crate::windows_recovery::{best_route_row, socket_address};
use sha2::{Digest, Sha256};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::mpsc::{self, SyncSender},
    thread::{self, JoinHandle},
    time::Duration,
};
use tun::AbstractDevice;
use tun2proxy::CancellationToken;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    CreateIpForwardEntry2, CreateUnicastIpAddressEntry, DeleteIpForwardEntry2, InitializeIpForwardEntry,
    InitializeUnicastIpAddressEntry, MIB_IPFORWARD_ROW2, MIB_UNICASTIPADDRESS_ROW,
};

const DLL_SHA256: &str = "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce";
const MTU: u16 = 1400;
const ADAPTER_DNS: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));

pub(crate) fn component() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let path = executable.parent()?.join("tools/tun/wintun.dll");
    path.is_file().then_some(path)
}

pub(crate) struct Session {
    stop: CancellationToken,
    worker: Option<JoinHandle<Result<(), String>>>,
}

impl Session {
    pub(crate) fn start(proxy: SocketAddr, peer: SocketAddr, dns: IpAddr) -> Result<Self, String> {
        let dll = component().ok_or("В комплекте отсутствует Wintun")?;
        if !cfg!(target_arch = "x86_64") {
            return Err("В этой сборке режим TUN доступен только на Windows x64".into());
        }
        verify_dll(&dll)?;
        let stop = CancellationToken::new();
        let worker_stop = stop.clone();
        let (ready, status) = mpsc::sync_channel(1);
        let worker = thread::Builder::new().name("windows-tun".into()).spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|error| error.to_string())?;
            runtime.block_on(run(dll, proxy, peer, dns, ready, worker_stop))
        }).map_err(|error| error.to_string())?;
        let mut session = Self { stop, worker: Some(worker) };
        match status.recv_timeout(Duration::from_secs(15)) {
            Ok(()) => Ok(session),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(session.finish().err()
                .unwrap_or_else(|| "TUN завершился до настройки маршрутов".into())),
            Err(mpsc::RecvTimeoutError::Timeout) => Err("TUN не подтвердил готовность за 15 секунд".into()),
        }
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|worker| worker.is_finished())
    }

    pub(crate) fn finish(&mut self) -> Result<(), String> {
        self.stop.cancel();
        self.worker.take().map_or(Ok(()), |worker| {
            worker.join().map_err(|_| "Поток TUN аварийно завершился".to_string())?
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn verify_dll(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    if format!("{:x}", Sha256::digest(&bytes)) != DLL_SHA256 {
        return Err("Контрольная сумма Wintun не совпала".into());
    }
    Ok(())
}

struct Routes(Vec<MIB_IPFORWARD_ROW2>);

impl Routes {
    fn add(&mut self, row: MIB_IPFORWARD_ROW2) -> Result<(), String> {
        let result = unsafe { CreateIpForwardEntry2(&row) };
        win32(result)?;
        self.0.push(row);
        Ok(())
    }
}

impl Drop for Routes {
    fn drop(&mut self) {
        for row in self.0.iter().rev() {
            unsafe { DeleteIpForwardEntry2(row) };
        }
    }
}

fn win32(code: u32) -> Result<(), String> {
    if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32).to_string()) }
}

fn endpoint(ip: IpAddr) -> SocketAddr {
    SocketAddr::new(ip, 0)
}

fn route(interface: u32, ip: IpAddr, prefix: u8, next_hop: IpAddr) -> MIB_IPFORWARD_ROW2 {
    let mut row = MIB_IPFORWARD_ROW2::default();
    unsafe { InitializeIpForwardEntry(&mut row) };
    row.InterfaceIndex = interface;
    row.DestinationPrefix.Prefix = socket_address(endpoint(ip));
    row.DestinationPrefix.PrefixLength = prefix;
    row.NextHop = socket_address(endpoint(next_hop));
    row.Metric = 0;
    row
}

async fn run(
    dll: PathBuf,
    proxy: SocketAddr,
    peer: SocketAddr,
    dns: IpAddr,
    ready: SyncSender<()>,
    stop: CancellationToken,
) -> Result<(), String> {
    let (mut original, _) = best_route_row(peer).ok_or("Нет маршрута к первому узлу SSH")?;
    if peer.ip() == ADAPTER_DNS {
        return Err("Адрес первого узла SSH совпадает с адресом DNS адаптера TUN".into());
    }
    let transport_interface = original.InterfaceIndex;
    let mut config = tun::Configuration::default();
    config.tun_name(format!("Secret Tunnel {}", std::process::id()))
        .address("192.0.2.1").netmask("255.255.255.255").metric(5).mtu(MTU).up()
        .platform_config(|platform| {
            platform.wintun_file(dll.into_os_string());
            // The profile resolver is on the SSH exit. Windows must address
            // the local adapter even when that resolver is a server loopback.
            platform.dns_servers(&[ADAPTER_DNS]);
            platform.wait_for_interfaces(true, true, Duration::from_secs(5));
        });
    let device = tun::create_as_async(&config).map_err(|error| error.to_string())?;
    let interface = device.tun_index().map_err(|error| error.to_string())? as u32;
    let ipv6 = "fd58:5354:554e::1".parse().unwrap();
    let mut address = MIB_UNICASTIPADDRESS_ROW::default();
    unsafe { InitializeUnicastIpAddressEntry(&mut address) };
    address.InterfaceIndex = interface;
    address.Address = socket_address(endpoint(ipv6));
    address.OnLinkPrefixLength = 128;
    win32(unsafe { CreateUnicastIpAddressEntry(&address) })?;

    let prefix = if peer.is_ipv4() { 32 } else { 128 };
    let mut routes = Routes(Vec::new());
    if original.DestinationPrefix.PrefixLength != prefix {
        original.DestinationPrefix.Prefix = socket_address(peer);
        original.DestinationPrefix.PrefixLength = prefix;
        original.Metric = 0;
        routes.add(original).map_err(|error| format!("Исключение транспорта SSH: {error}"))?;
    }
    for (first, second, next) in [("0.0.0.0", "128.0.0.0", "0.0.0.0"), ("::", "8000::", "::")] {
        let next = next.parse().unwrap();
        for network in [first, second] {
            routes.add(route(interface, network.parse().unwrap(), 1, next))?;
        }
    }
    routes.add(route(interface, ADAPTER_DNS, 32, IpAddr::V4(Ipv4Addr::UNSPECIFIED)))?;
    for (destination, expected) in [(peer, transport_interface), (endpoint(ADAPTER_DNS), interface),
        (endpoint("1.0.0.1".parse().unwrap()), interface), (endpoint("2606:4700:4700::1001".parse().unwrap()), interface)] {
        if !best_route_row(destination).is_some_and(|(entry, _)| entry.InterfaceIndex == expected) {
            return Err("Windows не выбрала ожидаемый маршрут TUN или SSH".into());
        }
    }
    let args = tun2proxy::Args {
        proxy: tun2proxy::ArgProxy { addr: proxy, ..Default::default() },
        dns_addr: dns,
        ipv6_enabled: true,
        max_sessions: 1024,
        ..Default::default()
    };
    ready.send(()).map_err(|_| "Запуск TUN отменён".to_string())?;
    let result = tun2proxy::run(device, MTU, args, stop).await.map_err(|error| error.to_string());
    drop(routes);
    result.map(|_| ())
}
