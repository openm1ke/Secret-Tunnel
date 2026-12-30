import SwiftUI
import UniformTypeIdentifiers

@main
struct SecretTunnelApp: App {
    init(){DriveBackground.register()}
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var controller = TunnelController()
    @AppStorage("appearance") private var appearance: Appearance = .system
    @AppStorage("accent") private var accent: Accent = .blue
    @AppStorage("language") private var language: AppLanguage = .ru

    var body: some Scene {
        WindowGroup {
            ContentView(appearance: $appearance, language: $language, accent: $accent)
                .environmentObject(controller)
                .onAppear { controller.setForeground(scenePhase == .active) }
                .onChange(of: scenePhase) { phase in
                    controller.setForeground(phase == .active)
                    if phase == .active { DriveModel.shared.recover() }
                    else if phase == .background { DriveBackground.schedule() }
                }
                .preferredColorScheme(appearance.colorScheme)
                .environment(\.locale, language.locale)
        }
    }
}

private enum Page: String, CaseIterable {
    case home = "Обзор"
    case apps = "Приложения"
    case files = "Файлы"
    case servers = "Серверы"
    case more = "Ещё"

    var icon: String {
        switch self {
        case .home: return "house"
        case .apps: return "square.grid.2x2"
        case .files: return "folder"
        case .servers: return "server.rack"
        case .more: return "ellipsis"
        }
    }
}

private enum MorePage: String {
    case speed = "Скорость"
    case catalog = "Каталог серверов"
    case terminal = "SSH-терминал"
    case monitor = "Монитор сервера"
    case files = "Файлы"
    case stats = "Статистика"
    case servers = "Серверы"
    case proxies = "Прокси"
    case settings = "Настройки"
    case logs = "Журнал"
    case about = "О программе"
}

struct ContentView: View {
    @EnvironmentObject private var c: TunnelController
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var textSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @Namespace private var navigation
    @State private var backPage = Page.more
    @State private var previousPages: [MorePage] = []
    @State private var chartOpen = false
    @Binding var appearance: Appearance
    @Binding var language: AppLanguage
    @Binding var accent: Accent
    @AppStorage("hideSensitive") private var hideSensitive = true
    @StateObject private var speedCheck = SpeedCheck()
    @State private var page: Page = .home
    @State private var morePage: MorePage?
    @State private var editingServer = false
    @State private var importingKey = false
    @State private var showAddress = false
    @State private var editingPort = false
    @State private var setupOpen = false
    @State private var setupPurchased = false
    @State private var transferOpen = false
    @State private var transferServerID: String?
    @State private var transferPayload = ""

    private var palette: MobilePalette { (colorScheme == .dark ? MobilePalette.dark : .light).accented(accent, dark: colorScheme == .dark) }

