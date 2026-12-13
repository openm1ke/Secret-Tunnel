import XCTest
import SwiftUI
import WebKit

@testable import SecretTunnel

final class TerminalTests: XCTestCase {
  func testRealPtyThroughCBridge() throws {
    guard
      let source = Bundle(for: Self.self).url(
        forResource: "TerminalFixture.local", withExtension: "json")
    else { throw XCTSkip("Disposable terminal fixture not supplied") }
    var config = try XCTUnwrap(
      JSONSerialization.jsonObject(with: Data(contentsOf: source)) as? [String: Any])
    XCTAssertTrue((config["user"] as? String ?? "").hasPrefix("stterminalqa"))
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let key = dir.appendingPathComponent("key")
    let bytes = try XCTUnwrap(config.removeValue(forKey: "private_key") as? String).data(
      using: .utf8)!
    try bytes.write(to: key)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: key.path)
    config["key_path"] = key.path
    func raw(_ value: [String: Any]) -> String {
      String(decoding: try! JSONSerialization.data(withJSONObject: value), as: UTF8.self)
    }
    let id = UUID().uuidString.replacingOccurrences(of: "-", with: "")
    let opened = jsonObject(
      RustCore.terminalOpen(
        raw(config), request: raw(["id": id, "size": ["cols": 80, "rows": 24]])))
    XCTAssertNil(opened["error"])
    func action(_ value: [String: Any]) -> [String: Any] {
      var v = value
      v["id"] = id
      return jsonObject(RustCore.terminalAction(raw(v)))
    }
    defer { _ = action(["op": "close"]) }
    let deadline = Date().addingTimeInterval(30)
    var phase = "connecting"
    var last: [String: Any] = [:]
    while Date() < deadline {
      let v = action(["op": "status"])
      last = v
      phase = v["phase"] as? String ?? "failed"
      if phase != "connecting" { break }
      Thread.sleep(forTimeInterval: 0.1)
    }
    XCTAssertEqual(phase, "ready", String(describing: last))
    let command =
      "stty -echo; printf 'IOS_%s\\n' TERMINAL; test -t 0 && printf 'PTY_%s\\n' OK; stty size\r"
    XCTAssertNil(
      action(["op": "input", "data": Data(command.utf8).base64EncodedString()])["error"])
    var ack = 0
    var output = Data()
    let end = Date().addingTimeInterval(10)
    while Date() < end {
      let v = action(["op": "poll", "ack": ack])
      ack = v["next"] as? Int ?? ack
      if let data = v["data"] as? String { output.append(Data(base64Encoded: data) ?? Data()) }
      let current = String(decoding: output, as: UTF8.self)
      if current.contains("IOS_TERMINAL") && current.contains("PTY_OK") && current.contains("24 80")
      {
        break
      }
      Thread.sleep(forTimeInterval: 0.1)
    }
    let text = String(decoding: output, as: UTF8.self)
    XCTAssertTrue(text.contains("IOS_TERMINAL"), text)
    XCTAssertTrue(text.contains("24 80"), text)
    let settings = TunnelSettings(
      host: "127.0.0.1", port: try XCTUnwrap(config["port"] as? Int),
      user: try XCTUnwrap(config["user"] as? String),
      hostKeySHA256: try XCTUnwrap(config["host_key_sha256"] as? String))
    try Shared.addProfile(settings, key: bytes, name: "Ubuntu Terminal QA")
  }

  @MainActor func testOfflineWebViewTransmitsAndRendersRealPty() async throws {
    guard Shared.profiles.contains(where:{$0.name=="Ubuntu Terminal QA"}) else {throw XCTSkip("Run the disposable C bridge fixture first")}
    let model=TerminalModel();model.server=Shared.profiles.first(where:{$0.name=="Ubuntu Terminal QA"})!.id
    let controller=UIHostingController(rootView:TerminalWebView(model:model))
    let scene=try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
    let window=UIWindow(windowScene:scene);window.frame=CGRect(x:0,y:0,width:834,height:1112);window.rootViewController=controller;window.makeKeyAndVisible()
    defer{model.close();window.isHidden=true}
    let loading=Date().addingTimeInterval(10)
    while !model.loaded && Date()<loading{try await Task.sleep(nanoseconds:100_000_000)}
    XCTAssertTrue(model.loaded,"Offline JavaScript bridge did not load")
    let web=try XCTUnwrap(model.web)
    _ = try await web.evaluateJavaScript("window.__output='';const receive=window.SecretTerminal.receive;window.SecretTerminal.receive=function(f){window.__output+=atob(f.data||'');return receive(f)};true")
    model.open()
    let connection=Date().addingTimeInterval(35)
    while model.phase=="connecting" && Date()<connection{try await Task.sleep(nanoseconds:100_000_000)}
    XCTAssertEqual(model.phase,"ready",model.error)
    let command="printf 'WK_%s\\n' TERMINAL; test -t 0 && printf 'BRIDGE_%s\\n' OK\r"
    let payload=Data(command.utf8).base64EncodedString()
    _ = try await web.evaluateJavaScript("window.webkit.messageHandlers.TerminalBridge.postMessage(JSON.stringify({type:'input',id:'"+model.id+"',data:'"+payload+"'}));true")
    let output=Date().addingTimeInterval(10);var matched=false
    while Date()<output{matched=(try await web.evaluateJavaScript("window.__output.includes('WK_TERMINAL') && window.__output.includes('BRIDGE_OK')") as? Bool) ?? false;if matched{break};try await Task.sleep(nanoseconds:100_000_000)}
    XCTAssertTrue(matched,"WebView did not render PTY output")
    model.close();XCTAssertEqual(model.phase,"closed");XCTAssertTrue(model.id.isEmpty)
  }
}
