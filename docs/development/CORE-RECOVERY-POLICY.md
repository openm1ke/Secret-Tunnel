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

After this slice: integrate shared decisions with the iOS Packet Tunnel's serialized
lifetime and desktop session controller; extend typed errors to legacy startup
paths; then type terminal/monitor/update APIs, diagnostics and full generated
command bindings. Keychain/Keystore and packet interception stay platform adapters.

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

Not yet implemented in this slice: replacing desktop session-control orchestration
or adding an iOS reconnect loop. The Swift reducer is available and tested, but the
Packet Tunnel provider's native lifetime has not been changed. A subsequent stage
must serialize start/stop/path events and exclude stale completions before adopting
it there. Physical sleep and packet capture remain independent QA gates.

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
