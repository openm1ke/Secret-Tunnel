import XCTest
import Darwin
@testable import SecretTunnel

final class CoreRecoveryTests:XCTestCase {
    func testSharedDecisionsThroughActualCBridge()throws {
        let url=try XCTUnwrap(Bundle(for:Self.self).url(forResource:"recovery-contract",withExtension:"json"))
        let fixture=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:url)) as? [String:Any])
        for value in try XCTUnwrap(fixture["cases"] as? [[String:Any]]) {
            let raw=String(decoding:try JSONSerialization.data(withJSONObject:try XCTUnwrap(value["request"])),as:UTF8.self)
            let actual=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(CoreNativeWire.recoveryPolicy(raw).utf8)) as? NSDictionary)
            XCTAssertEqual(actual,try XCTUnwrap(value["expected"] as? NSDictionary))
        }
    }
    func testNativeRetryKeepsSshForEngineRestartAndPreservesDeadlines()throws {
        let policy=CoreRecovery()
        XCTAssertEqual(try policy.applyRetry(["op":"poll","now":0,"ssh":true,"engine":false]).action,.restartEngine)
        for (index,delay) in [1000,2000,4000,8000,15000,15000].enumerated() {
            let now=index*30000
            let result=try policy.applyRetry(["op":"failed","now":now,"terminal":false])
            XCTAssertEqual(result.state.nextAttemptAt,UInt64(now+delay))
            XCTAssertEqual(try policy.applyRetry(["op":"poll","now":now+delay-1,"ssh":false,"engine":false]).action,.wait)
            XCTAssertEqual(try policy.applyRetry(["op":"poll","now":now+delay,"ssh":false,"engine":false]).action,.reconnectSsh)
        }
    }
    func testTerminalFailuresCannotBeClearedByHealthyOrNetworkObservation()throws {
        let policy=CoreRecovery()
        XCTAssertTrue(try policy.terminal("SSH_KEY_LOCKED:"))
        XCTAssertFalse(try policy.terminal("AGENT_CHECK_TIMEOUT:"))
        try policy.applyRetry(["op":"failed","now":0,"terminal":true])
        try policy.applyRetry(["op":"poll","now":1000,"ssh":true,"engine":true])
        try policy.applyRetry(["op":"poll","now":20000,"ssh":true,"engine":true])
        XCTAssertTrue(policy.retry.needsUser)
        try policy.applyRetry(["op":"reset"])
        XCTAssertFalse(policy.retry.needsUser)
    }
    func testSleepGapAndIdleDeferralAreSharedThroughTheCBridge()throws {
        let policy=CoreRecovery()
        try policy.applyWake(["op":"connected","now":0,"idle":false])
        XCTAssertNil(try policy.applyWake(["op":"observe","now":28_800_000,"idle":true,"can_resume":false]).resume)
        let result=try policy.applyWake(["op":"observe","now":28_801_000,"idle":false,"can_resume":true])
        XCTAssertEqual(result.resume?.cause,.monitorPause)
        try policy.applyWake(["op":"completed","now":28_801_000])
        XCTAssertNil(try policy.applyWake(["op":"observe","now":28_802_000,"idle":false,"can_resume":true]).resume)
    }
    func testMalformedNativeRequestDoesNotEchoSecrets()throws {
        let raw=CoreNativeWire.recoveryPolicy("{\"version\":1,\"action\":{\"policy\":\"classify_legacy\",\"error\":\"secret\",\"password\":\"secret\"}}")
        XCTAssertFalse(raw.contains("secret"))
        XCTAssertThrowsError(try TunnelApi.decode(raw))
    }
    func testNativeStartPreservesMissingKeyCauseAndSnapshot()throws {
        let fd=socket(AF_INET6,SOCK_STREAM,0);XCTAssertGreaterThanOrEqual(fd,0)
        guard fd>=0 else{return}
        var address=sockaddr_in6();address.sin6_family=sa_family_t(AF_INET6);address.sin6_addr=in6addr_loopback
        let result=withUnsafePointer(to:&address){$0.withMemoryRebound(to:sockaddr.self,capacity:1){Darwin.bind(fd,$0,socklen_t(MemoryLayout<sockaddr_in6>.size))}}
        guard result==0 else{close(fd);XCTFail("temporary loopback bind failed");return}
        var length=socklen_t(MemoryLayout<sockaddr_in6>.size)
        let read=withUnsafeMutablePointer(to:&address){$0.withMemoryRebound(to:sockaddr.self,capacity:1){getsockname(fd,$0,&length)}}
        close(fd);guard read==0 else{XCTFail("temporary loopback port unavailable");return}
        let missing=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString+".missing").path
        let config:[String:Any]=["host":"127.0.0.1","port":9,"user":"fixture","key_path":missing,"host_key_sha256":"SHA256:fixture","socks_port":Int(UInt16(bigEndian:address.sin6_port)),"new_session":true]
        defer{try? TunnelApi.stop()}
        let raw=String(decoding:try JSONSerialization.data(withJSONObject:config),as:UTF8.self)
        do {try TunnelApi.start(raw);XCTFail("missing key accepted")}catch let error as DriveFailure {XCTAssertEqual(error.code,.keyUnavailable)}
        XCTAssertEqual(try TunnelApi.status().snapshot.error,.keyUnavailable)
    }

}
