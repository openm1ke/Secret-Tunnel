# Changelog

## 0.4.39 — 2027-01-01

- On Windows with WinDivert and on macOS, Diagnostics → Statistics now shows current download and upload rates and session totals for the main SSH connection and each dedicated game or voice channel. Expand a finished session to see the breakdown.
- Fixed traffic from dedicated TCP and UDP listeners appearing as unattributed SOCKS traffic. When an app falls back to the main SSH connection, its usage stays with the app and each byte counts once toward the session total.
- Older sessions retain their original totals. The new breakdown is available for sessions recorded after updating.
- Update the apps and server agent together. No server configuration changes are required.

## 0.4.38 — 2027-01-01

- On Windows with WinDivert and on macOS, each app marked Game or Voice and video gets a dedicated SSH connection for both TCP and UDP. This works for Discord, games and other selected apps, up to eight at once. On Windows these rules take precedence over domain exceptions.
- Dedicated connections start with the tunnel and stay open while idle. If one fails, new TCP connections and UDP use the main SSH while the client reconnects. UDP returns after the agent accepts a new flow. Existing TCP connections stay on the transport that opened them, and apps must reopen broken connections.
- Reconnect the tunnel after changing the marks. Windows TUN and Android routing are unchanged. See the [Windows game test](docs/benchmarks/dbd-windows/README.md) for measurements and limitations.
- Update the apps and server agent together. No server configuration changes are required.

## 0.4.37 — 2027-01-01

- Desktop Overview shows a compact count of selected apps by category. Open the counts to manage apps, or use Back to return from DNS details and restore your scroll position.
- The desktop app remembers the main window size, position and maximized state between launches.
- When small UDP packets on a dedicated game or voice SSH connection take longer to reach the agent and return credit, the client temporarily slows bulk TCP downloads. The limit expires after UDP activity stops. See [measurements and limitations](docs/benchmarks/app-ssh-0436/queue.md).
- On short routes the agent can try a 96 KiB TCP download window and return to 64 KiB if delivery fails to improve or delays persist.
- Update the apps and server agent together. No server configuration changes are required.

## 0.4.36 — 2027-01-01

- Mark up to eight intercepted applications for voice and video or games on macOS, Windows process interception and Android 10+. Each gets an independent SSH connection for UDP. Games use a smaller SSH receive window. TCP and unmarked apps keep using the primary tunnel.
- A valid UDP datagram starts the connection. The first packet can wait up to three seconds for SSH. After a minute without UDP the connection closes until the next datagram. An interrupted connection retries independently while recently active. New associations can use the main SSH during recovery.
- Android can check the server agent version with restricted device access.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.35 — 2026-12-31

- The server agent resumes recently fast downloads with up to 128 KiB per flow on high-latency routes. It also checks for persistent congestion before reducing the session window after a small first round.
- The macOS route probe verifies that the connected SSH socket was bound to the requested physical interface. This corrects misleading measurements when a system VPN is active. The app keeps the user's routing preference.
- Added fixed-rate UDP echoes to the SOCKS5 video probe. See [measurements and limitations](docs/benchmarks/video-route-0435/README.md). Browser playback on Windows still needs verification.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.34 — 2026-12-31

- The server agent uses recent TCP delivery measurements to resume segmented downloads after short pauses. This reduces repeated slow ramps when streaming over SOCKS5. The restart window stays within the current limit and never exceeds 1 MiB.
- Added a [SOCKS5 video and audio probe and short trial results](docs/benchmarks/video-0434/README.md). In one two-hop test over the internet, simulated playback waited 635 ms instead of 1098 ms. Actual Windows browser playback remains unverified.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.33 — 2026-12-31

- The shared tunnel engine and server agent reuse buffers for delivery acknowledgements and release TCP credit with fewer temporary allocations.
- During interactive UDP traffic, the tunnel returns upload credit sooner and avoids small trailing SSH writes. When a busy upload builds a persistent queue, the client can temporarily reduce the TCP window and restore it if confirmed delivery slows.
- In [short two-hop trials](docs/benchmarks/upload-delivery-0432/README.md), the final window adjustment reduced UDP p95 at 4 Mbit/s. At 8 Mbit/s on Mac, median TCP upload speed fell by 3.4% compared with the build before that adjustment.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.32 — 2026-12-31

- Windows Guard checks the owner once per eligible group of consecutive TCP segments. In [short Windows trials](docs/benchmarks/windows-interception-2026-12-30/GUARD.md), median handler CPU time fell by 34% during downloads and 65% during uploads. The desktop app also reduces idle polling.
- Windows keeps DNS protection active during recovery and recognizes a partially started Guard when stopping or updating the service. See the [DNS and recovery checks](docs/benchmarks/windows-interception-2026-12-30/RECOVERY.md).
- With automatic reconnect enabled, Windows can retry a stalled SSH connection after a route change without counting it as a server failure. The early retry requires outstanding TCP data and repeated evidence of loss. In [one Windows test cycle](docs/benchmarks/windows-interception-2026-12-30/SSH-STABILITY.md), the original connection survived three brief disruptions. After the old connection was blocked, the selected application received an HTTPS response in 5.20 seconds.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.31 — 2026-12-30

- macOS resumes child process tracking after restoring capture rules. Guardian waits for process events while idle, and the app performs fewer full process scans. A change of executable under the same PID without a notification can take longer to detect.
- macOS recovers a stopped or crashed ProxyBridge CLI, checks capture after wake and network changes, and retains rules during scheduled SSH retries. See the [recovery tests and limitations](docs/benchmarks/apple-recovery-2026-12-30/README.md).
- The iOS source waits for the HEV packet reader before reporting readiness, rejects stale routes during startup and defers retries during sleep. It uses exit notifications to reduce polling and pauses app statistics requests in the background. iOS is outside the release builds.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.30 — 2026-12-30

- Android discards UDP packets queued during a VPN interruption when the TUN reader restarts. [Recovery tests](docs/benchmarks/android-vpn-recovery-2026-12-30/README.md) recorded no late UDP deliveries on Realme or the emulator.
- Android can [switch to a backup route](docs/benchmarks/android-ssh-stall-2026-12-30/README.md) after a confirmed SSH heartbeat timeout even when TCP stays open. During [active traffic](docs/benchmarks/android-active-stall-2026-12-30/README.md), detection took 34–36 seconds in short tests. The idle heartbeat interval is unchanged.
- After an SSH failure or a network change in [Android Doze](docs/benchmarks/android-doze-2026-12-30/README.md), the VPN keeps protected routes in place and shows recovery until forwarding resumes.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.29 — 2026-12-30

- Idle clients sleep until the next heartbeat deadline or the first new flow. The SSH keepalive and active traffic probe intervals are unchanged.
- Android checks stable networks and idle traffic counters less often. The TUN engine skips fast TCP ticks when only UDP is open. With the screen off and no backup route, the service reacts to SSH failures and checks the packet engine every 2.5 seconds. An isolated TUN failure may take up to 1.5 seconds longer to detect.
- On Realme, TUN thread scheduling events fell from 41 to 11 over ten seconds with a quiet UDP session. See the [system VPN measurements](docs/benchmarks/realme-vpn-idle-0429/README.md) for the controls and limitations.
- The iOS source uses smaller recovery snapshots, waits for network changes while offline and drops the periodic log reader and automatic HTTP self-test. See the [mobile tests](docs/benchmarks/mobile-idle-2026-12-30/README.md). iOS is outside the release builds.
- Update the applications and server agent together. No server configuration changes are required.

## 0.4.28 — 2026-12-30

- Reduce latency for short UDP exchanges through nested SSH jumps. An idle server agent can send flow-control credit and a prompt UDP reply together, avoiding a delayed TCP acknowledgement between the two writes.
- The agent skips the wait during closely spaced UDP traffic. No server tuning or protocol changes are required. Update the applications and agent together.
- In short tests, paired remote p95 fell by 30%. Burst throughput varied slightly (−1.1% remotely and −1.3% on Realme). The iOS simulator showed higher single-packet p95 on a local chain. See the [UDP measurements](docs/benchmarks/udp-ack-0428/README.md).

## 0.4.27 — 2026-12-29

- Reduce stalls in short UDP exchanges when an SSH jump forwards to another jump via direct-tcpip. The client coalesces SSH hints after UDP bursts, with no periodic traffic while idle. No server tuning is required.
- Direct connections, single-jump routes and chains consisting entirely of fixed relay grants keep their existing behavior. Update the applications and agent together.

