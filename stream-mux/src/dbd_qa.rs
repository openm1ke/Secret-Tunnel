//! Debug-only numeric events. No endpoints, raw errors or application data.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{sync_channel, SyncSender},
    OnceLock,
};
use std::time::Instant;

struct Row(u128, &'static str, [u64; 6]);
static SINK: OnceLock<(Instant, SyncSender<Row>)> = OnceLock::new();
static LOST: AtomicU64 = AtomicU64::new(0);

pub fn sample(id: u64, s: crate::Snapshot) {
    let d = s.diagnostics;
    let h = d.heartbeat;
    record(
        "queue",
        [
            id,
            s.send_queue_bytes as u64,
            s.receive_queue_bytes as u64,
            s.send_queue_peak as u64,
            s.receive_queue_peak as u64,
            s.udp_drops,
        ],
    );
    record(
        "mux",
        [
            id,
            d.udp_tx_attempts,
            d.udp_received,
            d.udp_credit_stall_events,
            s.protocol_errors,
            s.rejected,
        ],
    );
    record(
        "heartbeat",
        [
            id,
            h.probes,
            h.acknowledged,
            h.timeouts,
            h.last_rtt_ms.unwrap_or(u64::MAX),
            h.last_ack_age_ms.unwrap_or(u64::MAX),
        ],
    );
    if let Some(p) = s.peer {
        record(
            "peer",
            [
                id,
                p.send_queue_bytes,
                p.receive_queue_bytes,
                p.udp_drops,
                p.protocol_errors,
                p.sample_age_ms.unwrap_or(u64::MAX),
            ],
        );
    }
}

pub fn start(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    if SINK.get().is_some() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    let mut file = std::fs::File::create_new(path)?;
    writeln!(file, "us,event,a,b,c,d,e,f,lost")?;
    let (tx, rx) = sync_channel::<Row>(4096);
    std::thread::Builder::new()
        .name("qa-counters".into())
        .spawn(move || {
            while let Ok(Row(us, kind, [a, b, c, d, e, f])) = rx.recv() {
                let lost = LOST.load(Ordering::Relaxed);
                if writeln!(file, "{us},{kind},{a},{b},{c},{d},{e},{f},{lost}").is_err() {
                    break;
                }
            }
        })?;
    SINK.set((Instant::now(), tx))
        .map_err(|_| std::io::ErrorKind::AlreadyExists.into())
}

pub fn record(kind: &'static str, values: [u64; 6]) {
    if let Some((start, tx)) = SINK.get() {
        if tx
            .try_send(Row(start.elapsed().as_micros(), kind, values))
            .is_err()
        {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn game_credit_margin_and_third_high_sample() {
        let queue = std::sync::Arc::new(crate::AppQueue::default());
        let monitor = crate::app_queue::Monitor::new(queue.clone(), true);
        let t = Instant::now();
        let ms = Duration::from_millis;
        // Establish a measurable download rate. Equal to the margin resets the streak.
        for i in 0..=30 {
            queue.pace(t + ms(i * 10), 16384);
        }
        for (i, delay) in [40, 53, 53, 52, 53, 53, 53].into_iter().enumerate() {
            let sent = t + ms(310 + i as u64 * 70);
            let now = sent + ms(delay);
            monitor.sample(sent, now);
            queue.pace(now, 16384);
            let wait = queue.pace(now, 16384);
            assert_eq!(!wait.is_zero(), i == 6);
        }
    }

    #[tokio::test]
    async fn report_local_timer_overshoot() {
        for ms in [2, 5, 12, 40] {
            let wait = Duration::from_millis(ms);
            let mut observed = Vec::new();
            for _ in 0..40 {
                let before = Instant::now();
                tokio::time::sleep(wait).await;
                observed.push(before.elapsed().as_micros());
            }
            observed.sort_unstable();
            println!(
                "timer_us,{ms},40,{},{},{},{}",
                observed[19], observed[37], observed[39], observed[39]
            );
        }
    }
}
