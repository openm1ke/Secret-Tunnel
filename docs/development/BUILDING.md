# Build Secret Tunnel from source

[Русский README](../../README.md) · [English README](../../README.en.md) · [Contributing](../../CONTRIBUTING.md) · [Test commands](WORKFLOW.md#build-and-test)

For an installed app with the matching server agent and interception components, use the [release packages](https://openm1ke.github.io/Secret-Tunnel/releases.html). The commands here build a local development copy.

## Desktop prerequisites

Use Git, Node.js 22 with npm, Rust via rustup and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for the host OS. The repository pins Rust in [rust-toolchain.toml](../../rust-toolchain.toml). The project navigation and verification tools use Python 3.11 or later.

- **macOS** requires Xcode Command Line Tools. For per-app routing, install [ProxyBridge and its network extension](../MACOS.md) separately.
- **Windows x64** requires the MSVC Rust toolchain, Visual Studio Build Tools with **Desktop development with C++**, the Windows SDK and WebView2. Put NASM on `PATH` for the native dependencies. The [Windows packages](../WINDOWS-RELEASE.md) include the traffic interception component.
- **Linux** source builds need the WebKitGTK and build packages listed by Tauri. You can use the local SOCKS5 proxy. Public releases include a Linux server agent and no Linux desktop installer.

<details>
<summary>Windows setup with PowerShell</summary>

Install missing tools with WinGet. Use the Node.js 22 release for compatibility with the project.

```powershell
winget install --id Git.Git -e
winget install --id Rustlang.Rustup -e
winget install --id Microsoft.EdgeWebView2Runtime -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e
```

Select the C++ workload in Visual Studio Installer, restart the terminal and check the tools.

```powershell
git --version
node -v
npm.cmd -v
rustup show
cargo -V
nasm -v
```

If PowerShell blocks `npm.ps1`, use `npm.cmd` for the commands below. The embedded engine works without a system SSH client.

</details>

## Run the desktop app

```sh
git clone https://github.com/openm1ke/Secret-Tunnel.git
cd Secret-Tunnel
npm ci
npm run tauri -- dev --features desktop-files
```

Choose the [Cargo feature](../../src-tauri/Cargo.toml) for the code you are testing.

| Command | Desktop capabilities |
| --- | --- |
| `npm run tauri -- dev --features desktop-files` | Embedded SSH, TCP, UDP, server chains and Drive. Public desktop releases use this feature. |
| `npm run tauri -- dev --features embedded-ssh` | Embedded transport without the desktop file module. |
| `npm run tauri:dev` | Rust Core SSH with TCP and UDP. |

`npm run dev` starts the Vite frontend on its own. Use Tauri for native commands, SSH sessions and system integration. Windows per-app routing also needs the packaged ProxyBridge/WinDivert component and administrator privileges. See the [Windows preparation script](../../scripts/prepare-windows-component.ps1) and [release workflow](../../.github/workflows/release.yml) for the packaging steps.

## Build and check

Run these commands from the repository root with the desktop prerequisites installed.

```sh
npm run build
npm run test:localization
npm run test:editors
cargo test --manifest-path src-tauri/Cargo.toml --features desktop-files --lib --locked
```

The editor tests need Chrome and Python. They use simulated native responses. Test actual routing and recovery separately on the target OS.

Use the host's native toolchain for bundles.

```sh
npm run tauri -- build --features desktop-files
```

On macOS, use `npm run tauri -- build --features desktop-files --bundles app` for a local app without a DMG. The [Bash helper](../../scripts/build-release.sh) exposes this as `npm run release:embedded` on macOS and builds the host bundle on other platforms. Use Git Bash on Windows. Local build output is under `src-tauri/target/release/bundle/`.

For distribution, see [packaging and release instructions](../RELEASES.md) and [signed updates](../SIGNED-UPDATES-2026-11-30.md). A local Tauri build does not produce the complete release set.

## Mobile clients

- [Android and Android TV](../../android/) share a Kotlin client and Rust JNI bridge. See [the toolchain requirements](WORKFLOW.md#build-and-test) and [Android build script](../../scripts/build-android.sh). Set `ANDROID_APP_TARGET=both` for both variants.
- [iOS](../../ios/) uses SwiftUI and a Packet Tunnel extension. The [simulator build](../../scripts/build-ios.sh) can exercise the UI. Testing the extension requires a signed build on a physical device. Public releases do not include an IPA.

## Runtime reference

The [React frontend](../../src/) calls the [Tauri backend](../../src-tauri/). Desktop and mobile clients use [tunnel-core](../../tunnel-core/) for SSH. The embedded engine starts [the agent](../../udp-agent/) on the final server via SSH exec. The [multiplexer](../../stream-mux/) carries TCP streams and UDP associations with per-flow credit and bounded queues. Update the agent and clients together.

Rust Core counts bytes inside the forwarding loop. Existing profiles with `ssh_engine: "system"` load as `embedded`. A compatible agent is required at the exit, including for TCP. External client configuration, forwarding commands, compression and client-specific timers are not used. Explicit profile pins and strict known_hosts checks remain in effect. The Cargo flag `embedded-ssh` is accepted for build compatibility.

Build the development helper with `cargo build --locked --manifest-path tunnel-core/Cargo.toml --example core_ssh`. Set ST_CORE_SSH to the absolute path of the resulting executable for the ignored file roundtrip and session-load.py. The file test accepts ST_FILE_QA_SSH_HOST, ST_FILE_QA_SSH_PORT, ST_FILE_QA_SSH_USER, ST_FILE_QA_SSH_KEY, ST_FILE_QA_SSH_PIN and ST_FILE_QA_REMOTE_COMMAND for a disposable fixture. For authorized deployments use `scripts/deploy-agent.sh user@host -i path/to/key [-p port] [--pin SHA256:...]`. Without a pin, the host must already be trusted. The helper has no interactive passphrase prompt.

### Settings and profiles

| Setting | Behavior |
| --- | --- |
| Local proxy | Defaults to `127.0.0.1:1080`. Use a free loopback port. |
| DNS through the tunnel | The agent sends captured queries to the exit's selected resolver. In this context `127.0.0.1` means the exit server. |
| DNS for SOCKS names | The exit's system resolver preserves hosts and internal zones. The configured resolver is an explicit alternative. |
| IPinfo token | Optional exit IP and country lookup through the running proxy. |
| Hide IP addresses and tokens | Masks sensitive values until revealed. Check screenshots and logs before sharing them. |
| Verify proxy on startup | Checks reachability over SOCKS. Confirm app interception and system DNS separately. |
| Automatic reconnect | Retries after a connection loss with a configurable delay. Test the profile before enabling launch on startup. |
| Clear logs on start | Starts a new session with an empty runtime log. |
| Reset settings | Restores application defaults while preserving server and proxy profiles. |

The desktop configuration contains server and proxy profiles, the active selection, key paths and the optional IPinfo token. Treat it as sensitive. The default paths are `~/.config/secret-tunnel/config.json` on macOS and Linux and `%APPDATA%\secret-tunnel\config.json` on Windows.

Compare a new host fingerprint with an independent trusted source before confirming it. The wizard saves the confirmed fingerprint in the server profile. Legacy desktop profiles without a pin use `known_hosts`. Passphrase-protected keys are supported by the embedded engine. See the [English user guide](../help/knowledge.en.md) and [security policy](../../SECURITY.md) for key handling and reporting.

Older audits under `docs/` describe particular builds. Use the [changelog](../../CHANGELOG.md) and [current knowledge base](https://openm1ke.github.io/Secret-Tunnel/knowledge.html) to check current behavior.
