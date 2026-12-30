import NetworkExtension
import Network
import Darwin
import os.log

/// Device-wide tunnel: utun → hev-socks5-tunnel → Rust SOCKS5 (127.0.0.1) → SSH → server agent.
/// Sockets opened by this extension (the SSH connection) bypass its own tunnel.
final class PacketTunnelProvider: NEPacketTunnelProvider {
    private let log = OSLog(subsystem: "dev.secrettunnel.ios", category: "tunnel")
    private var hevThread: Thread?
    private let engineLock=NSLock()
    private let lifecycleLock=NSLock()
    private var recoveryLoop:ProviderRecoveryLoop?
    private var pathMonitor:NWPathMonitor?
    private let pathQueue=DispatchQueue(label:"dev.secrettunnel.provider-path")
    private func loop()->ProviderRecoveryLoop? {lifecycleLock.lock();defer{lifecycleLock.unlock()};return recoveryLoop}
    private static func monotonicMs()->UInt64 {
        var scale=mach_timebase_info_data_t();mach_timebase_info(&scale)
        // Unlike wall time and mach_absolute_time, this advances during sleep.
        return UInt64(Double(mach_continuous_time())*Double(scale.numer)/Double(scale.denom)/1_000_000)
    }
    private final class Runtime:ProviderTunnelRuntime {
        weak var owner:PacketTunnelProvider?
        weak var loop:ProviderRecoveryLoop?
        let settings:TunnelSettings
        private var options:[String:NSObject]?
        private var config=""
        init(owner:PacketTunnelProvider,settings:TunnelSettings,options:[String:NSObject]?){self.owner=owner;self.settings=settings;self.options=options}
        func prepare()throws {
            defer{options=nil}
            config=try settings.rustConfig(keyPath:Shared.keyURL.path,newSession:true)
            try SSHKeyAccess.unlockProvider(config:config,options:options)
            if let loop {owner?.observeCore(loop:loop);owner?.monitorPath(loop:loop)}
        }
        func startSsh(initial:Bool)throws {
            var value=jsonObject(config);value["new_session"]=initial
            guard let data=try? JSONSerialization.data(withJSONObject:value) else{throw DriveFailure(.invalidRequest,"Некорректные параметры подключения.")}
            try TunnelApi.start(String(decoding:data,as:UTF8.self))
        }
        func configureNetwork(_ completion:@escaping(Error?)->Void){
            guard let owner else{completion(DriveFailure(.cancelled,"Запуск отменён"));return}
            let jumps=jsonObject(config)["ssh_jumps"] as? [[String:Any]] ?? []
            let entry=TunnelNetworkPolicy.entryHost(target:settings.host,jumps:jumps)
            owner.setTunnelNetworkSettings(TunnelNetworkPolicy.networkSettings(server:entry),completionHandler:completion)
        }
        func startEngine()throws {
            guard let owner else{throw DriveFailure(.cancelled,"Запуск отменён")}
            let fd=st_find_utun_fd()
            guard fd>=0 else{throw DriveFailure(.operationFailed,"Не найден дескриптор utun")}
            try owner.startHev(fd:fd,socksPort:settings.socksPort)
        }
        func engineRunning()->Bool {owner?.engineRunning() ?? false}
        func status()throws->CoreStatus {try TunnelApi.status(monitor:true)}
        func stopSsh(){RustCore.stop()}
        func stopEngine()->Bool {owner?.stopHev() ?? true}
        func releaseKeys(){owner?.stopPath();owner?.closeCore();SSHKeyAccess.endSession()}
    }
    private func monitorPath(loop:ProviderRecoveryLoop){
        let monitor=NWPathMonitor()
        monitor.pathUpdateHandler={ [weak loop] path in
            let used=path.availableInterfaces.filter{path.usesInterfaceType($0.type)}
                .map{"\($0.type):\($0.index):\($0.name)"}.sorted().joined(separator:"|")
            loop?.networkChanged(online:path.status == .satisfied,identity:used)
        }
        pathMonitor=monitor;monitor.start(queue:pathQueue)
    }
    private func stopPath(){pathMonitor?.cancel();pathMonitor=nil}
    private var coreEvents:CoreSessionEvents?
    private let coreEventsLock=NSLock()
    private func observeCore(loop:ProviderRecoveryLoop){
        var lastPhase:CorePhase?;var lastGeneration:UInt64?
        let next=try? CoreSessionEvents { [weak self,weak loop] value in
            guard let self else{return}
            guard lastPhase != value.phase || lastGeneration != value.generation else{return}
            lastPhase=value.phase;lastGeneration=value.generation
            os_log("Rust lifecycle %{public}@ generation %llu",log:self.log,value.phase.rawValue,value.generation)
            loop?.coreChanged()
        }
        coreEventsLock.lock();let old=coreEvents;coreEvents=next;coreEventsLock.unlock();old?.close()
    }
    private func closeCore(){coreEventsLock.lock();let old=coreEvents;coreEvents=nil;coreEventsLock.unlock();old?.close()}

