import Foundation

private final class CoreEventSink: @unchecked Sendable {
    private let lock=NSLock()
    private var closed=false
    private var pending:CoreSnapshot?
    private var scheduled=false
    private var revision:UInt64?
    let receive:(CoreSnapshot)->Void
    init(_ receive:@escaping(CoreSnapshot)->Void){self.receive=receive}
    func offer(_ value:CoreSnapshot){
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
final class CoreSessionEvents {
    private let lifecycle=NSLock()
    private var handle:UInt64=0
    private let context:UnsafeMutableRawPointer
    init(receive:@escaping(CoreSnapshot)->Void)throws {
        context=Unmanaged.passRetained(CoreEventSink(receive)).toOpaque()
        handle=st_ios_session_observe({raw,context in
            guard let raw,let context else{return}
            let data=Data(String(cString:raw).utf8)
            guard let value=try? TunnelApi.decoder.decode(CoreSnapshot.self,from:data),value.version==1 else{return}
            Unmanaged<CoreEventSink>.fromOpaque(context).takeUnretainedValue().offer(value)
        },context)
        if handle==0 {Unmanaged<CoreEventSink>.fromOpaque(context).release();throw DriveFailure(.internalFailure,"Не удалось обработать ответ ядра.")}
    }
    func close(){lifecycle.lock();defer{lifecycle.unlock()};guard handle != 0 else{return}
        Unmanaged<CoreEventSink>.fromOpaque(context).takeUnretainedValue().close()
        st_ios_session_unobserve(handle);handle=0
        Unmanaged<CoreEventSink>.fromOpaque(context).release()
    }
    deinit{close()}
}
