//! Opt-in load comparison using the real SSH engine, STMUX and file protocol.
//! Both services use the authenticated profile. No public listener and no
//! files in the user's Drive. The fixture config directory must be disposable.
use super::*;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Instant;

const MIB: usize = 1 << 20;
const WINDOW: Duration = Duration::from_secs(5);
const ECHO: &str = include_str!("../../../scripts/tests/file-traffic-echo.py");
const FILE_FIXTURE: &str = r#"python3 -I -c '
import os, pathlib, subprocess, tempfile
os.umask(0o077)
p = pathlib.Path
with tempfile.TemporaryDirectory(dir=p.home(), prefix=".st-speed-") as home:
    conf = p(home)/".config/secret-tunnel"
    conf.mkdir(parents=True)
    (conf/"file-store.json").write_text("{\"bytes\":67108864,\"objects\":4}")
    subprocess.run([p.home()/".local/bin/secret-tunnel-agent","--file-stdio-v1"],
                   env=dict(os.environ, HOME=home), check=True, timeout=220)
'"#;

#[derive(Clone, Copy)]
struct Peer {
    socks: u16,
    address: [u8; 18],
}

impl Peer {
    fn open(self, mode: u8) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", self.socks)).unwrap();
        s.set_nodelay(true).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(6))).unwrap();
        s.write_all(&[5, 1, 0]).unwrap();
        let mut buf = [0; 10];
        s.read_exact(&mut buf[..2]).unwrap();
        assert_eq!(&buf[..2], &[5, 0]);
        s.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, self.address[0], self.address[1]])
            .unwrap();
        s.read_exact(&mut buf).unwrap();
        assert_eq!(&buf[..4], &[5, 0, 0, 1]);
        s.write_all(&self.address[2..]).unwrap();
        if mode == b'P' {
            s.write_all(&[mode]).unwrap();
        }
        s
    }
}

fn ping(s: &mut TcpStream, seq: u8) -> f64 {
    let now = Instant::now();
    s.write_all(&[seq; 32]).unwrap();
    let mut reply = [0; 32];
    s.read_exact(&mut reply).unwrap();
    assert_eq!(reply, [seq; 32]);
    now.elapsed().as_secs_f64() * 1000.0
}

fn bulk(mut s: TcpStream, direction: u8, until: Instant) -> (usize, f64) {
    let start = Instant::now();
    let mut n = 0;
    let mut confirmed = 0;
    const BLOCK: usize = 256 * 1024;
    let recv_ack = |s: &mut TcpStream| {
        let mut count = [0; 8];
        s.read_exact(&mut count)
            .expect("missing upload acknowledgement");
        let count = u64::from_be_bytes(count) as usize;
        assert_eq!(count % BLOCK, 0);
        count
    };
    let mut bytes = vec![93; 65536];
    s.write_all(&[direction]).unwrap();
    while Instant::now() < until && n < 32 * MIB {
        if direction == b'D' {
            let count = s.read(&mut bytes).unwrap();
            assert!(count > 0);
            n += count;
        } else {
            for _ in 0..BLOCK / bytes.len() {
                s.write_all(&bytes).unwrap();
                n += bytes.len();
            }
            // Bound queued bytes and count only data received at the peer.
            if n - confirmed >= MIB {
                confirmed = recv_ack(&mut s);
            }
        }
    }
    if direction == b'U' {
        while confirmed < n {
            confirmed = recv_ack(&mut s);
        }
        assert_eq!(confirmed, n);
    }
    (n, start.elapsed().as_secs_f64())
}