## 0.4.26 — 2026-12-29

- Linux agents serving fixed SSH relay grants now request immediate TCP acknowledgements after reading from the next SSH server. This reduces stalls in short UDP exchanges on affected chains.
- Update the agent on the intermediate relay to benefit. Ordinary SSH direct-tcpip forwarding is unchanged. No root privileges or system TCP changes are required for the optimization.

## 0.4.25 — 2026-12-29

- Reduce TCP stalls on local SOCKS connections and on Linux and Android SSH chains.
- Reuse small empty multiplexer queues, pass full TCP blocks by ownership and frame UDP replies directly from the agent receive buffer.
- Update the apps and Linux agent together. Existing profiles and the STMUX003 wire format are unchanged.

## 0.4.24 — 2026-12-28

- My Devices on desktop and Android automatically groups grants from the same app installation for owners and masters. Each route keeps its own SSH keys, permissions, pause and revoke controls.
- Update the agents and apps, then refresh All Devices on the invited device to link existing grants. Refresh the list on each managing device. Older grants without a verified link still support manual grouping.
- A separate signing key proves each association. Its public identifier lets servers recognize the same installation across routes. The private key stays out of invitations and profile exports.

## 0.4.23 — 2026-12-28

- See managed devices across servers in My Devices on desktop and Android. Expand a card to review routes, permissions and session status. Unreachable profiles are shown separately.
- Group independent grants under a local card name without changing access. Grouping is local to each installation.
- Invite devices through a multi-hop route from Android with a separate master profile on each relay. The agent checks the fixed destination and requires a one-time approval for the new key. Update agents on every hop before using delegated invitations.

## 0.4.22 — 2026-12-28

- Manage access in My Devices. Only the owner can appoint or remove masters. Masters manage other devices, and organizers can invite participants within their own permissions.
- See who invited a device, its reported hardware, recent events and active sessions. Pause and resume access without pairing again. Existing invitees stay connected under the owner when their organizer loses access.
- Simplify invitations on desktop and Android. Update agents on every hop before using the new controls. Keep the owner’s SSH access available for recovery.

## 0.4.21 — 2026-12-28

- Explain when an SSH key cannot forward a connection or issue device invitations. Keep existing devices and revocation available when issuing invitations is unavailable.
- Distinguish an unavailable IPv6 route from a timeout on Android. Keep IPv6 blocked for selected apps until both TCP and UDP checks succeed.
- Count UDP diagnostic failures separately from application traffic drops. Update the client and agent together for accurate counters.

## 0.4.20 — 2026-12-28

- Pair Android TV from a phone on the same local network using a one-time QR code. Review the invitation on the TV before accepting.
- Invite devices through pinned SSH chains with separate guest keys per hop and fixed relay destinations. Owner keys stay on the owner's device. Update the clients and agents on every hop together.
- Show the last service start, preserve invitations during refresh and confirm cancellation. Warn about incomplete relay removal when a connection breaks during revocation.

## 0.4.19 — 2026-12-28

- Pair a new device to a direct, pinned SSH profile using a single-use invitation and a separate code. Generate the permanent key on the recipient and revoke it independently, including live agent sessions.
- Enforce separate tunnel and file permissions in the agent. Keep shell, forwarding, and device administration unavailable to invited keys. Store each guest's sealed Drive binding separately from the account owner's key.
- Guide first connections and help diagnose problems using current session evidence. Explain traffic capture and disconnect protection per app.
- Improve remote-control focus on Android and Android TV. Verify two QR image enrollments, file integrity and independent revocation on a physical realme with an isolated Linux account.

## 0.4.18 — 2026-12-27

- Close STMUX before disconnecting SSH hops on normal Stop. Retire a stale Linux agent earlier only with a flushed heartbeat and corroborating TCP retransmission and ACK evidence.
- Bound server TCP bursts during repeated DNS replies on long paths. Validate mixed HTTPS and DNS traffic in eight realme sessions across two SSH hops.
- Finish IPv6 probing once both TCP and UDP are verified. Preserve selected-app capture and the network stabilization interval on Android.
- Reduce idle Android accounting and monitoring work. Wake the sampler on the first packet or shutdown.

## 0.4.17 — 2026-12-27

- Resume server-side STMUX TCP transfers gradually after a confirmed bulk idle interval. Preserve initial credit after light requests and retain delay feedback at the lower bound.
- Reuse the bounded STMUX write batch and reduce UDP allocations. Keep DNS policy enforcement on mixed UDP associations and validate server TCP targets before dispatch.
- Exercise idle downloads and agent loss through two SSH hops on realme. Direct IPv6 verification still requires a suitable physical network.

## 0.4.16 — 2026-12-27

- Detect sustained silence on active SSH transports sooner. Require a flushed heartbeat, previous acknowledgements and repeated traffic demand. Allow extra time for high latency, jitter and local queue pressure.
- Let a stalled primary SSH chain try its configured backup after a confirmed heartbeat timeout. Preserve host key verification and the switch cooldown.
- Keep selected Android apps captured when a managed VPN start cannot load the profile. Handle rapid Stop/Start requests and changes to either address family during recovery.
- Validate four Wi-Fi and mobile handovers on realme. Direct IPv6 validation remains pending. One sample per IPv4 and IPv4 DNS lane lacked a nearby successful control during a network change.

## 0.4.15 — 2026-12-26

- Fix Android selected-app traffic escaping during network recovery by retaining one VPN network and both address families throughout the session.
- Block forwarding for all selected apps while SSH recovers. Explicit stop still ends capture.
- Validate the fix with continuous TCP, UDP and DNS probes on realme, including recovery of IPv6 delivery through the German exit. Direct IPv6 leak validation still needs an IPv6-capable physical network.
- Update desktop etherparse to 0.21.2 following the dependency audit.

## 0.4.14 — 2026-12-26 (unpublished)

- Keep Android VPN capture stable during network recovery. Continuous real-device probes found selected UID traffic escaping while VPN routes were replaced.
- Capture both address families throughout the session. Stop forwarding while SSH recovers, retaining all selected applications inside the VPN until recovery or an explicit stop.
- Add continuous IPv4, IPv6 and DNS probes with separate control UIDs and bounded test fixtures. Direct IPv6 leak validation still requires an IPv6-capable physical network.

## 0.4.13 — 2026-12-26

- Automatically adapt Linux agent SSH channel output to recent TCP reordering and severe RTT growth. Supported servers use their existing SSH port and service. Unsupported telemetry keeps ordinary SSH delivery.
- Preserve host trust, STMUX003 and stricter administrator pacing limits. Add numeric channel diagnostics and recovery, multi-hop and leak regressions.
- Retry Gradle dependency resolution on Maven Central HTTP 429. Preserve compilation and test failures.

## 0.4.12 — 2026-12-22

- Share TCP pacing between Rust Core on Linux and Android and an optional Linux agent observer. Preserve stricter socket limits and avoid replacing an external change during recovery.
- Add an experimental observer for a dedicated, socket-activated SSH service. It stays off on ordinary agent installs. Existing SSH listeners, trust settings and STMUX003 profiles require no changes.
- Add repeatable download, observer failure and recovery checks, plus Android transport reports for playback pauses. The mobile test did not establish the cause of intermittent Reels stalls.

## 0.4.11 — 2026-12-21

- Keep protected Android applications blocked when loading a profile fails during VPN startup.
- Drain nested SSH reads under write pressure, preserve a single recovery deadline and expose transport diagnostics. Desktop SSH connections and checks now use the shared Rust engine.
- Temporarily pace outgoing SSH traffic on supported Linux and Android sockets after a sharp RTT increase with reordering and a small congestion window.
- Add repeatable fault, delivery and leak controls. Severe server-side packet reordering can still slow downloads. Server socket pacing is a lab experiment only.

## 0.4.10 — 2026-12-20

- Redesign the Android and experimental iOS overview with guided setup, a shared landscape, native transitions and a session clock. Animate traffic only on fresh directional samples and honor motion settings.
- Separate Android app capture from connection status. Keep detailed checks and traffic history expandable. Reset rate sampling across sessions, counter resets and long gaps.
- Improve mobile navigation, large text, keyboard search, file setup, server profiles, terminal, monitoring and theme previews. Keep Android TV remote focus and navigation.
- Update Russian and English help, screenshots and mobile regression coverage. Keep the existing SSH engine, keys, profiles and file formats.

