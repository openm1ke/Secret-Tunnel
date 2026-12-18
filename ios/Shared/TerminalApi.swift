import Foundation

enum TerminalCommand:CustomStringConvertible,CustomDebugStringConvertible {
    var description:String{"TerminalCommand"}
    var debugDescription:String{description}
    case open(String,TerminalSize),poll(String,UInt64),status(String),input(String,String),resize(String,TerminalSize),close(String),touch(String)
    func json()throws->[String:Any] {
        func size(_ value:TerminalSize)throws->Any {try JSONSerialization.jsonObject(with:CoreWire.encoder.encode(value))}
        switch self {
        case .open(let id,let value):return ["op":"open","id":id,"size":try size(value)]
        default:
            let request:[String:Any]
            switch self {
            case .poll(let id,let ack):request=["op":"poll","id":id,"ack":ack]
            case .status(let id):request=["op":"status","id":id]
            case .input(let id,let data):request=["op":"input","id":id,"data":data]
            case .resize(let id,let value):request=["op":"resize","id":id,"size":try size(value)]
            case .close(let id):request=["op":"close","id":id]
            case .touch(let id):request=["op":"touch","id":id]
            case .open:preconditionFailure("unreachable")
            }
            return ["op":"action","request":request]
        }
    }
}
enum TerminalApi {
    static func request(_ command:TerminalCommand,config:String="")throws->TerminalFrame {
        let raw=String(decoding:try JSONSerialization.data(withJSONObject:["version":1,"action":command.json()]),as:UTF8.self)
        return try decode(CoreNativeWire.terminalApi(config,request:raw))
    }
    static func render(_ frame:TerminalFrame)throws->[String:Any] {
        guard let value=try JSONSerialization.jsonObject(with:CoreWire.encoder.encode(frame)) as? [String:Any] else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")};return value
    }
    static func decode(_ raw:String)throws->TerminalFrame {
        do {
            let value=try TunnelApi.decode(raw)
            return try CoreWire.decoder.decode(TerminalFrame.self,from:JSONSerialization.data(withJSONObject:value))
        }catch let error as DriveFailure {throw error}
        catch {throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
    }
}
