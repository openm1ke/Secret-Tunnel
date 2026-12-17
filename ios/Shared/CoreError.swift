import Foundation

typealias DriveErrorCode = CoreErrorCode
struct DriveFailure:Error,LocalizedError,Decodable {
    let code:DriveErrorCode;let message:String
    init(_ code:DriveErrorCode,_ message:String){self.code=code;self.message=message}
    var errorDescription:String?{message}
}
