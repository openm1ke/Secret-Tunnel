# Native iOS

Use `context mobile` and the feature map. App/ is SwiftUI/controller code;
Shared/ carries app/extension configuration and key access; PacketTunnel/ owns VPN.
The Rust C bridge uses the same core as Android/desktop.

Generate/build with `scripts/build-ios.sh sim`; don't edit generated Xcode projects.
Keep copied static Rust libraries in ios/build/lib aligned with their headers/native
exports before linking. Run focused XCTest via the generated SecretTunnel scheme.
Simulator tests cover UI/embedded SSH, not Network Extension enforcement.
Public releases do not include an IPA. Installing on a device requires signing.
