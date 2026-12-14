# File crypto/protocol/store

Start with `context files` or `share`. This crate is shared by clients and agent;
platform adapters do not own a competing catalog or encryption format.
Existing encrypted data/key identity, atomic catalog updates, upload reservations,
quota/headroom and transfer cancellation must survive changes.

Run `cargo test --manifest-path file-core/Cargo.toml --features share --locked`
and affected adapter/agent tests. Storage tests require free space above the reserve.
Do not edit real user files or weaken production limits to satisfy fixtures.
