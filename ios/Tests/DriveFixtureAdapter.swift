import Foundation
@testable import SecretTunnel

/// Fixtures retain their readable dictionary builders; execution uses the typed API.
func typedDrive(_ config:String,request:String,root:String)->String {
    do {
        let command=try DriveApi.decoder.decode(DriveCommand.self,from:Data(request.utf8))
        let value=try DriveApi.execute(config,root:root,command:command).legacy()
        return String(decoding:try JSONSerialization.data(withJSONObject:value),as:UTF8.self)
    } catch {return String(decoding:(try? JSONSerialization.data(withJSONObject:["error":error.localizedDescription])) ?? Data(),as:UTF8.self)}
}
func typedDriveProgress(cancel:Bool=false)->String {
    // Progress is process-scoped and does not access this placeholder root.
    let action="{\"version\":1,\"action\":{\"op\":\"progress\",\"cancel\":"+(cancel ? "true":"false")+"}}"
    let raw=RustCore.driveApi("{}",root:FileManager.default.temporaryDirectory.path,request:action)
    return String(decoding:(try? JSONSerialization.data(withJSONObject:(jsonObject(raw)["value"] as? [String:Any])?["data"] ?? [:])) ?? Data(),as:UTF8.self)
}
