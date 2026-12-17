import Foundation

enum CorePhase:String,Decodable,CaseIterable {case stopped,stopping,connecting,reconnecting,connected,failed}
struct CoreDnsTls:Codable {let serverName:String;let port:Int}
struct CoreDnsPolicy:Codable {let resolver:String;let domains:String;let tls:CoreDnsTls?}
struct CoreSnapshot:Decodable {
    let version:Int;let revision:UInt64;let generation:UInt64;let phase:CorePhase;let rx:UInt64;let tx:UInt64
    let configuredDns:CoreDnsPolicy?;let activeDns:CoreDnsPolicy?;let error:DriveErrorCode?
}
struct CoreStatus {let snapshot:CoreSnapshot;let details:[String:Any];var running:Bool{snapshot.phase == .connected}}
enum TunnelApi {
    static var decoder:JSONDecoder {let d=JSONDecoder();d.keyDecodingStrategy = .convertFromSnakeCase;return d}
    private static func take(_ ptr:UnsafeMutablePointer<CChar>?)->String {
        guard let ptr else{return ""};defer{st_ios_free(ptr)};return String(cString:ptr)
    }
    static func decode(_ raw:String)throws->[String:Any] {
        guard let response=try? JSONSerialization.jsonObject(with:Data(raw.utf8)) as? [String:Any] else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
        guard let version=response["version"] as? Int else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
        guard version == 1 else{throw DriveFailure(.unsupportedVersion,"Версия API туннеля не поддерживается. Обновите приложение.")}
        guard let value=response["value"] as? [String:Any] else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
        if response["status"] as? String == "error" {throw try decoder.decode(DriveFailure.self,from:JSONSerialization.data(withJSONObject:value))}
        guard response["status"] as? String == "ok" else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")};return value
    }
    private static func call(_ action:[String:Any])throws->[String:Any] {
        let raw=String(decoding:try JSONSerialization.data(withJSONObject:["version":1,"action":action]),as:UTF8.self)
        return try decode(take(raw.withCString{st_ios_session_api($0)}))
    }
    static func start(_ config:String)throws {let cfg=try JSONSerialization.jsonObject(with:Data(config.utf8));_ = try call(["op":"start","config":cfg])}
    static func stop()throws {_ = try call(["op":"stop"])}
    static func status()throws->CoreStatus {
        let reply=try call(["op":"snapshot"])
        guard reply["kind"] as? String == "snapshot",let value=reply["data"] as? [String:Any],let raw=value["snapshot"],var details=value["details"] as? [String:Any] else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
        let snapshot=try decoder.decode(CoreSnapshot.self,from:JSONSerialization.data(withJSONObject:raw))
        guard snapshot.version==1 else{throw DriveFailure(.unsupportedVersion,"Версия API туннеля не поддерживается. Обновите приложение.")}
        details["running"]=snapshot.phase == .connected;details["starting"]=snapshot.phase == .connecting || snapshot.phase == .reconnecting
        details["rx"]=snapshot.rx;details["tx"]=snapshot.tx
        details["core_phase"]=snapshot.phase.rawValue;details["core_generation"]=snapshot.generation
        return CoreStatus(snapshot:snapshot,details:details)
    }
    static func check(_ config:String)throws->String {
        let cfg=try JSONSerialization.jsonObject(with:Data(config.utf8));let reply=try call(["op":"check_agent","config":cfg])
        guard let data=reply["data"] as? [String:Any],let summary=data["summary"] as? String else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")};return summary
    }
    static func validateDns(_ policy:DnsPolicy)throws->CoreDnsPolicy {
        let reply=try call(["op":"validate_dns","policy":policy.json()])
        guard let data=reply["data"] as? [String:Any],let value=data["policy"] else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
        return try decoder.decode(CoreDnsPolicy.self,from:JSONSerialization.data(withJSONObject:value))
    }
}
