import Foundation

/// Domain types shared with Rust; the JNI/C transport is deliberately versioned JSON.
struct DriveSpec:Codable {
    let bytes:UInt64
    let sha256:[UInt8]
    init(from decoder:Decoder)throws {
        let c=try decoder.container(keyedBy:CodingKeys.self)
        bytes=try c.decode(UInt64.self,forKey:.bytes);sha256=try c.decode([UInt8].self,forKey:.sha256)
        guard sha256.count==32 else{throw DriveFailure(.invalidRequest,"Не удалось прочитать параметры файловой операции.")}
    }
    init(_ raw:[String:Any])throws {self=try DriveApi.decoder.decode(Self.self,from:JSONSerialization.data(withJSONObject:raw))}
}
struct DriveDownload:Codable {let id:String;let expected:DriveSpec;let name:String}
indirect enum DriveCommand:Codable,CustomStringConvertible,CustomDebugStringConvertible {
    case enqueue(sources:[String],folder:String?)
    case enqueueDownloads(files:[DriveDownload])
    case runQueue,runDownloads,discardDownloads,localQueue,discardQueue,page,setup,bind,resume,discard
    case edit(revision:DriveSpec,change:DriveChange)
    case upload(source:String,name:String,folder:String?,version:String?,revision:DriveSpec)
    case save(id:String,expected:DriveSpec,destination:String)
    case purge(id:String,revision:DriveSpec)
    case export(destination:String,passphrase:String)
    case `import`(source:String,passphrase:String)
    enum Operation:String,Codable {
        case enqueue,enqueueDownloads="enqueue_downloads",runQueue="run_queue",runDownloads="run_downloads",discardDownloads="discard_downloads"
        case localQueue="local_queue",discardQueue="discard_queue",page,setup,bind,resume,discard,edit,upload,save,purge,export,`import`
        var transfer:Bool {[.enqueue,.enqueueDownloads,.runQueue,.runDownloads].contains(self)}
        var download:Bool {[.enqueueDownloads,.runDownloads,.discardDownloads].contains(self)}
    }
    var operation:Operation {switch self {
        case .enqueue:return .enqueue;case .enqueueDownloads:return .enqueueDownloads;case .runQueue:return .runQueue
        case .runDownloads:return .runDownloads;case .discardDownloads:return .discardDownloads;case .localQueue:return .localQueue
        case .discardQueue:return .discardQueue;case .page:return .page;case .setup:return .setup;case .bind:return .bind
        case .resume:return .resume;case .discard:return .discard;case .edit:return .edit;case .upload:return .upload
        case .save:return .save;case .purge:return .purge;case .export:return .export;case .import:return .import
    }}
    var description:String {"DriveCommand(\(operation.rawValue))"}
    var debugDescription:String {description}
    enum Keys:String,CodingKey {case op,sources,folder,files,edit,source,name,version,revision,id,expected,destination,passphrase}
    private struct EditPayload:Codable {let revision:DriveSpec;let change:DriveChange}
    init(from decoder:Decoder)throws {
        let c=try decoder.container(keyedBy:Keys.self)
        switch try c.decode(Operation.self,forKey:.op) {
        case .enqueue:self = .enqueue(sources:try c.decode([String].self,forKey:.sources),folder:try c.decodeIfPresent(String.self,forKey:.folder))
        case .enqueueDownloads:self = .enqueueDownloads(files:try c.decode([DriveDownload].self,forKey:.files))
        case .runQueue:self = .runQueue;case .runDownloads:self = .runDownloads;case .discardDownloads:self = .discardDownloads
        case .localQueue:self = .localQueue;case .discardQueue:self = .discardQueue;case .page:self = .page;case .setup:self = .setup
        case .bind:self = .bind;case .resume:self = .resume;case .discard:self = .discard
        case .edit:let edit=try c.decode(EditPayload.self,forKey:.edit);self = .edit(revision:edit.revision,change:edit.change)
        case .upload:self = .upload(source:try c.decode(String.self,forKey:.source),name:try c.decode(String.self,forKey:.name),folder:try c.decodeIfPresent(String.self,forKey:.folder),version:try c.decodeIfPresent(String.self,forKey:.version),revision:try c.decode(DriveSpec.self,forKey:.revision))
        case .save:self = .save(id:try c.decode(String.self,forKey:.id),expected:try c.decode(DriveSpec.self,forKey:.expected),destination:try c.decode(String.self,forKey:.destination))
        case .purge:self = .purge(id:try c.decode(String.self,forKey:.id),revision:try c.decode(DriveSpec.self,forKey:.revision))
        case .export:self = .export(destination:try c.decode(String.self,forKey:.destination),passphrase:try c.decode(String.self,forKey:.passphrase))
        case .import:self = .import(source:try c.decode(String.self,forKey:.source),passphrase:try c.decode(String.self,forKey:.passphrase))
        }
    }
    func encode(to encoder:Encoder)throws {
        var c=encoder.container(keyedBy:Keys.self);try c.encode(operation,forKey:.op)
        switch self {
        case let .enqueue(sources,folder):try c.encode(sources,forKey:.sources);try c.encode(folder,forKey:.folder)
        case let .enqueueDownloads(files):try c.encode(files,forKey:.files)
        case let .edit(revision,change):try c.encode(EditPayload(revision:revision,change:change),forKey:.edit)
        case let .upload(source,name,folder,version,revision):try c.encode(source,forKey:.source);try c.encode(name,forKey:.name);try c.encode(folder,forKey:.folder);try c.encode(version,forKey:.version);try c.encode(revision,forKey:.revision)
        case let .save(id,expected,destination):try c.encode(id,forKey:.id);try c.encode(expected,forKey:.expected);try c.encode(destination,forKey:.destination)
        case let .purge(id,revision):try c.encode(id,forKey:.id);try c.encode(revision,forKey:.revision)
        case let .export(destination,passphrase):try c.encode(destination,forKey:.destination);try c.encode(passphrase,forKey:.passphrase)
        case let .import(source,passphrase):try c.encode(source,forKey:.source);try c.encode(passphrase,forKey:.passphrase)
        default:break
        }
    }
    static func decode(_ raw:[String:Any])throws->Self {try DriveApi.decoder.decode(Self.self,from:JSONSerialization.data(withJSONObject:raw))}
}
enum DriveChange:Codable {
    case create(parent:String?,name:String),renameFolder(id:String,name:String),moveFolder(id:String,parent:String?),removeFolder(id:String)
    case renameFile(id:String,name:String),moveFiles(ids:[String],parent:String?),trash(ids:[String]),restore(ids:[String])
    case restoreVersion(id:String,version:String),trashVersion(id:String,version:String)
    enum Keys:String,CodingKey {case op,parent,name,id,ids,version}
    init(from decoder:Decoder)throws {
        let c=try decoder.container(keyedBy:Keys.self)
        switch try c.decode(String.self,forKey:.op) {
        case "create":self = .create(parent:try c.decodeIfPresent(String.self,forKey:.parent),name:try c.decode(String.self,forKey:.name))
        case "rename_folder":self = .renameFolder(id:try c.decode(String.self,forKey:.id),name:try c.decode(String.self,forKey:.name))
        case "move_folder":self = .moveFolder(id:try c.decode(String.self,forKey:.id),parent:try c.decodeIfPresent(String.self,forKey:.parent))
        case "remove_folder":self = .removeFolder(id:try c.decode(String.self,forKey:.id))
        case "rename_file":self = .renameFile(id:try c.decode(String.self,forKey:.id),name:try c.decode(String.self,forKey:.name))
        case "move_files":self = .moveFiles(ids:try c.decode([String].self,forKey:.ids),parent:try c.decodeIfPresent(String.self,forKey:.parent))
        case "trash":self = .trash(ids:try c.decode([String].self,forKey:.ids))
        case "restore":self = .restore(ids:try c.decode([String].self,forKey:.ids))
        case "restore_version":self = .restoreVersion(id:try c.decode(String.self,forKey:.id),version:try c.decode(String.self,forKey:.version))
        case "trash_version":self = .trashVersion(id:try c.decode(String.self,forKey:.id),version:try c.decode(String.self,forKey:.version))
        default:throw DriveFailure(.invalidRequest,"Не удалось прочитать параметры файловой операции.")
        }
    }
    func encode(to encoder:Encoder)throws {
        var c=encoder.container(keyedBy:Keys.self)
        switch self {
        case let .create(parent,name):try c.encode("create",forKey:.op);try c.encode(parent,forKey:.parent);try c.encode(name,forKey:.name)
        case let .renameFolder(id,name):try c.encode("rename_folder",forKey:.op);try c.encode(id,forKey:.id);try c.encode(name,forKey:.name)
        case let .moveFolder(id,parent):try c.encode("move_folder",forKey:.op);try c.encode(id,forKey:.id);try c.encode(parent,forKey:.parent)
        case let .removeFolder(id):try c.encode("remove_folder",forKey:.op);try c.encode(id,forKey:.id)
        case let .renameFile(id,name):try c.encode("rename_file",forKey:.op);try c.encode(id,forKey:.id);try c.encode(name,forKey:.name)
        case let .moveFiles(ids,parent):try c.encode("move_files",forKey:.op);try c.encode(ids,forKey:.ids);try c.encode(parent,forKey:.parent)
        case let .trash(ids):try c.encode("trash",forKey:.op);try c.encode(ids,forKey:.ids)
        case let .restore(ids):try c.encode("restore",forKey:.op);try c.encode(ids,forKey:.ids)
        case let .restoreVersion(id,version):try c.encode("restore_version",forKey:.op);try c.encode(id,forKey:.id);try c.encode(version,forKey:.version)
        case let .trashVersion(id,version):try c.encode("trash_version",forKey:.op);try c.encode(id,forKey:.id);try c.encode(version,forKey:.version)
        }
    }
}
struct DriveRecoveryIntent:Decodable {let version:Int;let server:String;let enabled:Bool;let request:DriveCommand;let generation:UInt64;let selectionSha256:String?}
enum DrivePhase:String,Decodable {case running,retrying,waitingNetwork="waiting_network"}
struct DriveRecoveryStatus:Decodable {let phase:DrivePhase;let attempt:Int}
struct DriveQueueProgress:Decodable {let completed:Int;let count:Int;let name:String;let completedBytes:UInt64;let totalBytes:UInt64;let direction:String?}
struct DriveProgress:Decodable {let busy:Bool;let done:UInt64;let total:UInt64;let queue:DriveQueueProgress?;let recovery:DriveRecoveryStatus?}
enum DriveErrorCode:String,Decodable,CaseIterable {case invalidRequest="invalid_request",unsupportedVersion="unsupported_version",invalidEndpoint="invalid_endpoint",busy,cancelled,queueConflict="queue_conflict",recoveryState="recovery_state",operationFailed="operation_failed",internalFailure="internal",networkUnavailable="network_unavailable",timeout,sshUnavailable="ssh_unavailable",sshAuthentication="ssh_authentication",hostKeyRejected="host_key_rejected",keyUnavailable="key_unavailable",keyMismatch="key_mismatch",agentIncompatible="agent_incompatible",setupRequired="setup_required",notFound="not_found",conflict,quotaExceeded="quota_exceeded",incomplete,integrity,storage,permissionDenied="permission_denied"}
struct DriveFailure:Error,LocalizedError,Decodable {
    let code:DriveErrorCode;let message:String
    init(_ code:DriveErrorCode,_ message:String){self.code=code;self.message=message}
    var errorDescription:String?{message}
}
struct DriveFile:Decodable {let id:String;let name:String?;let expected:DriveSpec?}
struct DrivePage:Decodable {
    let files:[DriveFile];let revision:DriveSpec?;let needsKey:Bool;let canUpload:Bool
    private let projection:DriveJSON
    private enum Keys:String,CodingKey {case files,revision,needsKey,canUpload}
    init(from decoder:Decoder)throws {
        let c=try decoder.container(keyedBy:Keys.self);files=try c.decode([DriveFile].self,forKey:.files)
        revision=try c.decodeIfPresent(DriveSpec.self,forKey:.revision);needsKey=try c.decode(Bool.self,forKey:.needsKey);canUpload=try c.decode(Bool.self,forKey:.canUpload)
        projection=try DriveJSON(from:decoder)
    }
    /// Existing catalog renderer projection, separate from typed commands and queue control.
    var legacy:[String:Any]{projection.any as? [String:Any] ?? [:]}
}
private enum DriveJSON:Decodable {
    case object([String:DriveJSON]),array([DriveJSON]),string(String),number(NSNumber),null
    init(from decoder:Decoder)throws {
        let c=try decoder.singleValueContainer()
        if c.decodeNil(){self = .null}
        else if let b=try? c.decode(Bool.self){self = .number(NSNumber(value:b))}
        else if let n=try? c.decode(UInt64.self){self = .number(NSNumber(value:n))}
        else if let n=try? c.decode(Int64.self){self = .number(NSNumber(value:n))}
        else if let v=try? c.decode(String.self){self = .string(v)}
        else if let a=try? c.decode([DriveJSON].self){self = .array(a)}
        else{self = .object(try c.decode([String:DriveJSON].self))}
    }
    var any:Any {switch self{case let .object(v):return v.mapValues(\.any);case let .array(v):return v.map(\.any);case let .string(v):return v;case let .number(v):return v;case .null:return NSNull()}}
}
struct DriveUploadQueue:Codable {let entries:[Item];let completed:Int;let count:Int;let totalBytes:UInt64;let completedBytes:UInt64
    struct Item:Codable {let name:String;let directory:Bool;let bytes:UInt64;let state:String}
}
struct DriveDownloadQueue:Codable {let entries:[Item];let completed:Int;let count:Int
    struct Item:Codable {let id:String;let name:String;let bytes:UInt64;let done:Bool;let destination:String?}
}
struct DriveKeyResult:Codable {let keyInfo:Info;struct Info:Codable {let fingerprint:String;let serverOnly:Bool;let ssh:Bool}}
struct DriveSetup:Codable {let drive:Bool;let download:Bool;let worker:Bool;let detail:String}
struct DriveLocalQueue:Codable {let queued:Bool;let pending:Bool}
enum DriveOutput:Decodable {
    case page(DrivePage),uploadQueue(DriveUploadQueue),downloadQueue(DriveDownloadQueue),key(DriveKeyResult),setup(DriveSetup),localQueue(DriveLocalQueue)
    case success,recovery(DriveRecoveryIntent?),progress(DriveProgress)
    private enum Keys:String,CodingKey {case kind,data}
    init(from decoder:Decoder)throws {
        let c=try decoder.container(keyedBy:Keys.self)
        switch try c.decode(String.self,forKey:.kind) {
        case "page":self = .page(try c.decode(DrivePage.self,forKey:.data));case "upload_queue":self = .uploadQueue(try c.decode(DriveUploadQueue.self,forKey:.data))
        case "download_queue":self = .downloadQueue(try c.decode(DriveDownloadQueue.self,forKey:.data));case "key":self = .key(try c.decode(DriveKeyResult.self,forKey:.data))
        case "setup":self = .setup(try c.decode(DriveSetup.self,forKey:.data));case "local_queue":self = .localQueue(try c.decode(DriveLocalQueue.self,forKey:.data))
        case "success":self = .success;case "recovery":self = .recovery(try c.decodeIfPresent(DriveRecoveryIntent.self,forKey:.data))
        case "progress":self = .progress(try c.decode(DriveProgress.self,forKey:.data))
        default:throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")
        }
    }
    func legacy()throws->[String:Any] {
        func object<T:Encodable>(_ value:T)throws->[String:Any]{try JSONSerialization.jsonObject(with:DriveApi.encoder.encode(value)) as? [String:Any] ?? [:]}
        switch self {
        case let .page(v):return v.legacy;case let .uploadQueue(v):return try object(v);case let .downloadQueue(v):return try object(v)
        case let .key(v):return try object(v);case let .setup(v):return try object(v);case let .localQueue(v):return try object(v)
        case .success:return ["ok":true];default:throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")
        }
    }
}
enum DriveControl:Encodable {
    case read,begin(server:String,request:DriveCommand),running(server:String,downloads:Bool),pause,suspend,clear,network(available:Bool)
    enum Keys:String,CodingKey {case op,server,request,downloads,available}
    func encode(to encoder:Encoder)throws {
        var c=encoder.container(keyedBy:Keys.self)
        switch self {
        case .read:try c.encode("read",forKey:.op);case .pause:try c.encode("pause",forKey:.op);case .suspend:try c.encode("suspend",forKey:.op);case .clear:try c.encode("clear",forKey:.op)
        case let .begin(server,request):guard request.operation.transfer else{throw DriveFailure(.invalidRequest,"Не удалось прочитать параметры файловой операции.")};try c.encode("begin",forKey:.op);try c.encode(server,forKey:.server);try c.encode(request,forKey:.request)
        case let .running(server,downloads):try c.encode("running",forKey:.op);try c.encode(server,forKey:.server);try c.encode(downloads,forKey:.downloads)
        case let .network(available):try c.encode("network",forKey:.op);try c.encode(available,forKey:.available)
        }
    }
}
enum DriveApi {
    static var decoder:JSONDecoder {let d=JSONDecoder();d.keyDecodingStrategy = .convertFromSnakeCase;return d}
    static var encoder:JSONEncoder {let e=JSONEncoder();e.keyEncodingStrategy = .convertToSnakeCase;return e}
    private enum Action:Encodable {
        case execute(DriveCommand),control(DriveControl),transfer(UInt64),progress(Bool)
        enum Keys:String,CodingKey {case op,command,generation,cancel}
        func encode(to encoder:Encoder)throws {
            var c=encoder.container(keyedBy:Keys.self)
            switch self {
            case let .execute(v):try c.encode("execute",forKey:.op);try c.encode(v,forKey:.command)
            case let .control(v):try c.encode("control",forKey:.op);try c.encode(v,forKey:.command)
            case let .transfer(v):guard v<=UInt64(Int64.max) else{throw DriveFailure(.invalidRequest,"Не удалось прочитать параметры файловой операции.")};try c.encode("transfer",forKey:.op);try c.encode(v,forKey:.generation)
            case let .progress(v):try c.encode("progress",forKey:.op);try c.encode(v,forKey:.cancel)
            }
        }
    }
    private struct Call:Encodable {let version=1;let action:Action}
    private struct Response:Decodable {
        let output:DriveOutput
        enum Keys:String,CodingKey {case version,status,value}
        init(from decoder:Decoder)throws {
            let c=try decoder.container(keyedBy:Keys.self)
            guard try c.decode(Int.self,forKey:.version)==1 else{throw DriveFailure(.unsupportedVersion,"Версия API Drive не поддерживается. Обновите приложение.")}
            let status=try c.decode(String.self,forKey:.status)
            if status=="error"{throw try c.decode(DriveFailure.self,forKey:.value)}
            guard status=="ok" else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")}
            output=try c.decode(DriveOutput.self,forKey:.value)
        }
    }
    static func decode(_ raw:String)throws->DriveOutput {
        do{return try decoder.decode(Response.self,from:Data(raw.utf8)).output}
        catch let e as DriveFailure {throw e}
        catch {throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")}
    }
    private static func call(_ config:String,root:String,action:Action)throws->DriveOutput {
        let json=String(decoding:try encoder.encode(Call(action:action)),as:UTF8.self)
        return try decode(RustCore.driveApi(config,root:root,request:json))
    }
    static func execute(_ config:String,root:String,command:DriveCommand)throws->DriveOutput {try call(config,root:root,action:.execute(command))}
    static func control(_ root:String,command:DriveControl)throws->DriveOutput {try call("{}",root:root,action:.control(command))}
    static func transfer(_ config:String,root:String,generation:UInt64)throws->DriveOutput {try call(config,root:root,action:.transfer(generation))}
    static func progress(_ root:String,cancel:Bool=false)throws->DriveProgress {
        guard case let .progress(v)=try call("{}",root:root,action:.progress(cancel)) else{throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")};return v
    }
}
