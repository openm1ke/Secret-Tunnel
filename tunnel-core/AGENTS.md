# Shared mobile Rust adapter

Start with `context ssh` or the specific feature. This crate uses `#[path]`
imports from src-tauri/src; changing those files affects all platforms.
JSON/JNI/C adapters must preserve confirmed host pins and reject unknown keys;
desktop known_hosts acceptance must not silently broaden mobile entry points.

Run `cargo test --manifest-path tunnel-core/Cargo.toml --locked` and
`cargo check --manifest-path android/native/Cargo.toml --locked` for shared changes.
Native library rebuilding/device QA is separate from a successful cargo check.
