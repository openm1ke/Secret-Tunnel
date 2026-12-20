# Rust core → native clients: remaining stages

Working branch: `codex/drive-typed-engine`. No version bump, public release or live
server deployment is part of this work. Desktop, Android and iOS keep all existing
features; Keystore/Keychain, VPN permission and OS background leases stay native.

Complete in order; record evidence before moving to the next stage:

1. **Typed Drive execution acceptance.** Windows build/backend tests, Android/iOS
   live upload/download fault, pause and restart checks on disposable pinned SSH.
   Keep first failures visible; a repeat is not an explanation. Current: Windows candidate build/backend PASS; Android/iOS live and process
   restart PASS. Evidence: ../benchmarks/core-native-stage1-2026-12-17.json.
   Additional Windows core/native GUI CI also passed (run 50066771215).
2. **Typed errors.** Preserve error causes from file/transport boundaries. Stable
   codes and explicit retry policy, no decisions based on translated strings.
   Keep old queue journals and ciphertext compatible. Current: implemented and locally validated on Rust/desktop/JNI/C, Android/iOS
   fault recovery. See TYPED-CORE-ERRORS.md and core-typed-errors receipt.
3. **Tunnel/DNS contract.** Shared typed commands and a bounded state/event API,
   consumed by both mobile adapters. Report confirmed facts separately from OS
   protection and never equate SOCKS readiness with leak protection. Current:
   implemented; native start/DNS/stop and Android worker-exit/reconnect checks pass.
   See TUNNEL-DNS-API.md and the session-api receipt.
4. **Bindings and SDK.** Generate/check Kotlin and Swift contracts from one source;
   package core with required runtime assets and an isolated consumer build.
   Preserve native lifetime/cancellation guarantees. Current: implemented. Generated
   models/ABI declarations checked in CI; extracted core/JNI/C/Swift consumers
   pass. Both mobile platforms pass fault recovery and process-restart integrity
   checks. See CORE-SOURCE-SDK.md and ../benchmarks/core-native-stage4-2026-12-17.json.

For every stage update scripts/dev-map.json with new entry points, run the map
and boundary checks, and save reproducible test receipts without secrets. Mobile
simulators do not prove physical-device Doze, BGProcessing or VPN enforcement.

## Final acceptance

