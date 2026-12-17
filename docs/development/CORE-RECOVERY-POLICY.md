# Shared recovery policy — next core stage

Branch `codex/core-recovery-policy`, based on merged PR #16. No release/version
change or production deployment. Preserve working SSH and fail-closed behavior.

1. Extract pure retry/stability and suspension-gap policy into Rust, using caller
   monotonic milliseconds and saturating arithmetic. Preserve Android's 1/2/4/8/15
   second retry schedule and 10-second stable-session reset. Terminal errors latch
   until explicit reset; changing network must not clear trust/auth failures.
2. Expose a versioned stateless reducer through JNI/C. State belongs to the native
   owner, so stop/replace cannot leave process-global policy handles alive. Use
   generated DTOs and shared fixtures; no settings, credentials or wall clock.
3. Replace Kotlin policy implementations with thin typed adapters. Keep VPN routes,
   socket protection, network identity, Doze notifications and OS leases native.
   Connect the Swift policy consumer and validate the same decision traces.
4. Check Rust deadlines/overflow, long outages, crash loops and sleep; compile both
   native bridges, Android/TV and iOS, then exercise live recovery. Do not equate
   simulated reducer events with physical-device Doze/NetworkExtension evidence.

Current integration connects iOS Packet Tunnel and the desktop controller as
described below. Remaining stages: typed legacy startup errors, terminal/monitor/
update contracts, diagnostics and full generated commands/binary SDK packaging.
Keychain/Keystore and packet interception stay platform adapters.

## Implemented slice

Rust now owns RetryState and WakeState and exports a bounded version-1 reducer.
Kotlin RecoveryPolicy/ResumePolicy are thin delegates; their existing 14 tests
moved intact to instrumentation so they execute Rust through JNI. Generated models
and one shared decision fixture cover both native languages. Swift has a tested
CoreRecovery consumer through the real C ABI. No global policy handle is allocated.

The 10-second stable-session reset and 1/2/4/8/15-second retry schedule remain.
A terminal failure now also stays latched when an explicit healthy observation is
submitted; only reset clears it. Android's service already stops normal recovery
polling when needsUser is true. Native owners still identify networks, own packet
engines, timers, keys and protection. Legacy startup string classification remains
one explicit compatibility boundary, including the existing terminal markers; this
is not a claim that every startup error is typed.

The initial slice exposed Swift policy decisions without changing the provider.
The following integration replaces that limitation; physical-device packet capture
and sleep remain independent acceptance gates.

## Validation

[Receipt](../benchmarks/core-recovery-policy-2026-12-17.json). Rust: 139 tests on
each crypto backend, including 10 policy tests; clippy has the previous 7 warnings.
Android/TV APKs for three ABIs, 16 KiB ELF checks and lint pass. 48 JVM tests per
flavor pass; the 14 migrated policy tests plus 2 bridge checks pass through actual
JNI on API 34. This is coverage relocation, not removal of policy scenarios.
iOS Simulator: 5 recovery C tests and 2 existing contract regressions pass against
a freshly rebuilt Rust archive. SDK extraction checks, 5 generator tests, 17 map
navigation tests and 7 core-boundary tests pass. No physical sleep or new SSH fault
was induced in this policy-only slice.

## iOS and desktop integration

The existing branch CI for `8c3fe8a` completed successfully: full macOS/Windows CI,
Android APK, dependency audit and navigation. [CI run](https://github.com/openm1ke/Secret-Tunnel/actions/runs/50141088593).

Desktop injects `DesktopRetry` into `session-control::PolicyController` through a
small `RetryPolicy` trait. The engine owns retry math; the lower-level controller
keeps atomic generation/Stop/installation checks without depending on the engine.
The compatibility `Controller<P>` alias still uses the old default. Production
desktop uses the shared reducer, preserving the configured base delay, 30-second
ceiling and deterministic 0–250 ms jitter. A trace comparison covers six base
values, 100 failures each, and stable-health resets against the old schedule.

`ProviderRecoveryLoop` serializes iOS native effects on one worker. Stop invalidates
its generation synchronously, interrupts pending Rust SSH, then waits for worker
cleanup. Late network-settings callbacks check both generation and path revision.
One startup attempt may own network configuration at a time; repeated observations
cannot create another SSH session while that callback is outstanding. Duplicate
Stop callers share cleanup. A packet engine must finish before another starts;
otherwise the provider refuses a replacement rather than overlapping native engines.

Network Extension retains its installed network settings during SSH recovery.
Core events, NWPathMonitor and sleep/wake feed the shared Rust policy. The native
clock uses mach_continuous_time (advances during sleep). A long suspension or path
change restarts SSH and packet processing; an engine-only exit preserves healthy
SSH. Recovery does not reset traffic counters or unlock keys again. App status
includes recovery diagnostics; negotiated SSH state still does not prove OS capture.

Initial transient SSH failures get at most three attempts through the same policy.
Trust/authentication failures stop immediately. Per-operation SSH deadlines are
unchanged. Network changes during an already-blocking SSH attempt await its existing
deadline; a revision check rejects old success. Stop cancels immediately and does
not wait for a later retry timer. Keys are released only after Stop/initial failure,
not on a transient reconnect. No direct DNS or network fallback is introduced.

[Integration receipt](../benchmarks/core-recovery-integration-2026-12-17.json).
144 core tests pass on each crypto backend, 77 desktop tests and 8 session-control
tests pass. iOS: 11 lifecycle scenarios + 5 C policy checks pass; these mock utun/hev
side effects while executing the real Rust reducer. A separate local SSH test
restored an independent SOCKS5 handshake without a manual tick: 10.79 seconds in
one run, 23.24 seconds in a distinct run with a delayed initial agent response.
These are fixture observations, not a throughput or latency comparison.

Cold local-VM startup remains a limitation: opening the diagnostic SSH channel
exceeded the existing 4-second deadline, including a three-attempt series. The
first user-manager startup took 1.7–2.3 seconds; this does not establish the full
cause. A warmed independent OpenSSH session isolated the recovery scenario. An
explicit 5-second first-capabilities delay then confirmed a transient initial
retry followed by successful automatic SSH recovery. Neither a warm pass nor the
retry policy is presented as a fix for the cold channel-admission timeout.

The first deferred-callback test after adding initial retries caught duplicate
bootstrap attempts. An explicit single-in-flight gate fixed it; all 16 iOS tests
were repeated successfully. A fresh Android emulator install was attempted before
Package Manager booted; after sys.boot_completed the same APK passed all 16 JNI
policy tests. Android/TV still pass 48 JVM tests per flavor and lint/16 KiB checks.
No physical iOS VPN/sleep/network-capture claim is made by Simulator tests.
