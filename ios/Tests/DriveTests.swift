import XCTest
@testable import SecretTunnel

final class DriveTests:XCTestCase {
    func testDesktopDriveThroughCBridgeAndFolderBatch() throws {
        let source:URL
        if let bundled=Bundle(for:Self.self).url(forResource:"DriveFixture.local",withExtension:"json"){
            source=bundled
        }else if let path=ProcessInfo.processInfo.environment["MOBILE_DRIVE_FIXTURE"],path.hasPrefix("/"),FileManager.default.fileExists(atPath:path){
            source=URL(fileURLWithPath:path)
        }else {throw XCTSkip("Disposable mobile Drive SSH fixture not supplied")}
        var endpoint=try XCTUnwrap(JSONSerialization.jsonObject(with:Data(contentsOf:source)) as? [String:Any])
        XCTAssertEqual(endpoint["host"] as? String,"127.0.0.1")
        XCTAssertTrue((endpoint["user"] as? String ?? "").hasPrefix("stdriveqa"))
        let dir=FileManager.default.temporaryDirectory.appendingPathComponent("drive-qa-"+UUID().uuidString,isDirectory:true)
        try FileManager.default.createDirectory(at:dir,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
        if let privateKey=endpoint.removeValue(forKey:"private_key") as? String{
            let key=dir.appendingPathComponent("key");try Data(privateKey.utf8).write(to:key,options:.atomic)
            try FileManager.default.setAttributes([.posixPermissions:0o600],ofItemAtPath:key.path);endpoint["key_path"]=key.path
        }
        let config=String(decoding:try JSONSerialization.data(withJSONObject:endpoint),as:UTF8.self)
        let root=dir.appendingPathComponent("ios-client",isDirectory:true)
        func call(_ request:[String:Any])throws->[String:Any]{
            let raw=String(decoding:try JSONSerialization.data(withJSONObject:request),as:UTF8.self)
            let value=jsonObject(RustCore.drive(config,request:raw,root:root.path))
            if let error=value["error"] as? String {XCTFail(error);throw SetupFailure(error)}
            return value
        }
        let page=try call(["op":"page"])
        XCTAssertEqual(page["needs_key"] as? Bool,false)
        let files=try XCTUnwrap(page["files"] as? [[String:Any]])
        let file=try XCTUnwrap(files.first{$0["name"] as? String == "Пример.bin"})
        let output=dir.appendingPathComponent("ios-downloaded.bin")
        try? FileManager.default.removeItem(at:output)
        _=try call(["op":"save","id":try XCTUnwrap(file["id"]),"expected":try XCTUnwrap(file["expected"]),"destination":output.path])
        let data=Data((0..<1_048_579).map{UInt8($0%251)})
        XCTAssertEqual(try Data(contentsOf:output),data)
        let folder=dir.appendingPathComponent("iOS batch",isDirectory:true)
        try FileManager.default.createDirectory(at:folder.appendingPathComponent("Empty"),withIntermediateDirectories:true)
        try Data("ios-first".utf8).write(to:folder.appendingPathComponent("first.txt"))
        try data.write(to:folder.appendingPathComponent("second.bin"))
        let plan=try call(["op":"enqueue","sources":[folder.path],"folder":NSNull()])
        XCTAssertEqual(plan["count"] as? Int,4)
        _=try call(["op":"run_queue"])
        let after=try call(["op":"page"])
        XCTAssertTrue(after["queue"] is NSNull)
        XCTAssertEqual((after["files"] as? [[String:Any]])?.count,files.count+2)
        XCTAssertEqual(jsonObject(RustCore.driveProgress())["busy"] as? Bool,false)

        // Add only a disposable QA profile, to inspect the normal Files screen.
        let settings=TunnelSettings(host:"127.0.0.1",port:try XCTUnwrap(endpoint["port"] as? Int),
            user:try XCTUnwrap(endpoint["user"] as? String),hostKeySHA256:try XCTUnwrap(endpoint["host_key_sha256"] as? String))
        try Shared.addProfile(settings,key:Data(contentsOf:URL(fileURLWithPath:try XCTUnwrap(endpoint["key_path"] as? String))),name:"QA Drive")
    }
}
