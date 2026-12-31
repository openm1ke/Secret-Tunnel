//! Loopback-only QoS probe. Shape port 32444 in a private network namespace.
use secret_tunnel_mux::{
    Config, Endpoint, Flow, FlowKind, Role, TCP_CHUNK, TCP_RECEIVE_WINDOW, UDP_WINDOW,
};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};

async fn open(c: &Endpoint, s: &Endpoint, kind: FlowKind) -> (Flow, Flow) {
    let (a, b) = tokio::join!(c.open(kind, vec![]), async {
        let f = s.accept().await.unwrap().flow;
        f.accept().unwrap();
        f
    });
    (a.unwrap(), b)
}
async fn run(upload: bool) {
    let addr = ("127.0.0.1", 32444);
    let listener = TcpListener::bind(addr).await.unwrap();
    let (a, b) = tokio::join!(TcpStream::connect(addr), listener.accept());
    let (a, b) = (a.unwrap(), b.unwrap().0);
    a.set_nodelay(true).unwrap();
    b.set_nodelay(true).unwrap();
    let cfg = Config {
        receive_window: TCP_RECEIVE_WINDOW,
        tcp_interactive_bytes: Some(96 * 1024),
        udp_window: Some(UDP_WINDOW),
        ..Config::default()
    };
    let (c, s) = tokio::join!(
        Endpoint::start(a, Role::Client, cfg.clone()),
        Endpoint::start(b, Role::Server, cfg)
    );
    let (c, s) = (c.unwrap(), s.unwrap());
    let (mut u, mut v) = open(&c, &s, FlowKind::Udp).await;
    let (left, right) = open(&c, &s, FlowKind::Tcp).await;
    let (tx, mut rx) = if upload { (left, right) } else { (right, left) };
    let echo = tokio::spawn(async move {
        while let Some(data) = v.recv().await.unwrap() {
            assert!(v.sender().try_send_datagram(data.to_vec()).unwrap());
        }
    });
    let sender = u.sender();
    let start = Instant::now();
    let warm = Duration::from_millis(450);
    let load = Duration::from_secs(3);
    let period = Duration::from_millis(if upload { 20 } else { 16 });
    let stop = warm + load;
    let udp = tokio::spawn(async move {
        let mut tick = tokio::time::interval(period);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut count = 0;
        loop {
            tick.tick().await;
            let elapsed = start.elapsed();
            if elapsed >= stop {
                break;
            }
            let mut data = vec![0; if upload { 170 } else { 106 }];
            data[3] = 1;
            data[8..10].copy_from_slice(&1234u16.to_be_bytes());
            data[10..18].copy_from_slice(&(elapsed.as_micros() as u64).to_be_bytes());
            assert!(sender.try_send_datagram(data).unwrap());
            if elapsed >= warm {
                count += 1;
            }
        }
        count
    });
    let ping = tokio::spawn(async move {
        let mut samples = Vec::new();
        let end = tokio::time::Instant::from_std(start + stop + Duration::from_millis(600));
        while let Ok(Ok(Some(data))) = tokio::time::timeout_at(end, u.recv()).await {
            let when = Duration::from_micros(u64::from_be_bytes(data[10..18].try_into().unwrap()));
            if when >= warm {
                samples.push((start.elapsed() - when).as_micros() as u64);
            }
        }
        (samples, u)
    });
    tokio::time::sleep_until((start + warm).into()).await;
    let writer = tokio::spawn(async move {
        let sender = tx.sender();
        while start.elapsed() < stop {
            sender.send(vec![42; TCP_CHUNK]).await.unwrap();
        }
        sender.eof().await.unwrap();
        tx
    });
    let mut total = 0;
    while let Some(data) = rx.recv().await.unwrap() {
        total += data.len();
    }
    let elapsed = (start.elapsed() - warm).as_secs_f64();
    let _tx = writer.await.unwrap();
    let sent = udp.await.unwrap();
    let (mut samples, _u) = ping.await.unwrap();
    echo.abort();
    assert_eq!(sent, samples.len());
    samples.sort_unstable();
    let p = |q: usize| samples[(q * sent).div_ceil(100) - 1] as f64 / 1000.;
    let snap = if upload { c.snapshot() } else { s.snapshot() };
    println!(
        "{}",
        serde_json::json!({
            "mbps": total as f64 * 8. / elapsed / 1e6,
            "sent": sent,
            "p50": p(50),
            "p95": p(95),
            "p99": p(99),
            "window": snap.diagnostics.tcp_flight.effective_bytes,
            "base": snap.diagnostics.tcp_flight.path_delay_ms,
        })
    );
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    tokio::time::timeout(
        Duration::from_secs(10),
        run(std::env::args().nth(1).as_deref() == Some("up")),
    )
    .await
    .unwrap();
}