    override func startTunnel(options:[String:NSObject]?,completionHandler:@escaping(Error?)->Void){
        guard Shared.hasKey else{completionHandler(fail("Импортируйте приватный SSH-ключ в приложении"));return}
        lifecycleLock.lock()
        guard recoveryLoop==nil else{lifecycleLock.unlock();completionHandler(fail("Предыдущий туннель ещё не остановлен."));return}
        let runtime=Runtime(owner:self,settings:Shared.loadSettings(),options:options)
        let next=ProviderRecoveryLoop(runtime:runtime,now:Self.monotonicMs) { [weak self] state in
            let phase=state["phase"] as? String ?? ""
            self?.reasserting=["retrying","reconnecting","waiting_network","needs_user"].contains(phase)
        }
        runtime.loop=next;recoveryLoop=next;lifecycleLock.unlock()
        next.start { [weak self,weak next] error in
            if let self, error != nil {
                self.lifecycleLock.lock()
                if self.recoveryLoop === next && next?.snapshot()["phase"] as? String == "failed" {self.recoveryLoop=nil}
                self.lifecycleLock.unlock()
            }
            completionHandler(error)
        }
    }
    override func stopTunnel(with reason:NEProviderStopReason,completionHandler:@escaping()->Void){
        os_log("Stopping tunnel, reason %d",log:log,reason.rawValue)
        guard let active=loop() else{completionHandler();return}
        active.stop { [weak self,weak active] in
            if let self {
                self.lifecycleLock.lock()
                if self.recoveryLoop === active && active?.snapshot()["phase"] as? String == "stopped" {self.recoveryLoop=nil}
                self.lifecycleLock.unlock()
            }
            completionHandler()
        }
    }
    override func sleep(completionHandler:@escaping()->Void){loop()?.sleep();completionHandler()}
    override func wake(){loop()?.wake()}

    /// The app polls status (traffic totals, errors, log tail) through provider messages.
    override func handleAppMessage(_ messageData: Data, completionHandler: ((Data?) -> Void)?) {
        var status = RustCore.statusValue()
        status["recovery"]=loop()?.snapshot()
        var tx = 0, txBytes = 0, rx = 0, rxBytes = 0
        hev_socks5_tunnel_stats(&tx, &txBytes, &rx, &rxBytes)
        status["tun_tx_bytes"] = txBytes
        status["tun_rx_bytes"] = rxBytes
        completionHandler?(try? JSONSerialization.data(withJSONObject: status))
    }

    private func engineRunning()->Bool {engineLock.lock();defer{engineLock.unlock()};return hevThread.map{!$0.isFinished} ?? false}
    private func stopHev()->Bool {
        let deadline=Self.monotonicMs()+3000
        while true {
            engineLock.lock();let thread=hevThread
            if thread == nil || thread!.isFinished {hevThread=nil;engineLock.unlock();return true}
            engineLock.unlock()
            // Quit can arrive before C has initialized its event pipe on startup.
            // Repeat until the owned thread actually exits; never overlap engines.
            hev_socks5_tunnel_quit()
            if Self.monotonicMs()>=deadline{return false}
            Thread.sleep(forTimeInterval:0.025)
        }
    }
    private func startHev(fd: Int32, socksPort: Int)throws {
        engineLock.lock();defer{engineLock.unlock()}
        guard hevThread.map({$0.isFinished}) ?? true else{throw fail("Предыдущий обработчик пакетов ещё не остановлен.")}
        try? Data().write(to: Shared.hevLogURL)
        let config = TunnelNetworkPolicy.hevConfiguration(socksPort: socksPort, logPath: Shared.hevLogURL.path)
        let thread = Thread { [log,weak self] in
            let bytes = Array(config.utf8)
            let code = bytes.withUnsafeBufferPointer {
                hev_socks5_tunnel_main_from_str($0.baseAddress, UInt32($0.count), fd)
            }
            os_log("hev-socks5-tunnel exited with %d", log: log, code)
            self?.loop()?.coreChanged()
        }
        thread.name = "hev-socks5-tunnel"
        thread.stackSize = 1 << 20
        hevThread = thread
        thread.start()
    }

    private func fail(_ message: String) -> NSError {
        NSError(domain: "SecretTunnel", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
    }
}
