import Foundation

enum ServerApi {
    struct Failure:LocalizedError {
        let code:CoreErrorCode
        let stage:CoreAgentStage?
        let message:String
        var errorDescription:String?{message}
    }
    private struct Reply<T:Decodable>:Decodable {
        let version:UInt16
        let status:String
        let stage:CoreAgentStage?
        let value:T
    }
    private static func call<T:Decodable>(_ config:String,_ action:[String:Any],archive:String="")throws->T {
        let data=try JSONSerialization.data(withJSONObject:["version":1,"action":action])
        let raw=CoreNativeWire.serverApi(config,request:String(decoding:data,as:UTF8.self),archive:archive)
        let bytes=Data(raw.utf8)
        if let failure=try? CoreWire.decoder.decode(Reply<DriveFailure>.self,from:bytes),
           failure.version==1,failure.status=="error" {
            throw Failure(code:failure.value.code,stage:failure.stage,message:failure.value.message)
        }
        guard let reply=try? CoreWire.decoder.decode(Reply<T>.self,from:bytes),reply.version==1,reply.status=="ok"
        else {throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
        return reply.value
    }
    static func inspect(_ config:String,id:String,updates:Bool)throws->MonitorSnapshot {
        let result:MonitorSnapshot=try call(config,["op":"inspect","id":id,"include_updates":updates])
        guard result.schema==1 else{throw DriveFailure(.unsupportedVersion,"Обновите приложение.")}
        return result
    }
    static func cancel(_ id:String)throws->Bool {
        struct Result:Decodable{let cancelled:Bool}
        let result:Result=try call("",["op":"cancel","id":id])
        return result.cancelled
    }
    static func download(_ version:String)throws->CoreAgentDownload {try call("",["op":"download","version":version])}
    static func check(_ config:String,id:String?=nil)throws->CoreAgentReport {
        var action=["op":"check"]
        action["id"]=id
        return try call(config,action)
    }
    static func install(_ config:String,version:String,archive:String)throws->CoreAgentReport {
        let result:CoreAgentReport=try call(config,["op":"install","version":version],archive:archive)
        guard result.stage == .complete,result.installed==version else{throw DriveFailure(.integrity,"Не удалось обработать ответ ядра.")}
        return result
    }
    static func diagnostics()throws->CoreDiagnostics {try call("",["op":"diagnostics"])}
}
