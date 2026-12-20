import SwiftUI
import WebKit

@MainActor final class TerminalModel: ObservableObject {
  @Published var server = Shared.selectedProfile?.id ?? Shared.profiles.first?.id ?? ""
  @Published var id = ""
  @Published var phase = "closed"
  @Published var error = ""
  weak var web: WKWebView?
  var loaded = false
  func script(_ method: String, _ value: Any) {
    guard loaded,
      let raw = try? JSONSerialization.data(withJSONObject: [value], options: [.fragmentsAllowed]),
      let args = String(data: raw, encoding: .utf8)
    else { return }
    web?.evaluateJavaScript(
      "window.SecretTerminal." + method + "(" + args.dropFirst().dropLast() + ")",
      completionHandler: nil)
  }
  func open() {
    guard id.isEmpty, let profile = Shared.profiles.first(where: { $0.id == server }) else {
      return
    }
    let config: String
    do { config = try profile.settings.rustConfig(keyPath: Shared.keyURL(for: profile).path) } catch
    {
      self.error = error.localizedDescription
      return
    }
    let session = UUID().uuidString.replacingOccurrences(of: "-", with: "")
    id = session
    phase = "connecting"
    error = ""
    Task {
      let value = await Task.detached {
        do {return try TerminalApi.render(TerminalApi.request(.open(session,TerminalSize(cols:80,rows:24)),config:config))}
        catch {return ["error":error.localizedDescription]}
      }.value
      guard id == session else { return }
      if let fault = value["error"] as? String {
        error = tr(fault)
        phase = "failed"
        id = ""
      } else {
        script("session", session)
      }
    }
  }
  func close() {
    let session = id
    id = ""
    if !session.isEmpty { _ = action(["op": "close"], id: session) }
    phase = "closed"
    script("session", "")
  }
  func action(_ request: [String: Any], id: String? = nil) -> [String: Any] {
    let owner=id ?? self.id
    do {
      let command:TerminalCommand
      switch request["op"] as? String {
      case "poll":guard let ack=request["ack"] as? UInt64 else{throw DriveFailure(.invalidRequest,"Некорректный запрос терминала.")};command = .poll(owner,ack)
      case "status":command = .status(owner)
      case "input":guard let data=request["data"] as? String else{throw DriveFailure(.invalidRequest,"Некорректный ввод терминала.")};command = .input(owner,data)
      case "resize":guard let size=request["size"] as? [String:Any],let cols=size["cols"] as? UInt32,let rows=size["rows"] as? UInt32 else{throw DriveFailure(.invalidRequest,"Размер терминала вне допустимого диапазона.")};command = .resize(owner,TerminalSize(cols:cols,rows:rows))
      case "close":command = .close(owner)
      case "touch":command = .touch(owner)
      default:throw DriveFailure(.invalidRequest,"Некорректный запрос терминала.")
      }
      return try TerminalApi.render(TerminalApi.request(command))
    } catch {return ["error":error.localizedDescription]}
  }

