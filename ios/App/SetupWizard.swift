import SwiftUI
import UniformTypeIdentifiers

private enum SetupStage: Int { case server, access, details, trust, finish }

@MainActor
final class SSHSetupModel: ObservableObject {
    @Published fileprivate var stage = SetupStage.server
    @Published var hasServer = true
    @Published var useKey = false
    @Published var host = ""
    @Published var name = ""
    @Published var port = "22"
    @Published var user = "root"
    @Published var password = ""
    @Published var keyPhrase = ""
    @Published var keyLabel = ""
    @Published var fingerprint = ""
    @Published private(set) var busy = false
    @Published private(set) var error = ""
    @Published private(set) var logs: [String] = []
    @Published private(set) var saved = false
    @Published private(set) var done = false
    private var key: Data?

    var valid: Bool {
        !host.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        !user.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        (1...65535).contains(Int(port) ?? 0) && (useKey ? key != nil : !password.isEmpty)
    }

    private func log(_ value: String) { logs = Array((logs + [value]).suffix(25)) }
    private func result(_ text: String) throws -> [String: Any] {
        let value = jsonObject(text)
        if let message = value["error"] as? String { throw SetupFailure(message) }
        guard !value.isEmpty else { throw SetupFailure(tr("Проверка не вернула результат. Повторите попытку.")) }
        return value
    }
    func clear() { password = ""; keyPhrase = ""; key = nil }
    func chooseKey(_ enabled: Bool) {
        clear(); keyLabel = ""; useKey = enabled; stage = .details; error = ""
    }
    func back() {
        guard !busy, !saved else { return }
        stage = stage == .finish || stage == .trust ? .details : SetupStage(rawValue: max(0, stage.rawValue - 1))!
        fingerprint = ""; error = ""
    }
    func importKey(_ url: URL) {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        do {
            let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
            guard size > 0, size <= 1_048_576 else { throw SetupFailure(tr("Выберите файл ключа размером до 1 МБ.")) }
            let data = try Data(contentsOf: url)
            guard String(decoding: data, as: UTF8.self).contains("PRIVATE KEY") else {
                throw SetupFailure(tr("Выберите приватный SSH-ключ, файл без .pub."))
            }
            key = data; keyLabel = url.lastPathComponent; error = ""
        } catch { self.error = error.localizedDescription }
    }
    func probe() async {
        guard !busy, valid else { return }
        busy = true; error = ""; fingerprint = ""
        defer { busy = false }
        log(tr("Подключаемся к SSH-серверу…"))
        var settings = TunnelSettings()
        settings.host = host; settings.port = Int(port)!; settings.user = user
        do {
            let config = try settings.rustConfig(keyPath: "")
            let raw = await Task.detached { RustCore.probe(config) }.value
            let value = try result(raw)
            guard let pin = value["fingerprint"] as? String, pin.hasPrefix("SHA256:"), pin.count == 50 else {
                throw SetupFailure(tr("Сервер вернул некорректный отпечаток."))
            }
            fingerprint = pin; stage = .trust
            log(tr("Сервер ответил. Получен отпечаток ключа."))
        } catch { self.error = error.localizedDescription; log(tr("Проверка остановлена. Проверьте данные и повторите попытку.")) }
    }
    func configure(install: Bool = false) async {
        guard !busy, fingerprint.hasPrefix("SHA256:"), fingerprint.count == 50 else { return }
        busy = true; error = ""; stage = .finish
        defer { busy = false }
        do {
            if !saved {
                if !useKey && key == nil {
                    log(tr("Создаём отдельный ключ приложения…"))
                    let value = try result(await Task.detached { RustCore.generateKey() }.value)
                    guard let privateKey = value["private"] as? String else { throw SetupFailure(tr("Не удалось создать ключ.")) }
                    key = Data(privateKey.utf8)
                }
                guard let key else { throw SetupFailure(tr("Выберите приватный SSH-ключ.")) }
                let temporary = FileManager.default.temporaryDirectory.appendingPathComponent("ssh-setup-\(UUID().uuidString).key")
                defer { try? FileManager.default.removeItem(at: temporary) }
                try key.write(to: temporary, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
                try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: temporary.path)
                if useKey {
                    let path=temporary.path;let phrase=keyPhrase;keyPhrase=""
                    let state=jsonObject(await Task.detached {RustCore.keyState(path)}.value)
                    if let error=state["error"] as? String {throw SetupFailure(error)}
                    if state["encrypted"] as? Bool == true {
                        _ = try await Task.detached {try SSHKeyAccess.unlock(path:path,phrase:phrase)}.value
                    }
                }
                var settings = Shared.loadSettings()
                settings.host = host.trimmingCharacters(in: .whitespacesAndNewlines)
                settings.port = Int(port) ?? 0
                settings.user = user.trimmingCharacters(in: .whitespacesAndNewlines)
                settings.hostKeySHA256 = fingerprint
                settings.jumpProfileID = nil
                var config = jsonObject(try settings.rustConfig(keyPath: temporary.path))
                config["check_agent"] = false
                let json = String(decoding: try JSONSerialization.data(withJSONObject: config), as: UTF8.self)
                if useKey {
                    log(tr("Проверяем вход по выбранному ключу…"))
                    _ = try result(await Task.detached { RustCore.check(json) }.value)
                } else {
                    log(tr("Входим по паролю и добавляем публичный ключ…"))
                    let secret = password
                    _ = try result(await Task.detached { RustCore.enroll(json, password: secret) }.value)
                    log(tr("Повторный вход по новому ключу прошёл."))
                }
                log(tr("Сохраняем подключение…"))
                try Shared.saveSetup(settings, key: key, name: name)
                saved = true; clear()
            }
            let config = try Shared.loadSettings().rustConfig(keyPath: Shared.keyURL.path)
            if install {
                log(tr("Скачиваем агент и проверяем подпись…"))
                let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
                let archive = try await SetupAgentRelease.download(version: version)
                defer { SetupAgentRelease.remove(archive) }
                log(tr("Устанавливаем агент в домашнюю папку пользователя…"))
                _ = try await Task.detached { try ServerApi.install(config, version: version, archive: archive.path) }.value
            }
            log(tr("Проверяем серверный агент и поддержку TCP/UDP…"))
            _ = try result(await Task.detached { RustCore.check(config) }.value)
            done = true; log(tr("Подключение проверено и сохранено."))
        } catch { self.error = error.localizedDescription; log(tr("Настройка остановлена. Исправьте причину и повторите попытку.")) }
    }
}

