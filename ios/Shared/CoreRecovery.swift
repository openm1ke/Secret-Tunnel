import Foundation

// Worker-owned reducer state. No global handles, sockets or native clocks in Rust.
final class CoreRecovery {
    private(set) var retry=CoreRetryState(failures:0,nextAttemptAt:0,needsUser:false,healthySince:nil)
    private(set) var wake=CoreWakeState(lastCompleted:nil,idleSince:nil,pending:nil)
    private func call(_ action:[String:Any])throws->[String:Any] {
        let raw=String(decoding:try JSONSerialization.data(withJSONObject:["version":1,"action":action]),as:UTF8.self)
        return try TunnelApi.decode(CoreNativeWire.recoveryPolicy(raw))
    }
    private func object<T:Encodable>(_ value:T)throws->Any {
        try JSONSerialization.jsonObject(with:CoreWire.encoder.encode(value))
    }
    @discardableResult func applyRetry(_ event:[String:Any],maxFailures:Int?=nil)throws->CoreRetryDecision {
        let value=try call(["policy":"retry","state":object(retry),"event":event,"max_failures":maxFailures.map{$0 as Any} ?? NSNull()])
        guard value["kind"] as? String=="retry",let data=value["data"] else{throw DriveFailure(.internalFailure,"Core recovery response")}
        let result=try CoreWire.decoder.decode(CoreRetryDecision.self,from:JSONSerialization.data(withJSONObject:data))
        retry=result.state;return result
    }
    @discardableResult func applyWake(_ event:[String:Any],minimumPauseMs:UInt64=90_000)throws->CoreWakeDecision {
        let value=try call(["policy":"wake","state":object(wake),"event":event,"minimum_pause_ms":minimumPauseMs])
        guard value["kind"] as? String=="wake",let data=value["data"] else{throw DriveFailure(.internalFailure,"Core recovery response")}
        let result=try CoreWire.decoder.decode(CoreWakeDecision.self,from:JSONSerialization.data(withJSONObject:data))
        wake=result.state;return result
    }
    func terminal(_ error:Error)throws->Bool {
        guard let error=error as? DriveFailure else{return try terminal(error.localizedDescription)}
        let value=try call(["policy":"classify","code":error.code.rawValue])
        guard value["kind"] as? String=="terminal",let terminal=value["data"] as? Bool else{throw DriveFailure(.internalFailure,"Core recovery response")}
        return terminal
    }
    func terminal(_ error:String)throws->Bool {
        let value=try call(["policy":"classify_legacy","error":error])
        guard value["kind"] as? String=="terminal",let terminal=value["data"] as? Bool else{throw DriveFailure(.internalFailure,"Core recovery response")}
        return terminal
    }
}