## 0.4.9 — 2026-12-20

- Redesign the desktop overview around server selection, the current SSH route, Start, Stop and Restart. The tunnel light reflects session state. Directional motion requires recent traffic from the current session and respects reduced motion.
- Show interception, disconnect protection and session DNS independently. Expire stale observations and keep detailed diagnostics and the journal available on demand.
- Simplify server profiles, app selection, settings and navigation. Show automatic application of changes, pending edits and recovery actions. Give the SSH terminal and server monitor direct entries.
- Move the Drive upload queue above the file list, distinguish current-file progress from completed files, and keep pause and recovery available across tab changes.
- Refresh the built-in guide and screenshots. Keep network behavior, native commands, stored profiles, keys and file formats unchanged.

## 0.4.8 — 2026-12-20

- Share typed server monitoring with cancellation and bounded responses across desktop, Android and iOS.
- Consolidate signed agent download planning, installation and version confirmation in Rust.
- Project session and probe diagnostics from the same generation. Keep OS interception and fail-closed evidence unknown without independent confirmation.
- Add Android AAR and Apple XCFramework packaging with independent native consumers. Validate disposable direct/jump SSH and signed agent installation. Physical-device sleep/network acceptance and intermittent SSH channel latency remain open.

## 0.4.7 — 2026-12-18

- Consolidate the unreleased 0.4.6 Drive events with the standalone shared Rust engine, typed execution/errors, generated Kotlin/Swift contracts and isolated source SDK checks.
- Share retry and suspension policy across Android, iOS Packet Tunnel and desktop. Preserve desktop backoff/jitter, bound transient iOS startup retries, retain network settings during recovery and reject stale callbacks after Stop or route changes.
- Preserve structural SSH startup causes through worker outcomes, JNI/C and desktop recovery. Authentication/host-key failures stop automatic retries; timeouts and transport faults keep their bounded recovery behaviour. Refine generic exit notifications without overwriting definitive or stopped generations.
- Introduce one versioned terminal API across desktop, Android and iOS, with generated phase/size/frame models and typed failures. Preserve bounded ACK-driven output, input ordering, cancellation, renderer isolation and the rule against reconnecting/replaying shell commands.
- Validate real disposable direct/jump PTY, Android Activity/WebView, Swift/C, isolated SDK and Android/Windows candidates. Keep physical-device sleep/Doze/NetworkExtension acceptance and cold-VM SSH channel-admission timeouts as explicit open work.

## 0.4.6 — 2026-12-17

- Deliver complete Rust Drive queue snapshots to Android and iOS instead of polling progress. Coalesce frequent progress, keep idle subscriptions asleep, and avoid waking workers for every chunk while a delivery is pending.
- Share one ordered Android native subscription between Activity and foreground service; replace the service network tick with connectivity callbacks and clean staged inputs when their worker finishes.
- Fence stale recovery status with both generation and an in-memory epoch, including queue clear/recreate. Preserve existing journal v1, encrypted files, keys and SSH host verification.
- Keep JNI/C callback contexts alive until unsubscribe completes; bound both native and UI delivery with latest-value slots. Verify real SSH interruption, progress, pause, recovery and integrity on mobile simulators, plus shared contract and lifecycle regressions.

## 0.4.5 — 2026-12-17

- Introduce a versioned typed Rust Drive API shared by Android and iOS: commands, results, errors, queue progress and recovery intent. Preserve all existing file actions and checked catalogue rendering.
- Reject unknown operations, extra fields and unsupported versions without echoing secret input. Keep existing encrypted files, file keys and journal v1 compatible.
- Resume old upload intent without the optional folder field; separate public download selection from durable completion state.
- Verify shared Rust/Kotlin/Swift fixtures, real SSH interruption, pause, suspension and process restart with SHA-256 checks on mobile simulators. Physical-device background scheduling remains separate QA; no SSH speed gain is claimed.

## 0.4.4 — 2026-12-17

- Make the shared Rust SSH/SOCKS/DNS/Drive engine independent of desktop sources. Desktop, Android and iOS consume the same library while retaining their existing cryptographic backends, host verification and wire protocol.
- Share mobile Drive queue recovery policy in Rust: durable intent, bounded retries, network waiting, retained manual pause and automatic continuation after system suspension. Fence stale workers so they cannot erase newer intent or undo pause.
- Avoid repeatedly reading large queue journals while offline. Reject a different file selection while a previous queue is pending instead of silently replacing it; retain encrypted partial files and existing Drive keys.
- Preserve the selected iOS Drive route across asynchronous startup and report journal errors accurately. Fix recursive terminal asset copying that broke repeated Android builds.
- Validate Android/iOS SSH interruption, process restart, pause, suspension and SHA-256 integrity. Complete Windows/macOS native GUI and platform CI. Synthetic SSH A/B found no demonstrated speedup or material transport regression; physical-device Doze and iOS background scheduling remain separate QA.

## 0.4.3 — 2026-12-16

- Add durable mobile Drive download queues with multi-file selection, sequential transfer, retained pause, bounded retries and recovery after app restart. Resume encrypted partial files by offset and authenticate contents before publishing local copies.
- Keep completed downloads available for system export; cancelling the save dialog preserves the local copy. Explicit queue cleanup leaves server files and upload recovery intact.
- Validate SSH interruption, process restart, pause/manual resume and two-file integrity on Android Emulator and iOS Simulator. Use atomic rename for local publication in Android sandboxes.

## 0.4.2 — 2026-12-16

- Update the transitive build-time semver dependency to 6.3.2 for GHSA-rfgr-cjwv-66j6.

- Make desktop server forms, overview facts, app selection, privacy diagnostics and settings adapt to pane width. Keep protection controls above the app list and apply app selections automatically, with explicit failure/retry and preservation of unrelated drafts.
- Guide Drive access recovery on a second PC through encrypted profile import. Retain the local relay route and original profiles, without switching the active tunnel or replacing the encrypted Drive key.
- Keep Android Drive uploads in a foreground service and persist recovery intent on Android/iOS. Resume after SSH interruptions and process restart, preserve manual pause, and use bounded iOS background execution.
- Unify the website palette and theme controls, fix narrow-screen help overflow, and refresh help/screenshots and the development map.

## 0.4.1 — 2026-12-16

- Introduce the desktop Workspace: five primary sections, grouped advanced pages, separate SSH/interception/Guard/DNS status and an on-demand journal. Preserve existing profile editors and native commands.
- Refresh the tunnel-and-light identity with slate arches, a warm exit light and connecting/connected states; use neutral light/dark surfaces with optional blue, graphite and warm accents.
- Bring the shared visual direction to Android, Android TV and iOS; expose files and servers directly while retaining diagnostics and advanced tools.
- Simplify the website introduction and first-run steps, refresh help and demonstration screenshots.

## 0.3.57 — 2026-12-14

- Add an opt-in AdGuard DNS preset on desktop, Android/TV and iOS: verified DNS over TLS, selected DNS for SOCKS domain names and advertising/tracking domain filtering. Existing DNS preferences stay unchanged until selected.
- Reject DNS sinkhole addresses 0.0.0.0, :: and IPv4-mapped unspecified addresses in the server resolver, so filtered SOCKS destinations cannot connect to services on the VPS itself. Keep TLS certificate checks and no plain-DNS fallback.
- Verify filtering over real RU, FR and RU → FR routes, including TCP/UDP DNS, SOCKS domain destinations and wrong TLS-name rejection; validate native UI settings, mobile persistence and agent regressions. See [AdGuard QA](docs/ADGUARD-DNS-QA-2026-12-14.md).

## 0.3.56 — 2026-12-14

- Fix desktop SSH terminal and server monitor for existing profiles verified through known_hosts without a separately stored host fingerprint, including jump hosts. Keep strict host verification and reject unknown or changed keys. Mobile profiles still require confirmed fingerprints.
- Isolate the packaged terminal document from Tauri application CSP injection. Show a recoverable error if its offline renderer fails to load.
- Verify terminal PTY and server monitoring against disposable Ubuntu on direct/jump routes, and reject changed host keys without learning new ones. See [recovery QA](docs/SSH-TOOLS-RECOVERY-QA-2026-12-14.md).

## 0.3.55 — 2026-12-14

