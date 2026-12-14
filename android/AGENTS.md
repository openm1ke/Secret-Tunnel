# Android and Android TV

Use `context mobile`, then `dns`, `files`, `keys` or `recovery` as relevant.
MainActivity is UI composition; SettingsStore persists profiles/settings;
TunnelVpnService owns VPN lifetime. JNI delegates to shared `tunnel-core`.
Do not duplicate the Rust SSH implementation in Kotlin.

JDK 17+, SDK/NDK versions: see docs/development/WORKFLOW.md.
From android/: `./gradlew :app:testMobileDebugUnitTest
:app:processMobileDebugResources :app:processTvDebugResources`.
JNI changes also need `cargo check --manifest-path android/native/Cargo.toml --locked`.
Use isolated `.testbuild` builds for device QA, preserve production profiles.
Emulator/JNI checks do not prove physical-device Doze, network recovery or VPN capture.
