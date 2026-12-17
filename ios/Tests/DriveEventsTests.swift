import XCTest
@testable import SecretTunnel
final class DriveEventsTests:XCTestCase {
    func testSharedSnapshots()throws {
        let url=try XCTUnwrap(Bundle(for:Self.self).url(forResource:"drive-events-contract",withExtension:"json"))
        let values=try DriveApi.decoder.decode([DriveSnapshot].self,from:Data(contentsOf:url))
        XCTAssertEqual(values.count,9)
        XCTAssertEqual(values.first?.state,.idle)
        XCTAssertFalse(try XCTUnwrap(values.first{$0.state == .paused}).automatic)
        XCTAssertTrue(try XCTUnwrap(values.first{$0.state == .suspended}).automatic)
        XCTAssertEqual(values.first{$0.state == .completed}?.progress.queue?.completed,2)
    }
    @MainActor func testCBridgeEventsAndPauseRestore()async throws {
        let root=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true)
        defer{try? FileManager.default.removeItem(at:root)}
        let initial=expectation(description:"initial");let queued=expectation(description:"queued");let paused=expectation(description:"paused")
        var last:DriveSnapshot?
        var observer:DriveEvents?=try DriveEvents(root:root.path){v in
            last=v
            if v.state == .idle {initial.fulfill()}
            if v.state == .queued {queued.fulfill()}
            if v.state == .paused {paused.fulfill()}
        }
        defer{observer?.close()}
        await fulfillment(of:[initial],timeout:5)
        let journal=DriveRecoveryStore(root:root)
        let generation=try journal.begin(server:"qa",request:.runQueue)
        await fulfillment(of:[queued],timeout:5);XCTAssertEqual(last?.generation,generation)
        try journal.pause();await fulfillment(of:[paused],timeout:5);XCTAssertEqual(last?.automatic,false)
        observer?.close();observer=nil
        let restored=expectation(description:"restore")
        observer=try DriveEvents(root:root.path){v in if v.state == .paused && !v.automatic {restored.fulfill()}}
        await fulfillment(of:[restored],timeout:5)
        observer?.close();observer=nil
    }
}
