import XCTest
@testable import SecretTunnel

final class ServerApiTests:XCTestCase {
    func testDiagnosticsAndErrors()throws {
        XCTAssertEqual(try ServerApi.download("1.2.3").asset,"SecretTunnel-1.2.3-server-linux-x86_64.tar.gz")
        XCTAssertThrowsError(try ServerApi.download("../invalid"))
        let facts=try ServerApi.diagnostics()
        XCTAssertEqual(facts.dnsCapture,.unknown)
        XCTAssertEqual(facts.failClosed,.unknown)
        XCTAssertFalse(try ServerApi.cancel(String(repeating:"d",count:32)))
        do { _ = try ServerApi.check("secret");XCTFail("bad endpoint") }
        catch let e as ServerApi.Failure {XCTAssertEqual(e.code,.invalidEndpoint);XCTAssertFalse(e.message.contains("secret"))}
    }
    func testLiveMonitorAndAgentCheck()throws {
        guard let path=ProcessInfo.processInfo.environment["ST_MONITOR_QA"] else{throw XCTSkip("No disposable monitor fixture")}
        let config=try String(contentsOfFile:path,encoding:.utf8)
        let endpoint=try XCTUnwrap(try JSONSerialization.jsonObject(with:Data(config.utf8)) as? [String:Any])
        XCTAssertEqual(endpoint["host"] as? String,"127.0.0.1")
        guard endpoint["host"] as? String=="127.0.0.1",(endpoint["user"] as? String)?.hasPrefix("stmonitorqa")==true else{return XCTFail()}
        let result=try ServerApi.inspect(config,id:String(repeating:"b",count:32),updates:true)
        XCTAssertFalse(result.disks.isEmpty)
        XCTAssertGreaterThan(result.memoryTotal ?? 0,0)
        XCTAssertNotNil(result.updates.checkedAt)
        XCTAssertEqual(try ServerApi.check(config).stage,.complete)
        do { _ = try ServerApi.install(config,version:"0.4.7",archive:path+".missing");XCTFail() }
        catch let e as ServerApi.Failure {XCTAssertEqual(e.stage,.verify);XCTAssertEqual(e.code,.integrity)}
    }
}
