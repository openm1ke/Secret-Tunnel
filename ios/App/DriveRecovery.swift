import Foundation
import BackgroundTasks
import Network

/// Rust owns persistence and recovery; this adapter sets iOS sandbox protection.
struct DriveRecoveryStore {
    let root:URL
    struct Job {
        let server:String
        let enabled:Bool
        let request:[String:Any]
        let generation:UInt64
    }
    private func call(_ request:[String:Any])throws->[String:Any]? {
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700,.protectionKey:FileProtectionType.completeUntilFirstUserAuthentication])
        var excluded=root;var values=URLResourceValues();values.isExcludedFromBackup=true;try excluded.setResourceValues(values)
        let json=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
        let raw=RustCore.driveControl(root.path,request:json)
        if raw=="null" {return nil}
        let value=jsonObject(raw)
        if let error=value["error"] as? String {throw SetupFailure(error)}
        return value
    }
    func read()->Job? {
        guard let value=try? call(["op":"read"]),let server=value["server"] as? String,
              let request=value["request"] as? [String:Any] else{return nil}
        return Job(server:server,enabled:value["enabled"] as? Bool ?? false,request:request,generation:(value["generation"] as? NSNumber)?.uint64Value ?? 0)
    }
    @discardableResult func begin(server:String,request:[String:Any])throws->UInt64 {
        guard let value=try call(["op":"begin","server":server,"request":request]),let generation=value["generation"] as? NSNumber else {throw CocoaError(.fileReadCorruptFile)}
        return generation.uint64Value
    }
    func running(server:String,downloads:Bool=false)throws {_ = try call(["op":"running","server":server,"downloads":downloads])}
    func pause()throws {_ = try call(["op":"pause"])}
    func suspend()throws {_ = try call(["op":"suspend"])}
    func clear()throws {_ = try call(["op":"clear"])}
}

/// iOS schedules SSH processing opportunistically; it is not a background URLSession.
enum DriveBackground {
    static var identifier:String {(Bundle.main.bundleIdentifier ?? "dev.secrettunnel.ios")+".drive-transfer"}
    static func register() {
        BGTaskScheduler.shared.register(forTaskWithIdentifier:identifier,using:nil) { task in
            Task { @MainActor in
                task.expirationHandler={Task { @MainActor in DriveModel.shared.suspendForSystem() }}
                DriveModel.shared.handleBackground {ok in task.setTaskCompleted(success:ok)}
            }
        }
    }
    @MainActor static func schedule() {
        guard DriveModel.shared.automaticRecovery else {BGTaskScheduler.shared.cancel(taskRequestWithIdentifier:identifier);return}
        let request=BGProcessingTaskRequest(identifier:identifier)
        request.requiresNetworkConnectivity=true
        request.requiresExternalPower=false
        request.earliestBeginDate=Date(timeIntervalSinceNow:30)
        try? BGTaskScheduler.shared.submit(request)
    }
}

final class DriveNetwork: @unchecked Sendable {
    private let monitor=NWPathMonitor()
    init(root:URL){monitor.pathUpdateHandler={ path in
        let json="{\"op\":\"network\",\"available\":"+(path.status == .satisfied ? "true":"false")+"}"
        _ = RustCore.driveControl(root.path,request:json)
    };monitor.start(queue:DispatchQueue(label:"DriveNetwork"))}
    deinit{monitor.cancel()}
}