- Fix desktop batch uploads for existing SSH profiles verified through known_hosts without an explicit stored pin. Pass the validated native route directly to the shared queue instead of serializing its missing pin as null. Preserve host verification, route tuning and socket binding. Reproduce the old failure, verify single/multiple uploads byte-for-byte, and reject a changed SSH host key.

- Add an interactive SSH terminal on desktop, Android and iOS, using saved pinned direct/jump profiles without a server agent. Support PTY resize, UTF-8/ANSI, terminal keys and interactive programs.
- Bound terminal queues, acknowledge rendered output, preserve input ordering and cancel abandoned sessions. Bundle xterm offline in an isolated renderer, confirm multiline paste and disable remote clipboard access. Mobile backgrounding closes the shell; commands are never replayed automatically.
- Add read-only server monitoring across desktop and mobile: CPU, memory, swap, disk/inodes, network and service status, plus an explicit package-cache check without installing updates.
- Verify real Ubuntu shells on direct/jump routes, macOS GUI commands, Android WebView/JNI and iOS C/WKWebView. Physical Windows 10 and mobile-device runtime checks remain separate. See [terminal QA](docs/SSH-TERMINAL-QA-2026-12-14.md) and [monitor QA](docs/SERVER-MONITOR-QA-2026-12-13.md).

## 0.3.54 — 2026-12-13

- Upload multiple files or complete folders to Drive on Windows and macOS. Drop files and folders from the system file manager into the open Drive. A sequential encrypted queue preserves nested and empty folders, checkpoints completed objects and resumes interrupted transfers without re-uploading completed files.
- Add native Drive screens on Android and iOS, sharing the desktop catalog and encryption. Browse folders, upload and save documents, manage versions and trash, and back up the file key. Existing Drive data opens with the same final SSH server address, port, user and private key after SSH key access has been enabled.
- Keep tunnel traffic ahead of file transfers. Mobile document preparation runs outside the UI thread, retains private staged sources for resuming and supports cancellation. Long-running mobile background transfers remain outside this release's guarantees. iOS remains a source/simulator build rather than a published IPA.
- Verify desktop-to-mobile compatibility and resumable folder uploads against an isolated Ubuntu SSH server, plus native Android JNI and iOS C-bridge transfers. Real Windows Explorer drag-and-drop and physical-device sleep/network changes still need manual QA. See the [Drive QA report](docs/architecture/privacy-hub/MOBILE-DRIVE-QA-2026-12-13.md).

## 0.3.53 — 2026-12-13

- On Windows and macOS, open Drive on another computer with the same final SSH server address, port, user and private key. Enable access once under **Files → File key → Access from other devices** on the computer that can already read the files. Keep a password-protected backup before changing the SSH key or server address.
- Verify an imported file key against existing Drive data before assigning it to that server. Preserve the device key used by other servers and clear the displayed catalog when access fails. See the [transfer instructions](docs/FILES-SETUP.md).
- Identify which server directory has unsafe write permissions when storage setup fails. Keep existing files and storage limits during an agent update.

## 0.3.52 — 2026-12-13

- Open Files in Drive on macOS and Windows. Prepare storage when installing the agent, support setup from the app and preserve existing limits. Automatic capacity reserves space for the host, pending transfers and logs.
- Add opt-in Secret Share with an isolated HTTPS service for public IPv4, expiring encrypted snapshots and link revocation. Include the service and viewer in the signed Linux server archive.
- Give tunnel traffic priority over desktop file transfers. Apply a shared speed limit, reduce it when SSH latency rises and pace background downloads and public Share responses separately.

## 0.3.51 — 2026-12-12

- Add Files on macOS and Windows. Drive encrypts uploads locally, resumes interrupted transfers and keeps folders, file versions and trash. Back up the file key with a password before moving to another device.
- Add an optional HTTPS download queue to the Linux x86_64 agent. The worker fetches files on the server and encrypts the results for Drive. Both storage and the worker require explicit [server setup](docs/FILES-SETUP.md).
- Keep public Share links in the local test program. This release adds no public file endpoint.

## 0.3.50 — 2026-12-11

- Windows x64 can route new TCP and UDP connections from all applications through WinDivert with system DNS interception and an exception for the embedded SSH transport.
- Add an optional Wintun adapter for IPv4 and IPv6 internet routes. It forwards TCP and UDP through the main SSH session and restores the original routes on Stop. Use an IP address for the first SSH hop and disable the backup route for this mode.
- Windows resolves child processes as they make new connections, including children started after interception begins. Existing Discord selections also pick up the updater by its installation path.
- Verify child socket attribution and all-app rules on Windows 11. In Parallels, verify TCP, UDP, DNS and route cleanup through Wintun with a local SOCKS endpoint. Physical Windows 10 interception and both new modes over a live SSH server remain open.

## 0.3.49 — 2026-12-11

- Desktop: check whether the SSH exit agent supports DNS over TLS and the selected resolver for SOCKS domain names before enabling interception. On Windows, require reconnecting SSH when the saved DNS policy differs from the active session.
- Windows: show separate statuses for system DNS routing, blocking and unconfirmed protection. After resume or a change to the SSH route, show the result of fresh data-path probes and report unconfirmed UDP separately.
- Update audited Rust dependencies and DOMPurify. See the [dependency review](docs/DEPENDENCY-STABILIZATION-2026-11-30.md).
- Windows 10: verify strict DoT on FR and through RU → FR, check the older RU agent's compatibility errors, and confirm DNS and HTTPS return within 3.07 s after one S3 resume. Physical network switching and the pre-SSH interval after resume remain open. See the [Windows QA report](docs/WINDOWS-DNS-RECOVERY-QA-2026-12-10.md).
- macOS: optionally retain selected application interception rules across SSH disconnects and app exit. A separate Stop action releases the rules. System DNS remains outside this protection.
- Android 10+: support Android-managed Always-on VPN and show the system lockdown state. When device authentication is required, retain the protected routes and wait for authentication before starting SSH. System startup after reboot was verified on Android 14. Automatic restart after forced process termination remains open.
- Linux agent: prevent new process privileges, add optional non-root enforcement and per-process resource limits, and support a public-only TCP/UDP egress policy with explicit CIDR exceptions. Existing destinations remain available until the server owner configures the policy.

## 0.3.48 — 2026-12-10

- Windows: after an upgrade, switch the saved legacy ProxyBridge path to the bundled component when it supports system DNS protection. Keep custom paths, application rules, and DNS settings. New configurations find the bundled component relative to the installed app.
- Desktop: give manual application rules and the interception component path full-width fields in the expanded Applications settings. Refresh the Windows guide.

## 0.3.47 — 2026-12-05

- Windows: keep system DNS interception active when SSH is stopped; release it only when interception is explicitly disabled. Apply DNS-policy changes to the running redirector and preserve fail-closed behavior while SSH is unavailable.
- Record Windows worker start/readiness and structured SSH route stages so reconnect delays can be distinguished by hop and phase. Keep existing connection deadlines; do not retry an unfinished direct-tcpip channel.
- Validate the exact r2 candidate on Windows 10: direct DNS TCP/UDP returned after explicit Stop in 3/3 cycles; selected traffic remained blocked during SSH loss and recovered without re-enabling interception. A first UDP sent before Stop completed remained blocked as expected.
- RU → FR may still time out before the second SSH handshake because SYN packets are intermittently absent at FR. This network-path limitation is documented separately and is not changed by this release.

## 0.3.46 — 2026-12-04

- Add optional strict DNS over TLS from the final SSH server to the selected resolver. Verify the TLS certificate name and trust chain, reuse bounded connections, preserve DNS IDs and negative replies, and never fall back to plaintext after a TLS failure. Update the server agent together with the app.
- Support encrypted OpenSSH keys in desktop, Android and the experimental iOS client. Keep original key files encrypted; add passphrase inputs to setup wizards. Desktop users can opt in to Keychain / Credential Manager storage; Android can require device authentication for each new manual tunnel start while automatic recovery keeps an active session running.
- Add a dedicated privacy status screen on desktop and Android/TV with observed SSH algorithms, server trust, session DNS, interception state and connection probes. A displayed status is not a guarantee of application capture or leak prevention.
- Preserve encrypted SSH key bytes in QR/link/file transfers. Transfers still require their separate encryption code; an encrypted SSH key also requires its original passphrase on the receiving device.
- Speed up Windows installer driver verification using bounded block comparison, retain an identical locked driver, show progress and stop explicitly on timeout. Retain guard-aware update/uninstall behavior and final native DNS packet protection.
- Validate real Keychain access across process restart, Android/TV unit and lint checks, iOS simulator key handoff, and Realme SSH/DoT through macOS and Ubuntu agents. Windows guard and system DNS options remain experimental and disabled by default; physical sleep/network changes, full VPS UDP/second SSH and iPad extension acceptance remain open. iOS is excluded from published release assets.

