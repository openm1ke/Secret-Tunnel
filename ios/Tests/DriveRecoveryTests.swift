import XCTest
@testable import SecretTunnel

final class DriveRecoveryTests:XCTestCase {
    func testCrashWindowsPauseAndCompletion() throws {
        let root=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer{try? FileManager.default.removeItem(at:root)}
        let first=DriveRecoveryStore(root:root)
        try first.begin(server:"qa",request:try DriveCommand.decode(["op":"enqueue","sources":["/private/file"]]))
        let restarted=DriveRecoveryStore(root:root)
        XCTAssertEqual(restarted.read()?.request.operation.rawValue,"enqueue")
        try restarted.running(server:"qa")
        try first.begin(server:"qa",request:try DriveCommand.decode(["op":"enqueue","sources":["/private/file"]]))
        XCTAssertEqual(restarted.read()?.request.operation.rawValue,"run_queue")
        XCTAssertThrowsError(try first.begin(server:"other",request:try DriveCommand.decode(["op":"enqueue","sources":["/private/file"]])))
        try first.pause()
        try first.running(server:"qa")
        XCTAssertEqual(restarted.read()?.enabled,false)
        try restarted.begin(server:"qa",request:try DriveCommand.decode(["op":"run_queue"]))
        XCTAssertEqual(first.read()?.enabled,true)
        try first.clear()
        XCTAssertNil(restarted.read())
    }
    func testDownloadPauseSurvivesPhaseAndRestart() throws {
        let root=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer{try? FileManager.default.removeItem(at:root)}
        let journal=DriveRecoveryStore(root:root)
        try journal.begin(server:"qa",request:try DriveCommand.decode(["op":"run_downloads"]))
        try journal.pause();try journal.running(server:"qa",downloads:true)
        let next=DriveRecoveryStore(root:root)
        XCTAssertEqual(next.read()?.enabled,false)
        XCTAssertEqual(next.read()?.request.operation.rawValue,"run_downloads")
        XCTAssertThrowsError(try next.begin(server:"qa",request:try DriveCommand.decode(["op":"enqueue","sources":["/private/file"]])))
        try next.begin(server:"qa",request:try DriveCommand.decode(["op":"run_downloads"]))
        XCTAssertEqual(next.read()?.enabled,true)
    }
}
