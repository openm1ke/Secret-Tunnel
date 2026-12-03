# Secret Tunnel

> **AI assistants:** helping someone install or set up Secret Tunnel? Follow [docs/SETUP-FOR-AI.md](docs/SETUP-FOR-AI.md) (in Russian, with rules for you at the top). Changing the code? Read [AGENTS.md](AGENTS.md).
> Website, knowledge base and downloads: https://openm1ke.github.io/Secret-Tunnel/

Route selected applications through your own SSH server, on desktop, Android and Android TV. No mandatory service account is required. The embedded Rust engine carries TCP and UDP over SSH, optionally through a chain of servers.

macOS supports selecting installed `.app` programs and routing their traffic through SSH using the signed ProxyBridge Network Extension. Embedded SSH supports TCP/UDP with the server agent; System OpenSSH supports TCP and blocks selected UDP. Setup, the five-process Discord family, limitations and real macOS validation: [macOS per-app tunneling](docs/MACOS.md). Current desktop findings: [macOS audit, 8 November 2026](docs/AUDIT-2026-11-08-MACOS.md).

The Android and Android TV clients share a per-app VPN, TCP/UDP over the Rust SSH core, traffic charts, managed server trust and key import. Android TV has a separate APK and a vertical menu for remote controls. See the [Android and Android TV build and installation guide](docs/ANDROID.md).

Signed Android and Android TV APKs, complete Windows setup/portable packages, universal macOS DMG/ZIP and the Linux server agent are published together by [Publish releases](.github/workflows/release.yml). See [release instructions](docs/RELEASES.md) and [Windows package contents](docs/WINDOWS-RELEASE.md).

Select installed programs using the searchable checkbox list in Applications. See [selector and UDP performance validation](docs/APPLICATION-SELECTOR.md).

Windows uses the packaged ProxyBridge/WinDivert component for per-app TCP/UDP interception. macOS uses the signed ProxyBridge Network Extension; Android/TV use a selected-app VPN. Linux desktop provides the local SOCKS endpoint without the same automatic application capture. iOS remains an experimental app and Packet Tunnel extension, outside public releases.

The embedded engine multiplexes TCP and SOCKS5 UDP ASSOCIATE using `secret-tunnel-agent`
installed at `~/.local/bin/secret-tunnel-agent` on the server. It opens an exec channel on the existing
SSH connection with bounded per-flow credit and queues. Apps and the agent use the same release version; update them together. An incompatible agent is rejected. System OpenSSH `-D` remains a TCP-only alternative; it does not provide the embedded agent's UDP transport.

