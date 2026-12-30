import Foundation

/// OS-specific side effects are serialized by the loop. stopSsh must also be safe
/// during a blocking startSsh: the Rust bridge uses generation cancellation.
protocol ProviderTunnelRuntime:AnyObject {
    var hasExitEvents:Bool {get}
    func prepare()throws
    func startSsh(initial:Bool)throws
    func configureNetwork(_ completion:@escaping(Error?)->Void)
    func startEngine()throws
    func engineRunning()->Bool
    func status()throws->CoreStatus
    func stopSsh()
    func stopEngine()->Bool
    func releaseKeys()
}

extension ProviderTunnelRuntime { var hasExitEvents:Bool {false} }

private final class ProviderStartResult {
    private let lock=NSLock()
    private var completion:((Error?)->Void)?
    init(_ completion:@escaping(Error?)->Void){self.completion=completion}
    func finish(_ error:Error?){lock.lock();let next=completion;completion=nil;lock.unlock();next?(error)}
}

/// One native worker and a synchronous cancellation gate. A late network-settings
/// callback can never install an engine after Stop or into a replacement session.
final class ProviderRecoveryLoop {
    private enum Lifetime {case idle,active,stopping,blocked}
    private struct Gate {
        var generation:UInt64=0
        var lifetime=Lifetime.idle
        var online=true
        var sleeping=false
        var path:String?
        var pathRevision:UInt64=0
    }
    private let lock=NSLock()
    private var gate=Gate()
    private var cached:[String:Any]=["phase":"stopped"]
    private var stopWaiters=[()->Void]()
    private let worker=DispatchQueue(label:"dev.secrettunnel.provider-recovery",qos:.userInitiated)
    private let runtime:ProviderTunnelRuntime
    private let now:()->UInt64
    private let automatic:Bool
    private let stateChanged:([String:Any])->Void
    private let policy=CoreRecovery()
    // Worker-owned below; no timer wakes a suspended CPU.
    private var ready=false
    private var initialInFlight=false
    private var pendingStart:ProviderStartResult?
    private var tickRevision:UInt64=0
    private var work:DispatchWorkItem?
    private var lastPathRevision:UInt64=0
    private var lastError=""

    init(runtime:ProviderTunnelRuntime,automatic:Bool=true,now:@escaping()->UInt64,stateChanged:@escaping([String:Any])->Void={_ in}){self.runtime=runtime;self.automatic=automatic;self.now=now;self.stateChanged=stateChanged}
    private func view()->Gate {lock.lock();defer{lock.unlock()};return gate}
    private func current(_ generation:UInt64)->Bool {let value=view();return value.generation==generation && value.lifetime == .active}
    private func report(_ phase:String){lock.lock();cached=["phase":phase,"attempts":policy.retry.failures,"needs_user":policy.retry.needsUser,"error":String(lastError.prefix(500))];let value=cached;lock.unlock();stateChanged(value)}
    func snapshot()->[String:Any]{lock.lock();defer{lock.unlock()};return cached}
    private func failure(_ text:String)->Error {DriveFailure(.operationFailed,text)}

