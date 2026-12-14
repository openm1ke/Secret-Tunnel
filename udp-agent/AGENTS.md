# Linux SSH exit agent

Start with `context dns`, `mux`, `files` or `share`. multiplex.rs owns flow
forwarding; dns.rs/dot.rs own session-local resolution/DoT. file commands share
file-core and must preserve storage reserves and existing encrypted objects.

Run `cargo test --manifest-path udp-agent/Cargo.toml --features download,share-https
--locked`; local storage tests need sufficient free space above the host reserve.
Do not reduce production reserves to make a test pass. CI uses Linux/Windows too.

No local/system DNS fallback after selected-DNS/DoT failure. Verify certificates;
reject sinkhole destinations before connecting to services on the VPS itself.
Keep TCP/UDP flow limits, cancellation and credits bounded. DNS fixtures on Windows
must tolerate protocol-specific port exclusions and ICMP resets from closed clients.
Installing an agent on a live VPS is a separate, explicitly authorized operation.
