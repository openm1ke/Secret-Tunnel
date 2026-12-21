<h1 align="center">
  <img src="site/assets/logo.svg" alt="Logo" width="42" height="42" align="absmiddle">
  Secret Tunnel
</h1>

<p align="center">
  Choose which apps connect through your own SSH server.<br>
  Everything else keeps its usual connection.
</p>

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/releases.html"><strong>Download</strong></a>&nbsp;&nbsp;&nbsp;<a href="https://openm1ke.github.io/Secret-Tunnel/">Site</a>&nbsp;&nbsp;
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html">Knowledge&nbsp;base</a>&nbsp;&nbsp;&nbsp;<a href="README.md" lang="ru">Русский</a>
</p>

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/#features">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/readme/overview-dark.webp">
      <img width="100%" src="docs/readme/overview-light.webp" alt="Secret Tunnel on desktop and Android showing the active route, transfer rates and connection time">
    </picture>
  </a>
</p>

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#windows">Windows</a>&nbsp;&nbsp;&nbsp;<a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#macos">macOS</a>&nbsp;&nbsp;
  <a href="https://openm1ke.github.io/Secret-Tunnel/guide.html#android">Android</a>&nbsp;&nbsp;&nbsp;<a href="https://openm1ke.github.io/Secret-Tunnel/guide.html#android-tv">Android&nbsp;TV</a>
</p>

## Your first connection

You need **a Linux x86_64 server with SSH access**. No Secret Tunnel account is required. If you are still choosing a server, the app can [compare plans and latency](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#hosting-catalog).

1. **[Download the app](https://openm1ke.github.io/Secret-Tunnel/releases.html)** for your device. Per-app routing requires administrator privileges on Windows and the [ProxyBridge extension](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#macos) on Mac. Phones and TVs have separate APKs.
2. **[Add your server](https://openm1ke.github.io/Secret-Tunnel/guide.html#quick-start).** On desktop, open **Servers → Setup wizard**. On your phone, tap **Set up connection**. Enter the address and choose a sign-in method. Verify the [host key fingerprint](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#host-key) with your provider, then let the wizard install the agent.
3. **Choose apps and connect.**
   - On desktop, press **Start** in **Overview**. Select programs under **Apps**, click **Enable interception** and restart those programs.
   - On Android, select apps first, tap **Connect** and approve the VPN request.

Already set up on another device? [Transfer your profile](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#profile-transfer) using a QR code, a link or a `.stprofile` file. Send the decryption code separately.

## What you can do

- **[Choose a route](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#servers).** Connect to one server or chain several together. Set a backup route for recovery.
- **[Store files on your server](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#desktop-files).** Upload an entire folder to Drive, pause the queue and resume later.
- **[Monitor your server](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#ssh-terminal).** Check CPU, memory and disk usage. Open the built-in SSH terminal to run commands.
- **[Check connectivity](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#diagnostics).** See which apps are sending data, measure speed and test TCP, UDP, DNS and IPv6 through the proxy.

<p align="center">
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#applications">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/desktop-applications-dark.webp">
      <img width="49%" src="site/assets/screens/desktop-apps.png" alt="Selecting desktop apps for the tunnel">
    </picture>
  </a>
  <a href="https://openm1ke.github.io/Secret-Tunnel/knowledge.html#desktop-files">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/desktop-files-dark.webp">
      <img width="49%" src="site/assets/screens/desktop-files-light.webp" alt="Server files and folders in Drive">
    </picture>
  </a>
</p>

<details>
<summary><strong>Android and Android TV</strong> · First launch, app selection and remote controls</summary>

<p align="center">
  <img width="31%" src="site/assets/screens/android-start.webp" alt="Setting up or importing a server profile on Android">
  <img width="31%" src="site/assets/screens/android-apps.png" alt="Finding and selecting Android apps">
  <img width="31%" src="site/assets/screens/android-settings.png" alt="Android themes and accent colors">
</p>

Use the arrow keys on the remote to move through the TV menu and press OK to confirm. You can [import an existing profile from USB](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#android-tv).

![Android TV home screen on an emulator with Overview selected in the sidebar](site/assets/screens/android-tv-home.webp)

</details>

## How the tunnel works

The embedded SSH client carries TCP and UDP over an encrypted connection to your server. Only the last server in a chain needs the [agent](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#agent). **Keep the app and agent on the same release.** Desktop also provides a [local SOCKS5 proxy](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#proxy).

The light in the tunnel indicates an active SSH connection. Overview reports app interception, disconnect protection and DNS separately. System DNS on macOS may still go directly to the network. On Android, disconnect protection lasts while the OS keeps the VPN active.

<details>
<summary><strong>Keys, DNS and updates</strong></summary>

- SSH encrypts the connection to the exit server. Protection beyond that point depends on the application protocol, such as HTTPS.
- The embedded client supports [passphrase-protected SSH keys](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#keys). Desktop users can save the passphrase in the system credential store. Android protects imported keys using Android Keystore.
- [DNS over TLS](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#dns-tls) encrypts queries from the agent to the resolver. A browser using its own secure DNS may take a different route.
- The updater [verifies the signed checksum list](docs/SIGNED-UPDATES-2026-11-30.md) for client and agent packages. The Windows installer currently lacks an Authenticode signature and the macOS app is not notarized by Apple.

</details>

## Help

Read the [English user guide](docs/help/knowledge.en.md) or search the [Russian knowledge base](https://openm1ke.github.io/Secret-Tunnel/knowledge.html) by topic or log code, such as [`AGENT_MISSING`](https://openm1ke.github.io/Secret-Tunnel/knowledge.html?q=AGENT_MISSING).

[Illustrated setup](https://openm1ke.github.io/Secret-Tunnel/guide.html) · [Troubleshooting](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#troubleshooting) · [Update the agent](https://openm1ke.github.io/Secret-Tunnel/knowledge.html#agent) · [Setup for AI assistants](docs/SETUP-FOR-AI.md)

## Development

The desktop app uses React, TypeScript and Tauri 2. Android and Android TV use Kotlin. All clients share the [Rust core](tunnel-core/) and [server agent](udp-agent/). The experimental [iOS client](ios/) is available as source only.

[Build from source](docs/development/BUILDING.md) · [Project map](docs/development/README.md) · [Contributing](CONTRIBUTING.md) · [Coding agents](AGENTS.md)

[Latest release](https://github.com/openm1ke/Secret-Tunnel/releases/latest) · [Changelog](CHANGELOG.md) · [Security](SECURITY.md) · [MIT license](LICENSE)
