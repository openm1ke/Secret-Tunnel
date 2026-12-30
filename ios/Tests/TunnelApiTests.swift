import XCTest
@testable import SecretTunnel

final class TunnelApiTests:XCTestCase {
    func testSharedLifecycleDnsSnapshots()throws {
        let source=try XCTUnwrap(Bundle(for:Self.self).url(forResource:"session-contract",withExtension:"json"))
        let root=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:source)) as? [String:Any])
        let values=try XCTUnwrap(root["snapshots"] as? [[String:Any]])
        var phases=Set<String>()
        for value in values {
            let snapshot=try TunnelApi.decoder.decode(CoreSnapshot.self,from:JSONSerialization.data(withJSONObject:value))
            phases.insert(snapshot.phase.rawValue);XCTAssertEqual(snapshot.rx,4294967297)
            XCTAssertEqual(snapshot.configuredDns?.tls?.serverName,"dns.adguard-dns.com")
            XCTAssertEqual(snapshot.activeDns != nil,snapshot.phase == .connected)
        };XCTAssertEqual(phases,Set(CorePhase.allCases.map(\.rawValue)))
    }
    func testGeneratedUnsignedCountersRejectNegativeAndFractions()throws {
        for raw in ["-1","1.5","18446744073709551616"] {
            XCTAssertThrowsError(try CoreWire.decoder.decode(DriveProgress.self,from:Data("{\"busy\":true,\"done\":\(raw)}".utf8)))
        }
        XCTAssertThrowsError(try CoreWire.decoder.decode(DriveRecoveryStatus.self,from:Data("{\"phase\":\"running\",\"attempt\":-1}".utf8)))
        let value=try CoreWire.decoder.decode(DriveProgress.self,from:Data("{\"busy\":true,\"done\":4294967297}".utf8));XCTAssertEqual(value.done,4294967297)
    }
    func testMalformedAndFutureRepliesFailClosed() {
        XCTAssertThrowsError(try TunnelApi.decode("{}")){XCTAssertEqual(($0 as? DriveFailure)?.code,.internalFailure)}
        XCTAssertThrowsError(try TunnelApi.decode("{\"version\":2}")){XCTAssertEqual(($0 as? DriveFailure)?.code,.unsupportedVersion)}
    }
    @MainActor func testRealCSessionStartDnsAndStopEvents()async throws {
        guard let source=Bundle(for:Self.self).url(forResource:"DriveFixture.local",withExtension:"json") else{throw XCTSkip("Disposable loopback fixture required")}
        var config=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:source)) as? [String:Any])
        XCTAssertEqual(config["host"] as? String,"127.0.0.1");XCTAssertTrue((config["user"] as? String ?? "").hasPrefix("stdriveqa"))
        let root=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true);defer{try? FileManager.default.removeItem(at:root)}
        let key=root.appendingPathComponent("key");try Data(try XCTUnwrap(config.removeValue(forKey:"private_key") as? String).utf8).write(to:key)
        // Fixture orchestration fields are not part of a production tunnel request.
        config.removeValue(forKey:"download_restart");config.removeValue(forKey:"restart_phase")
        config["key_path"]=key.path;config["socks_port"]=13093;config["new_session"]=true
        var values=[CoreSnapshot]();let events=try CoreSessionEvents{values.append($0)}
        defer{RustCore.stop();events.close()}
        let raw=String(decoding:try JSONSerialization.data(withJSONObject:config),as:UTF8.self)
        let error=await Task.detached{RustCore.start(raw)}.value;XCTAssertEqual(error,"")
        let status=try TunnelApi.status();XCTAssertTrue(status.running);XCTAssertNotNil(status.snapshot.activeDns)
        let monitor=try TunnelApi.status(monitor:true)
        XCTAssertTrue(monitor.running)
        XCTAssertEqual(monitor.snapshot.generation,status.snapshot.generation)
        XCTAssertNotNil(status.details["logs"])
        XCTAssertNil(monitor.details["logs"])
        XCTAssertNil(monitor.details["health"])
        XCTAssertNotNil(monitor.details["diagnostics"])
        let deadline=Date(timeIntervalSinceNow:20)
        while !values.contains(where:{$0.phase == .connected}) && Date()<deadline{try await Task.sleep(nanoseconds:25_000_000)}
        XCTAssertTrue(values.contains{$0.phase == .connected})
        XCTAssertEqual(try TunnelApi.validateDns(CoreDnsPolicy(resolver:"1.1.1.1",domains:.system,tls:nil)).resolver,"1.1.1.1")
        let summary=await Task.detached{RustCore.check(raw)}.value
        XCTAssertEqual(jsonObject(summary)["ok"] as? Bool,true)
        RustCore.stop()
        XCTAssertFalse(try TunnelApi.status(monitor:true).running)
        let stopped=Date(timeIntervalSinceNow:5)
        while values.last?.phase != .stopped && Date()<stopped{try await Task.sleep(nanoseconds:25_000_000)}
        XCTAssertEqual(values.last?.phase,.stopped)
    }
}
