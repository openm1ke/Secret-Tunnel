import Foundation
import NetworkExtension

struct StatusPolling {
    static let interval: TimeInterval = 1.5
    private var enabled = false
    private var token: UInt64 = 0
    private var sentAt: TimeInterval?

    mutating func setEnabled(_ enabled: Bool) {
        self.enabled = enabled
        sentAt = nil
    }

    mutating func begin(at now: TimeInterval) -> UInt64? {
        guard enabled else { return nil }
        if let sentAt, now - sentAt < 3 * Self.interval { return nil }
        token &+= 1
        sentAt = now
        return token
    }

    mutating func finish(_ request: UInt64) -> Bool {
        guard sentAt != nil, token == request else { return false }
        sentAt = nil
        return true
    }
}

/// Owns the NETunnelProviderManager for our Packet Tunnel extension and polls its status.
@MainActor
final class TunnelController: ObservableObject {
    struct ServerCheck {
        let passed: Bool
        let detail: String
    }
    @Published private(set) var serverCheck: ServerCheck?
    @Published var settings = Shared.loadSettings() { didSet { clearCheck() } }
    @Published var hasKey = Shared.hasKey { didSet { clearCheck() } }
    @Published var vpnStatus: NEVPNStatus = .invalid
    @Published var message = ""
    @Published var busy = false
    @Published var pendingFingerprint = ""
    @Published var rx: Int64 = 0
    @Published var tx: Int64 = 0
    @Published var logs: [String] = []
    @Published var tunnelError = ""
    @Published private(set) var vpnError = ""
    @Published private(set) var startingVPN = false
    @Published private(set) var traffic = [TrafficSample]()
    @Published private(set) var currentTraffic: TrafficSample?

    private var manager: NETunnelProviderManager?
    private var statusObserver: NSObjectProtocol?
    private var logsVisible = false
    private var foreground = false
    private var polling = StatusPolling()
    private var pollTimer: Timer?
    private var lastCounters: (time: TimeInterval, rx: Int64, tx: Int64)?

    private var tunnelBundleID: String {
        Bundle.main.object(forInfoDictionaryKey: "STTunnelBundleID") as? String ?? "dev.secrettunnel.ios.PacketTunnel"
    }

    init() {
        #if DEBUG
        importLocalDeviceProfiles()
        #endif
        #if !targetEnvironment(simulator)
        Task {
            await loadManager()
            #if DEBUG
            if ProcessInfo.processInfo.arguments.contains("--check-saved-servers") { await runLocalDeviceChecks() }
            if ProcessInfo.processInfo.arguments.contains("--ipv6-device-checks") { await runIPv6DeviceChecks() }
            #endif
        }
        #endif
    }

    var simulator: Bool {
        #if targetEnvironment(simulator)
        true
        #else
        false
        #endif
    }

    var connectedDate: Date? { isConnected ? manager?.connection.connectedDate : nil }
    var isConnected: Bool { vpnStatus == .connected }
    var isActive: Bool { [.connecting, .connected, .reasserting].contains(vpnStatus) }
    var canEditServer: Bool { !busy && !startingVPN && !isActive && vpnStatus != .disconnecting }
    var hasEndpoint: Bool {
        !settings.host.trimmingCharacters(in: .whitespaces).isEmpty &&
        !settings.user.trimmingCharacters(in: .whitespaces).isEmpty &&
        (1...65535).contains(settings.port)
    }
    var isConfigured: Bool { hasEndpoint && hasKey && !settings.hostKeySHA256.isEmpty }
    var connectionError: String { vpnError.isEmpty ? tunnelError : vpnError }

    func selectServer(_ id: String) {
        guard canEditServer else { return }
        do {
            try Shared.selectProfile(id)
            settings = Shared.loadSettings()
            hasKey = Shared.hasKey
            pendingFingerprint = ""
            vpnError = ""; tunnelError = ""; message = ""
        } catch { message = error.localizedDescription }
    }

    func editServer(host: String, port: Int, user: String, jumpID: String? = nil) -> Bool {
        guard canEditServer else { return false }
        let host = host.trimmingCharacters(in: .whitespaces)
        let user = user.trimmingCharacters(in: .whitespaces)
        guard !host.isEmpty, !user.isEmpty, (1...65535).contains(port) else {
            message = tr("Укажите адрес, пользователя и порт от 1 до 65535.")
            return false
        }
        var updated = settings
        if updated.host != host || updated.port != port {
            updated.hostKeySHA256 = ""
            pendingFingerprint = ""
        }
        updated.host = host
        updated.port = port
        updated.user = user
        updated.jumpProfileID = jumpID
        guard saveSettings(updated) else { return false }
        if updated != settings {
            settings = updated
            vpnError = ""
            message = ""
        }
        return true
    }