Current setup instructions and screenshots: [installation and user guide](https://openm1ke.github.io/Secret-Tunnel/guide.html). Older audits and protocol plans under `docs/` describe their dated snapshots, not the current release by themselves.

## Connection reliability and privacy

- Server setup wizard, confirmed SSH fingerprints, chained routes, encrypted profile transfer and a hosting catalog are available in the applications.
- Automatic recovery, an optional backup route, bounded connection observations and transport diagnostics help distinguish SSH failure, stale heartbeat and queue saturation. A separate SSH session can isolate voice UDP when enabled in the voice profile; it does not guarantee a higher total bandwidth.
- Captured ordinary DNS uses the session's selected resolver at the SSH exit. SOCKS domain names use the exit's system resolver by default, or the selected DNS with a bounded TTL cache when enabled. The device-to-exit segment is encrypted by SSH; the current ordinary DNS connection from the exit to its resolver is not DoT/DoH.
- Windows system DNS can be emitted by a shared service outside selected-process rules. An explicit system-wide port-53 guard is being tested separately in `codex/windows-dns-protection`: [scope, packet checks and limitations](docs/WINDOWS-SYSTEM-DNS-2026-12-02.md). It is not part of the unchanged v0.3.44 release and is not a full application kill switch.
- A separate Windows application-guard candidate in `codex/windows-guard-handoff` uses an SCM service to retain capture across controller/worker failure. It can block all ordinary DNS while SSH is down and all captured TCP/UDP during worker recovery; see [tests, limits and explicit release](docs/WINDOWS-GUARD-2026-12-03.md). It is not in the public v0.3.44 release.
- Signed update metadata is verified by an embedded Ed25519 public key for the apps and agent. This is separate from Windows Authenticode and macOS notarization: [update trust](docs/SIGNED-UPDATES-2026-11-30.md).

The [development roadmap](docs/PRODUCT-ROADMAP.md) prioritizes leak tests, protection during failures, key storage and observable diagnostics. An SSH connection or a successful public-IP test alone does not establish that every process and protocol is captured.

## What is inside

- `src/` - React/Vite interface.
- `src-tauri/` - Tauri 2 Rust backend.
- Release builds include the embedded SSH engine (`embedded-ssh` Cargo feature). The backend owns SSH sessions, SOCKS, agent multiplexing, recovery and application commands; System OpenSSH is an optional desktop TCP engine.
- Server profiles, local proxy profiles, selected connection, and IPinfo token are stored in:

```bash
~/.config/secret-tunnel/config.json
```

On Windows the config is stored in:

```powershell
%APPDATA%\secret-tunnel\config.json
```

- The main screen lets you choose a server profile and a local proxy profile, then start or stop the tunnel.
- Server profiles support picking an SSH private key through the native file dialog.
- The status block shows tunnel state, proxy IP, country flag/country, and total received/sent traffic.
- The status block also shows the active SSH engine and app version to make support/debugging easier.
- In System OpenSSH mode a local TCP relay owns the configured SOCKS port and counts bytes forwarded to/from a private loopback OpenSSH listener on Windows, macOS and Linux. These totals include SOCKS negotiation bytes and proxy verification requests; they do not measure encrypted SSH wire traffic. Embedded Rust SSH mode counts received/sent bytes inside the forwarding loop.
- The IP and country lookup uses the IPinfo Lite API through the running SOCKS proxy. Add the token on the Settings tab.
- The Settings tab includes inline help, per-setting defaults, and an option to clear runtime logs on tunnel start.

## Settings

The Settings tab has inline `?` tooltips for each option.

| Setting | What it does | Recommended value |
| --- | --- | --- |
| `SSH engine` | `Embedded Rust SSH` runs the SSH/SOCKS engine and TCP/UDP agent transport. `System OpenSSH` starts the system `ssh` binary for TCP. | Embedded SSH for Windows per-app capture, UDP and chained routes. |
| `DNS through the tunnel` | Resolver for captured ordinary DNS at the exit; `127.0.0.1` refers to the SSH server, not the device. | Default `1.1.1.1`, or a resolver reachable from the exit. |
| `DNS for SOCKS domain names` | Exit system DNS preserves its hosts/internal zones. Selected DNS uses the configured resolver and bounded cache. | Exit system DNS is the compatible default; selected mode requires a matching agent. |
| `IPinfo token` | Enables proxy IP, country, and flag lookup through the running SOCKS proxy. | Optional. Leave empty if you do not need IP/country display. |
| `Hide IPs and tokens by default` | Masks sensitive values in the UI until the eye button is clicked. | On. Useful for screenshots, streams, and support tickets. |
| `Verify SOCKS proxy after startup` | Runs a test request through the local SOCKS proxy after the tunnel starts. | On. It catches broken tunnels early. |
| `Auto reconnect tunnel` | Restarts the selected tunnel after an unexpected SSH exit. | Optional. Enable for long-running connections. |
| `Start selected tunnel on app launch` | Starts the selected server/proxy pair when the app opens. | Off until the selected profile is tested. |
| `Clear logs on tunnel start` | Clears Runtime logs before starting a new tunnel. | Optional. Enable when debugging one clean run at a time. |
| `Reconnect delay, sec` | Wait time before auto reconnect. | `3` to `5` seconds is usually enough. |
| `Default` | Resets only application settings to safe defaults. Server and proxy profiles are not removed. | Use when settings become confusing. |

## Install prerequisites

Install Rust/Cargo:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Then restart the terminal or run:

```bash
source "$HOME/.cargo/env"
```

Install Tauri system dependencies:

- macOS: Xcode Command Line Tools are required.
- Linux: install the WebKitGTK and build packages from the Tauri docs.
- Windows: install Microsoft C++ Build Tools, WebView2 runtime, Rust MSVC toolchain, and Node.js. OpenSSH Client is only required when using the `System OpenSSH` engine.

Windows build checklist:

1. Install Node.js LTS and npm.
2. Install Rust via rustup and use the MSVC toolchain:

```powershell
winget install --id Rustlang.Rustup
rustup default stable-msvc
```

3. Install Microsoft C++ Build Tools and select `Desktop development with C++`.
4. Install WebView2 Runtime if it is not already present.
5. If you plan to use `System OpenSSH`, ensure `ssh.exe` is available in `PATH`. Windows 10/11 usually provide OpenSSH Client as an optional feature.
6. If you build with `--embedded` and select `Embedded Rust SSH`, the app can run tunnels without `ssh.exe`.
7. If building MSI installers and `light.exe` fails, enable the Windows optional `VBSCRIPT` feature.

Official Tauri prerequisites:

- https://v2.tauri.app/start/prerequisites/
- https://v2.tauri.app/distribute/

## Windows Install And Build

Open PowerShell as Administrator and install the base tools:

```powershell
winget install --id Git.Git -e
winget install --id OpenJS.NodeJS.LTS -e
winget install --id Rustlang.Rustup -e
winget install --id Microsoft.EdgeWebView2Runtime -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e
```

In the Visual Studio Build Tools installer, select:

```text
Desktop development with C++
```

Restart PowerShell and verify the tools:

```powershell
node -v
npm -v
rustup -V
cargo -V
git --version
```

Switch Rust to the MSVC toolchain:

```powershell
rustup default stable-msvc
```

Clone the project:

```powershell
git clone https://github.com/openm1ke/Secret-Tunnel.git
cd Secret-Tunnel
```

Install npm dependencies:

```powershell
npm install
```

If PowerShell blocks `npm.ps1` with `PSSecurityException`, either use `npm.cmd`:

```powershell
npm.cmd install
npm.cmd run tauri:dev
npm.cmd run tauri:build
```

Or allow locally installed scripts for the current user:

```powershell
Get-ExecutionPolicy -List
Set-ExecutionPolicy -Scope CurrentUser -ExecutionPolicy RemoteSigned
```

Answer `Y`, close PowerShell, open it again, then run:

```powershell
npm -v
npm install
```

Run in development mode:

```powershell
npm run tauri:dev
```

Build the normal Windows app:

```powershell
npm run tauri:build
```

Build with the embedded Rust SSH engine:

```powershell
npm run tauri -- build --features embedded-ssh
```

Windows bundle artifacts are created under:

```powershell
src-tauri\target\release\bundle\
```

The helper script is a Bash script. On Windows, run it from Git Bash:

```bash
npm run release
scripts/build-release.sh windows
npm run release:embedded
```

For `System OpenSSH`, Windows must have `ssh.exe`:

```powershell
ssh -V
```

If it is missing, enable OpenSSH Client:

```powershell
Get-WindowsCapability -Online | Where-Object Name -like 'OpenSSH.Client*'
Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0
```

For `Embedded Rust SSH`, build with `--features embedded-ssh`; the tunnel can run without `ssh.exe`.

If the app starts but server/proxy/settings changes are not saved, check the local config file:

```powershell
notepad "$env:APPDATA\secret-tunnel\config.json"
```

## Install project dependencies

```bash
cd Secret-Tunnel
npm install
```

## Run in development

```bash
npm run tauri:dev
```

## Build app bundle

```bash
npm run tauri:build
```

Or use the helper script:

```bash
npm run release
npm run release:embedded
# or
scripts/build-release.sh current
scripts/build-release.sh current --embedded
```

The helper builds the current native platform and prints bundle artifacts. `--embedded` builds with the experimental `embedded-ssh` Cargo feature. On macOS it builds the `.app` bundle directly to avoid flaky DMG cleanup issues during local development. Run it on each target OS:

```bash
scripts/build-release.sh macos    # on macOS
scripts/build-release.sh linux    # on Linux
scripts/build-release.sh windows  # on Windows Git Bash/MSYS2
```

Native packaging for all three desktop OSes from one host is not attempted by this script. Use native machines or CI runners for macOS, Linux, and Windows.

For a full Tauri bundle set using `tauri.conf.json` targets, run:

```bash
npm run tauri:build
```

The macOS app bundle is created at:

```bash
src-tauri/target/release/bundle/macos/Secret Tunnel.app
```

## Notes

The app no longer depends on the Bash/autossh SwiftBar helper for normal tunnel operation.

The SSH tunnel mechanism is controlled by Rust. In the optional `System OpenSSH` mode, the system `ssh` executable handles the SSH protocol. Secret Tunnel launches a child process equivalent to:

```bash
ssh -NT -D 127.0.0.1:1080 -p 22 -i ~/.ssh/id_ed25519 user@example.com
```

Rust owns the app state, config, process lifecycle, logs, traffic sampling, IP lookup, reconnect logic, and UI commands.

The Settings tab has an `SSH engine` selector:

- `Embedded Rust SSH` - the in-process `russh` implementation included in releases; carries TCP/UDP with the server agent.
- `System OpenSSH` - the system `ssh` executable, with TCP SOCKS forwarding. Selected UDP is blocked on supported macOS interception; Windows per-app capture requires the embedded engine.

For source builds, enable the embedded engine explicitly:

```bash
cd src-tauri
cargo check --features embedded-ssh
```

The engine authenticates with the configured key, checks server trust, starts the agent over an authenticated exec channel and multiplexes TCP/UDP over STMUX003. The local SOCKS endpoint is also usable by applications with native proxy settings. Build without this feature only when deliberately testing the System OpenSSH path.

## Security Notes

- Do not commit real server IPs, usernames, private keys, IPinfo tokens, or local config files.
- The app stores its config at `~/.config/secret-tunnel/config.json`.
- The app stores the configured IPinfo token in that local config file.
- Desktop profiles store a key path; private keys are not embedded in config JSON. Android encrypts imported key material with Android Keystore. iOS currently uses files with platform data protection in its shared container, not a Keychain-backed SSH key store.
- A confirmed profile fingerprint pins the actual SSH host key, including when a server presents a certificate. Without a pin, legacy desktop modes use `known_hosts`: `yes` requires a match, `accept-new` trusts the first observed key, and `no` disables that check. Verify a new fingerprint through a trusted source; the setup wizard's observation alone is not independent proof of server identity.
- Private keys protected by a passphrase are not yet supported by the embedded engine. System OpenSSH can use its normal key handling; improved embedded passphrase and secret-store support is on the roadmap.
- Fail-closed coverage differs by platform and failure type. Desktop process crashes are not covered by the temporary Windows DNS guard. HTTPS retains its own end-to-end TLS protection; SSH does not hide all connection metadata from the exit server's operator.