## 0.3.45 — 2026-12-03 (pre-release)

- Windows: add optional system DNS capture over SSH and an opt-in persistent application guard. A protected SCM service retains filters across GUI, worker and service failures; explicit Stop releases protection. Keep both options disabled by default.
- Preserve strict UDP client identities, isolate the second UDP route, reclaim closed associations and replace unresponsive workers using bounded heartbeat checks. Fix SOCKS recovery after the listener owner's PID changes and delay listening until SSH is ready.
- Coordinate the Windows installer and desktop updater with Guard. Require explicit Stop before updates; explicit uninstall releases capture and removes the service before deleting the client. Retain application files on unknown state or cleanup failure.
- Validate Windows 10 with Clash: eight GUI restarts, first DNS UDP through interception and SOCKS, three SSH off/on cycles and repeated worker/service crashes. Windows CI covers 26 SCM scenarios, concurrent UDP, hangs and installer failures. Real VPS UDP/second SSH, physical sleep/network changes, global IPv6 and release installer/UAC acceptance remain open.
- Ship the matching Windows, macOS universal, Android/TV and Linux agent as an intermediate pre-release with independently signed update checksums. Existing servers are not updated by publishing these files.

## 0.3.44 — 2026-12-02

- Desktop: separate profile editors and native request coordination from the application shell. Keep connection selection independent of the edited server/proxy and preserve newer input across delayed saves, deletes, background polls and file dialogs.
- Preserve unsaved settings during save/reset requests and retain an unsaved backup-route selection across polling. Bind SSH diagnostic results to the tested form and connection settings so an older result cannot validate a changed address.
- Match the embedded SSH diagnostic deadline for profiles with a pinned host key even when system OpenSSH is selected. Align the desktop CSS minimum width with the native window's 860 px minimum.
- Add permanent browser regressions to CI: 24 editor scenarios plus DNS, route failover, transport health and connection-observation suites. Validate Russian/English, light/dark themes, native macOS saves and Windows/macOS/Linux CI.
- Publish matching Windows, macOS universal, Android/TV and Linux agent versions together with independently signed update checksums. The networking behavior and DNS controls introduced in 0.3.43 are preserved.

## 0.3.43 — 2026-12-02

- Desktop and Android/TV: choose the DNS server for captured TCP/UDP port 53 traffic, including a custom numeric IPv4 address. Apply one immutable DNS policy to the main SSH, priority UDP SSH and backup route; saved changes take effect on the next manual connection.
- Add an explicit SOCKS domain-name mode: preserve the exit system resolver by default, or use the selected DNS through the updated agent. Selected mode never falls back to system DNS on errors and requires the agent's negotiated domain_dns capability.
- Server agent: share an asynchronous resolver across TCP/UDP domain flows within each SSH session, coalesce concurrent name lookups and cache responses according to TTL. Bound cached answers, live lookups and legacy UDP name mappings; retain capacity limits when blocking system lookups outlive their callers.
- Match raw UDP DNS replies to their original request and resolver without rewriting DNS IDs or payloads. Bound pending request memory, reject ambiguous collisions and retire failed admissions so one query cannot overwrite another query's return address.
- Show active DNS settings in diagnostics and explain exit-side local DNS, Android Private DNS, application DoH/DoT and the remaining Windows system-DNS capture boundary. Update the setup guide and screenshots.
- Validate physical Android 14 DNS failure/recovery, protected Wi-Fi reconnect, backup routing, the second UDP SSH and mixed traffic. Check the existing SSH chain without modifying production agents; document ColorOS and direct-DNS control limitations.

## 0.3.42 — 2026-12-01

- Desktop and Android/TV: add an optional backup SSH server or chain. Switch after two retryable route failures, retain reconnect backoff and allow at least 30 seconds between route changes. Keep the configured primary unchanged and stay on a working backup until manual reconnect; authentication and host-key failures stop recovery.
- Validate TCP and UDP/DNS through the exit before accepting a backup-enabled route as connected, and monitor data-path checks independently of SSH liveness. Preserve desktop interception rules, local proxy ports and the Android VPN block for protected applications during recovery. Existing connections are not migrated between SSH sessions.
- Show transport acknowledgements, payload progress, queue budgets and fresh server statistics separately, including the optional second SSH for priority UDP. Display the actual active route and reconnect wait.
- Add an opt-in bounded connection journal with independent process/UID, interception-rule, DNS-name and actual SSH-route observations. Keep uncertain relationships explicit, retire old session observers safely and record priority-SSH fallback.
- Server agent: keep periodic diagnostic Stats inside SSH and disable implicit syslog snapshots by default. Allow server logging explicitly with the trailing --syslog-diagnostics flag, reducing avoidable journal traffic without removing client diagnostics.
- Validate real Android VPN chain-to-direct failover, protected traffic during a dual-route outage, automatic restoration, host-key rejection and Stop during backoff. Publish Windows, universal macOS, Android/TV and the matching Linux agent with independently signed checksums.

## 0.3.41 — 2026-12-01

- Android: reconnect SSH and packet forwarding after a prolonged Doze interval or suspended monitor, including wake-up on the same Wi-Fi network. Avoid repeated reconnects during Doze and retain the VPN block for protected applications during recovery.
- Android/TV: show and retain the last recovery reason, duration, attempt count and result on the connection screen and in the copyable diagnostic log. Ordinary idle traffic does not trigger a restart.
- Keep the first terminal SSH worker error across repeated status polls on every client. Desktop recovery resets its retry backoff only after a stable running interval.
- Require independently signed update checksums for desktop/mobile updates and server-agent installation; verify the signature, version and payload before installation. Publish signed checksums together with every supported platform and the agent. Add a restrictive desktop Content Security Policy.
- Stabilize shared SSH dependencies, update the reviewed Rust/Tauri/frontend and Android build toolchains, and validate cross-platform builds. Retry the bounded OpenSSH session-slot release race after agent discovery without weakening host-key verification.
- Validate Android 14 VPN TCP/UDP before and after forced Doze with an intentionally stalled old agent: recovery in 7.18 seconds, followed by 63 TCP and 72 UDP exchanges without errors. Confirm protected traffic stays blocked during server outage and resumes automatically after server return. Overnight Realme behavior still requires device verification.

## 0.3.40 — 2026-11-29

- Desktop: keep the SSH server or local proxy being edited selected after saving and background refreshes. Editing a profile remains independent of the profile selected for the tunnel connection.
- Desktop: ignore older configuration polls after a command returns an updated configuration. A delayed save preserves a different profile selected in the meantime and any edits made after the save started.
- Desktop: preserve selection and unsaved input on save failures; after deletion, show an existing profile without overwriting a newer editing context.
- Validate 11 browser scenarios with mocked native commands, covering existing/new profiles, repeated saves, polling, failed writes, delayed responses and deletion. TypeScript, production UI build and localization checks pass.

## 0.3.39 — 2026-11-29

- Windows: retain a byte-for-byte identical WinDivert driver during reinstallation instead of trying to overwrite its loaded `.sys` file. Keep the original signed driver and existing application settings.
- Windows: install and verify a missing or different driver before replacing application files. If Windows denies access, offer retry/cancel with an explanation; silent installations return an error instead of skipping the driver.
- Windows: preserve the reusable driver during update uninstalls and avoid scheduling its deletion after reboot, which could affect a subsequent reinstall.
- Add NSIS installer regression tests for file locks, damaged drivers, Unicode paths, failed replacement and uninstall/reinstall cycles to Windows CI and release builds. Validate the scenarios with pinned NSIS 3.11 in a Windows 11 ARM64 virtual machine; a full Windows 10 installation with the real driver still requires device verification.

## 0.3.38 — 2026-11-28