    func start(_ completion:@escaping(Error?)->Void){
        let result=ProviderStartResult(completion)
        lock.lock()
        guard gate.lifetime == .idle else{lock.unlock();result.finish(failure("Предыдущий туннель ещё не остановлен."));return}
        gate.generation &+= 1;gate.lifetime = .active
        gate.online=true;gate.sleeping=false;gate.path=nil;gate.pathRevision=0
        let generation=gate.generation;lock.unlock()
        worker.async { [self] in
            guard current(generation) else{result.finish(failure("Запуск отменён"));return}
            pendingStart=result;ready=false;initialInFlight=false;lastError=""
            do {
                try policy.applyRetry(["op":"reset"])
                report("connecting")
                try runtime.prepare()
                guard current(generation) else{return}
                attemptInitial(generation,result:result)
            } catch {failInitial(error.localizedDescription,generation:generation,result:result)}
        }
    }
    private func attemptInitial(_ generation:UInt64,result:ProviderStartResult){
        guard current(generation),!initialInFlight,!view().sleeping else{return}
        guard view().online else{failInitial("Нет доступной сети для подключения SSH.",generation:generation,result:result);return}
        if now()<policy.retry.nextAttemptAt {scheduleInitial(generation,result:result);return}
        let revision=view().pathRevision
        initialInFlight=true
        do {try runtime.startSsh(initial:true)} catch {initialInFlight=false;retryInitial(error,generation:generation,result:result);return}
        guard current(generation) else{return}
        guard view().pathRevision==revision && view().online else{initialInFlight=false;retryInitial(DriveFailure(.networkUnavailable,"Сеть изменилась во время подключения."),generation:generation,result:result);return}
        if view().sleeping {
            initialInFlight=false
            runtime.stopSsh()
            return
        }
        runtime.configureNetwork { [weak self] error in
            guard let self else{return}
            self.worker.async { self.finishNetwork(error,generation:generation,pathRevision:revision,result:result) }
        }
    }
    private func retryInitial(_ error:Error,generation:UInt64,result:ProviderStartResult){
        guard current(generation) else{return}
        runtime.stopSsh();lastError=error.localizedDescription
        do {
            let terminal=try policy.terminal(error)
            let decision=try policy.applyRetry(["op":"failed","now":now(),"terminal":terminal],maxFailures:3)
            if decision.state.needsUser {failInitial(error.localizedDescription,generation:generation,result:result);return}
            report("connecting");scheduleInitial(generation,result:result)
        } catch {failInitial(error.localizedDescription,generation:generation,result:result)}
    }
    private func scheduleInitial(_ generation:UInt64,result:ProviderStartResult){
        guard automatic && current(generation) else{return}
        work?.cancel();tickRevision &+= 1;let revision=tickRevision
        let time=now()
        let delay=policy.retry.nextAttemptAt>time ? policy.retry.nextAttemptAt-time:0
        let next=DispatchWorkItem { [weak self] in
            guard let self,self.tickRevision==revision else{return}
            self.attemptInitial(generation,result:result)
        }
        work=next;worker.asyncAfter(deadline:.now()+Double(delay)/1000,execute:next)
    }
    private func finishNetwork(_ error:Error?,generation:UInt64,pathRevision:UInt64,result:ProviderStartResult){
        guard current(generation),initialInFlight else{result.finish(failure("Запуск отменён"));return}
        initialInFlight=false
        if let error {failInitial(error.localizedDescription,generation:generation,result:result);return}
        guard view().pathRevision==pathRevision && view().online else{failInitial("Сеть изменилась во время подключения.",generation:generation,result:result);return}
        if view().sleeping {
            runtime.stopSsh()
            return
        }
        do {
            try runtime.startEngine()
            guard current(generation) else{return}
            // Do not attribute an old transport to a path seen during HEV startup.
            let path=view()
            guard path.online && path.pathRevision==pathRevision else {
                failInitial("Сеть изменилась во время подключения.",generation:generation,result:result)
                return
            }
            ready=true;lastPathRevision=pathRevision
            try policy.applyWake(["op":"connected","now":now(),"idle":false])
            _=try policy.applyRetry(["op":"healthy","now":now()])
            lastError="";report("connected");pendingStart=nil;result.finish(nil)
            schedule(generation,after:healthyInterval)
        } catch {failInitial(error.localizedDescription,generation:generation,result:result)}
    }
    private func failInitial(_ error:String,generation:UInt64,result:ProviderStartResult){
        guard current(generation) else{return}
        runtime.stopSsh();let stopped=runtime.stopEngine();runtime.releaseKeys()
        ready=false;initialInFlight=false;pendingStart=nil;lastError=error;report(stopped ? "failed":"blocked")
        lock.lock();if gate.generation==generation {gate.lifetime=stopped ? .idle:.blocked};lock.unlock()
        result.finish(failure(error))
    }
    func stop(_ completion:@escaping()->Void){
        lock.lock();stopWaiters.append(completion)
        if gate.lifetime == .stopping {lock.unlock();return}
        gate.generation &+= 1;gate.lifetime = .stopping;cached["phase"]="stopping";lock.unlock()
        // Interrupt SSH before waiting for the serialized worker, which may be in
        // a handshake. New Start is refused until cleanup confirms engine exit.
        runtime.stopSsh()
        worker.async { [self] in
            work?.cancel();work=nil;tickRevision &+= 1
            runtime.stopSsh();let stopped=runtime.stopEngine();runtime.releaseKeys()
            ready=false;initialInFlight=false;pendingStart?.finish(failure("Запуск отменён"));pendingStart=nil
            report(stopped ? "stopped":"blocked")
            lock.lock();gate.lifetime=stopped ? .idle:.blocked;let waiters=stopWaiters;stopWaiters.removeAll();lock.unlock()
            waiters.forEach{$0()}
        }
    }
    func networkChanged(online:Bool,identity:String){
        lock.lock()
        guard gate.lifetime == .active else{lock.unlock();return}
        let changed=gate.path.map{$0 != identity} ?? false
        let interrupt=changed || gate.online != online
        if interrupt {gate.pathRevision &+= 1}
        gate.path=identity;gate.online=online
        let generation=gate.generation
        lock.unlock()
        guard interrupt else{return}
        // Network side effects stay on the owner worker. A route attempt already
        // in progress keeps its existing bounded SSH deadline; its revision check
        // rejects stale success. Unlike Stop, this cannot cancel a later session.
        worker.async { [self] in if ready && current(generation){schedule(generation,after:0)} }
    }
    func sleep(){lock.lock();gate.sleeping=true;lock.unlock()}
    func wake(){
        lock.lock();gate.sleeping=false;let generation=gate.generation;lock.unlock()
        worker.async { [self] in
            guard current(generation) else{return}
            if ready {schedule(generation,after:0)}
            else if let pendingStart, !initialInFlight {
                // A retry that expired in sleep has no outstanding timer.
                // Reuse the original deadline and the single pending completion.
                scheduleInitial(generation,result:pendingStart)
            }
        }
    }
    func coreChanged(){let generation=view().generation;worker.async { [self] in if ready && current(generation){schedule(generation,after:0)} }}
    // Tests drive deterministic time through the same worker without waiting for timers.
    func check(_ completion:@escaping()->Void){let generation=view().generation;worker.async { [self] in
        if !ready,let pendingStart,current(generation){attemptInitial(generation,result:pendingStart)}else{tick(generation)}
        completion()
    }}
    // SSH and HEV exit events trigger immediate checks. Keep a fallback for missed events.
    private var healthyInterval:UInt64 {runtime.hasExitEvents ? 5000 : 1000}
    private func schedule(_ generation:UInt64,after milliseconds:UInt64){
        guard automatic && ready && current(generation) else{return}
        work?.cancel();tickRevision &+= 1;let revision=tickRevision
        let next=DispatchWorkItem { [weak self] in guard let self,self.tickRevision==revision else{return};self.tick(generation) }
        work=next;worker.asyncAfter(deadline:.now()+Double(milliseconds)/1000,execute:next)
    }
    private func transportCurrent(_ generation:UInt64,revision:UInt64)->Bool {
        let path=view()
        guard path.generation==generation && path.lifetime == .active else{return false}
        guard path.online && path.pathRevision==revision else {
            // networkChanged already queued the next check on this worker.
            runtime.stopSsh()
            report("waiting_network")
            return false
        }
        return true
    }
    private func tick(_ generation:UInt64){
        guard ready && current(generation) else{return}
        let start=now();let path=view()
        do {
            let wake=try policy.applyWake(["op":"observe","now":start,"idle":path.sleeping,"can_resume":!path.sleeping]).resume
            defer{_ = try? policy.applyWake(["op":"completed","now":now()])}
            guard !path.sleeping else{report("suspended");return}
            guard path.online else{
                if path.pathRevision != lastPathRevision {runtime.stopSsh();lastPathRevision=path.pathRevision}
                // Only a new path or a wake event can restore connectivity.
                // networkChanged queues the next check on this same worker.
                report("waiting_network");return
            }
            if policy.retry.needsUser {report("needs_user");return}
            if path.pathRevision != lastPathRevision || wake != nil {
                if path.pathRevision != lastPathRevision {try policy.applyRetry(["op":"reset"])}
                lastPathRevision=path.pathRevision
                runtime.stopSsh()
                guard runtime.stopEngine() else {
                    lastError="Обработчик пакетов не завершился. Остановите туннель."
                    try policy.applyRetry(["op":"failed","now":now(),"terminal":true])
                    report("needs_user");return
                }
            }
            let status=try runtime.status()
            let decision=try policy.applyRetry(["op":"poll","now":start,"ssh":status.running,"engine":runtime.engineRunning()])
            switch decision.action {
            case .healthy: lastError="";report("connected")
            case .reconnectSsh:
                report("reconnecting")
                runtime.stopSsh()
                guard current(generation) else{return}
                try runtime.startSsh(initial:false)
                guard transportCurrent(generation,revision:path.pathRevision) else{return}
                if !runtime.engineRunning(){try runtime.startEngine()}
                guard transportCurrent(generation,revision:path.pathRevision) else{return}
                try policy.applyWake(["op":"connected","now":now(),"idle":false])
                try policy.applyRetry(["op":"healthy","now":now()]);report("connected")
            case .restartEngine:
                try runtime.startEngine()
                guard transportCurrent(generation,revision:path.pathRevision) else{return}
                try policy.applyRetry(["op":"healthy","now":now()]);report("connected")
            case .wait: report("retrying")
            case .needsUser: report("needs_user");return
            }
            schedule(generation,after:decision.action == .healthy ? healthyInterval : decision.delayMs)
        } catch {
            guard current(generation) else{return}
            lastError=error.localizedDescription
            do {
                let terminal=try policy.terminal(error)
                let decision=try policy.applyRetry(["op":"failed","now":now(),"terminal":terminal])
                report(decision.state.needsUser ? "needs_user":"retrying")
                if !decision.state.needsUser {schedule(generation,after:decision.delayMs)}
            } catch {lastError=error.localizedDescription;report("needs_user")}
        }
    }
}
