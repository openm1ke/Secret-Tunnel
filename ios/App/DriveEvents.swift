import Foundation

// A notification is a complete snapshot, so coalesced revisions need no replay.
enum DriveQueueState:String,Decodable {case idle,queued,running,retrying,waitingNetwork="waiting_network",paused,suspended,completed,failed}
struct DriveSnapshot:Decodable {
    let version:Int;let revision:UInt64;let state:DriveQueueState;let server:String?;let generation:UInt64
    let pending:Bool;let automatic:Bool;let error:DriveErrorCode?;let progress:DriveProgress
}
private final class DriveEventSink: @unchecked Sendable {
    private let lock=NSLock()
    private var closed=false
    private var pending:DriveSnapshot?
    private var scheduled=false
    private var revision:UInt64?
    let receive:(DriveSnapshot)->Void
    init(_ receive:@escaping(DriveSnapshot)->Void){self.receive=receive}
    func offer(_ value:DriveSnapshot){
        lock.lock();guard !closed else{lock.unlock();return};pending=value
        let enqueue = !scheduled;scheduled=true;lock.unlock()
        if enqueue {DispatchQueue.main.async{self.deliver()}}
    }
    private func deliver(){
        lock.lock();let value=closed ? nil:pending;pending=nil;scheduled=false;lock.unlock()
        if let value,revision.map({value.revision>$0}) ?? true {revision=value.revision;receive(value)}
    }
    func close(){lock.lock();closed=true;pending=nil;lock.unlock()}
}
final class DriveEvents {
    private let lifecycle=NSLock()
    private var handle:UInt64=0
    private let context:UnsafeMutableRawPointer
    init(root:String,receive:@escaping(DriveSnapshot)->Void)throws {
        context=Unmanaged.passRetained(DriveEventSink(receive)).toOpaque()
        handle=root.withCString {st_ios_drive_observe($0,{raw,context in
            guard let raw,let context else{return}
            let data=Data(String(cString:raw).utf8)
            guard let value=try? DriveApi.decoder.decode(DriveSnapshot.self,from:data),value.version==1 else{return}
            Unmanaged<DriveEventSink>.fromOpaque(context).takeUnretainedValue().offer(value)
        },context)}
        if handle==0 {Unmanaged<DriveEventSink>.fromOpaque(context).release();throw DriveFailure(.internalFailure,"Не удалось обработать ответ Drive.")}
    }
    func close(){lifecycle.lock();defer{lifecycle.unlock()};guard handle != 0 else{return}
        Unmanaged<DriveEventSink>.fromOpaque(context).takeUnretainedValue().close()
        st_ios_drive_unobserve(handle);handle=0
        Unmanaged<DriveEventSink>.fromOpaque(context).release()
    }
    deinit{close()}
}
