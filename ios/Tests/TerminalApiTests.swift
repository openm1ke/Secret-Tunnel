import XCTest
@testable import SecretTunnel
final class TerminalApiTests:XCTestCase {
    func testCloseAndLateInputUseTypedCContractWithoutCredentials()throws {
        let id="cccccccccccccccccccccccccccccccc"
        XCTAssertEqual(try TerminalApi.request(.close(id)).phase,.closed)
        XCTAssertEqual(try TerminalApi.request(.close(id)).phase,.closed)
        do { _ = try TerminalApi.request(.input(id,"YQ=="));XCTFail("late input accepted") }
        catch let error as DriveFailure {XCTAssertEqual(error.code,.notFound)}
    }
    func testMalformedAndWrongVersionAreTypedAndDoNotEchoSecrets()throws {
        for raw in ["{}",#"{"version":1,"action":{"op":"open","id":"secret","size":{"cols":80,"rows":24}}}"#] {
            let reply=CoreNativeWire.terminalApi("",request:raw)
            XCTAssertFalse(reply.contains("secret"));XCTAssertThrowsError(try TerminalApi.decode(reply))
        }
        let reply=CoreNativeWire.terminalApi("",request:#"{"version":2,"action":{"op":"action","request":{"op":"close","id":"dddddddddddddddddddddddddddddddd"}}}"#)
        do {_ = try TerminalApi.decode(reply);XCTFail("version accepted")}
        catch let error as DriveFailure {XCTAssertEqual(error.code,.unsupportedVersion)}
    }
    func testDisposableLivePtyThroughTypedCBridge()throws {
        guard let path=ProcessInfo.processInfo.environment["ST_TERMINAL_QA"] else{throw XCTSkip("Disposable loopback fixture not supplied")}
        let raw=try String(contentsOfFile:path,encoding:.utf8)
        let config=try XCTUnwrap(try JSONSerialization.jsonObject(with:Data(raw.utf8)) as? [String:Any])
        XCTAssertEqual(config["host"] as? String,"127.0.0.1")
        XCTAssertTrue((config["user"] as? String)?.hasPrefix("stterminalqa")==true)
        guard config["host"] as? String=="127.0.0.1",(config["user"] as? String)?.hasPrefix("stterminalqa")==true else{return}
        let id=UUID().uuidString.replacingOccurrences(of:"-",with:"")
        defer{_ = try? TerminalApi.request(.close(id))}
        _ = try TerminalApi.request(.open(id,TerminalSize(cols:80,rows:24)),config:raw)
        let deadline=DispatchTime.now().uptimeNanoseconds+30_000_000_000
        var ready=false
        while DispatchTime.now().uptimeNanoseconds<deadline {
            let frame=try TerminalApi.request(.status(id))
            if frame.phase == .ready {ready=true;break}
            if frame.phase == .failed {XCTFail(frame.reason ?? "PTY failed");return}
            Thread.sleep(forTimeInterval:0.02)
        }
        XCTAssertTrue(ready);guard ready else{return}
        let data=Data("printf 'SWIFT_%s\\n' TERMINAL\r".utf8).base64EncodedString()
        _ = try TerminalApi.request(.input(id,data))
        var ack:UInt64=0;var output=""
        while DispatchTime.now().uptimeNanoseconds<deadline {
            let frame=try TerminalApi.request(.poll(id,ack));ack=frame.next
            output+=String(decoding:Data(base64Encoded:frame.data) ?? Data(),as:UTF8.self)
            if output.contains("SWIFT_TERMINAL"){break};Thread.sleep(forTimeInterval:0.02)
        }
        XCTAssertTrue(output.contains("SWIFT_TERMINAL"))
    }

}
