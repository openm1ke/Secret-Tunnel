import SwiftUI

struct MobileGroup<Content: View>: View {
    let palette: MobilePalette
    @ViewBuilder var content: () -> Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 20, style: .continuous)
        VStack(spacing: 0, content: content)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(palette.surface)
            .clipShape(shape)
            .overlay(shape.strokeBorder(palette.border, lineWidth: 0.6).allowsHitTesting(false))
    }
}

struct MobileRow: View {
    let palette: MobilePalette
    let icon: String
    let title: String
    var subtitle: String = ""
    var expanded: Bool? = nil
    let action: () -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                if !textSize.isAccessibilitySize {
                    Image(systemName: icon)
                        .font(.system(size: 17, weight: .medium))
                        .foregroundColor(palette.accent)
                        .frame(width: 36, height: 36)
                        .background(RoundedRectangle(cornerRadius: 11).fill(palette.raised))
                        .accessibilityHidden(true)
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).font(.body.weight(.medium)).foregroundColor(palette.text)
                    if !subtitle.isEmpty {
                        Text(subtitle).font(.footnote).foregroundColor(palette.muted)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                Image(systemName: "chevron.right")
                    .font(.footnote.weight(.semibold))
                    .foregroundColor(palette.muted)
                    .rotationEffect(.degrees(expanded == true ? 90 : 0))
                    .animation(reduceMotion ? nil : .easeInOut(duration: 0.18), value: expanded)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityValue(expanded.map { $0 ? tr("Развёрнуто") : tr("Свёрнуто") } ?? "")
    }
}

struct MobileEntrance: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var entered = false

    func body(content: Content) -> some View {
        content
            .opacity(entered || reduceMotion ? 1 : 0.5)
            .offset(y: entered || reduceMotion ? 0 : 7)
            .onAppear {
                withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) { entered = true }
            }
    }
}

struct MobileInfoCard: View {
    let palette: MobilePalette
    let symbol: String
    let title: String
    let detail: String
    let button: String
    let action: () -> Void

    var body: some View {
        MobileGroup(palette: palette) {
            VStack(spacing: 12) {
                Image(systemName: symbol)
                    .font(.system(size: 30, weight: .medium))
                    .foregroundColor(palette.accent)
                    .frame(width: 68, height: 68)
                    .background(RoundedRectangle(cornerRadius: 22).fill(palette.raised))
                    .accessibilityHidden(true)
                Text(title).font(.title3.weight(.semibold))
                Text(detail).font(.subheadline).foregroundColor(palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 4)
                Button(button, action: action)
                    .buttonStyle(MobileButtonStyle(palette: palette, primary: true))
                    .padding(.top, 8)
            }
            .multilineTextAlignment(.center)
            .padding(18)
            .padding(.top, 10)
        }
    }
}