- Add English alongside Russian on desktop, Android and Android TV, with a shared translation catalog. Choose the language under Settings → Appearance → Language; Russian remains the default.
- Remember the language on each device and switch the interface without restarting the tunnel. Translate the desktop tray menu and Android VPN notifications while preserving server names, application names and SSH connection settings.
- Localize the connection wizard, hosting catalog, server transfer, connection checks, statistics, speed tests and common errors. Include an English offline help document and update the Russian setup guide and its settings screenshot.
- Keep network state identifiers and statistics categories independent of display language. Verify interpolation, unchanged user-provided arguments, language persistence and Android's stricter ICU regular expressions with shared-catalog and device tests.
- Update the experimental iOS interface and native permission descriptions with Russian and English resources. Validate the interface and localization in the iPad simulator; iOS is not included in public release artifacts.

## 0.3.37 — 2026-11-28

- Add a dedicated hosting catalog to desktop, Android and Android TV, with country flags, monthly prices, hardware, traffic conditions and provider links. The experimental iOS client includes layouts for iPhone and iPad.
- Compare latency with five short TCP connections from the current device. Filter countries, sort results, cancel checks and return to the SSH setup wizard after purchasing a VPS. Providers without a confirmed endpoint remain visible without a network probe.
- Include OVHcloud, ITLDC, Timeweb Cloud, FirstVDS, IPHoster, Vultr and Hetzner. Daily GitHub Actions refreshes official sources and publishes validated data independently of app releases.
- Preserve the last valid catalog and each offer's original verification date on source failures. Keep catalog data separate from SSH profiles, reject unsafe test addresses and refuse measurements while the application's tunnel is active.
- Validate adapters, cache, cancellation, site publication and the shared contract. Verify desktop/mobile builds, iPad refresh and real TCP checks. Latency and advertised port speeds do not guarantee rented VPS performance.

## 0.3.36 — 2026-11-26

- Verify server IPv6 TCP and UDP egress independently inside SSH. Android enables IPv6 only when both checks succeed, and repeats them after reconnecting or changing networks; otherwise IPv6 stays blocked while IPv4 remains available.
- Reject unsupported numeric IPv6 destinations in the embedded SOCKS engine without a direct fallback. Preserve tunnelled DNS redirection and IPv4-mapped addresses.
- Experimental iOS: capture both IPv4 and IPv6, apply the full-tunnel network policy, and use the first SSH hop as the VPN entry address. IPv6 stays inside the VPN even when the server has no IPv6 egress.
- Include separate IPv6 TCP/UDP results in Android diagnostics. Add isolated VPN probes and regression tests for capability checks, blocked traffic, DNS and connection cleanup.
- Validated Android 14 VPN network changes and physical iPad TCP/UDP traffic, including an SSH chain. A separate valid iPad control confirmed that a Wi-Fi-scoped IPv6 connection cannot bypass the active VPN; repeated controls in two other runs were unavailable before VPN startup and were inconclusive.

## 0.3.35 — 2026-11-24

- Retire a UDP association when its server receive task exits, so the client can recreate the mapping instead of keeping a connection that sends requests but cannot receive replies.
- Bound UDP socket sends to five seconds and interrupt them when their flow closes, releasing held receive credit on both the client and server.
- Android: include UDP receive failures, app and Android versions, and the device model in copied diagnostics.
- Validated 35 minutes of Android VPN traffic, SSH rekeys and recovery after injected UDP mapping failures and packet loss on Android 14 and 17. The reported Realme slowdown still needs a device log to establish its exact cause.

## 0.3.34 — 2026-11-23

- Windows: confirm that the update helper is ready before quitting the app. Keep a separately verified installer copy, show installation progress, preserve the existing install directory and reopen the app after installer failures. Startup failures leave the app open; persistent diagnostics appear after restart.
- Windows: load the helper's modules from the native Windows PowerShell directory so launching from PowerShell 7 or CI does not hide required commands.

## 0.3.33 — 2026-11-23

- Share saved SSH servers by QR code, encrypted link or `.stprofile` file. Transfer a server with its SSH jump chain, or all configured servers, from «Серверы» → «Поделиться».
- Android and the experimental iOS client scan transfer QR codes. Android TV imports files through the system document picker, including USB drives exposed by its file provider; file-manager fallback is available when the document picker is missing.
- AES-256-GCM protects the connection settings and private keys, with an independently generated 100-bit transfer code and Argon2id key derivation. The code is never included in the QR, link or file. Imports validate the data, show a preview and create new profiles without replacing existing settings.
- Preserve SSH host fingerprints and enforce them with the embedded SSH engine. iOS now also resolves and validates imported SSH jump chains.
- Validated desktop export/import, cross-platform QR decoding, Android mobile and TV imports without network access, wrong-code rejection, bounded decompression and preservation of keys, routes and existing profiles. Physical camera scanning and USB import on a real television still require device testing.

## 0.3.32 — 2026-11-22

- Desktop, Android and the experimental iOS client have a step-by-step SSH setup wizard. Use an existing private key or sign in with a server password to generate and register a separate Ed25519 key, then verify a fresh key-based login. The password is not saved.
- Confirm the SSH host fingerprint before sending credentials. The wizard keeps a progress log, explains common connection errors and supports retries without duplicating a generated public key on the server.
- Check the server agent and install the matching Linux x86_64 build after verifying its SHA-256 checksum.
- iOS stores multiple server profiles with separate keys and preserves the previous single-server configuration. Switching profiles requires stopping the VPN.
- Validated password enrollment and existing-key setup against Ubuntu, Android 14 instrumentation and iOS simulator tests. Two server profiles were also checked on iPadOS 15.8.8 with system VPN, HTTPS and matching exit addresses.

## 0.3.31 — 2026-11-16

- Android and Android TV refresh the app list after installs, removals and updates, and when returning to the app. The list keeps the search and selected apps.
- Desktop refreshes the app list on opening its tab, returning to the window and every 15 seconds while the tab is focused. Manually added executables stay in the list.
- The Android and Android TV header displays the tunnel animation from the desktop tray and shows the tunnel state with its arches and exit light.
- Android keeps older process exits in the journal and shows a startup warning once when Android confirms that the last tunnel startup was interrupted.

## 0.3.30 — 2026-11-16

- Android TV gets a separate signed APK and a scrollable vertical menu with every section accessible from the remote.
- Fixed VPN startup on 32-bit ARM Android TV devices. Android now reports native startup errors and unexpected exits during connection.
- Android TV keeps focus on the server version check, shows focus on switches and lists, and scrolls the journal with the remote.
- The website and built-in help explain how to install the Android TV APK from a USB drive.

## 0.3.29 — 2026-11-15

- Desktop: server checks return a result or a timeout without blocking tunnel controls. Fixed a crash in the embedded SSH check that left the button waiting.
- Android: verify a saved SSH server, its fingerprint, and the server agent while the VPN stays connected. The server screen shows the result and lets you retry after a failure.

## 0.3.28 — 2026-11-14

- Android: disable automatic darkening only on API 29 and later. Android 8 and 9 keep the built-in appearance options, and both APK variants pass Android Lint.
- Includes the appearance changes from 0.3.27, whose release build was blocked by Android Lint.

## 0.3.27 — 2026-11-14

- Desktop and Android: choose system, light or dark appearance under «Настройки» → «Оформление». The choice applies immediately and is remembered after restart.
- The iOS development build offers the same three choices under «Настройки» → «Тема».
- Website: choose an appearance in the header. The preference follows across the home, setup, knowledge base and downloads pages.

## 0.3.26 — 2026-11-14

- Android: the VPN restores SSH after switching between Wi-Fi and mobile data. The per-app «Блокировать при обрыве туннеля» checkbox keeps selected traffic from going direct while Android holds the VPN interface.
- Android: a network change interrupts the speed test, closes its connections and leaves the app running. An interrupted run is excluded from history.
- macOS, Windows and Android 10+: the «Голос» profile can use a separate SSH connection for UDP from marked apps. New UDP flows fall back to the primary SSH connection if the second one drops.
- The connection screen reports SSH and interception separately and checks TCP, UDP, DNS and IPv6 through SOCKS. Windows can match verified Dorion WebView2 child processes to their host app when using ProxyBridge.

## 0.3.25 — 2026-11-14

- Android: «Ещё» → «О программе» shows the installed version and checks GitHub for stable releases manually or at startup. New releases show their notes and download progress. The app verifies the APK checksum, version and signature before opening Android's installer.
- Android: check the agent version and install the matching Linux x86_64 agent through the configured SSH route.
- Android: setup instructions and a searchable knowledge base with an offline copy.

## 0.3.24 — 2026-11-13

