# Typed terminal API — native core stage

Branch `codex/core-typed-terminal-api`, based on merged PR #18 (`ce859dc`).
No version bump, release tag, public release or production VPS change.

## Contract and ownership

`terminal::dispatch` accepts version 1 `Command::Open` or `Command::Action` with
the existing poll/status/input/resize/close/touch operations. Its lazy host callback
resolves saved credentials for Open only. JNI/C pass endpoint configuration as a
separate host argument, never through renderer requests. Desktop resolves the
saved profile in Tauri and keeps DesktopKnownHosts acceptance; mobile requires
explicitly confirmed pins as before. Unknown fields/versions and oversized or
malformed requests fail before the host credential callback.

The reply carries a typed `Frame` or the shared code/message error. `TerminalPhase`,
`Size` and `Frame` are generated into Kotlin and Swift from Rust. The generator
now supports u32 as bounded Kotlin Long / Swift UInt32; shell exit code
4294967295 does not become negative. Kotlin instrumentation rejects overflow.
Android, iOS and desktop use the new API. Old terminal exports remain compatible.

The Rust manager owns the shell lifetime, command queue, cancellation and renderer
lease. Route/PTY failures retain codes in `Frame.failure`; renderer text stays in
`reason`. Closing an in-progress capability prevents late admission. Input queue
saturation is `busy`, not a silent drop or automatic replay. Disconnect never
reconnects/replays an interactive shell. Output events remain the existing
ACK-driven bounded frames: this stage types the protocol and does not add a
second owner or a push subscription. The renderer confirms raw-byte offsets only
after xterm consumes them. No command/output logging is added; command wrappers
have opaque descriptions.

Existing bounds remain: four live transports; 64 KiB output, 16 KiB per frame/input,
32 native input commands and a 45-second renderer lease. No unbounded observer
queue, retry timer or durable terminal journal is introduced. Renderer isolation,
CSP, clipboard confirmation and external-navigation restrictions are preserved.

## Evidence and limits

[Local acceptance receipt](../benchmarks/core-typed-terminal-2026-12-18.json): 152 core tests per backend, 77 desktop tests, 20 Swift/C host tests with the controlled warm fixture, 20 JNI checks and one real Android Activity/WebView scenario. Validation
includes both core crypto backends, desktop backend, generated contracts, extracted
SDK, Android/TV lint/ABIs/signatures, real JNI and Swift/C contract checks. The
focused desktop fixture verifies real offline xterm rendering, fragmented UTF-8 ACK,
keyboard/Ctrl+C, paste consent, HTML/OSC52 rejection, tab retention and Close.

A real disposable loopback Ubuntu SSH user exercises PTY directly and through a
jump: resize, UTF-8, Ctrl+C, idle and exit. A separate Swift/C test opens a real
shell and verifies command output; the Android Activity/WebView test does the
same and verifies close on background. The iOS app sources are type-checked
against the simulator SDK without building an app bundle. These do not prove
physical NetworkExtension, Doze, sleep or network interception.

Keep the first failures visible:
- The first Swift/C live open exceeded the existing 8-second session-channel
  deadline after SSH login. Independent OpenSSH succeeded; a separate warmed
  control with an active SSH session passed. This remains the previously open
  VM channel-admission investigation, not a deadline increase or claimed fix.
- A new host-pin fixture initially used malformed `SHA256:wrong` and was rejected
  during admission as `invalid_endpoint`. A valid mismatching fingerprint is now
  used to exercise actual `host_key_rejected`; no trust checks were relaxed.
- The old terminal browser mock spoke legacy IPC, so the first full UI run timed
  out. It now speaks the versioned API; the focused terminal suite passes.
- Initial SDK/generator checks exposed a Phase name collision and missing u32
  support. Separate TerminalPhase and bounded u32 generation resolve them.

Next contracts to extract: server monitor and agent update. Terminal push callbacks
can be considered separately if measured polling overhead justifies them; ACK,
buffering and native lifetime guarantees must remain authoritative.