    var body: some View {
        VStack(spacing: 0) {
            header
            if page == .more && morePage == .catalog {
                HostingCatalogView(palette: palette, showsBack: false, onPurchased: { setupPurchased = true; setupOpen = true }).environmentObject(c)
            } else if page == .more && morePage == .terminal && !Shared.profiles.isEmpty {
                TerminalView(palette:palette)
            } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    currentPage
                }
                .padding(.horizontal, 16)
                .padding(.top, 8)
                .padding(.bottom, 20)
                .frame(maxWidth: 620)
                .frame(maxWidth: .infinity)
            }
            .coordinateSpace(name: "tunnelViewport")
            .modifier(MobileEntrance())
            .id(page.rawValue + (morePage?.rawValue ?? ""))
            }
            bottomBar
        }
        .foregroundColor(palette.text)
        .background(palette.background.ignoresSafeArea())
        .tint(palette.accent)
        .onChange(of: page) { _ in showAddress = false }
        .onChange(of: scenePhase) { if $0 != .active { showAddress = false } }
        .fileImporter(isPresented: $importingKey, allowedContentTypes: [.data, .text, .item]) { result in
            if case let .success(url) = result { c.importKey(url) }
        }
        .sheet(isPresented: $editingServer) {
            ServerEditor(settings: c.settings, palette: palette)
                .environmentObject(c)
        }
        .sheet(isPresented: $editingPort) {
            ProxyEditor(port: c.settings.socksPort, palette: palette)
                .environmentObject(c)
        }
        .sheet(isPresented: $setupOpen) {
            SetupWizard(palette: palette, serverPurchased: setupPurchased).environmentObject(c)
        }
        .onChange(of: setupOpen) { if !$0 { setupPurchased = false } }
        .sheet(isPresented: $transferOpen) {
            ProfileTransferView(serverID: transferServerID, initialPayload: transferPayload, palette: palette).environmentObject(c)
        }
        .onOpenURL { url in
            guard url.scheme == "secrettunnel", url.host == "import", !transferOpen else { return }
            guard url.absoluteString.utf8.count <= 1_048_576 else { c.message = tr("Ссылка переноса больше 1 МБ."); return }
            transferServerID = nil; transferPayload = url.absoluteString; transferOpen = true
        }
    }

    private var header: some View {
        HStack(spacing: 0) {
            if page == .more, morePage != nil {
                Button(action: back) {
                    Label(tr(previousPages.last?.rawValue ?? backPage.rawValue), systemImage: "chevron.left")
                        .font(.body.weight(.medium))
                        .frame(minHeight: 44)
                        .padding(.horizontal, 8)
                        .contentShape(Rectangle())
                }
                .foregroundColor(palette.accent)
                Spacer(minLength: 8)
                Text(status)
                    .font(.caption.weight(.semibold))
                    .foregroundColor(statusColor)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .background(Capsule().fill(palette.raised))
            } else {
                TunnelSymbol(connected: c.isConnected, connecting: page != .home && (c.busy || c.startingVPN || (c.isActive && !c.isConnected)))
                    .frame(width: 30, height: 30)
                    .padding(.leading, 8)
                Text("Secret Tunnel")
                    .font(.title3.weight(.semibold))
                    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                    .padding(.leading, 10)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                if page == .home { shortcut("list.bullet.rectangle", .logs) }
                shortcut("slider.horizontal.3", .settings)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
    }

    private func shortcut(_ icon: String, _ destination: MorePage) -> some View {
        Button { go(destination) } label: {
            Image(systemName: icon)
                .font(.system(size: 20, weight: .medium))
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(tr(destination.rawValue))
    }

    private var bottomBar: some View {
        HStack(spacing: 2) {
            ForEach(Page.allCases, id: \.self) { tab in
                Button {
                    page = tab
                    morePage = nil
                    previousPages.removeAll()
                    backPage = .more
                    showAddress = false
                } label: {
                    VStack(spacing: 4) {
                        Image(systemName: tab.icon)
                            .font(.system(size: 21, weight: .medium))
                        Text(tr(tab.rawValue))
                            .font(.caption2.weight(page == tab ? .semibold : .regular))
                            .lineLimit(1)
                            .minimumScaleFactor(0.72)
                    }
                    .frame(maxWidth: .infinity, minHeight: 56)
                    .contentShape(Rectangle())
                    .background {
                        if page == tab {
                            RoundedRectangle(cornerRadius: 17, style: .continuous).fill(palette.raised)
                                .matchedGeometryEffect(id: "tab", in: navigation)
                        }
                    }
                    .foregroundColor(page == tab ? palette.accent : palette.muted)
                }
                .buttonStyle(.plain)
                .dynamicTypeSize(...DynamicTypeSize.large)
                .accessibilityShowsLargeContentViewer {
                    Label(tr(tab.rawValue), systemImage: tab.icon)
                }
                .accessibilityLabel(tr(tab.rawValue))
                .accessibilityAddTraits(page == tab ? .isSelected : [])
            }
        }
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.21), value: page)
        .padding(.horizontal, 6)
        .padding(.vertical, 5)
        .background(palette.surface.ignoresSafeArea(edges: .bottom))
        .overlay(alignment: .top) { Divider().background(palette.border) }
    }

    @ViewBuilder private var currentPage: some View {
        switch page {
        case .home: home
        case .apps: apps
        case .files: files
        case .servers: servers
        case .more:
            if let morePage {
                if morePage != .servers && morePage != .speed && morePage != .stats && morePage != .terminal && (morePage != .monitor || !Shared.profiles.isEmpty) {
                    heading(tr(morePage.rawValue))
                }
                switch morePage {
                case .speed: speed
                case .catalog: EmptyView()
                case .files: files
                case .terminal: addServerForTool(terminal: true)
                case .monitor:
                    if Shared.profiles.isEmpty { addServerForTool(terminal: false) }
                    else { ServerMonitorView(palette: palette) }
                case .stats: stats
                case .servers: servers
                case .proxies: proxies
                case .settings: settings
                case .logs:
                    logs.onAppear { c.setLogsVisible(true) }
                        .onDisappear { c.setLogsVisible(false) }
                case .about: about
                }
            } else {
                more
            }
        }
    }

    private func addServerForTool(terminal: Bool) -> some View {
        MobileInfoCard(palette: palette, symbol: terminal ? "terminal" : "waveform.path.ecg",
                       title: terminal ? tr("SSH-терминал") : tr("Монитор сервера"),
                       detail: terminal ? tr("Добавьте сервер, чтобы открыть консоль по SSH.")
                           : tr("Добавьте сервер, чтобы следить за нагрузкой и службами."),
                       button: tr("Добавить сервер")) { page = .servers; morePage = nil }
    }

    private var status: String {
        if c.busy { return tr("Проверка") }
        if c.isConnected { return tr("Подключено") }
        if c.vpnStatus == .reasserting { return tr("Переподключение") }
        if c.startingVPN || c.vpnStatus == .connecting { return tr("Подключение") }
        if c.vpnStatus == .disconnecting { return tr("Остановка") }
        if !c.connectionError.isEmpty { return tr("Ошибка") }
        return c.simulator ? tr("Симулятор") : tr("Остановлен")
    }

    private var statusColor: Color {
        if c.isConnected { return palette.accent }
        if c.busy || c.startingVPN || c.isActive || c.vpnStatus == .disconnecting { return palette.warning }
        return c.connectionError.isEmpty ? palette.muted : palette.error
    }

    private var firstRun: Bool { !c.hasEndpoint && !c.hasKey && !c.isActive && !c.startingVPN }

    private var heroTitle: String {
        if c.busy { return tr("Проверяем сервер") }
        if c.isConnected { return tr("Подключено") }
        if c.startingVPN || c.isActive || c.vpnStatus == .disconnecting { return status }
        if !c.connectionError.isEmpty { return tr("Не удалось подключиться") }
        if firstRun { return tr("Ваш первый туннель") }
        if !c.isConfigured { return tr("Настройте подключение") }
        if c.simulator, let check = c.serverCheck {
            return check.passed ? tr("SSH и агент проверены") : tr("Проверка не прошла")
        }
        return c.simulator ? tr("Проверка SSH") : tr("Готов к подключению")
    }

    private var sceneState: TunnelLandscape.Phase {
        if c.isConnected { return .on }
        if c.startingVPN || c.isActive || c.busy { return .waiting }
        return .off
    }

    @ViewBuilder private var heroDetail: some View {
        if let date = c.connectedDate {
            Text(date, style: .timer).monospacedDigit()
                .accessibilityLabel(tr("Время соединения"))
        } else if c.busy {
            Text(tr("Проверка SSH"))
        } else if firstRun {
            Text(tr("Понадобятся SSH-сервер и ключ"))
        } else if c.simulator {
            Text(tr("Симулятор"))
        } else if c.isConfigured {
            Text(tr("VPN для всего устройства"))
        } else {
            Text(tr("Добавьте SSH-сервер, импортируйте ключ и подтвердите отпечаток."))
        }
    }

    private var home: some View {
        Group {
            MobileGroup(palette: palette) {
                VStack(spacing: 0) {
                    Text(heroTitle)
                        .font(.title.weight(.bold))
                        .accessibilityAddTraits(.isHeader)
                        .padding(.horizontal, 16)
                    heroDetail
                        .font(.subheadline)
                        .foregroundColor(palette.muted)
                        .padding(.horizontal, 16)
                        .padding(.top, 6)
                    TunnelLandscape(phase: sceneState, sample: c.currentTraffic,
                                    unobstructed: !setupOpen && !editingServer && !transferOpen)
                        .padding(.top, 2)
                }
                .multilineTextAlignment(.center)
                .padding(.top, 23)
                .background(palette.sky)
                if !c.connectionError.isEmpty {
                    Text(tr(c.connectionError)).font(.subheadline).foregroundColor(palette.error)
                        .padding(.horizontal, 16).padding(.top, 14)
                }
                if !firstRun {
                    MobileRow(palette: palette, icon: "server.rack",
                              title: Shared.selectedProfile?.name ?? tr("Основной прокси"),
                              subtitle: addressSummary) { go(.proxies) }
                }
                homeAction.padding(14)
            }
            if !c.message.isEmpty {
                card {
                    if let check = c.serverCheck, check.passed, check.detail == c.message {
                        DisclosureGroup(tr("Результат проверки")) {
                            Text(tr(c.message)).font(.footnote).textSelection(.enabled).padding(.top, 8)
                        }
                        .frame(minHeight: 44)
                    } else {
                        Text(tr(c.message)).font(.subheadline).textSelection(.enabled)
                    }
                }
            }
            if firstRun {
                MobileGroup(palette: palette) {
                    MobileRow(palette: palette, icon: "square.and.arrow.down", title: tr("Импортировать"),
                              subtitle: tr("QR-код, ссылка или файл")) { importProfile() }
                        .disabled(!c.canEditServer || speedCheck.running)
                    Divider().padding(.leading, 64)
                    MobileRow(palette: palette, icon: "server.rack", title: tr("Настроить вручную"),
                              subtitle: tr("Адрес сервера и SSH-ключ")) { editingServer = true }
                        .disabled(!c.canEditServer || speedCheck.running)
                    Divider().padding(.leading, 64)
                    MobileRow(palette: palette, icon: "globe", title: tr("Каталог серверов"),
                              subtitle: tr("Подобрать хостинг")) { go(.catalog) }
                }
            } else {
                if c.isConnected { trafficCards }
                MobileGroup(palette: palette) {
                    MobileRow(palette: palette, icon: "shield", title: tr("VPN для всего устройства"),
                              subtitle: tr("Приложения")) { page = .apps }
                    Divider().padding(.leading, 64)
                    MobileRow(palette: palette, icon: "chart.bar", title: tr("График скорости"), expanded: chartOpen) {
                        withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.21)) { chartOpen.toggle() }
                    }
                    if chartOpen { chart.transition(.opacity) }
                    Divider().padding(.leading, 64)
                    MobileRow(palette: palette, icon: "speedometer", title: tr("Скорость"),
                              subtitle: tr("Проверки скорости и задержки")) { go(.speed) }
                }
            }
            if c.simulator {
                Label(tr("В симуляторе доступны SSH и проверка агента. Для VPN нужен iPhone или iPad."), systemImage: "info.circle")
                    .font(.footnote).foregroundColor(palette.muted)
                    .padding(.horizontal, 6)
            }
        }
    }

    private func importProfile() {
        transferServerID = nil
        transferPayload = ""
        transferOpen = true
    }

    @ViewBuilder private var homeAction: some View {
        if c.isActive {
            action(tr("Остановить"), primary: true, c.toggle)
        } else if !c.isConfigured {
            action(tr("Настроить подключение"), primary: true) { setupOpen = true }
                .disabled(!c.canEditServer || speedCheck.running)
        } else if c.simulator {
            action(c.serverCheck == nil ? tr("Проверить вход и агент") : tr("Повторить проверку"), primary: true, c.checkServer)
                .disabled(c.busy || speedCheck.running)
        } else {
            action(tr("Подключить"), primary: true, c.toggle)
                .disabled(c.startingVPN || c.busy || c.vpnStatus == .disconnecting)
        }
    }

    private var addressSummary: String {
        guard c.hasEndpoint else { return tr("Адрес не указан") }
        return hideSensitive && !showAddress ? tr("Адрес скрыт") : "\(c.settings.host):\(c.settings.port)"
    }

    private var files: some View {
        Group {
            if morePage != .files { heading(tr("Файлы")) }
            DriveView(palette: palette) { page = .servers; morePage = nil }
        }
    }

    private var apps: some View {
        Group {
            heading(tr("Приложения"))
            MobileInfoCard(palette: palette, symbol: "shield", title: tr("VPN для всего устройства"),
                           detail: tr("Этот VPN охватывает IPv4- и IPv6-трафик устройства. Для выбора отдельных приложений iOS требует, чтобы ими управлял MDM."),
                           button: tr("К подключению")) { page = .home }
            rowLink(tr("Статистика"), tr("Трафик текущего сеанса"), icon: "chart.bar") { go(.stats) }
        }
    }

    private var speed: some View {
        Group {
            heading(tr("Скорость"))
            card {
                Text(tr("Быстрый тест")).font(.headline)
                if !SpeedCheck.available {
                    detail(tr("Для теста через SOCKS5 нужен iOS 17 или новее."))
                } else {
                    detail(c.simulator ? tr("HTTPS через SSH и агент. Тест передаёт до 3 МБ.") : tr("HTTPS через локальный SOCKS5. Тест передаёт до 3 МБ."))
                    if let result = speedCheck.result {
                        valueRow(tr("Загрузка"), String(format: tr("%.1f Мбит/с"), result.down))
                        valueRow(tr("Отправка"), String(format: tr("%.1f Мбит/с"), result.up))
                    }
                    if !speedCheck.error.isEmpty {
                        Text(speedCheck.error).font(.subheadline).foregroundColor(palette.error)
                    }
                    if c.simulator ? c.isConfigured : c.isConnected {
                        action(speedCheck.running ? tr("Измеряем скорость…") : tr("Начать тест"), primary: true) {
                            speedCheck.start(settings: c.settings, simulator: c.simulator)
                        }
                        .disabled(speedCheck.running || c.busy)
                    } else {
                        action(c.simulator ? tr("Настроить сервер") : tr("К подключению")) {
                            if c.simulator { go(.servers) } else { page = .home }
                        }
                    }
                }
            }
            trafficCards
            chart
        }
    }

    private var stats: some View {
        Group {
            heading(tr("Статистика"))
            card {
                Text(tr("За сеанс VPN")).font(.headline)
                valueRow(tr("Получено"), bytes(Double(c.rx)))
                valueRow(tr("Отправлено"), bytes(Double(c.tx)))
                if c.rx == 0, c.tx == 0 {
                    detail(c.simulator ? tr("Счётчики VPN доступны при подключении на iPhone или iPad.") : tr("Данные появятся после подключения VPN."))
                }
            }
        }
    }

    private func toolGroup(_ label: String, _ items: [(MorePage, String)]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(label).font(.subheadline.weight(.medium)).foregroundColor(palette.muted)
                .padding(.leading, 4)
                .accessibilityAddTraits(.isHeader)
            MobileGroup(palette: palette) {
                ForEach(items.indices, id: \.self) { i in
                    if i != 0 { Divider().padding(.leading, 64) }
                    let (destination, symbol) = items[i]
                    MobileRow(palette: palette, icon: symbol, title: tr(destination.rawValue)) { go(destination) }
                }
            }
        }
        .padding(.top, 4)
    }

    private var more: some View {
        Group {
            heading(tr("Ещё"))
            toolGroup(tr("Приложение"), [(.settings, "slider.horizontal.3"), (.logs, "list.bullet.rectangle"), (.about, "info.circle")])
            toolGroup(tr("Диагностика"), [(.speed, "speedometer"), (.stats, "chart.bar")])
            toolGroup(tr("Инструменты"), [(.terminal, "terminal"), (.monitor, "waveform.path.ecg"),
                                         (.proxies, "arrow.left.arrow.right"), (.catalog, "globe")])
        }
    }

    private var servers: some View {
        Group {
            heading(tr("Серверы"))
            if !c.hasEndpoint {
                action(tr("Мастер настройки"), primary: true) { setupOpen = true }
                    .disabled(!c.canEditServer || speedCheck.running)
            }
            ForEach(Shared.profiles) { profile in
                card {
                    Text(profile.name).font(.headline)
                    if let jump = profile.settings.jumpProfileID, let parent = Shared.profiles.first(where: { $0.id == jump }) {
                        Text(tr("Через {0}", parent.name)).font(.footnote).foregroundColor(palette.muted)
                    }
                    if Shared.selectedProfile?.id == profile.id {
                        Label(tr("Выбран для подключения"), systemImage: "checkmark.circle.fill").foregroundColor(palette.accent)
                    } else {
                        action(tr("Использовать")) { c.selectServer(profile.id) }
                            .disabled(!c.canEditServer || speedCheck.running)
                    }
                    action(tr("Поделиться")) { transferServerID = profile.id; transferPayload = ""; transferOpen = true }
                        .disabled(c.busy || speedCheck.running)
                }
            }
            MobileGroup(palette: palette) {
                MobileRow(palette: palette, icon: "server.rack",
                          title: c.hasEndpoint ? tr("Изменить сервер") : tr("Добавить сервер"),
                          subtitle: addressSummary) { editingServer = true }
                    .disabled(!c.canEditServer || speedCheck.running)
                if c.hasEndpoint && hideSensitive {
                    action(showAddress ? tr("Скрыть адрес") : tr("Показать адрес")) { showAddress.toggle() }
                        .padding(.horizontal, 14)
                        .padding(.bottom, 12)
                }
                Divider().padding(.leading, 64)
                MobileRow(palette: palette, icon: "key",
                          title: c.hasKey ? tr("Заменить приватный ключ") : tr("Импортировать приватный ключ"),
                          subtitle: c.hasKey ? tr("Импортирован") : tr("Не импортирован")) { importingKey = true }
                    .disabled(!c.canEditServer || speedCheck.running)
            }
            if c.hasEndpoint || !c.pendingFingerprint.isEmpty { serverTrust }
            MobileGroup(palette: palette) {
                if c.hasEndpoint {
                    MobileRow(palette: palette, icon: "plus", title: tr("Мастер настройки")) { setupOpen = true }
                        .disabled(!c.canEditServer || speedCheck.running)
                    Divider().padding(.leading, 64)
                }
                MobileRow(palette: palette, icon: "square.and.arrow.down", title: tr("Импортировать"),
                          subtitle: tr("QR-код, ссылка или файл")) { importProfile() }
                    .disabled(!c.canEditServer || speedCheck.running)
                Divider().padding(.leading, 64)
                MobileRow(palette: palette, icon: "globe", title: tr("Каталог серверов")) { go(.catalog) }
            }
            if !c.hasEndpoint && !c.message.isEmpty { detail(c.message) }
        }
    }

    private var serverTrust: some View {
        card {
            Text(tr("Доверие к серверу")).font(.headline)
            valueRow(tr("Отпечаток"), c.settings.hostKeySHA256.isEmpty ? tr("Не подтверждён") : tr("Подтверждён"))
            if !c.pendingFingerprint.isEmpty {
                Text(c.pendingFingerprint).font(.footnote.monospaced()).textSelection(.enabled)
                action(tr("Отпечаток совпадает — доверять"), primary: true, c.trustFingerprint)
                    .disabled(!c.canEditServer || speedCheck.running)
            }
            action(tr("Получить отпечаток сервера"), c.probeServer)
                .disabled(!c.canEditServer || !c.hasEndpoint || speedCheck.running)
            SSHRouteKeysView(settings:c.settings).disabled(!c.canEditServer)
            action(tr("Проверить вход и агент"), primary: c.isConfigured, c.checkServer)
                .disabled(c.busy || !c.isConfigured || speedCheck.running)
            if !c.message.isEmpty { detail(c.message) }
        }
    }

    private var proxies: some View {
        card {
            Text(tr("Основной прокси")).font(.headline)
            valueRow(tr("Локальный порт SOCKS5"), String(c.settings.socksPort))
            rowLink(tr("Сервер SSH"), addressSummary, icon: "server.rack") { go(.servers) }
            action(tr("Изменить порт")) { editingPort = true }
                .disabled(!c.canEditServer || speedCheck.running)
        }
    }

    private var settings: some View {
        Group {
            AppearanceChoices(palette: palette, appearance: $appearance, accent: $accent, language: $language)
            card { DnsSettingsView(palette: palette) }
            card {
                Text(tr("Конфиденциальность")).font(.headline)
                Toggle(tr("Скрывать IP-адреса"), isOn: $hideSensitive)
                    .tint(palette.accent)
                    .onChange(of: hideSensitive) { _ in showAddress = false }
                detail(tr("Скрывает адрес сервера на главной и на экране «Серверы»."))
            }
        }
    }

    private var logs: some View {
        card {
            if c.message.isEmpty && c.connectionError.isEmpty && c.logs.isEmpty {
                detail(tr("Записей пока нет. Здесь появятся результаты проверки SSH и сообщения VPN."))
            }
            if !c.message.isEmpty { detail(c.message) }
            if !c.connectionError.isEmpty { Text(tr(c.connectionError)).foregroundColor(palette.error) }
            ForEach(Array(c.logs.suffix(30).enumerated()), id: \.offset) { _, line in
                Text(line).font(.footnote.monospaced()).textSelection(.enabled)
            }
        }
    }

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    }

    private var about: some View {
        card {
            Text("Secret Tunnel").font(.headline)
            detail(tr("Версия {0}", version))
            Link(destination: URL(string: "https://openm1ke.github.io/Secret-Tunnel/")!) {
                Label(tr("Сайт и справка"), systemImage: "arrow.up.right")
                    .font(.subheadline.weight(.semibold))
                    .frame(minHeight: 44)
                    .foregroundColor(palette.accent)
            }
        }
    }

    @ViewBuilder private var trafficCards: some View {
        if textSize.isAccessibilitySize {
            VStack(spacing: 12) { download; upload }
        } else {
            HStack(spacing: 12) { download; upload }
        }
    }

    private var download: some View {
        metric(tr("Загрузка"), icon: "arrow.down", rate: c.currentTraffic?.down ?? 0, total: c.rx, color: palette.receive)
    }

    private var upload: some View {
        metric(tr("Отправка"), icon: "arrow.up", rate: c.currentTraffic?.up ?? 0, total: c.tx, color: palette.upload)
    }

    private func metric(_ title: String, icon: String, rate: Double, total: Int64, color: Color) -> some View {
        card {
            Label(title, systemImage: icon).font(.footnote.weight(.semibold)).foregroundColor(color)
            Text(tr("{0}/с", bytes(rate))).font(.title2.weight(.semibold).monospacedDigit())
            detail(tr("Всего: {0}", bytes(Double(total))))
        }
        .accessibilityElement(children: .combine)
    }

    private var chart: some View {
        card {
            Text(tr("График скорости")).font(.headline)
            let peak = max(1024, c.traffic.map { max($0.down, $0.up) }.max() ?? 0)
            detail(tr("{0}/с", bytes(peak)))
            Canvas { context, size in
                for fraction in [0.0, 0.5, 1.0] {
                    let y = size.height * fraction
                    let line = Path { path in
                        path.move(to: CGPoint(x: 0, y: y))
                        path.addLine(to: CGPoint(x: size.width, y: y))
                    }
                    context.stroke(line, with: .color(palette.border), lineWidth: 1)
                }
                guard c.traffic.count > 1, let end = c.traffic.last?.time else { return }
                for (value, color): (KeyPath<TrafficSample, Double>, Color) in [
                    (\.down, palette.receive), (\.up, palette.upload)
                ] {
                    let line = Path { path in
                        for (index, sample) in c.traffic.enumerated() {
                            let point = CGPoint(
                                x: (sample.time - end + 60) / 60 * size.width,
                                y: (1 - sample[keyPath: value] / peak) * size.height
                            )
                            if index == 0 { path.move(to: point) } else { path.addLine(to: point) }
                        }
                    }
                    context.stroke(line, with: .color(color), style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
                }
            }
            .frame(height: 60)
            .accessibilityHidden(true)
            HStack {
                detail(tr("−60 с"))
                Spacer()
                detail(tr("Последний замер"))
            }
        }
    }

    private func go(_ destination: MorePage) {
        if page == .more, let current = morePage {
            if current != destination { previousPages.append(current) }
        } else {
            backPage = page
            previousPages.removeAll()
        }
        page = .more
        morePage = destination
        showAddress = false
    }

    private func back() {
        morePage = previousPages.popLast()
        if morePage == nil { page = backPage }
        showAddress = false
    }

    private func heading(_ title: String) -> some View {
        Text(tr(title))
            .font(.title.weight(.bold))
            .accessibilityAddTraits(.isHeader)
    }

    private func detail(_ text: String) -> some View {
        Text(tr(text)).font(.subheadline).foregroundColor(palette.muted)
    }

    private func valueRow(_ title: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(tr(title)).font(.subheadline)
            Spacer(minLength: 0)
            detail(value).multilineTextAlignment(.trailing)
        }
        .accessibilityElement(children: .combine)
    }

    private func card<Content: View>(raised: Bool = false, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8, content: content)
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(raised ? palette.raised : palette.surface))
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(palette.border, lineWidth: 0.6).allowsHitTesting(false))
    }

    private func action(_ title: String, primary: Bool = false, _ run: @escaping () -> Void) -> some View {
        Button(tr(title), action: run)
            .buttonStyle(MobileButtonStyle(palette: palette, primary: primary))
    }

    private func rowLink(_ title: String, _ subtitle: String, icon: String, _ run: @escaping () -> Void) -> some View {
        MobileGroup(palette: palette) {
            MobileRow(palette: palette, icon: icon, title: title, subtitle: subtitle, action: run)
        }
    }
}

private func bytes(_ value: Double) -> String {
    if value >= 1_048_576 { return String(format: "%.1f MiB", value / 1_048_576) }
    if value >= 1_024 { return String(format: "%.1f KiB", value / 1_024) }
    return "\(Int64(value)) B"
}
