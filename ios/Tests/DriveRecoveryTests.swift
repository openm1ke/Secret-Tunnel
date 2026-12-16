import XCTest
@testable import SecretTunnel

final class DriveRecoveryTests:XCTestCase {
    func testCrashWindowsPauseAndCompletion() throws {
        let root=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer{try? FileManager.default.removeItem(at:root)}
        let first=DriveRecoveryStore(root:root)
        try first.begin(server:"qa",request:["op":"enqueue","sources":["/private/file"]])
        let restarted=DriveRecoveryStore(root:root)
        XCTAssertEqual(restarted.read()?.request["op"] as? String,"enqueue")
        try restarted.running(server:"qa")
        try first.begin(server:"qa",request:["op":"enqueue"])
        XCTAssertEqual(restarted.read()?.request["op"] as? String,"run_queue")
        XCTAssertThrowsError(try first.begin(server:"other",request:["op":"enqueue"]))
        try first.pause()
        try first.running(server:"qa")
        XCTAssertEqual(restarted.read()?.enabled,false)
        try restarted.begin(server:"qa",request:["op":"run_queue"])
        XCTAssertEqual(first.read()?.enabled,true)
        try first.clear()
        XCTAssertNil(restarted.read())
    }
}