- Desktop: «О программе» checks for updates and downloads the selected release with SHA-256 verification. On macOS it keeps the previous bundle and restores it if macOS rejects the launch request. On Windows the installed edition waits for the installer to finish successfully before reopening. The portable edition links to the release page.
- Desktop: check, install, or update the agent on a configured SSH server. The client downloads the agent that matches its own version, verifies it, and sends it over SSH. The server installer runs its self-test and preserves a copy of the previous binary for rollback.
- Desktop: searchable setup instructions and knowledge base, with an offline copy bundled in the app.
- Desktop: the application picker offers tiles, a table, and cards, with traffic and selection dates in the detailed views. The server screen shows the latest check result.

## 0.3.23 — 2026-11-12

- Android: «Скорость» with the desktop's tests — quick, full, bandwidth, browsing, mixed, latency and UDP, M-Lab NDT7 — through the tunnel or straight from the phone, on Cloudflare or the nearest LibreSpeed server, with history, exit country and a tunnel-vs-direct comparison. History uses the desktop's `speedtests.json` fields.
- Android: «Статистика» with tunnel sessions and each app's traffic for today, 7 or 30 days or all time, kept in `sessions.json` like on the desktop. Traffic that went through the proxy itself (speed tests, apps set to use it) shows as «Без перехвата».
- Android: the home screen shows the exit IP and country after connecting («Проверять прокси после подключения»), hidden until tapped («Скрывать IP-адреса»).
- Android: bottom tabs are now «Главная», «Приложения», «Скорость», «Статистика», «Ещё»; servers, proxies, settings and the journal are under «Ещё».
- Android: cipher, SSH queue, call priority and UDP windows moved from each proxy profile to «Ещё» → «Настройки» and apply to every connection, as on the desktop. The selected profile's values carry over on update. Server form labels match the desktop: «Порт SSH», «Пользователь», «Подключаться через».
- Desktop: «UDP · загрузка» and «UDP · отправка» in «Для опытных: встроенный SSH», the UDP windows Android already had. «По умолчанию» keeps 1 MiB / 512 slots for downloads and the agent's own window for uploads.
- Server and proxy forms: a Russian name fills the ID by transliteration ("Мой сервер" → `moy-server`), and the ID field can be edited. Before, a Russian name left the ID empty and «Сохранить» disabled, and typing in the ID field had no effect.
- Website: step-by-step install guide with pictures for macOS, Windows and Linux, from a hoster's root password to the first connection: https://openm1ke.github.io/Secret-Tunnel/guide.html

## 0.3.22 — 2026-11-12

- Windows: the application picker shows each program's icon, the one Explorer shows for the program or its shortcut. Entries added by process name only keep a letter badge.

## 0.3.21 — 2026-11-12

- New icon on desktop and Android: a tunnel mouth with the exit light. Android uses an adaptive icon with a monochrome layer for themed icons (Android 13+).
- Desktop tray and menu-bar icon. Closing the window keeps the app and the tunnel running there; the menu shows the tunnel's state and can open the window, connect, disconnect, check speed, open settings and quit. The icon follows the tunnel: a dark light when off, a yellow light when connected, and arches lighting up in turn while connecting. On macOS the Dock icon brings the window back. Setting: "Сворачивать в трей / строку меню при закрытии окна", on by default.
- The sidebar counts selected applications as soon as interception runs; it counted their rules until the Applications tab was opened.
- Statistics count programs an application starts under its own signature as that application: ChatGPT's `codex`, `Codex (Renderer)` and `node` show as ChatGPT.
- Website with a knowledge base, screenshots and every release: https://openm1ke.github.io/Secret-Tunnel/

## 0.3.20 — 2026-11-12

- Fixed the Windows release check for application traffic attribution. The client uses a single deadline for matching a flow, and the test waits for the attribution to finish.
- Includes the desktop interface, statistics, and speed tests from 0.3.19, and the call detection changes from 0.3.18.

## 0.3.19 — 2026-11-12

Desktop (macOS first; Windows shares the interface and the speed tests).

- Redesigned window: route ribbon from this computer through each server to the exit country, full-width traffic chart, a log dock, application icons, country flags on every platform.
- SSH to the server bypasses other VPNs' TUN interfaces on macOS (bound to the physical interface), so a running Clash no longer wraps the tunnel in a second VPN. Setting: "SSH мимо других VPN", on by default.
- Interception on macOS matches what the system reports. Rules carry the code-signing identifier of every program inside a selected app, not only bundle IDs: ChatGPT's agent `codex` is signed `codex` and went direct. DNS that intercepted apps send through the tunnel goes to 1.1.1.1: the system resolver (Clash's 114.114.114.114, a home router) does not answer from the server, which kept Discord at its update check.
- Programs a selected app starts (node, python, MCP servers, updaters) are followed while running, via kernel process events, and get a rule within about a second. Rules change without dropping connections: the old ProxyBridge CLI is stopped without cleanup and the new one only replaces the rules. Setting: "Подхватывать программы, запущенные выбранными приложениями".
- The application picker keeps the selection: shared helper IDs (Sparkle, Mozilla) no longer select or deselect other applications.
- Statistics: sessions with duration, route, exit country and traffic per application, kept locally.
- Journal: connections in plain words (through the tunnel, direct, blocked) with host names learned from tunnelled DNS, filters for events, connections, errors and service entries, IP hiding, repeats collapsed.
- Speed: Cloudflare, LibreSpeed and M-Lab NDT7 tests through the tunnel or over the computer's own connection, with gauges, latency under load, UDP round trips, the exit address and country, a comparison of the two, and a history that shows chains of servers.
- Quitting from the menu stops interception and the tunnel, as closing the window did.
- 0.3.18 (call detection) was not published; its change is part of this release.

## 0.3.18 — 2026-11-12

- A UDP flow counts as a call only while it carries short datagrams both ways, the quieter direction at least three per 500 ms and 30% of the busier one. Short datagrams one way are the ACKs of a download: on a phone the Instagram feed's QUIC flows held the call budget on 18 of 19 snapshots and capped TCP at 96 KiB per round trip, 7–12 Mbit/s on an 85 ms path, and Speedtest triggered it during half of its download. Bench, 4 TCP downloads plus a 2 Mbit/s QUIC-like flow with an ACK per two datagrams: call mode 8 s of 10 before, 0 now; a voice stream is still detected.
- During a call the TCP budget also decides once per round trip on the mean delay of its own bytes. Judging every sample halved it on each delay spike of a jittery path (Wi-Fi with 20 ms jitter) and held it at 96 KiB. On the jitter-free bench voice p95 is 95–99 ms instead of 89 ms on a 10 Mbit/s link with four transfers.

## 0.3.17 — 2026-11-11

- The apps and the server agent share one version number: agent 0.3.17 is the one built with the 0.3.17 apps (the agent was 0.3.13 next to app 0.3.16). `scripts/set-version.py X.Y.Z` writes it to every version file, including the Android versionCode, and the release workflow refuses a tag that any of them does not match (`--check`).
- The standard SSH queue is labelled 4 MiB in the Android and desktop settings; its window changed in 0.3.10.
- `scripts/deploy-agent.sh user@host [ssh options]` builds the Linux agent locally and installs it without the release workflow.

## 0.3.16 — 2026-11-11

- A UDP flow may have up to 512 datagrams unacknowledged instead of 192, and Android and desktop clients ask for a 1 MiB / 512-datagram downlink window by default (was 256 KiB / 192 and 128 KiB / 128). Credit returns once the app took a datagram, so 192 capped one QUIC download at 37 Mbit/s on a 50 ms path and dropped every burst beyond it: a phone lost 6.1% of its downlink datagrams (4 076 of 67 035) in an hour of normal use. Bench, phone-like window, 50 ms: a 40 Mbit/s stream lost 15–25% and a 60 Mbit/s one 45–62%; now 0–0.04%. Voice p95 with a parallel UDP and TCP download 70 → 74 ms.
- Agents announce the new limit in `max_udp_slots`; clients stay within the agent's limit, so mixed versions keep working with 192. The Android UDP window setting accepts up to 512 slots.

## 0.3.15 — 2026-11-11

