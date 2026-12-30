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
        func releaseKeys(){owner?.stopDiagnostics();owner?.stopPath();owner?.closeCore();SSHKeyAccess.endSession()}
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
            if let self {
                if error != nil {
                    self.lifecycleLock.lock()
                    if self.recoveryLoop === next && next?.snapshot()["phase"] as? String == "failed" {self.recoveryLoop=nil}
                    self.lifecycleLock.unlock()
                } else {self.startDiagnostics(socksPort:runtime.settings.socksPort)}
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

    // MARK: - Diagnostics (readable with `idevicesyslog | grep PacketTunnel`)

    private var diagnosticsTimer: DispatchSourceTimer?
    private var hevLogOffset: UInt64 = 0
    private var rustLogCount = 0

    private func stopDiagnostics(){diagnosticsTimer?.cancel();diagnosticsTimer=nil}

    private func startDiagnostics(socksPort: Int) {
        DispatchQueue.global(qos: .utility).async { [self] in
            os_log("Self-test via SOCKS: %{public}@", log: log, socksSelfTest(port: socksPort))
        }
        let timer = DispatchSource.makeTimerSource(queue: .global(qos: .utility))
        timer.schedule(deadline: .now() + 2, repeating: 5)
        timer.setEventHandler { [weak self] in self?.logDiagnostics() }
        diagnosticsTimer = timer
        timer.resume()
    }

    private func logDiagnostics() {
        var txPackets = 0, txBytes = 0, rxPackets = 0, rxBytes = 0
        hev_socks5_tunnel_stats(&txPackets, &txBytes, &rxPackets, &rxBytes)
        let status = RustCore.statusValue()
        os_log("TUN stats: tx %d pkts/%d B, rx %d pkts/%d B; SSH rx %{public}@ tx %{public}@ running %{public}@ error %{public}@; memory %.1f MB",
               log: log, txPackets, txBytes, rxPackets, rxBytes,
               "\(status["rx"] ?? 0)", "\(status["tx"] ?? 0)", "\(status["running"] ?? false)", "\(status["error"] ?? "")",
               Self.footprintMB())
        // New Rust log lines other than periodic heartbeat/TCP samples.
        let lines = status["logs"] as? [String] ?? []
        if lines.count < rustLogCount { rustLogCount = 0 }
        for line in lines.dropFirst(rustLogCount) where !line.contains("SSH heartbeat") && !line.contains("SSH TCP") {
            os_log("Rust: %{public}@", log: log, String(line.prefix(400)))
        }
        rustLogCount = lines.count
        // New hev log output.
        let hevLogSize = (try? FileManager.default.attributesOfItem(atPath: Shared.hevLogURL.path)[.size] as? NSNumber)?.intValue ?? -1
        os_log("hev log %{public}@ size %d", log: log, Shared.hevLogURL.path, hevLogSize)
        if let handle = try? FileHandle(forReadingFrom: Shared.hevLogURL) {
            defer { try? handle.close() }
            try? handle.seek(toOffset: hevLogOffset)
            let data = handle.readDataToEndOfFile()
            hevLogOffset += UInt64(data.count)
            for line in String(decoding: data, as: UTF8.self).split(separator: "\n").suffix(20) {
                os_log("hev: %{public}@", log: log, String(line.prefix(400)))
            }
        }
    }

    /// Physical memory footprint (what iOS compares against the extension memory limit).
    private static func footprintMB() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let result = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        return result == KERN_SUCCESS ? Double(info.phys_footprint) / 1_048_576 : -1
    }

    /// HTTP HEAD to 1.1.1.1:80 through our SOCKS5 server on [::1], bypassing utun/hev.
    private func socksSelfTest(port: Int) -> String {
        let fd = socket(AF_INET6, SOCK_STREAM, 0)
        guard fd >= 0 else { return "socket() failed \(errno)" }
        defer { close(fd) }
        var timeout = timeval(tv_sec: 10, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        var addr = sockaddr_in6()
        addr.sin6_len = UInt8(MemoryLayout<sockaddr_in6>.size)
        addr.sin6_family = sa_family_t(AF_INET6)
        addr.sin6_port = in_port_t(UInt16(port).bigEndian)
        addr.sin6_addr = in6addr_loopback
        let connected = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in6>.size))
            }
        }
        guard connected == 0 else { return "connect to SOCKS failed errno \(errno)" }
        func send(_ bytes: [UInt8]) -> Bool { bytes.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) } == bytes.count }
        func recv(_ count: Int) -> [UInt8] {
            var buffer = [UInt8](repeating: 0, count: count)
            let n = buffer.withUnsafeMutableBytes { read(fd, $0.baseAddress, count) }
            return n > 0 ? Array(buffer.prefix(n)) : []
        }
        guard send([5, 1, 0]), recv(2) == [5, 0] else { return "SOCKS greeting failed" }
        guard send([5, 1, 0, 1, 1, 1, 1, 1, 0, 80]) else { return "SOCKS connect send failed" }
        let reply = recv(10)
        guard reply.count >= 2, reply[1] == 0 else { return "SOCKS CONNECT rejected: \(reply)" }
        guard send(Array("HEAD / HTTP/1.1\r\nHost: 1.1.1.1\r\nConnection: close\r\n\r\n".utf8)) else {
            return "HTTP send failed"
        }
        let response = recv(256)
        guard !response.isEmpty else { return "no HTTP response (errno \(errno))" }
        return "OK: " + (String(decoding: response, as: UTF8.self).split(separator: "\r\n").first.map(String.init) ?? "")
    }

    private func fail(_ message: String) -> NSError {
        NSError(domain: "SecretTunnel", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
    }
}