    private func saveSettings(_ value: TunnelSettings) -> Bool {
        do {
            try Shared.save(value)
            return true
        } catch {
            message = error.localizedDescription
            return false
        }
    }

    func setDns(_ dns:DnsPolicy) throws {
        guard canEditServer else {return}
        _=try dns.json()
        var updated=settings;updated.dns=dns
        guard saveSettings(updated) else {throw SSHKeyAccess.Failure(text:message)}
        settings=updated
    }

    func setSocksPort(_ port: Int) -> Bool {
        guard canEditServer, (1024...65535).contains(port) else { return false }
        var updated = settings
        updated.socksPort = port
        guard saveSettings(updated) else { return false }
        settings = updated
        return true
    }

    func importKey(_ url: URL) {
        guard canEditServer else { return }
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        do {
            try Shared.storeKey(from: url)
            hasKey = true
            message = tr("Ключ импортирован")
        } catch {
            message = error.localizedDescription
        }
    }

    /// Fetches the server host key so the user can compare it before trusting.
    func probeServer() {
        guard canEditServer, hasEndpoint else { return }
        clearCheck()
        pendingFingerprint = ""
        guard let config = checkedRuntimeConfig() else { return }
        busy = true
        message = tr("Получаем ключ сервера…")
        Task.detached {
            let result = jsonObject(RustCore.probe(config))
            await MainActor.run {
                self.busy = false
                if let pin = result["fingerprint"] as? String {
                    self.pendingFingerprint = pin
                    self.message = tr("Сверьте отпечаток с сервером и подтвердите")
                } else {
                    self.message = result["error"] as? String ?? tr("Не удалось получить ключ")
                }
            }
        }
    }

    func trustFingerprint() {
        guard canEditServer, !pendingFingerprint.isEmpty else { return }
        var confirmed = settings
        confirmed.hostKeySHA256 = pendingFingerprint
        guard saveSettings(confirmed) else { return }
        settings = confirmed
        pendingFingerprint = ""
        message = tr("Отпечаток сохранён")
    }

    private func clearCheck() {
        guard let previous = serverCheck else { return }
        serverCheck = nil
        if message == previous.detail { message = "" }
    }

    /// Logs in from the app (not through the VPN) and checks the server agent.
    func checkServer() {
        guard isConfigured, !busy else { return }
        clearCheck()
        guard let config = checkedRuntimeConfig() else { return }
        let checked = settings
        busy = true
        message = tr("Проверяем вход по ключу и агент…")
        Task.detached {
            let result = jsonObject(RustCore.check(config))
            await MainActor.run {
                self.busy = false
                guard self.settings == checked else { return }
                let passed = result["ok"] as? Bool == true
                let summary = passed ? result["summary"] as? String ?? tr("Сервер готов")
                                     : result["error"] as? String ?? tr("Проверка не прошла")
                self.message = summary
                self.serverCheck = ServerCheck(passed: passed, detail: summary)
            }
        }
    }

    func toggle() {
        if isActive { manager?.connection.stopVPNTunnel(); SSHKeyAccess.endSession() } else { Task { await connect() } }
    }

    private func checkedRuntimeConfig() -> String? {
        do { return try settings.rustConfig(keyPath: Shared.keyURL.path) }
        catch { message = error.localizedDescription; return nil }
    }

    private func connect() async {
        guard !startingVPN, !busy, vpnStatus != .disconnecting else { return }
        guard isConfigured else {
            message = tr("Импортируйте ключ и подтвердите отпечаток сервера")
            return
        }
        #if targetEnvironment(simulator)
        vpnError = tr("VPN доступен на iPhone и iPad. В симуляторе можно проверить SSH и агент.")
        #else
        guard Shared.groupContainer != nil else {
            vpnError = tr("Недоступна общая папка VPN. Проверьте App Group и подпись сборки.")
            return
        }
        vpnError = ""
        tunnelError = ""
        startingVPN = true
        defer { startingVPN = false }
        do {
            let manager = try await preparedManager()
            let config=try settings.rustConfig(keyPath:Shared.keyURL.path)
            let options=try await Task.detached {try SSHKeyAccess.providerOptions(config:config)}.value
            try manager.connection.startVPNTunnel(options:options)
            statusChanged()
        } catch {
            vpnError = error.localizedDescription
        }
        #endif
    }

    private func loadManager() async {
        let managers = (try? await NETunnelProviderManager.loadAllFromPreferences()) ?? []
        manager = managers.first { ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == tunnelBundleID }
        observe()
    }

