# Typed SSH startup and recovery causes

Branch: `codex/core-typed-startup-errors`, based on merged PR #17 (`0a1edb8`).
No version bump, production server change, tag or public release.

## Boundary

`embedded_ssh::start_typed_cancellable` returns the existing shared `ApiError`
(code + original diagnostic message). The code survives route admission, worker
outcome, JNI/C session API and the platform recovery consumer. Legacy start APIs
remain rendering-only String wrappers; the main embedded startup consumers no
longer recover by inspecting translated diagnostic text.

Route admission retains host-key rejection, key loading, authentication rejection
and timeout as structural causes. Agent discovery exposes `parse_typed` and
`validate_typed`; missing/incompatible/malformed agents stop automatic retries.
An explicit agent resource limit is `busy` (terminal, as in the old policy).
STMUX negotiation exposes `StartError`: I/O kinds distinguish invalid protocol
from EOF/network failure, without matching strings such as `STMUX003`.
No on-wire SSH/mux formats or durable queue/file formats changed.

Desktop uses `code.retryable()` for embedded startup and failover. Android's
service uses `TunnelApi.start` and passes `DriveFailure` to the shared reducer.
iOS Provider runtime throws a typed error through `TunnelApi.start`; its loop
passes that error to classification without first converting it to text.
The recovery reducer accepts `classify { code }`, using the existing generated
error enum; unknown codes fail validation rather than guessing a retry class.
Messages are still available for logs/UI, not persisted as policy state.

The native worker's generic exit notification may arrive before its final typed
outcome. `Source::failed` permits only an `operation_failed` placeholder to be
refined into a definitive cause. Another definitive cause, an old generation,
or a stopping/stopped session cannot be overwritten by a later notification.

## Deliberate compatibility limits

The optional external System OpenSSH engine and old platform/OS exceptions still
have an explicit legacy string-classification boundary. Shell diagnostics from
pre-metadata agents also keep the existing legacy-version detection in the
protocol parser. The normal shared embedded engine does not use these rendered
strings to decide startup recovery. The optional second UDP SSH retains its
String presentation API and its existing fallback to the primary SSH channel.

This change neither fixes nor increases the cold-VM diagnostic SSH channel
admission deadline. It reports its timeout accurately and preserves bounded
retry/Stop behaviour. Host trust is never relaxed, and no direct DNS/traffic
fallback is introduced. Actual interception, Doze and NetworkExtension remain
independent platform acceptance checks.

## Validation and quick entry points

- Core: 148 library tests on each crypto backend, including real disposable
  loopback SSH failures (host pin, auth, missing key, missing agent, invalid
  response, transport EOF), worker cancellation, and busy loopback port.
- Mux: 67 tests, including structural invalid-magic versus EOF negotiation.
- Desktop with `desktop-files`: 77 tests; ignored live tests are not passes.
- Android/TV: 48 JVM tests per flavor; test APKs for three ABIs, lint, 16 KiB ELF
  alignment and signatures. Android JNI instrumentation: 18 tests, including
  contradictory diagnostic text and a real native missing-key failure whose code
  remains in the session snapshot.
- Swift/C: 17 host XCTest tests against the rebuilt C archive (6 contract/startup
  and 11 lifecycle). Host tests compile Foundation adapters, not an app or VPN.
- Bindings, core boundary, navigation and dependency pin checks; developer map
  and local AST graph refreshed. Existing graph parser warnings are not compiler
  failures. Core clippy retains 7 previous warnings and introduces none.

Run `python3 scripts/dev.py context recovery` or `context ssh` for bounded source
windows. For fast Swift/C checks on macOS, use:

```sh
python3 scripts/test-core-swift.py --target-dir /path/to/reusable/cargo-target
```

This compiles the C bridge and a temporary XCTest bundle only, copies the shared
JSON fixture into that bundle and removes it afterwards. It does not read the
installed app's config, access Keychain or launch an OS tunnel. No physical iOS
VPN, device sleep or leak-protection claim is made by this harness.

First regression run exposed the removed legacy diagnostic prefix and a new EOF
fixture stopping early on QoS capability validation. Restore the diagnostic
prefix and disable QoS only in that EOF fixture to reach its intended transport
failure; the final suite passes. Early standalone XCTest runner attempts lacked
the SDK's Swift XCTest overlay; the committed host runner uses the actual XCTest
bundle loader and records failures normally. A new Swift fixture also required
`Darwin.bind` to disambiguate XCTest's instance method.
