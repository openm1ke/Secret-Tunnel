import Foundation

struct DnsPolicy: Codable, Equatable {
    struct TLS: Codable, Equatable { var server_name: String; var port: Int = 853 }
    var resolver: String = "1.1.1.1"
    var domains: String = "system"
    var tls: TLS?
    static let adGuard = DnsPolicy(resolver:"94.140.14.14", domains:"selected", tls:.init(server_name:"dns.adguard-dns.com"))
    static let tlsNames = ["1.1.1.1":"one.one.one.one", "9.9.9.9":"dns.quad9.net", "8.8.8.8":"dns.google", "94.140.14.14":"dns.adguard-dns.com", "94.140.15.15":"dns.adguard-dns.com"]
    func json() throws -> [String:Any] {
        let parts=resolver.split(separator:".",omittingEmptySubsequences:false)
        guard parts.count==4, parts.allSatisfy({part in
            guard let number=Int(part) else {return false}; return (0...255).contains(number) && String(number)==part
        }), let first=Int(parts[0]), (1...223).contains(first) else {
            throw NSError(domain:"SecretTunnel.DNS",code:1,userInfo:[NSLocalizedDescriptionKey:"Укажите IPv4-адрес DNS-сервера, доступного с выхода SSH"])
        }
        if let tls {
            let valid=tls.server_name.utf8.count<=253 && !tls.server_name.isEmpty && tls.server_name.split(separator:".",omittingEmptySubsequences:false).allSatisfy {
                $0.range(of:"^[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?$",options:.regularExpression) != nil
            }
            guard valid, (1...65535).contains(tls.port), domains=="selected" else {throw NSError(domain:"SecretTunnel.DNS",code:2,userInfo:[NSLocalizedDescriptionKey:"Укажите TLS-имя DNS-сервера и порт DoT"])}
        }
        return try JSONSerialization.jsonObject(with: JSONEncoder().encode(self)) as! [String:Any]
    }
}

/// Settings shared by the app and the Packet Tunnel extension through the App Group.
struct TunnelSettings: Codable, Equatable {
    var host = ""
    var port = 22
    var user = ""
    /// SHA256 host key fingerprint confirmed by the user.
    var hostKeySHA256 = ""
    var socksPort = 10808
    var jumpProfileID: String?
    var dns: DnsPolicy?

    /// JSON for the Rust core (`ios/native`).
    func rustConfig(keyPath: String, newSession: Bool = false) throws -> String {
        let value: [String: Any] = [
            "name": "iOS",
            "dns": try (dns ?? DnsPolicy()).json(),
            "host": host.trimmingCharacters(in: .whitespaces),
            "port": port,
            "user": user.trimmingCharacters(in: .whitespaces),
            "key_path": keyPath,
            "host_key_sha256": hostKeySHA256,
            "socks_port": socksPort,
            "new_session": newSession,
            "ssh_jumps": try Shared.sshJumps(for: self),
        ]
        let data = try JSONSerialization.data(withJSONObject: value)
        return String(decoding: data, as: UTF8.self)
    }
}

enum Shared {
    static var appGroup: String {
        Bundle.main.object(forInfoDictionaryKey: "STAppGroup") as? String ?? "group.dev.secrettunnel.ios"
    }

