import XCTest
@testable import SecretTunnel

final class DriveApiTests:XCTestCase {
    private func fixtures()throws->[String:Any] {
        let source=try XCTUnwrap(Bundle(for:Self.self).url(forResource:"drive-api-contract",withExtension:"json"))
        return try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:source)) as? [String:Any])
    }
    func testEveryCommandAndCatalogChangeRoundTrips()throws {
        let commands=try XCTUnwrap(fixtures()["commands"] as? [[String:Any]]);XCTAssertEqual(commands.count,27)
        for raw in commands {
            let command=try DriveCommand.decode(raw)
            let encoded=try JSONSerialization.jsonObject(with:DriveApi.encoder.encode(command)) as? [String:Any]
            XCTAssertEqual(raw as NSDictionary,try XCTUnwrap(encoded) as NSDictionary,command.operation.rawValue)
        }
    }
    func testEveryResponseAndStableFailureCode()throws {
        let responses=try XCTUnwrap(fixtures()["responses"] as? [[String:Any]]);var errors=0
        for raw in responses {
            let json=String(decoding:try JSONSerialization.data(withJSONObject:raw),as:UTF8.self)
            if raw["status"] as? String=="error" {
                do {_ = try DriveApi.decode(json);XCTFail("Expected typed error")}
                catch let error as DriveFailure {XCTAssertEqual(error.code.rawValue,(raw["value"] as? [String:Any])?["code"] as? String);errors+=1}
            }else {
                let output=try DriveApi.decode(json)
                switch output {
                case let .page(value):XCTAssertEqual(value.files.first?.name,"пример.txt");XCTAssertNotNil(value.legacy["can_upload"])
                case let .progress(value):XCTAssertGreaterThanOrEqual(value.total,value.done)
                case let .recovery(value):if let value {XCTAssertEqual(value.request.operation,.runDownloads);XCTAssertFalse(value.enabled)}
                default:XCTAssertFalse(try output.legacy().isEmpty)
                }
            }
        };XCTAssertEqual(errors,9)
    }
    func testMalformedResponsesAndRedactedSecretDescription()throws {
        XCTAssertThrowsError(try DriveApi.decode("{}")){XCTAssertEqual(($0 as? DriveFailure)?.code,.internalFailure)}
        XCTAssertThrowsError(try DriveApi.decode("{\"version\":2}")){XCTAssertEqual(($0 as? DriveFailure)?.code,.unsupportedVersion)}
        XCTAssertFalse(String(describing:DriveCommand.export(destination:"/key",passphrase:"DO-NOT-LOG")).contains("DO-NOT-LOG"))
        XCTAssertThrowsError(try DriveSpec(["bytes":1,"sha256":[1]]))
    }
}

extension DriveApiTests {
    func testRealCBridgeAndLegacyJournalAreCompatible()throws {
        let root=FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true)
        defer{try? FileManager.default.removeItem(at:root)}
        let file=root.appendingPathComponent("queue-recovery.json")
        let old=Data("{\"version\":1,\"server\":\"old\",\"enabled\":false,\"request\":{\"op\":\"run_queue\"}}".utf8)
        try old.write(to:file)
        let journal=DriveRecoveryStore(root:root)
        XCTAssertEqual(try journal.readChecked()?.generation,0);XCTAssertEqual(try Data(contentsOf:file),old)
        try journal.begin(server:"old",request:.runQueue)
        XCTAssertThrowsError(try journal.begin(server:"other",request:.runQueue)){XCTAssertEqual(($0 as? DriveFailure)?.code,.queueConflict)}
        try journal.pause();XCTAssertEqual(try journal.readChecked()?.enabled,false)
        let raw=RustCore.driveApi("{}",root:root.path,request:"{\"version\":2,\"action\":{\"op\":\"progress\",\"cancel\":false}}")
        XCTAssertThrowsError(try DriveApi.decode(raw)){XCTAssertEqual(($0 as? DriveFailure)?.code,.unsupportedVersion)}
        try journal.clear();XCTAssertNil(try journal.readChecked());XCTAssertNotNil(try DriveApi.progress(root.path))
    }
}
