//! Single-threaded copy and allocation probe. Run with --release.
//! Pass --delivery-credit to exercise the shared TCP budget used by SSH.
use secret_tunnel_mux::{
    relay, udp_protocol, Config, DatagramBuffers, Endpoint, FlowKind, Role, TCP_CHUNK,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;
use tokio::{
    io::{duplex, AsyncWriteExt},
    net::UdpSocket,
};

struct Count;
static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
#[global_allocator]
static ALLOC: Count = Count;

// SAFETY: forward each allocation and its matching layout unchanged to System.
// Counting uses no heap storage, logging or locks inside the allocator.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size(), Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size, Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn sample(kind: &str, size: usize, packets: usize, start: Instant, a: usize, b: usize) {
    let ns = start.elapsed().as_nanos();
    let calls = CALLS.load(Relaxed) - a;
    let bytes = BYTES.load(Relaxed) - b;
    println!(
        "{}",
        serde_json::json!({"kind":kind,"size":size,"packets":packets,"ns":ns,"allocs":calls,"bytes":bytes})
    );
}

async fn tcp(size: usize, config: Config) {
    let (a, b) = duplex(65536);
    let (c, s) = tokio::join!(
        Endpoint::start(a, Role::Client, config.clone()),
        Endpoint::start(b, Role::Server, config)
    );
    let (c, s) = (c.unwrap(), s.unwrap());
    let (left, mut right) = tokio::join!(c.open(FlowKind::Tcp, vec![]), async {
        let f = s.accept().await.unwrap().flow;
        f.accept().unwrap();
        f
    });
    let mut left = left.unwrap();
    let (mut app, mut socket) = duplex(size);
    let data = vec![37; size];
    let packets = 4096;
    let task = tokio::spawn(async move { relay(&mut left, &mut socket, |_, _| {}).await });
    let (a, b, start) = (CALLS.load(Relaxed), BYTES.load(Relaxed), Instant::now());
    tokio::join!(
        async {
            for _ in 0..packets {
                app.write_all(&data).await.unwrap();
            }
            app.shutdown().await.unwrap();
        },
        async {
            for _ in 0..packets {
                assert_eq!(&*right.recv().await.unwrap().unwrap(), &data);
            }
            assert!(right.recv().await.unwrap().is_none());
        }
    );
    sample("tcp", size, packets, start, a, b);
    right.sender().eof().await.unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(c.snapshot().send_queue_bytes, 0);
}

async fn udp(size: usize) {
    let send = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let receive = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let dest = receive.local_addr().unwrap();
    let pool = DatagramBuffers::default();
    let payload = vec![42; size];
    let expected = udp_protocol::encode_packet(send.local_addr().unwrap(), &payload).unwrap();
    let packets = 4096;
    let (a, b, start) = (CALLS.load(Relaxed), BYTES.load(Relaxed), Instant::now());
    for _ in 0..packets {
        send.send_to(&payload, dest).await.unwrap();
        let framed = pool
            .recv_with(&receive, |data, peer| {
                udp_protocol::encode_packet(peer, data).unwrap()
            })
            .await
            .unwrap();
        assert_eq!(framed, expected);
    }
    sample("udp", size, packets, start, a, b);
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    tokio::time::timeout(std::time::Duration::from_secs(60), run())
        .await
        .expect("copy probe timed out");
}

async fn run() {
    let mut config = Config::default();
    if std::env::args().any(|arg| arg == "--delivery-credit") {
        config.tcp_interactive_bytes = Some(96 * 1024);
    }
    for size in [160, 4096, TCP_CHUNK] {
        tcp(size, config.clone()).await;
    }
    for size in [160, 1200, 8192] {
        udp(size).await;
    }
}
