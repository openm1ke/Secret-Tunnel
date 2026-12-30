import XCTest
import Darwin
@testable import SecretTunnel

/// Real Rust SSH/SOCKS, with OS network settings and packet engine replaced.
/// Simulator cannot establish NetworkExtension routing or fail-closed behavior.
private final class LiveProviderRuntime:ProviderTunnelRuntime {
    private var config:[String:Any]
    private var engine=false
    private var events:CoreSessionEvents?
    weak var loop:ProviderRecoveryLoop?
    init(config:[String:Any]){self.config=config}
    func prepare()throws{events=try CoreSessionEvents { [weak loop] _ in loop?.coreChanged() }}
    func startSsh(initial:Bool)throws {
        var value=config;value["new_session"]=initial
        guard let data=try? JSONSerialization.data(withJSONObject:value) else{throw DriveFailure(.invalidRequest,"Invalid QA config")}
        try TunnelApi.start(String(decoding:data,as:UTF8.self))
    }
    func configureNetwork(_ completion:@escaping(Error?)->Void){completion(nil)}
    func startEngine()throws{engine=true}
    func engineRunning()->Bool{engine}
    func status()throws->CoreStatus{try TunnelApi.status(monitor:true)}
    func stopSsh(){RustCore.stop()}
    func stopEngine()->Bool{engine=false;return true}
    func releaseKeys(){events?.close();events=nil}
}

final class ProviderRecoveryLiveTests:XCTestCase {
    private func greeting(_ port:UInt16)->Bool {
        let fd=socket(AF_INET6,SOCK_STREAM,0);guard fd>=0 else{return false};defer{close(fd)}
        var timeout=timeval(tv_sec:0,tv_usec:300000)
        setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&timeout,socklen_t(MemoryLayout<timeval>.size))
        var address=sockaddr_in6();address.sin6_len=UInt8(MemoryLayout<sockaddr_in6>.size)
        address.sin6_family=sa_family_t(AF_INET6);address.sin6_port=port.bigEndian;address.sin6_addr=in6addr_loopback
        let result=withUnsafePointer(to:&address){$0.withMemoryRebound(to:sockaddr.self,capacity:1){connect(fd,$0,socklen_t(MemoryLayout<sockaddr_in6>.size))}}
        guard result==0 else{return false}
        let request:[UInt8]=[5,1,0]
        guard request.withUnsafeBytes({write(fd,$0.baseAddress,3)})==3 else{return false}
        var reply=[UInt8](repeating:0,count:2)
        return recv(fd,&reply,2,MSG_WAITALL)==2 && reply==[5,0]
    }
    private func drop()throws {
        let fd=socket(AF_INET,SOCK_STREAM,0);guard fd>=0 else{throw NSError(domain:"QA",code:1)};defer{close(fd)}
        var address=sockaddr_in();address.sin_len=UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family=sa_family_t(AF_INET);address.sin_port=UInt16(32023).bigEndian;address.sin_addr.s_addr=inet_addr("127.0.0.1")
        let result=withUnsafePointer(to:&address){$0.withMemoryRebound(to:sockaddr.self,capacity:1){connect(fd,$0,socklen_t(MemoryLayout<sockaddr_in>.size))}}
        guard result==0 else{throw NSError(domain:"QA",code:2)}
        guard "drop\n".withCString({write(fd,$0,5)})==5 else{throw NSError(domain:"QA",code:3)}
        var reply=[UInt8](repeating:0,count:3);_ = read(fd,&reply,3)
    }
    func testRealSshDropAutomaticallyRestoresSocksWithoutManualTick()async throws {
        guard let source=Bundle(for:Self.self).url(forResource:"DriveFixture.local",withExtension:"json") else{throw XCTSkip("Disposable local SSH fixture required")}
        var config=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:source)) as? [String:Any])
        guard config["host"] as? String=="127.0.0.1",(config["user"] as? String ?? "").hasPrefix("stdriveqa") else{throw NSError(domain:"QA",code:4)}
        let expectRetry=config.removeValue(forKey:"expect_initial_retry") as? Bool ?? false
        let root=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true)
        defer{try? FileManager.default.removeItem(at:root)}
        let key=root.appendingPathComponent("key");try Data(try XCTUnwrap(config.removeValue(forKey:"private_key") as? String).utf8).write(to:key)
        try FileManager.default.setAttributes([.posixPermissions:0o600],ofItemAtPath:key.path)
        config["key_path"]=key.path;config["socks_port"]=13103
        let runtime=LiveProviderRuntime(config:config)
        let loop=ProviderRecoveryLoop(runtime:runtime,now:{DispatchTime.now().uptimeNanoseconds/1_000_000})
        runtime.loop=loop
        let started=expectation(description:"real SSH ready")
        var startError:Error?
        loop.start{startError=$0;started.fulfill()};await fulfillment(of:[started],timeout:30)
        var testError:Error?
        do {
            if let startError {throw startError}
            XCTAssertTrue(greeting(13103))
            if expectRetry {XCTAssertGreaterThanOrEqual(loop.snapshot()["attempts"] as? Int ?? 0,1)}
            print("QA initial transient failures: \(loop.snapshot()["attempts"] ?? 0)")
            let generation=try TunnelApi.status().snapshot.generation
            try drop()
            let begin=DispatchTime.now().uptimeNanoseconds
            let deadline=begin+30_000_000_000
            var restored=false
            while DispatchTime.now().uptimeNanoseconds<deadline {
                if let state=try? TunnelApi.status(),state.running,state.snapshot.generation>generation,greeting(13103){restored=true;break}
                try await Task.sleep(nanoseconds:50_000_000)
            }
            XCTAssertTrue(restored,"Automatic recovery did not restore independent SOCKS5")
            print("QA provider automatic SOCKS recovery seconds: \(Double(DispatchTime.now().uptimeNanoseconds-begin)/1_000_000_000)")
        } catch {testError=error}
        let stopped=expectation(description:"native cleanup")
        loop.stop{stopped.fulfill()};await fulfillment(of:[stopped],timeout:10)
        XCTAssertFalse(greeting(13103));XCTAssertEqual(loop.snapshot()["phase"] as? String,"stopped")
        if let testError {throw testError}
    }
}