    static var groupContainer: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup)
    }

    /// App Group container; falls back to Application Support (e.g. unsigned simulator builds).
    static var container: URL {
        if let groupContainer { return groupContainer }
        let url = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    static var keyURL: URL { keyURL(for: selectedProfile) }
    static var settingsURL: URL { container.appendingPathComponent("settings.json") }
    static var hevLogURL: URL { container.appendingPathComponent("tun.log") }

    static func loadSettings() -> TunnelSettings {
        if let profile = selectedProfile { return profile.settings }
        return legacySettings()
    }

    static func legacySettings() -> TunnelSettings {
        guard let data = try? Data(contentsOf: settingsURL),
              let value = try? JSONDecoder().decode(TunnelSettings.self, from: data)
        else { return TunnelSettings() }
        return value
    }

    static func save(_ settings: TunnelSettings) throws {
        var catalog = try profileCatalog()
        if let index = catalog.profiles.firstIndex(where: { $0.id == catalog.selectedID }) {
            catalog.profiles[index].settings = settings
            try saveCatalog(catalog)
            return
        }
        let data = try JSONEncoder().encode(settings)
        try data.write(to: settingsURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    static func storeKey(from source: URL) throws {
        let data = try Data(contentsOf: source)
        guard data.count <= 1_048_576, String(decoding: data, as: UTF8.self).contains("PRIVATE KEY") else {
            throw NSError(domain: "SecretTunnel", code: 1, userInfo: [NSLocalizedDescriptionKey: "Файл не похож на приватный SSH-ключ"])
        }
        try data.write(to: keyURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    static var hasKey: Bool { FileManager.default.fileExists(atPath: keyURL.path) }

    static func saveSetup(_ settings: TunnelSettings, key: Data, name: String = "Мой сервер") throws {
        try addProfile(settings, key: key, name: name)
    }
}

/// Swift wrappers for the Rust C API (`secret_tunnel_ios.h`).
enum RustCore {
    static func terminalOpen(_ config:String,request:String)->String {take(config.withCString {c in request.withCString {st_ios_terminal_open(c,$0)}})}
    static func terminalAction(_ request:String)->String {take(request.withCString {st_ios_terminal_action($0)})}
    static func serverMonitor(_ config:String,includeUpdates:Bool=false)->String {take(config.withCString {st_ios_server_monitor($0,includeUpdates ? 1:0)})}
    static func drive(_ config:String, request:String, root:String) -> String {
        take(config.withCString { c in request.withCString { r in root.withCString { st_ios_drive(c,r,$0) } } })
    }
    static func driveApi(_ config:String,root:String,request:String)->String {take(config.withCString {c in root.withCString {r in request.withCString {st_ios_drive_api(c,r,$0)}}})}
    static func driveControl(_ root:String, request:String)->String {take(root.withCString {r in request.withCString {st_ios_drive_control(r,$0)}})}
    static func driveTransfer(_ config:String,root:String,generation:UInt64)->String {take(config.withCString {c in root.withCString {st_ios_drive_transfer(c,$0,generation)}})}
    static func driveTunnelActive(_ active:Bool){st_ios_drive_tunnel_active(active ? 1 : 0)}
    static func driveProgress(cancel:Bool=false) -> String {take(st_ios_drive_progress(cancel ? 1 : 0))}
    static func hosting(_ json: String, cacheDir: String, vpnActive: Bool) -> String {
        take(json.withCString { request in cacheDir.withCString { st_ios_hosting(request, $0, vpnActive ? 1 : 0) } })
    }
    private static func take(_ ptr: UnsafeMutablePointer<CChar>?) -> String {
        guard let ptr else { return "" }
        defer { st_ios_free(ptr) }
        return String(cString: ptr)
    }

    static func start(_ json:String)->String {do{try TunnelApi.start(json);return ""}catch{return error.localizedDescription}}
    static func stop(){do{try TunnelApi.stop()}catch{st_ios_stop()}}
    static func statusValue()->[String:Any] {do{return try TunnelApi.status().details}catch{return ["error":error.localizedDescription,"running":false]}}
    static func status()->String {String(decoding:(try? JSONSerialization.data(withJSONObject:statusValue())) ?? Data(),as:UTF8.self)}
    static func probe(_ json: String) -> String { take(json.withCString { st_ios_probe($0) }) }
    static func check(_ json:String)->String {
        let value:[String:Any];do{value=["ok":true,"summary":try TunnelApi.check(json)]}catch{value=["ok":false,"error":error.localizedDescription]}
        return String(decoding:(try? JSONSerialization.data(withJSONObject:value)) ?? Data(),as:UTF8.self)
    }
    static func transferExport(_ json: String) -> String { take(json.withCString { st_ios_transfer_export($0) }) }
    static func transferUnlock(_ payload: String, code: String, preview: Bool) -> String {
        take(payload.withCString { payload in code.withCString { st_ios_transfer_unlock(payload, $0, preview ? 1 : 0) } })
    }
    static func keyState(_ path:String)->String {take(path.withCString {st_ios_key_state($0)})}
    static func keyUnlock(_ path:String, phrase:String)->String {take(path.withCString {path in phrase.withCString {st_ios_key_unlock(path,$0)}})}
    static func keyForget(_ fingerprint:String)->String {take(fingerprint.withCString {st_ios_key_forget($0)})}
    static func generateKey() -> String { take(st_ios_generate_key()) }
    static func enroll(_ json: String, password: String) -> String {
        take(json.withCString { config in password.withCString { st_ios_enroll_password(config, $0) } })
    }
    static func installAgent(_ json: String, version: String, archive: String) -> String {
        take(json.withCString { config in version.withCString { version in archive.withCString { st_ios_install_agent(config, version, $0) } } })
    }
    static func verifyRelease(_ sums: String, signature: String, version: String) -> String {
        take(sums.withCString { sums in signature.withCString { signature in version.withCString { st_ios_verify_release(sums, signature, $0) } } })
    }
}

func jsonObject(_ text: String) -> [String: Any] {
    (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] ?? [:]
}
