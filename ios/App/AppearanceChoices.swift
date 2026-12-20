import SwiftUI

struct AppearanceChoices: View {
    let palette: MobilePalette
    @Binding var appearance: Appearance
    @Binding var accent: Accent
    @Binding var language: AppLanguage
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var textSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var stacked: Bool { textSize >= .xLarge }

    var body: some View {
        MobileGroup(palette: palette) {
            VStack(alignment: .leading, spacing: 10) {
                Text(tr("Тема")).font(.headline)
                layout {
                    ForEach(Appearance.allCases, id: \.self) { theme in
                        option(theme.label, selected: theme == appearance) {
                            appearance = theme
                        } preview: {
                            Image(uiImage: theme == .dark ? TunnelLandscape.night : TunnelLandscape.day)
                                .resizable().aspectRatio(contentMode: .fit)
                                .overlay {
                                    if theme == .system {
                                        Image(uiImage: TunnelLandscape.night).resizable()
                                            .mask { HStack(spacing: 0) { Color.clear; Color.black } }
                                    }
                                }
                                .frame(width: stacked ? 80 : nil)
                                .clipShape(RoundedRectangle(cornerRadius: 8))
                        }
                    }
                }
                Text(tr("Акцентный цвет")).font(.headline).padding(.top, 6)
                layout {
                    ForEach(Accent.allCases, id: \.self) { choice in
                        option(choice.label, selected: choice == accent) {
                            accent = choice
                        } preview: {
                            let base = scheme == .dark ? MobilePalette.dark : MobilePalette.light
                            Circle().fill(base.accented(choice, dark: scheme == .dark).accent)
                                .frame(width: 20, height: 20)
                        }
                    }
                }
                Divider()
                layout {
                    Text(tr("Язык")).font(.body.weight(.medium))
                    if !stacked { Spacer() }
                    Picker(tr("Язык"), selection: $language) {
                        ForEach(AppLanguage.allCases, id: \.self) { value in Text(value.label).tag(value) }
                    }.pickerStyle(.menu).labelsHidden().frame(minHeight: 44)
                }
            }.padding(14)
        }
    }

    @ViewBuilder private func layout<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        if stacked { VStack(spacing: 4, content: content) }
        else { HStack(alignment: .top, spacing: 4, content: content) }
    }

    private func option<Preview: View>(_ name: String, selected: Bool, action: @escaping () -> Void,
                                       @ViewBuilder preview: () -> Preview) -> some View {
        Button(action: action) {
            let text = Text(name).font(.footnote.weight(selected ? .semibold : .regular))
                .foregroundColor(selected ? palette.accent : palette.text)
            let shape = RoundedRectangle(cornerRadius: 13, style: .continuous)
            Group {
                if stacked {
                    HStack { preview(); text; Spacer(minLength: 0) }
                } else {
                    VStack(spacing: 6) { preview(); text.minimumScaleFactor(0.86) }
                }
            }
            .padding(7)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(shape.fill(selected ? palette.raised : .clear))
            .overlay(shape.strokeBorder(selected ? palette.accent : .clear, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.18), value: selected)
    }
}
