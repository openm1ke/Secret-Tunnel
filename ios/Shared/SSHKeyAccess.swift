import Foundation

/// Manual iOS unlocks live only in this process. Provider options are transient OS
/// IPC, never NETunnelProviderProtocol.providerConfiguration or an App Group file.
enum SSHKeyAccess {
    private static let lock = NSLock()
    private static var phrases: [String: Data] = [:]
    private static var sourceFingerprints:[String:String] = [:]
    private static var fingerprints: Set<String> = []
    struct Failure: LocalizedError {
        let text: String
        var errorDescription: String? { text }
    }
    private static func checked(_ raw: String) throws -> [String:Any] {
        let value=jsonObject(raw)
        if let error=value["error"] as? String {throw Failure(text:error)}
        return value
    }
    static func unlock(path:String, phrase:String) throws -> [String:Any] {
        let value=try checked(RustCore.keyUnlock(path,phrase:phrase))
        guard value["encrypted"] as? Bool == true else {return value}
        guard let id=value["key_id"] as? String, id.count==64, let fingerprint=value["fingerprint"] as? String,
              !phrase.isEmpty, phrase.utf8.count<=16384 else {throw Failure(text:"Не удалось получить состояние ключа.")}
        lock.lock(); defer{lock.unlock()}
        guard phrases[id] != nil || phrases.count<32 else {throw Failure(text:"Достигнут лимит разблокированных ключей.")}
        if var previous=phrases.removeValue(forKey:id) {previous.resetBytes(in:0..<previous.count)}
        phrases[id]=Data(phrase.utf8);sourceFingerprints[id]=fingerprint;fingerprints.insert(fingerprint)
        return value
    }
    static func paths(config:String) -> [String] {
        let value=jsonObject(config)
        let main=value["key_path"] as? String
        let jumps=(value["ssh_jumps"] as? [[String:Any]] ?? []).compactMap{$0["key_path"] as? String}
        return Array(Set(jumps + (main.map{[$0]} ?? []))).sorted()
    }
    static func providerOptions(config:String) throws -> [String:NSObject] {
        var result=[String:String]()
        for path in paths(config:config) {
            let state=try checked(RustCore.keyState(path))
            if state["encrypted"] as? Bool != true {continue}
            guard let id=state["key_id"] as? String else {throw Failure(text:"Не удалось получить состояние ключа.")}
            lock.lock();let phrase=phrases[id].flatMap{String(data:$0,encoding:.utf8)};lock.unlock()
            guard let phrase else {throw Failure(text:"Разблокируйте приватный ключ SSH в настройках сервера.")}
            result[id]=phrase
        }
        return ["ssh_passphrases":result as NSDictionary]
    }
    static func unlockProvider(config:String, options:[String:NSObject]?) throws {
        let values=options?["ssh_passphrases"] as? [String:String] ?? [:]
        guard values.count<=32, values.reduce(0,{$0+$1.value.utf8.count})<=128*1024 else {throw Failure(text:"Слишком большой запрос разблокировки.")}
        for path in paths(config:config) {
            let state=try checked(RustCore.keyState(path))
            if state["encrypted"] as? Bool != true {continue}
            guard let id=state["key_id"] as? String, let phrase=values[id], !phrase.isEmpty,phrase.utf8.count<=16384 else {
                throw Failure(text:"Разблокируйте приватный ключ SSH в настройках сервера.")
            }
            let unlocked=try checked(RustCore.keyUnlock(path,phrase:phrase))
            if let fingerprint=unlocked["fingerprint"] as? String {lock.lock();fingerprints.insert(fingerprint);lock.unlock()}
        }
    }
    static func forget(path:String) throws {
        let state=try checked(RustCore.keyState(path))
        if let fingerprint=state["fingerprint"] as? String {_=try checked(RustCore.keyForget(fingerprint))}
        lock.lock();defer{lock.unlock()}
        if let fingerprint=state["fingerprint"] as? String {
            for id in sourceFingerprints.filter({$0.value==fingerprint}).map({$0.key}) {
                if var value=phrases.removeValue(forKey:id) {value.resetBytes(in:0..<value.count)}
                sourceFingerprints.removeValue(forKey:id)
            }
            fingerprints.remove(fingerprint)
        }
    }
    static func endSession() {
        lock.lock();let keys=fingerprints;fingerprints.removeAll();sourceFingerprints.removeAll()
        for id in Array(phrases.keys) {if var value=phrases.removeValue(forKey:id){value.resetBytes(in:0..<value.count)}}
        lock.unlock()
        for fingerprint in keys {_=RustCore.keyForget(fingerprint)}
    }
}