fn measure(client: &mut FileClient, peer: Peer, source: ObjectId, data: &[u8], phase: &str) {
    let mut parts = phase.split('-');
    let direction = parts.next().unwrap().as_bytes()[0];
    let load = parts.next().unwrap();
    let mode = parts.next().unwrap();
    assert!(matches!(direction, b'D' | b'U'));
    assert!(matches!(load, "bulk" | "ping"));
    assert!(matches!(mode, "none" | "free" | "priority" | "manual"));
    traffic::configure(traffic::Policy {
        limit_kib_s: if mode == "manual" { 512 } else { 0 },
        prioritize_tunnel: mode == "priority",
    })
    .unwrap();
    let mut echo = peer.open(b'P');
    ping(&mut echo, 0);
    let stream = (load == "bulk").then(|| peer.open(direction));
    let dest = ObjectId::new_v4();
    let spec = ObjectSpec {
        bytes: 32 * MIB as u64,
        sha256: [0; 32],
    };
    let writing = direction == b'U' && mode != "none";
    if writing {
        client.begin(dest, spec).unwrap();
    }
    let mut buffer = vec![0; MIB];
    let mut done = 0usize;
    let start = Instant::now();
    let until = start + WINDOW;
    let ((rtts, caps), (bytes, secs), file_secs) = std::thread::scope(|scope| {
        let latency = scope.spawn(move || {
            let mut rtts = vec![];
            let mut caps = std::collections::BTreeMap::new();
            while Instant::now() < until {
                let speed = traffic::current_limit();
                *caps.entry(speed).or_insert(0u32) += 1;
                let t = Instant::now();
                rtts.push(ping(&mut echo, rtts.len() as u8));
                std::thread::sleep(Duration::from_millis(100).saturating_sub(t.elapsed()));
            }
            (rtts, caps)
        });
        let tunnel = stream.map(|s| scope.spawn(move || bulk(s, direction, until)));
        while mode != "none" && Instant::now() < until && done < 32 * MIB {
            if writing {
                let status = client.append(dest, done as u64, &data[..MIB]).unwrap();
                done += MIB;
                assert_eq!(status.offset, done as u64);
            } else {
                let pos = done % data.len();
                let len = MIB.min(data.len() - pos);
                let read = client.read(source, pos as u64, &mut buffer[..len]).unwrap();
                assert!(read > 0);
                assert_eq!(&buffer[..read], &data[pos..pos + read]);
                done += read;
            }
        }
        let elapsed = start.elapsed().as_secs_f64();
        (
            latency.join().unwrap(),
            tunnel.map(|h| h.join().unwrap()).unwrap_or((0, 1.0)),
            elapsed,
        )
    });
    if writing {
        assert!(client.abort(dest, spec).unwrap().is_none());
    }
    println!(
        "LOAD {}",
        json!({"phase":phase, "rtt_ms":rtts, "cap_counts":caps, "tunnel_bytes":bytes, "tunnel_secs":secs,
        "file_bytes":done, "file_secs":file_secs,"tunnel_mbps":bytes as f64 * 8e-6 / secs,
        "file_mbps":done as f64 * 8e-6 / file_secs})
    );
    std::thread::sleep(Duration::from_millis(450));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized SSH test profile and an explicit, bounded load matrix"]
async fn compare_file_load() {
    let phases = std::env::var("ST_FILE_LOAD_PHASES").unwrap();
    assert!((1..=16).contains(&phases.split(',').count()));
    let (_, id) = tests::configure_fixture();
    let (server, options) = credentials(&id).unwrap();
    let socks = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let tunnel = embedded_ssh::start_with_options(
        server.clone(),
        embedded_ssh::EmbeddedProxy {
            host: "127.0.0.1".into(),
            port: socks,
        },
        Arc::new(Mutex::new(Vec::new())),
        options.clone(),
    )
    .unwrap();
    assert!(!ECHO.contains('\''));
    let result = embedded_ssh::with_command_stream(
        server.clone(),
        options.clone(),
        &format!("python3 -I -u -c '{ECHO}'"),
        |mut channel| async move {
            let mut address = [0u8; 18];
            timed(channel.read_exact(&mut address))
                .await
                .map_err(|e| e.to_string())?;
            let result = file_protocol_on((server, options), FILE_FIXTURE, move |client| {
                assert_eq!(client.info().map_err(transfer_error)?.usage.objects, 0);
                traffic::configure(traffic::Policy {
                    limit_kib_s: 0,
                    prioritize_tunnel: false,
                })?;
                let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                let sealed = dir.path().join("sample.age");
                let receiver = pq::Identity::generate();
                let spec = crypto::encrypt(
                    std::io::repeat(47).take(4 * MIB as u64),
                    &receiver.to_public(),
                    &sealed,
                )
                .map_err(transfer_error)?;
                let data = std::fs::read(sealed).unwrap();
                let source = ObjectId::new_v4();
                client
                    .upload(source, spec, std::io::Cursor::new(&data))
                    .map_err(transfer_error)?;
                for phase in phases.split(',') {
                    measure(client, Peer { socks, address }, source, &data, phase);
                }
                client.remove(source).map_err(transfer_error)?;
                assert_eq!(client.info().unwrap().usage.objects, 0);
                Ok(())
            })
            .await;
            let _ = channel.write_all(&[0]).await;
            result
        },
    )
    .await;
    tunnel.stop();
    result.unwrap();
}