All four stages are implemented on this branch. Current native-runtime source is
`b2059cc`; later changes are SDK tooling, QA orchestration, maps and evidence.
The Android/Windows candidate run [50103761711](https://github.com/openm1ke/Secret-Tunnel/actions/runs/50103761711)
passed metadata, agent, Android/TV, Windows and receipt jobs. Windows: 126 core
library tests + 1 integration test, 63 desktop backend tests, installer fixtures.
Intentional ignored live/benchmark tests are not counted as passes.

Final mobile checks: Android 62 JVM tests per flavor; real JNI 8 PASS / 4 phase
skips. iOS 15 PASS / 4 phase skips against the rebuilt C library. Separate staged
process restarts completed on both platforms and downloaded files passed SHA-256.
Android: 13.56 s from relaunch through integrity verification; iOS: 14.74 s to
remove the recovery intent, then a separate integrity XCTest passed. These are
local fixture timings, not throughput or physical-device background guarantees.

The source SDK, generated contracts and the feature map are ready for the next
native-client work. Use `python3 scripts/dev.py context core-api` for entry points;
use `python3 scripts/generate-core-bindings.py --check` to detect DTO drift.
Physical-device Doze/BGProcessing/Packet Tunnel and live Windows interception QA
remain separate checks. No version, tag, public release or production VPS changed.

Next active stage: [shared retry and suspension policy](CORE-RECOVERY-POLICY.md),
branch `codex/core-recovery-policy`. PR #16 was merged as `c288ad5` after all
17 checks passed or were intentionally skipped; no release was started.

The active recovery branch now connects the shared policy to desktop and iOS
Packet Tunnel. See CORE-RECOVERY-POLICY.md for lifecycle ownership, test receipts
and the still-open cold-VM diagnostic-channel timeout. Public releases remain off.

## Recovery integration acceptance and next work

The recovery implementation at `e778ea2` passed Android/TV builds and the native
Windows backend/GUI checks. Android run: 50148402892; Windows job: 154639161007
in run 50148402779. The macOS hosted job was never acquired (runner capacity);
the later full Intel retry was explicitly cancelled to respect the current
Android/Windows-only build scope. Do not describe that overall CI run as green.
Local iOS compilation/lifecycle and core checks remain recorded in
CORE-RECOVERY-POLICY.md; physical NetworkExtension acceptance is still separate.
No version bump, release tag or public release is authorized. Use the independent
`platform-builds.yml` workflow for requested Android/Windows candidates. Avoid
starting full platform CI merely to repeat checks already completed for the same
runtime source; documentation-only acceptance commits can use `[skip ci]`.

Remaining extraction work, in suggested order:

1. Replace the legacy SSH startup string-classification boundary with typed
   causes from engine to platform adapters. Keep trust/auth failures terminal,
   retain original diagnostic causes and test cancellation/network races.
2. Add typed terminal, server-monitor and agent-update commands/events with
   cancellation and bounded output. Keep PTY rendering, UI and OS credential
   prompts in adapters; share protocol, parsing and error semantics in Rust.
3. Consolidate diagnostics/privacy observations into a typed snapshot/event
   contract. Separate measured tunnel/DNS facts from actual OS interception and
   fail-closed evidence; never infer protection from SOCKS readiness alone.
4. Extend generated bindings from current DTOs/ABI declarations to the remaining
   command surface; provide reproducible versioned binary SDK bundles and small
   Kotlin/Swift consumers. Existing source SDK and generated DTOs are complete,
   not a claim that every feature has a native command contract yet.
5. Run native-device acceptance before replacing more UI: Android Doze/background,
   iOS Packet Tunnel/background and real Windows sleep/network/interception.
   These are verification gates, not OS code that should move into Rust.

A minimal native UI pilot can follow one complete typed vertical slice. Rewriting
all screens is not a prerequisite for the shared core and is not authorized by
this extraction stage. The cold-VM diagnostic SSH channel timeout remains an
independent reliability investigation rather than an accepted recovery fix.


Typed embedded-SSH startup is implemented on `codex/core-typed-startup-errors`:
see [TYPED-SSH-STARTUP.md](TYPED-SSH-STARTUP.md). The optional System OpenSSH and
native OS exception compatibility boundaries remain explicit. Next extraction
stage is typed terminal/monitor/update contracts; physical-device acceptance and
the cold-VM diagnostic-channel investigation remain separate open work.


PR #18 (typed SSH startup) was merged as `ce859dc` after Android/Windows candidates
passed, without a release. Active stage: [typed terminal API](TYPED-TERMINAL-API.md),
branch `codex/core-typed-terminal-api`. Terminal commands/frames and failure codes
now cross JNI/C/Tauri through one versioned contract; generated mobile models,
ACK ownership and cancellation remain in the common Rust manager. Next stages
are monitor and update contracts, then diagnostic snapshot/binary SDK acceptance.


Release preparation: PR #19 merged the accepted terminal API as `e57b561`.
Version 0.4.7 consolidates PR #16–#19 and the previously unpublished 0.4.6 queue
events. Release/publication is now explicitly authorized by the user; previous
no-release notes above describe the scope of their individual development stages.
Remaining extraction: monitor, agent-update, diagnostics and binary SDK acceptance.

## Server API and binary SDK — codex/core-typed-monitor

The shared core now owns monitor execution and cancellation, agent download
planning and SSH confirmation, session diagnostic projection and typed probe
results. See [server API](SERVER-API.md) and [binary SDK](NATIVE-SDK.md).
The binary SDK has independent Kotlin/Swift consumers. Existing application
screens and compatibility exports remain in place.

Acceptance is separate from extracting code. Physical Android Doze, signed iOS
Packet Tunnel, Windows network transitions and real OS interception still need
their own environment. The optional external OpenSSH error boundary and cold
SSH startup investigation are separate follow-ups. No release in this branch.
