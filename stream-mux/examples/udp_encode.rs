//! Run unchanged against both revisions. Output is one JSON row per sample.
use secret_tunnel_mux::udp_protocol::{encode_packet, parse_packet, PacketAddress};
use std::hint::black_box;
use std::net::SocketAddr;
use std::time::Instant;

fn main() {
    let count = 100_000;
    for target in ["192.0.2.1:443", "[2001:db8::1]:443"] {
        let address: SocketAddr = target.parse().unwrap();
        for size in [32, 160, 1200] {
            let payload = vec![0x5a; size];
            let encoded = encode_packet(address, &payload).unwrap();
            let parsed = parse_packet(&encoded).unwrap();
            assert_eq!(parsed.address, PacketAddress::Socket(address));
            assert_eq!(parsed.payload, &payload);
            // Discard the first iteration in each cell to warm the allocator.
            for sample in 0..=10 {
                let start = Instant::now();
                for _ in 0..count {
                    black_box(encode_packet(black_box(address), black_box(&payload)).unwrap());
                }
                let ns = start.elapsed().as_nanos();
                if sample > 0 {
                    println!(
                        r#"{{"ipv6":{},"size":{size},"sample":{sample},"count":{count},"ns":{ns}}}"#,
                        address.is_ipv6()
                    );
                }
            }
        }
    }
}
