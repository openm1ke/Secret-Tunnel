import SwiftUI

enum Appearance: String, CaseIterable {
    case system, light, dark

    var label: String {
        switch self {
        case .system: return tr("Системная")
        case .light: return tr("Светлая")
        case .dark: return tr("Тёмная")
        }
    }

    var colorScheme: ColorScheme? {
        switch self {
        case .system: return nil
        case .light: return .light
        case .dark: return .dark
        }
    }
}

enum Accent: String, CaseIterable {
    case blue, graphite, warm
    var label: String { switch self { case .blue: return tr("Синий"); case .graphite: return tr("Графитовый"); case .warm: return tr("Тёплый") } }
}

struct MobilePalette {
    let background: Color
    let surface: Color
    let raised: Color
    let border: Color
    let text: Color
    let muted: Color
    let accent: Color
    let onAccent: Color
    let upload: Color
    let warning: Color
    let error: Color

    // Match Android's MobileUi.kt so the connection states read the same on both platforms.
    var sky: Color { Self.color(background == Self.dark.background ? 0x22314a : 0xe5effb) }
    var receive: Color { Self.color(background == Self.dark.background ? 0x66d8bd : 0x06755f) }

    static let light = MobilePalette(
        background: color(0xf4f6fa), surface: color(0xffffff), raised: color(0xe9eff9),
        border: color(0xdce3ed), text: color(0x18263b), muted: color(0x52647d),
        accent: color(0x2f5eb8), onAccent: color(0xffffff), upload: color(0x694fbe),
        warning: color(0x8a5300), error: color(0xa42324)
    )

    static let dark = MobilePalette(
        background: color(0x111721), surface: color(0x1a2332), raised: color(0x24334a),
        border: color(0x34445d), text: color(0xe8effb), muted: color(0xabbdd7),
        accent: color(0xa7c8ff), onAccent: color(0x111721), upload: color(0xbdb2ff),
        warning: color(0xffcd7e), error: color(0xff9d9d)
    )

    func accented(_ choice: Accent, dark: Bool) -> MobilePalette {
        let selected: Color
        switch choice {
        case .blue: selected = accent
        case .graphite: selected = Self.color(dark ? 0xbdc4d0 : 0x49515f)
        case .warm: selected = Self.color(dark ? 0xe2c29b : 0x875e31)
        }
        return MobilePalette(background:background,surface:surface,raised:raised,border:border,text:text,muted:muted,accent:selected,onAccent:onAccent,upload:upload,warning:warning,error:error)
    }

    private static func color(_ hex: UInt32) -> Color {
        Color(
            red: Double((hex >> 16) & 255) / 255,
            green: Double((hex >> 8) & 255) / 255,
            blue: Double(hex & 255) / 255
        )
    }
}

struct MobileButtonStyle: ButtonStyle {
    let palette: MobilePalette
    var primary = false
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(primary ? .headline : .subheadline.weight(.semibold))
            .multilineTextAlignment(.center)
            .padding(.horizontal, 12)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, minHeight: primary ? 52 : 48)
            .foregroundColor(primary ? palette.onAccent : palette.accent)
            .background(
                RoundedRectangle(cornerRadius: 14).fill(primary ? palette.accent : palette.raised)
            )
            .opacity(isEnabled ? (configuration.isPressed ? 0.8 : 1) : 0.48)
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.98 : 1)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.14), value: configuration.isPressed)
    }
}
