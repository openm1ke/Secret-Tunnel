# AdGuard DNS preset — development QA, 2026-12-14

Development branch: `codex/adguard-dot-preset`, based on public 0.3.56. The measurements below used development builds before the release version bump. The user subsequently authorized merging and publishing these changes as **0.3.57**.

## Behavior

Desktop, Android/TV and iOS offer **AdGuard DNS · блокировка рекламы · DoT**. Selecting it sets resolver `94.140.14.14`, `domains=selected`, TLS name `dns.adguard-dns.com`, port 853. Desktop/iOS require Save; Android persists all four fields in one preferences transaction. Settings apply to the next tunnel session. Existing profiles are not automatically changed. Advanced overrides remain possible and incomplete/modified AdGuard parameters display as custom DNS.

The preset filters advertising/tracking domains using the provider's list. It does not install a separate filter, inspect HTTPS content or promise removal of Twitch/YouTube video ads. Applications with their own DoH/DoT keep their own policy. Provider configuration: https://adguard-dns.io/kb/general/dns-providers/ ; DNS limitations: https://adguard-dns.io/kb/adguard-home/faq/ .

## Server issue found and fixed

RU had agent **0.3.31** without `dns_tls`; the preflight rejected DoT instead of falling back. FR had agent **0.3.56** and successfully filtered raw DNS over TCP/UDP, but its domain resolver accepted AdGuard's `0.0.0.0` answer as a connection address. A domain SOCKS CONNECT could then reach a listening service on the VPS itself.

The resolver now rejects unspecified IPv4/IPv6 addresses, including IPv4-mapped `::ffff:0.0.0.0`, before TCP/UDP destination creation. It rejects the complete lookup if any returned address is such a sinkhole. This also covers a mixed ordinary/sinkhole answer and does not change explicitly configured internal DNS or valid loopback answers. No own domain list is introduced. Unit fixtures verify rejection and recovery for the next ordinary name.

## Authorized agent update

The user explicitly approved updating both RU and FR with the test agent. Built Linux x86_64 static-musl agent with the existing `download` feature; version remains 0.3.56 and this binary is **a development build, not the public release binary**. SHA-256:

`0121ac7ef2b3d469f68960656b10a225f3146f02e96307d2bc02b550b2fb6076`

Used the repository installer with `ST_AGENT_SETUP_FILES=0`: no storage/service/policy setup, no public endpoints and no running-session termination. Both servers passed packaged TCP half-close, empty/voice/51,200-byte UDP, 24 association isolation and EOF checks. Previous binaries and rollback pointers were created and their hashes verified by the installer. Existing agent processes keep the old executable until their SSH sessions reconnect.

Rollback can use the same installer with `ST_AGENT_SETUP_FILES=0 sh install-server-agent.sh --rollback`. Do not overwrite or delete the recorded backup before rollback. RU's previous binary is 0.3.31; FR's previous binary reports 0.3.56. No SSH keys, host trust, application profiles or global DNS settings were changed.

## Real SSH route results

Each route was run twice with the exact preset, strict SSH host verification and an isolated localhost SOCKS port. Each complete attempt checked:

- UDP DNS: `example.com` resolves, `doubleclick.net` returns NXDOMAIN or unspecified A sinkhole.
- TCP DNS: same positive and negative controls over the agent's DoT handling.
- Domain SOCKS CONNECT: `example.com:443` succeeds; `doubleclick.net:443` is rejected.
- Independent DNS preflight with TLS name `wrong.example` fails.
- Stopping the fixture closes its local SOCKS port.

| Route | Attempt | Result | Complete scenario, seconds |
| --- | ---: | --- | ---: |
| ru | 1 | PASS | 4.94 |
| fr | 1 | PASS | 6.17 |
| fr-via-ru | 1 | PASS | 7.51 |
| ru | 2 | PASS | 4.59 |
| fr | 2 | PASS | 6.24 |
| fr-via-ru | 2 | PASS | 7.28 |

Times include the positive/negative controls and a second SSH connection for the bad TLS name. They are not ping measurements or throughput benchmarks. All **six scenarios passed** after the agent update. A disposable loopback SSH laboratory with the corrected native agent also passed the same checks in 4.87 seconds.

## UI and build validation

- Browser: 29 editor scenarios and ten state suites passed, including AdGuard auto-selection of DoT/selected DNS, save and tab return, and unchanged legacy/custom DNS. Native IPC is mocked in browser tests.
- macOS native debug app: preset selected through the actual GUI and saved JSON verified as the exact four-field policy. Dedicated test bundle and HOME; production configuration unchanged.
- Android: **55 unit tests passed**, including four DNS tests. Mobile and TV debug APKs built. Android 14 emulator UI selected AdGuard; preferences confirmed resolver, selected mode, TLS name and port persisted together.
- iOS: app and tests built. **Two DNS XCTest cases passed** on iPad Simulator 27.2. UI selection enabled DoT and selected mode; saved settings JSON retained the exact preset. No real iOS Packet Tunnel check: simulator lacks Network Extension support.
- Server: **54 tests passed**, one explicitly ignored, with features `download,share-https`. The first run on the nearly full Mac failed storage admission tests because the existing disk reserve was larger than free space. Re-running on a disposable 4 GiB sparse APFS fixture passed all tests without reducing storage reserves or changing production code. The fixture volume was detached and removed.
- TypeScript/Vite, localization (RU/EN), shared dependency pins, generated help and unified version checks passed. Existing Vite chunk-size and Gradle deprecation warnings remain.

## Release CI fixture recovery

The first release-preparation Windows CI hit WSAEACCES (10013) when binding the
fixture TCP listener to its independently allocated UDP port. The sinkhole
regression itself passed. Windows reserves the two protocols' ranges separately;
a UDP bind cannot reserve the corresponding TCP endpoint. The fixture now
releases the UDP socket and selects a new pair on AddrInUse/PermissionDenied,
with a five-second elapsed-time deadline. Persistent failures still fail the
test. A separate Windows run also exposed WSAECONNRESET (10054) from the
fixture's UDP receive after a reply to an already closed client socket. The
fixture now consumes that Windows ICMP notification and continues serving;
other receive errors still fail. A Windows-only regression alternates closed
clients with live lookups. Production networking code and limits are unaffected.
The unpublished
release run was cancelled before publication; version 0.3.57 is retained.

## Limits and cleanup

No physical Windows 10 GUI, Realme VPN/TUN, iOS device tunnel or long-duration network/sleep test was performed. Real SSH checks exercised the shared Rust engine on macOS, through actual RU and FR servers. Wrong-name failure proves functional rejection in these checks; no independent VPS packet capture was used to prove the absence of all plaintext DNS traffic.

Disposable Android/iOS emulators were removed; temporary native app closed. The production Mac profile settings were not changed. Private endpoint/credential references and original server logs stayed outside the repository. Public evidence includes screenshots and only endpoint-free live test summaries. Both server test agents remain installed as approved, with rollback backups.

The opt-in regression is `tunnel-core/tests/adguard_dns.rs`. `ST_ADGUARD_QA` points to private JSON containing `target` and ordered `jumps` profiles (name, host, port, user, key_path, optional host_key_sha256). It never writes application configuration or known_hosts. Run the compiled ignored test deliberately against an authorized SSH route; normal CI skips it.
