import Foundation

enum DriveErrorCode:String,Decodable,CaseIterable {case invalidRequest="invalid_request",unsupportedVersion="unsupported_version",invalidEndpoint="invalid_endpoint",busy,cancelled,queueConflict="queue_conflict",recoveryState="recovery_state",operationFailed="operation_failed",internalFailure="internal",networkUnavailable="network_unavailable",timeout,sshUnavailable="ssh_unavailable",sshAuthentication="ssh_authentication",hostKeyRejected="host_key_rejected",keyUnavailable="key_unavailable",keyMismatch="key_mismatch",agentIncompatible="agent_incompatible",setupRequired="setup_required",notFound="not_found",conflict,quotaExceeded="quota_exceeded",incomplete,integrity,storage,permissionDenied="permission_denied"}
struct DriveFailure:Error,LocalizedError,Decodable {
    let code:DriveErrorCode;let message:String
    init(_ code:DriveErrorCode,_ message:String){self.code=code;self.message=message}
    var errorDescription:String?{message}
}
