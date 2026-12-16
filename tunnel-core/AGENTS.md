# Shared native Rust engine

Start with `context ssh` or the specific feature. This crate owns the shared
SSH/SOCKS/UDP, DNS, observation and Drive implementation. Desktop consumes it
as a library; do not reintroduce #[path] imports from src-tauri or duplicate
engine globals in adapters. `python3 scripts/check-core-boundary.py` enforces this.

JSON/JNI/C adapters must preserve confirmed host pins and reject unknown keys;
desktop known_hosts acceptance must not silently broaden mobile entry points.
Keep mobile's ssh-ring default and desktop's ssh-aws-lc backend distinct until
an intentional, measured cryptographic-backend change is approved.

Run `cargo test --manifest-path tunnel-core/Cargo.toml --locked`, the same with
`--no-default-features --features ssh-aws-lc`, desktop tests and Android JNI checks.
Native library rebuilding/device QA is separate from a successful cargo check.
