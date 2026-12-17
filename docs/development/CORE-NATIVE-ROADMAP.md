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
   Preserve native lifetime/cancellation guarantees. Current: generated contracts and
   isolated source SDK implemented; native acceptance in progress. See CORE-SOURCE-SDK.md.

For every stage update scripts/dev-map.json with new entry points, run the map
and boundary checks, and save reproducible test receipts without secrets. Mobile
simulators do not prove physical-device Doze, BGProcessing or VPN enforcement.
