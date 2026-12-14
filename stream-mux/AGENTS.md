# Shared STMUX003 protocol

Start with `context mux`. lib.rs owns frames/admission/flow credit;
tcp_flight.rs owns TCP pacing, heartbeat.rs liveness, agent.rs feature negotiation.
Client, mobile and Linux agent compile this same protocol. Avoid one-sided changes.

Run `cargo test --manifest-path stream-mux/Cargo.toml --locked` plus affected
core/agent/desktop checks. Preserve queue/window bounds and release credits on
EOF, cancellation and failed admission. On Windows use elapsed-time deadlines,
not counts of sleeps. Live load measurements need controlled conditions.
