# Desktop backend and shared native source

Use the feature map before reading `lib.rs`/`embedded_ssh.rs` end to end.
`lib.rs` owns config/state/IPC; `embedded_ssh.rs` owns SSH/routes/SOCKS.
Many files compile unchanged inside `tunnel-core`: inspect `tunnel-core/src/lib.rs`
and module paths before assuming an edit is desktop-only.

Check native desktop with `cargo test --manifest-path src-tauri/Cargo.toml
--features desktop-files --locked`; shared edits also need core/Android checks.
`--ignored` tests require deliberately prepared live fixtures; don't run en masse.
Windows code needs a Windows runner; macOS checks cannot establish Windows behavior.

Preserve strict host checks, cancellation, bounded queues and active session state.
Tauri synchronous commands execute on the UI thread; use async/workers for I/O.
macOS ProxyBridge matches each process's own identity, not its parent. Reload via
handoff; SIGTERM/EOF clears interception. See WORKFLOW.md for platform details.

Native UI smoke: `python3 scripts/desktop_qa.py all`. The `qa-webdriver` feature
is debug-only, requires owned temporary config and an exact build receipt, and
uses an incognito WebView. Keep the driver out of normal builds and preserve
startup refusal before any production config/Guard access.