  func receive(_ raw: String) {
    guard raw.utf8.count <= 100_000, let bytes = raw.data(using: .utf8),
      let msg = (try? JSONSerialization.jsonObject(with: bytes)) as? [String: Any],
      let type = msg["type"] as? String
    else { return }
    guard type=="ready" || msg["id"] as? String==id else{return}
    switch type {
    case "ready":
      loaded = true
      script("language", AppLanguage.current.rawValue)
      if !id.isEmpty { script("session", id) }
    case "clipboard": if let text = UIPasteboard.general.string { script("paste", text) }
    case "confirmPaste":
      guard let text = msg["text"] as? String, let web = web else { return }
      let owner=id
      let alert = UIAlertController(
        title: tr("Вставить команды?"),
        message: tr("Вставка может выполнить несколько команд. Продолжить?"), preferredStyle: .alert
      )
      alert.addAction(UIAlertAction(title: tr("Отмена"), style: .cancel))
      alert.addAction(
        UIAlertAction(title: tr("Вставить"), style: .default) { [weak self] _ in
          guard self?.id==owner,let data = try? JSONSerialization.data(withJSONObject: [text]),
            let raw = String(data: data, encoding: .utf8)
          else { return }
          self?.web?.evaluateJavaScript(
            "window.SecretTerminal.paste(" + raw.dropFirst().dropLast() + ",true)",
            completionHandler: nil)
        })
      var presenter = web.window?.rootViewController
      while let top = presenter?.presentedViewController { presenter = top }
      presenter?.present(alert, animated: true)
    default:
      guard !id.isEmpty else { return }
      var request: [String: Any]
      switch type {
      case "poll": request = ["op": "poll", "ack": msg["ack"] ?? 0]
      case "input": request = ["op": "input", "data": msg["data"] ?? ""]
      case "resize":
        request = ["op": "resize", "size": ["cols": msg["cols"] ?? 80, "rows": msg["rows"] ?? 24]]
      default: return
      }
      let value = action(request)
      if let fault = value["error"] as? String {
        error = tr(fault)
        script("error", error)
      } else if type == "poll" {
        phase = value["phase"] as? String ?? "failed"
        if let reason = value["reason"] as? String { error = tr(reason) }
        script("receive", value)
      }
    }
  }
}
struct TerminalWebView: UIViewRepresentable {
  @ObservedObject var model: TerminalModel
  final class Coordinator: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
    let model: TerminalModel
    let root: URL
    init(_ model: TerminalModel, _ root: URL) {
      self.model = model
      self.root = root
    }
    func userContentController(
      _ userContentController: WKUserContentController, didReceive message: WKScriptMessage
    ) {
      guard message.frameInfo.isMainFrame,
        message.webView?.url?.standardizedFileURL == root.standardizedFileURL,
        let raw = message.body as? String
      else { return }
      model.receive(raw)
    }
    func webView(
      _ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
      decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
      decisionHandler(
        navigationAction.request.url?.standardizedFileURL == root.standardizedFileURL
          ? .allow : .cancel)
    }
  }
  func makeCoordinator() -> Coordinator {
    Coordinator(
      model, Bundle.main.url(forResource: "index", withExtension: "html", subdirectory: "terminal")!
    )
  }
  func makeUIView(context: Context) -> WKWebView {
    let config = WKWebViewConfiguration()
    config.websiteDataStore = .nonPersistent()
    config.userContentController.add(context.coordinator, name: "TerminalBridge")
    let web = WKWebView(frame: .zero, configuration: config)
    web.navigationDelegate = context.coordinator
    web.isOpaque = false
    web.backgroundColor = UIColor(red: 0.06, green: 0.12, blue: 0.15, alpha: 1)
    model.web = web
    web.loadFileURL(
      context.coordinator.root,
      allowingReadAccessTo: context.coordinator.root.deletingLastPathComponent())
    return web
  }
  func updateUIView(_ uiView: WKWebView, context: Context) {}
  static func dismantleUIView(_ uiView: WKWebView, coordinator: Coordinator) {
    uiView.configuration.userContentController.removeScriptMessageHandler(forName: "TerminalBridge")
    uiView.stopLoading()
    coordinator.model.close()
    coordinator.model.loaded = false
    coordinator.model.web = nil
  }
}
struct TerminalView: View {
  let palette: MobilePalette
  @StateObject private var model = TerminalModel()
  @Environment(\.scenePhase) private var scenePhase
  private var running: Bool { model.phase == "ready" || model.phase == "connecting" }
  var body: some View {
    VStack(spacing: 10) {
      Text(tr("SSH-терминал")).font(.title2.weight(.bold))
        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16)
      HStack {
        Picker(tr("Сервер"), selection: $model.server) {
          ForEach(Shared.profiles) { p in Text(p.name).tag(p.id) }
        }.frame(minHeight: 44).disabled(running)
        Spacer(minLength: 4)
        Button(tr(running ? "Отключить" : "Подключить")) {
          if running {
            model.close()
          } else {
            if !model.id.isEmpty { model.close() }
            model.open()
          }
        }
        .buttonStyle(MobileButtonStyle(palette: palette, primary: true))
        .fixedSize(horizontal: false, vertical: true)
        .disabled(Shared.profiles.isEmpty)
      }
      .padding(8)
      .background(RoundedRectangle(cornerRadius: 18).fill(palette.surface))
      .padding(.horizontal, 16)
      Text(tr("В фоне терминал отключается. Для длительных задач используйте tmux на сервере."))
        .font(.caption).foregroundColor(palette.muted).padding(.horizontal, 16)
      if !model.error.isEmpty {
        Text(model.error).font(.caption).foregroundColor(palette.error).textSelection(.enabled).padding(.horizontal, 16)
        if let profile = Shared.profiles.first(where: { $0.id == model.server }) {
          SSHRouteKeysView(settings: profile.settings)
        }
      }
      TerminalWebView(model: model)
    }.onDisappear { model.close() }.onChange(of: scenePhase) { if $0 != .active { model.close() } }
  }
}
