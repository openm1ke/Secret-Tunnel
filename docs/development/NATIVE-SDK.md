# Native SDK v1

Local development bundle, not a signed release. Build from the repository on
Apple Silicon using JDK 17, Android SDK/NDK and Xcode from WORKFLOW.md.
Set JAVA_HOME, ANDROID_HOME and GRADLE_USER_HOME to your Android build environment.
Run python3 scripts/package-native-sdk.py. Only use --reuse for matching local
outputs. The manifest hashes payloads, not their provenance. ZIP entries are
sorted with normalized times. Reproducibility requires the same compiler and inputs.

Android: add SecretTunnelCore.aar as a local implementation dependency to a
Kotlin Android project (min SDK 26, JDK 17, Kotlin 2.4.21). Keep JNI names.
The AAR supplies NativeBridge, CoreNativeTransport, models and ServerApi.
Use this in a separate consumer; do not combine it with the app's own bridge.
An Android VpnService and a TUN forwarder remain host responsibilities.

Apple: link the static XCFramework (arm64 device and arm64 Simulator), Security,
SystemConfiguration, libresolv and libiconv. Import secret_tunnel_ios.h in the
bridging header and compile Swift/*.swift in the consuming target (Swift 5 mode).
The SDK does not grant Network Extension entitlements.

See examples/Monitor.kt and examples/Monitor.swift. Run SSH and signed archive
checks on workers only. Build the endpoint from a trusted host profile with
host, port, user, key_path, host_key_sha256 and optional ssh_jumps. Do not log
the config. Diagnostics reflect the current process. In particular on iOS,
read the active session in the extension, not a new instance in the UI process.