    private func preparedManager() async throws -> NETunnelProviderManager {
        let manager = self.manager ?? NETunnelProviderManager()
        let proto = NETunnelProviderProtocol()
        proto.providerBundleIdentifier = tunnelBundleID
        proto.serverAddress = TunnelNetworkPolicy.entryHost(target: settings.host, jumps: try Shared.sshJumps(for: settings))
        proto.disconnectOnSleep = false
        TunnelNetworkPolicy.configure(proto)
        manager.protocolConfiguration = proto
        manager.localizedDescription = "Secret Tunnel"
        manager.isEnabled = true
        do {
            try await manager.saveToPreferences()
            // Reload so the system-backed connection object is current after the first save.
            try await manager.loadFromPreferences()
        } catch {
            throw VPNProfileError(underlying: error)
        }
        self.manager = manager
        observe()
        return manager
    }

    private func observe() {
        if let statusObserver { NotificationCenter.default.removeObserver(statusObserver) }
        guard let manager else { return }
        vpnStatus = manager.connection.status
        statusObserver = NotificationCenter.default.addObserver(
            forName: .NEVPNStatusDidChange, object: manager.connection, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.statusChanged() }
        }
        statusChanged()
    }

    private func statusChanged() {
        guard let manager else { return }
        let wasActive=isActive
        vpnStatus = manager.connection.status
        if !wasActive && isActive { logs = [] }
        if wasActive && !isActive {SSHKeyAccess.endSession()}
        if !isConnected {
            lastCounters = nil
            currentTraffic = nil
        }
        updatePolling()
        if !isActive {
            if vpnStatus == .disconnected, #available(iOS 16.0, *) {
                manager.connection.fetchLastDisconnectError { error in
                    guard let error else { return }
                    Task { @MainActor in
                        if self.vpnStatus == .disconnected {
                            self.vpnError = error.localizedDescription
                        }
                    }
                }
            }
        }
    }

    func setForeground(_ active: Bool) {
        guard foreground != active else { return }
        foreground = active
        updatePolling()
    }

    private func updatePolling() {
        pollTimer?.invalidate()
        pollTimer = nil
        polling.setEnabled(foreground && isActive)
        guard foreground && isActive else {
            lastCounters = nil
            currentTraffic = nil
            return
        }
        pollTimer = Timer.scheduledTimer(withTimeInterval: StatusPolling.interval, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.poll() }
        }
        pollTimer?.tolerance = 0.15
        poll()
    }

    func setLogsVisible(_ visible: Bool) {
        logsVisible = visible
        if visible { poll() }
    }

    private func poll() {
        if currentTraffic?.isFresh == false { currentTraffic = nil }
        guard let session = manager?.connection as? NETunnelProviderSession,
              let request = polling.begin(at: ProcessInfo.processInfo.systemUptime) else { return }
        do {
            let command = logsVisible || !isConnected ? Data("status".utf8) : TunnelApi.trafficRequest
            try session.sendProviderMessage(command) { [weak self] data in
                Task { @MainActor in
                    guard let self, self.polling.finish(request), self.isActive,
                          let data, let value = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
                    if self.isConnected, let rx = value["rx"] as? NSNumber, let tx = value["tx"] as? NSNumber {
                        self.sampleTraffic(rx: rx.int64Value, tx: tx.int64Value)
                    }
                    if let lines = value["logs"] as? [String], self.logs != lines { self.logs = lines }
                    let error = value["error"] as? String ?? ""
                    if self.tunnelError != error { self.tunnelError = error }
                }
            }
        } catch {
            _ = polling.finish(request)
        }
    }

    private func sampleTraffic(rx: Int64, tx: Int64) {
        let now = ProcessInfo.processInfo.systemUptime
        let previous = lastCounters
        lastCounters = (now, rx, tx)
        if self.rx != rx { self.rx = rx }
        if self.tx != tx { self.tx = tx }
        guard let sample = TrafficSample.measure(previous: previous, time: now, rx: rx, tx: tx) else {
            currentTraffic = nil
            traffic.removeAll()
            return
        }
        currentTraffic = sample
        traffic.removeAll { $0.time < now - 60 }
        traffic.append(sample)
    }
}

private struct VPNProfileError: LocalizedError {
    let underlying: Error
    var errorDescription: String? {
        tr("Не удалось настроить профиль VPN. {0}", underlying.localizedDescription)
    }
}

struct TrafficSample {
    let time: TimeInterval
    let down: Double
    let up: Double

    var isFresh: Bool { (0...3.5).contains(ProcessInfo.processInfo.systemUptime - time) }

    static func measure(previous: (time: TimeInterval, rx: Int64, tx: Int64)?,
                        time: TimeInterval, rx: Int64, tx: Int64) -> TrafficSample? {
        guard let previous else { return nil }
        let elapsed = time - previous.time
        guard (0.1...5).contains(elapsed), rx >= previous.rx, tx >= previous.tx else { return nil }
        return TrafficSample(time: time, down: Double(rx - previous.rx) / elapsed, up: Double(tx - previous.tx) / elapsed)
    }
}
