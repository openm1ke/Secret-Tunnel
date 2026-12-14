# SSH terminal and monitor recovery — 0.3.56

## Reproduced cause

The 0.3.55 desktop terminal and server monitor required an explicit host fingerprint in every route profile. Existing desktop profiles may instead authenticate the server against `~/.ssh/known_hosts`, including jump hosts. The utility precondition rejected these profiles before attempting SSH, although the main tunnel and Drive could connect. The rejected “SSH host key” is the server identity, not the user's private authentication key.

## Change

A shared trust adapter validates every hop. Desktop utility sessions accept either an explicit SHA-256 fingerprint or an existing known_hosts record; the actual handshake still verifies the received key. Explicit pins remain authoritative, including old profiles whose known_hosts mode was disabled: the valid pin still authenticates the host and the utility forces strict mode. Blank desktop pins use known_hosts. Missing records, malformed pins and unpinned profiles with disabled host verification produce an actionable error identifying the profile. Utility sessions force strict verification even for an accept-new profile and never learn a new host key automatically. Android/iOS JSON entry points retain their confirmed-pin requirement.

The packaged terminal HTML now comes from its committed offline shell instead of passing through Tauri's app asset HTML/CSP rewriting. Only terminal JS/CSS use the asset resolver. The renderer remains sandboxed, has no Tauri IPC and cannot fetch remote resources; inline styles are restricted to that isolated document. A failed renderer load disables Connect and offers a reload after ten seconds. Terminal keepalive/idle settings also carry through intermediate SSH handshakes.

## Completed checks

- Desktop Rust: **168 passed**, 25 intentionally ignored; feature `desktop-files`, locked dependencies.
- Windows CI: **153 backend tests passed**, 25 intentionally ignored; includes trust-policy and isolated renderer regressions. Native interception/installer fixtures and the complete CI workflow also passed.
- Candidate workflow: all Windows, universal macOS, Android/TV, Linux agent and candidate-signature jobs passed on `3f32863` (run 49183645361). Candidate artifacts are not production update assets.
- Shared core: **98 passed**, one intentionally ignored in the unit run. Mobile terminal/monitor still call the pin-only entry points.
- Live integration: **one scenario passed**, 10.21 s. Disposable Ubuntu 24.04 account, isolated HOME/known_hosts, no server agent. Real direct and one-jump terminal PTY sessions succeeded without profile pins, produced the expected command marker and `29 93` terminal dimensions. Both monitor routes returned memory data. Changed host keys were rejected by terminal and monitor; a missing record was rejected without creating known_hosts. The mobile entry point rejected the same unpinned route.
- Packaged macOS debug app (Tauri custom protocol, version 0.3.56): offline renderer loaded; a jump profile with no pin connected, pasted command produced `GUI_KNOWN_HOSTS` and PTY size `15 95`. Monitor snapshots succeeded over jump (1,505 ms) and direct (2,596 ms) routes. These times are individual observations, not performance benchmarks.
- Browser: **29 editor scenarios and ten state suites passed**, using the built UI and production CSP with isolated mocked IPC. Terminal coverage includes intentionally blocked renderer JS, disabled Connect, visible load failure, successful reload, keyboard input, output acknowledgements, hostile remote markup and multiline-paste confirmation.
- TypeScript/Vite, localization, shared dependency pins, generated help and unified version checks passed. Vite retains its existing large-chunk warning.

## Limits and cleanup

The real SSH runtime was tested on macOS against disposable local Ubuntu; this is not physical Windows 10 GUI validation. No production servers, SSH identities, user known_hosts or production settings were changed. The disposable account and private key were removed and the Ubuntu VM stopped. The local GUI used an isolated HOME and config; its sessions were closed. Public release publication is a separate step.

To repeat the live regression, compile `tunnel-core/tests/desktop_server_tools.rs` with `--no-run`, prepare the documented disposable loopback fixture and execute the compiled test with `--ignored`. It requires `ST_DESKTOP_TOOLS_QA` JSON containing host, port, user, key_path, qa_home and wrong_known_hosts, and an isolated HOME equal to qa_home. Never point it at a production account or normal known_hosts: it deliberately substitutes the fixture trust file to test rejection.
