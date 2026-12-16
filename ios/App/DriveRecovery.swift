import Foundation
import BackgroundTasks
import Network

/// Durable intent is separate from the encrypted native queue. No credentials here.
struct DriveRecoveryStore {
    let root:URL
    struct Job {
        let server:String
        let enabled:Bool
        let request:[String:Any]
    }
    private var file:URL {root.appendingPathComponent("queue-recovery.json")}
    func read()->Job? {
        guard let data=try? Data(contentsOf:file),let value=(try? JSONSerialization.jsonObject(with:data)) as? [String:Any],
              value["version"] as? Int == 1,let server=value["server"] as? String,let request=value["request"] as? [String:Any] else{return nil}
        return Job(server:server,enabled:value["enabled"] as? Bool ?? false,request:request)
    }
    private func write(server:String,request:[String:Any],enabled:Bool)throws {
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
        let data=try JSONSerialization.data(withJSONObject:["version":1,"server":server,"request":request,"enabled":enabled])
        try data.write(to:file,options:[.atomic,.completeFileProtectionUntilFirstUserAuthentication])
        var excluded=file;var values=URLResourceValues();values.isExcludedFromBackup=true;try excluded.setResourceValues(values)
    }
    func begin(server:String,request:[String:Any])throws {
        if FileManager.default.fileExists(atPath:file.path) && read()==nil {throw CocoaError(.fileReadCorruptFile)}
        if let old=read() {
            guard old.server==server else {throw CocoaError(.fileWriteFileExists)}
            let download=(request["op"] as? String ?? "").contains("downloads")
            guard (old.request["op"] as? String ?? "").contains("downloads")==download else {throw CocoaError(.fileWriteFileExists)}
            try write(server:server,request:request["op"] as? String == "enqueue_downloads" ? request : old.request,enabled:true)
        } else {try write(server:server,request:request,enabled:true)}
    }
    func running(server:String,downloads:Bool=false)throws {try write(server:server,request:["op":downloads ? "run_downloads":"run_queue"],enabled:read()?.enabled ?? false)}
    func pause()throws {if let job=read(){try write(server:job.server,request:job.request,enabled:false)}}
    func clear()throws {if FileManager.default.fileExists(atPath:file.path){try FileManager.default.removeItem(at:file)}}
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
    private let lock=NSLock()
    private var online=true
    var available:Bool {lock.lock();defer{lock.unlock()};return online}
    init(){monitor.pathUpdateHandler={ [weak self] path in
        guard let self else{return};self.lock.lock();self.online=path.status == .satisfied;self.lock.unlock()
    };monitor.start(queue:DispatchQueue(label:"DriveNetwork"))}
    deinit{monitor.cancel()}
}