- The TCP budget without a call decides on the delay its own bytes saw in each round trip, weighted by size, instead of the fastest delivery of the round. Ping replies and other light packets pass the writer's round robin at once; with 1 MiB per connection their fast deliveries hid the queue behind bulk flows, and on a phone 12–15% of a speed test's frames waited over 100 ms on the server (loaded ping about 100 ms). The cut threshold is now max(base/4, 50 ms). Bench, 80 Mbit/s and 50 ms: no frame waits over 100 ms (0.3.14: up to 70 per 8 s); 200 ms route, 16 downloads: 2 instead of 814, loaded ping 220 instead of 261 ms; throughput unchanged.
- 0.3.14 (1 MiB window per connection) was not published; its change is part of this release.

## 0.3.14 — 2026-11-11

- One TCP connection may have up to 1 MiB unacknowledged instead of 256 KiB, in both directions. A single connection carries at most `window / RTT`, so one download or upload was capped at 40 Mbit/s on a 50 ms path and 10 Mbit/s on a 200 ms path. Bench: 40 → 154 Mbit/s at 50 ms and 10 → 41 Mbit/s at 200 ms without a rate limit; 39 → 74 Mbit/s on an 80 Mbit/s link with a 50 ms path and the phone's 1 MiB SSH window. Sixteen connections and calls are unchanged. Each flow still grows into the window gradually, and the session budget keeps the queue short.
- The session receive cap is 1 GiB of promised buffer instead of 256 MiB, so 1024 connections still fit; memory is used only while a local app leaves data unread.
- iOS keeps 256 KiB per connection because of the Network Extension memory limit. The window is `tcp_receive_window_bytes` in the SSH tuning (64 KiB–1 MiB).
- Needs the agent from this release for uploads; downloads use the client's window with any elastic agent.

## 0.3.13 — 2026-11-11

- The TCP budget without a call keeps up to max(base/8, 20 ms) of queue and cuts above max(base/4, 40 ms), instead of 10 and 30 ms. With 10 ms a phone's uploads fell to 46–52 Mbit/s in two of three Speedtest runs. On the bench throughput is unchanged and the loaded ping is 97 ms in the phone-like case (82 ms in 0.3.12, 107 ms in 0.3.10). On the phone the uplink is now limited by per-flow windows instead of the budget; download 61–77 Mbit/s, loaded ping 55–101 ms (0.3.10: 77–188).

## 0.3.12 — 2026-11-11

- The session TCP budget follows delivery delay all the time, not only during a call. Once per round trip it compares the fastest `Delivered` of that round with the uncongested delay: it doubles while there is no queue (from 1 MiB), then grows by a quarter; a queue above max(base/4, 30 ms) shrinks it to leave max(base/8, 10 ms). Before, 8 MiB could wait in the agent and the SSH path. 16 downloads, 80 Mbit/s, 50 ms RTT: ping on another connection 107 → 82 ms with a 1 MiB SSH window; 16 uploads 174 → 72 ms; 200 ms route 369 → 268 ms; 10 Mbit/s with a call 164 → 81 ms. Throughput is unchanged or slightly higher.
- After 5 s without an uncongested sample the budget is halved for two round trips so the kept queue drains and the delay estimate stays the path's own; that estimate is the lowest of the last 10–20 s, so a path that became slower is not throttled for the rest of the session. Diagnostics show it as `tcp_flight.path_delay_ms`; Android shows it in the log.
- A flow with at most 32 KiB in flight draws on a separate 512 KiB reserve, so a ping reply, an API call or the start of a connection does not wait for permits behind bulk downloads, also during a call.
- Profiles without a TCP budget (maximum throughput) are unchanged. 0.3.11 was a test build of a stricter variant that cost a phone 25–50% of its speed and was not published.

## 0.3.10 — 2026-11-11

- The server agent resolves names in UDP destinations outside the packet loop. A slow lookup no longer delays datagrams to known addresses in the same association, concurrent lookups of one name are merged and cached for 30 s, the waiting queue is bounded, and nothing waiting for a name is sent after the flow was closed.
- The default SSH channel window is 4 MiB on desktop and Android (iOS keeps 2 MiB). It bounds the download of the whole session: 16 flows at 200 ms RTT went from 42.6 to 83 Mbit/s on the test bench. Profiles with the reduced queue keep 1 MiB.
- Includes 0.3.9 (TCP budget follows queueing delay while UDP priority is active); its build was not published because a CI package mirror failed.

## 0.3.9 — 2026-11-11

- The Balanced and Voice profiles no longer cap TCP at a fixed 96 or 64 KiB per round trip while UDP priority is active. The budget starts there, grows by about one TCP chunk per round trip while deliveries return near the path delay and halves when a queue builds up. On a 50 ms path, four downloads with a call running reached 157 instead of 15 Mbit/s; voice p95 stayed within 8% of the fixed budget on the shaped 5 and 2 Mbit/s routes. Apps that merely look like a call (reconnect bursts, latency probes, QUIC) now cost little. Requires the agent from this release for downloads.

## 0.3.8 — 2026-11-11

- QUIC downloads no longer switch on the UDP priority budget. Their short ACKs looked like a call on a phone scrolling Instagram, which capped parallel TCP downloads. A flow now counts as a call only while it carries less than about 6 Mbit/s; voice and ordinary video calls still qualify. Requires the agent from this release on the server for downloads.

## 0.3.7 — 2026-11-11

- Fixed new connections being refused while the tunnel showed "Running". Idle UDP flows reserved larger windows than the session budget assumed, so Android ran out after 128 of its 512 flows. The budget now fits the advertised flow limit, DNS associations close 5 s after their reply, and refusals appear once per 10 s in the journal and as a counter in the Android status.
- TCP connections can grow from a 64 KiB to a 256 KiB window while the path stays fast. One connection at 50 ms RTT now carries about 39 instead of 9.6 Mbit/s. Slow links keep 64 KiB, so voice latency is unchanged. Both the client and the agent from this release are needed; mixed versions keep 64 KiB.
- The UDP priority budget now engages only for a sustained run of short datagrams on one flow, never for DNS. Page loads no longer cap concurrent TCP downloads for 15 s.
- Added a native iOS/iPadOS 15+ client with a Packet Tunnel extension (device-wide, IPv4-only, built from source).
- Independent audit with reproducible stands: [report](docs/CLAUDE-INDEPENDENT-AUDIT.md).

## 0.3.6 — 2026-11-10

- Added per-session UDP priority in Embedded SSH. Balanced uses a 96 KiB TCP flight budget during sustained short UDP traffic, Voice uses 64 KiB, and Maximum speed disables the extra budget. The first two profiles require the bundled agent on the destination server.
- Added full-route heartbeat, transport diagnostics and Android network handover recovery. The Android journal shows the negotiated budget and queue timings on both ends.
- Verified Windows SOCKS TCP and UDP, Android per-app VPN and concurrent clients with different settings. The benchmark records the remaining startup delay when bulk TCP and UDP begin together. [Validation](docs/QOS-SCHEDULING-2026-11-10.md).

## Earlier changes

- Added an Android APK target in the same repository: native per-app VpnService, shared Rust SSH/SOCKS TCP/UDP transport, key import protected by Android Keystore, host-key pinning, reconnect, traffic chart and logs. Added Linux/WSL build scripts and Android CI.
- Added protected transport sockets for Android and removed the coarse session lock after SSH authentication so independent channel opens do not block each other.

- Added installed-program discovery, searchable checkbox selection and app-family updater rules, plus manual exe selection and apply-without-restarting-SSH.
- Optimized UDP framing and server output batching, bounded DNS caching and idle-flow cleanup; echo integrity/throughput measurements are recorded in docs/APPLICATION-SELECTOR.md.

- Added Discord updater discovery and exact executable-path rules so Discord Update.exe can be proxied without capturing unrelated application updaters.

- Added experimental Windows application-routing UI and a ProxyBridge/WinDivert adapter; TCP/UDP interception validated with dedicated test processes, Discord voice validation pending.

- Added a local counted TCP relay for System OpenSSH traffic graphs on Windows, macOS and Linux, with bounded connections and cleanup on tunnel stop.

- Prevented SSH and curl console windows from appearing during Windows tunnel operations; debug clients now also use the Windows GUI subsystem.
- Added experimental SOCKS5 UDP ASSOCIATE over an existing embedded SSH connection and a standalone UDP relay agent.

- Added System OpenSSH and experimental Embedded Rust SSH engines.
- Added server, local proxy, and settings tabs.
- Added IPinfo Lite lookup, country flags, proxy IP masking, runtime logs, reconnect settings, and traffic chart.
- Added macOS/Linux/Windows build helper.
