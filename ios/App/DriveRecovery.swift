import Foundation
import BackgroundTasks
import Network

/// Rust owns persistence and recovery; this adapter sets iOS sandbox protection.
struct DriveRecoveryStore {
    let root:URL
    private func call(_ command:DriveControl)throws->DriveOutput {
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700,.protectionKey:FileProtectionType.completeUntilFirstUserAuthentication])
        var excluded=root;var values=URLResourceValues();values.isExcludedFromBackup=true;try excluded.setResourceValues(values)
        return try DriveApi.control(root.path,command:command)
    }
    func readChecked()throws->DriveRecoveryIntent? {
        guard case let .recovery(value)=try call(.read) else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")};return value
    }
    func read()->DriveRecoveryIntent? {try? readChecked()}
    @discardableResult func begin(server:String,request:DriveCommand)throws->UInt64 {
        guard case let .recovery(value)=try call(.begin(server:server,request:request)),let value else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")}
        return value.generation
    }
    func running(server:String,downloads:Bool=false)throws {_ = try call(.running(server:server,downloads:downloads))}
    func pause()throws {_ = try call(.pause)}
    func suspend()throws {_ = try call(.suspend)}
    func clear()throws {_ = try call(.clear)}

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
        _ = try? DriveApi.control(root.path,command:.network(available:path.status == .satisfied))
    };monitor.start(queue:DispatchQueue(label:"DriveNetwork"))}
    deinit{monitor.cancel()}
}
