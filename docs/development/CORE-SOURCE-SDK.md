# Experimental Rust source SDK and generated mobile contracts

The shared engine no longer needs a desktop checkout to compile. Create a source
archive with `python3 scripts/package-core-sdk.py --check`. The check extracts a
fresh archive outside the checkout, then runs locked/offline Cargo check. On macOS
it also type-checks the Foundation-only Swift API consumer against the generated
C declarations. Set `CARGO_TARGET_DIR` to reuse a build cache. Fetch dependencies
once before an offline check. This is a source SDK, not a published crate, binary
AAR or XCFramework; native libraries still need platform builds and signing.

Android JNI and iOS C adapter sources/manifests are included alongside the core.
The isolated check also compiles their Rust crates (iOS on macOS only); Kotlin
Keystore/VpnService and Swift Keychain/NetworkExtension wrappers remain in the app.

Only Git-tracked files in the core/adapter path-dependency closure, literal embedded
assets and explicit consumer contracts are included. Untracked files, local QA
credentials, app settings, target caches and UI trees are excluded. The archive's
SDK-MANIFEST.json records the source commit, dirty state and each input hash.
No signing or authenticity claim is made by this local manifest.

`python3 scripts/generate-core-bindings.py` reads selected Rust declarations and
`tools/bindings/contract.json`. It generates Kotlin/Swift error, DNS, session and
Drive queue/progress and recovery-policy models, strict codecs, a Kotlin native transport interface,
C ABI declarations and Swift owned-string calls. Run `--check` in CI to reject
stale output. Selected declarations use a deliberately restricted parser; adding
unsupported wire syntax/types must fail and requires reviewed generator support.
The generator is not a full Rust/serde compiler. Canonical responses are the
supported input: custom serde default functions are not reimplemented in clients.
Kotlin rejects integers beyond its signed Long/Int capacity instead of truncating.

Drive commands and catalog projections still have handwritten typed facades and
shared fixture tests. Android JNI and iOS exported functions remain reviewed Rust
adapters; generation does not prove ABI behavior. Their native bridge tests cover
real calls/callbacks. Callbacks borrow payloads, must only copy/enqueue, and must
not unsubscribe themselves. Unsubscribe joins before the native context is freed.

OS socket protection, Keystore/Keychain, VPN permission, foreground/background
leases, file pickers and interception remain platform responsibilities. Session
readiness and an applied DNS policy do not independently prove leak protection.
Physical-device sleep, Doze and NetworkExtension tests remain separate gates.

The Foundation-only ProviderRecoveryLoop source is included as a consumer.
NetworkExtension/hev side effects are injected; the actual provider remains an
iOS target and is not part of the Foundation-only SDK typecheck.
