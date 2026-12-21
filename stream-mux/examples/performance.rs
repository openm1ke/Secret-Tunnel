//! Run with --release. No sockets or keys. Each record is one fresh transport.
use secret_tunnel_mux::{Config, Endpoint, FlowKind, Role, TCP_CHUNK};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

const BYTES: usize = 2 * 1024 * 1024;

async fn bench(mux: bool, chunk: usize, buffer: usize, window: usize) -> Result<Value, String> {
    let (mut a, mut b) = duplex(buffer);
    let data = vec![37; chunk];
    let (open, elapsed, stats) = if mux {
        let config = Config {
            receive_window: window,
            ..Config::default()
        };
        let (client, server) = tokio::join!(
            Endpoint::start(a, Role::Client, config.clone()),
            Endpoint::start(b, Role::Server, config)
        );
        let client = client?;
        let server = server?;
        let start = Instant::now();
        let (left, right) = tokio::join!(client.open(FlowKind::Tcp, vec![]), async {
            let flow = server.accept().await.ok_or("no incoming flow")?.flow;
            flow.accept()?;
            Ok::<_, String>(flow)
        });
        let left = left?;
        let mut right = right?;
        let open = start.elapsed();
        let tx = left.sender();
        let start = Instant::now();
        tokio::try_join!(
            async {
                for _ in 0..BYTES / chunk {
                    tx.send(data.clone()).await?;
                }
                Ok::<_, String>(())
            },
            async {
                for _ in 0..BYTES / chunk {
                    let packet = right.recv().await?.ok_or("short read")?;
                    if *packet != data[..] {
                        return Err("payload mismatch".into());
                    }
                }
                Ok::<_, String>(())
            }
        )?;
        let elapsed = start.elapsed();
        let stats = client.snapshot();
        if stats.send_queue_peak > stats.send_budget || stats.protocol_errors != 0 {
            return Err("queue or protocol invariant".into());
        }
        client.shutdown();
        server.shutdown();
        (
            Some(open.as_nanos()),
            elapsed,
            Some(json!({"frames":stats.frames_tx,
        "batches":stats.write_batches,"queue_peak":stats.send_queue_peak,
        "window":stats.peer_tcp_window})),
        )
    } else {
        let mut out = vec![0; chunk];
        let start = Instant::now();
        tokio::try_join!(
            async {
                for _ in 0..BYTES / chunk {
                    a.write_all(&data).await?;
                }
                Ok::<_, std::io::Error>(())
            },
            async {
                for _ in 0..BYTES / chunk {
                    b.read_exact(&mut out).await?;
                    if out != data {
                        return Err(std::io::Error::other("payload mismatch"));
                    }
                }
                Ok::<_, std::io::Error>(())
            }
        )
        .map_err(|e| e.to_string())?;
        (None, start.elapsed(), None)
    };
    Ok(
        json!({"open_ns":open,"elapsed_ns":elapsed.as_nanos(),"bytes":BYTES,
              "mbps":BYTES as f64*8.0/elapsed.as_secs_f64()/1e6,"stats":stats}),
    )
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut failures = 0;
    for (chunk, buffer, window) in [
        (TCP_CHUNK, 65536, 65536),
        (4096, 65536, 65536),
        (1024, 65536, 65536),
        (TCP_CHUNK, 4096, 65536),
        (TCP_CHUNK, 65536, 1048576),
    ] {
        for trial in 0..=100 {
            for mux in [trial % 2 == 0, trial % 2 != 0] {
                let outcome = tokio::time::timeout(
                    Duration::from_secs(10),
                    bench(mux, chunk, buffer, window),
                )
                .await;
                let result = match outcome {
                    Ok(Ok(value)) => value,
                    Ok(Err(error)) => {
                        failures += 1;
                        json!({"error":error})
                    }
                    Err(_) => {
                        failures += 1;
                        json!({"error":"timeout"})
                    }
                };
                println!(
                    "{}",
                    json!({"mux":mux,"trial":trial,"warmup":trial==0,"chunk":chunk,
                             "buffer":buffer,"window":window,"result":result})
                );
                tokio::task::yield_now().await;
            }
        }
    }
    assert_eq!(failures, 0);
}