struct SetupFailure: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

struct SetupWizard: View {
    @EnvironmentObject private var controller: TunnelController
    @Environment(\.dismiss) private var dismiss
    @StateObject private var model = SSHSetupModel()
    @State private var importing = false
    @State private var hosting = false
    let palette: MobilePalette
    @MainActor init(palette: MobilePalette, serverPurchased: Bool = false) {
        self.palette = palette
        let model = SSHSetupModel()
        if serverPurchased { model.stage = .access }
        _model = StateObject(wrappedValue: model)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack {
                    Text(tr("Настройка подключения")).font(.title3.weight(.bold))
                    Spacer()
                    Button { dismiss() } label: {
                        Image(systemName: "xmark")
                            .font(.body.weight(.medium))
                            .frame(width: 44, height: 44)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel(tr("Закрыть мастер"))
                    .disabled(model.busy)
                }
                if model.stage != .finish {
                    VStack(alignment: .leading, spacing: 9) {
                        Text(tr("Шаг {0} из 4", model.stage.rawValue + 1)).font(.footnote.weight(.medium)).foregroundColor(palette.muted)
                        HStack(spacing: 6) {
                            ForEach(0..<4) { i in
                                Capsule().fill(i <= model.stage.rawValue ? palette.accent : palette.border)
                                    .frame(height: 5)
                            }
                        }.accessibilityHidden(true)
                    }
                    .padding(.bottom, 10)
                }
                VStack(alignment: .leading, spacing: 15) { content }
                    .modifier(MobileEntrance())
                    .id(model.stage.rawValue)
                if !model.error.isEmpty {
                    Text(tr(model.error)).foregroundColor(palette.error).accessibilityIdentifier("setup.error")
                }
                if !model.logs.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        if model.busy { ProgressView().tint(palette.accent) }
                        Text(tr("Ход настройки")).font(.subheadline.weight(.semibold))
                        ForEach(Array(model.logs.enumerated()), id: \.offset) { _, line in
                            Text(line).font(.footnote).foregroundColor(palette.muted).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(14).frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 14).fill(palette.surface))
                }
                if model.stage != .server && !model.saved {
                    button(tr("Назад")) { model.back() }
                }
            }
            .padding(20).frame(maxWidth: 620).frame(maxWidth: .infinity)
        }
        .background(palette.background.ignoresSafeArea()).foregroundColor(palette.text).tint(palette.accent)
        .interactiveDismissDisabled(model.busy)
        .fileImporter(isPresented: $importing, allowedContentTypes: [.data, .text, .item]) { result in
            if case let .success(url) = result { model.importKey(url) }
        }
        .onChange(of: model.busy) { controller.busy = $0 }
        .onChange(of: model.saved) { saved in
            if saved { controller.settings = Shared.loadSettings(); controller.hasKey = Shared.hasKey }
        }
        .onDisappear { model.clear(); controller.busy = false }
        .fullScreenCover(isPresented: $hosting) {
            HostingCatalogView(palette: palette, onPurchased: { model.stage = .access }).environmentObject(controller)
        }
    }

    @ViewBuilder private var content: some View {
        switch model.stage {
        case .server:
            Text(tr("У вас уже есть сервер?")).font(.title2.weight(.bold))
            Text(tr("Для подключения нужен ваш VPS с доступом по SSH.")).foregroundColor(palette.muted)
            button(tr("Да, сервер уже куплен"), primary: true) { model.stage = .access }
            button(tr("Пока нет сервера")) { hosting = true }
            if !model.hasServer { Text(tr("Выберите VPS с Linux x86_64 у своего хостера. После покупки понадобятся адрес, SSH-порт и данные для входа.")).foregroundColor(palette.muted) }
        case .access:
            Text(tr("Как вы входите на сервер?")).font(.title2.weight(.bold))
            button(tr("Логин и пароль от хостера"), primary: true) { model.chooseKey(false) }
            button(tr("У меня есть SSH-ключ")) { model.chooseKey(true) }
        case .details:
            field(tr("Адрес сервера"), text: $model.host, keyboard: .URL)
            field(tr("Порт SSH"), text: $model.port, keyboard: .numberPad)
            field(tr("Пользователь"), text: $model.user)
            if model.useKey {
                Text(model.keyLabel.isEmpty ? tr("Выберите приватный SSH-ключ, файл без .pub.") : model.keyLabel).font(.footnote)
                button(tr("Выбрать файл")) { importing = true }
                SecureField(tr("Парольная фраза ключа · если требуется"),text:$model.keyPhrase).textContentType(.password).disabled(model.busy)
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    Text(tr("Пароль сервера")).font(.subheadline.weight(.semibold))
                    SecureField(tr("Пароль сервера"), text: $model.password).textContentType(.password)
                        .padding(12).background(RoundedRectangle(cornerRadius: 12).fill(palette.surface))
                        .accessibilityIdentifier("setup.password")
                }.disabled(model.busy)
                Text(tr("Приложение создаст отдельный ключ. Пароль не сохраняется.")).font(.footnote).foregroundColor(palette.muted)
            }
            field(tr("Название сервера · необязательно"), text: $model.name)
            button(tr("Проверить адрес"), primary: true) { Task { await model.probe() } }.disabled(!model.valid)
        case .trust:
            Text(tr("Подтвердите сервер")).font(.title3.weight(.semibold))
            Text(tr("Сверьте отпечаток с данными в панели хостера. Он защищает от подключения к подменённому серверу."))
            Text(model.fingerprint).font(.footnote.monospaced()).textSelection(.enabled).padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 12).fill(palette.surface))
            button(tr("Доверять и настроить"), primary: true) { Task { await model.configure() } }
        case .finish:
            if model.done {
                Label(tr("Подключение готово"), systemImage: "checkmark.shield.fill").font(.title3.weight(.semibold))
                Text(tr("Теперь можно подключить туннель на главной странице."))
                button(tr("Готово"), primary: true) { dismiss() }
            } else if !model.busy {
                if model.saved {
                    Text(tr("Вход по ключу проверен. Для передачи трафика нужен серверный агент."))
                    button(tr("Установить агент и проверить"), primary: true) { Task { await model.configure(install: true) } }
                }
                button(tr("Повторить проверку")) { Task { await model.configure() } }
            } else { Text(tr("Настраиваем подключение…")).font(.title3.weight(.semibold)) }
        }
    }
    private func button(_ title: String, primary: Bool = false, _ action: @escaping () -> Void) -> some View {
        Button(title, action: action).buttonStyle(MobileButtonStyle(palette: palette, primary: primary)).disabled(model.busy)
    }
    private func field(_ title: String, text: Binding<String>, keyboard: UIKeyboardType = .default) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.subheadline.weight(.semibold))
            TextField(title, text: text).keyboardType(keyboard).textInputAutocapitalization(.never).disableAutocorrection(true)
                .padding(12).background(RoundedRectangle(cornerRadius: 12).fill(palette.surface))
                .accessibilityIdentifier("setup.\(title)")
        }.disabled(model.busy)
    }
}
