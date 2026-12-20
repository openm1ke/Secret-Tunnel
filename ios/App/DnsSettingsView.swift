import SwiftUI

struct DnsSettingsView: View {
    let palette: MobilePalette
    @EnvironmentObject private var controller:TunnelController
    @State private var resolver="1.1.1.1"
    @State private var selected=false
    @State private var tls=false
    @State private var tlsName="one.one.one.one"
    @State private var port="853"
    @State private var error=""
    private let names=DnsPolicy.tlsNames
    private var adGuard:Bool {resolver == DnsPolicy.adGuard.resolver && selected && tls && tlsName == DnsPolicy.adGuard.tls?.server_name && port == "853"}
    private var preset:String {adGuard ? DnsPolicy.adGuard.resolver : ["1.1.1.1","9.9.9.9","8.8.8.8"].contains(resolver) ? resolver : "custom"}
    private func applyPreset(_ value:String) {
        resolver=value == "custom" ? "" : value
        if value == DnsPolicy.adGuard.resolver {
            selected=true;tls=true;tlsName=DnsPolicy.adGuard.tls!.server_name;port="853"
        } else if let name=names[value] {tlsName=name}
    }
    var body: some View {
        VStack(alignment:.leading,spacing:12) {
            Text(tr("DNS через туннель")).font(.headline)
            Picker(tr("DNS через туннель"),selection:Binding(get:{preset},set:applyPreset)) {
                Text("Cloudflare · 1.1.1.1").tag("1.1.1.1")
                Text("Quad9 · 9.9.9.9").tag("9.9.9.9")
                Text("Google · 8.8.8.8").tag("8.8.8.8")
                Text(tr("AdGuard DNS · блокировка рекламы · DoT")).tag(DnsPolicy.adGuard.resolver)
                Text(tr("Свой IPv4-адрес")).tag("custom")
            }
            if preset == "custom" {
                TextField(tr("Адрес DNS"),text:$resolver).keyboardType(.decimalPad).textFieldStyle(.roundedBorder)
                    .onChange(of:resolver){if let name=names[$0]{tlsName=name}}
            }
            if adGuard {Text(tr("AdGuard DNS блокирует рекламные и отслеживающие домены. Не убирает всю рекламу Twitch и YouTube. DoH/DoT приложений могут обходить этот DNS. Изменения — при следующем подключении.")).font(.footnote)}
            Toggle(tr("Выбранный DNS"),isOn:$selected).disabled(tls)
            Toggle("DNS over TLS (DoT)",isOn:$tls).onChange(of:tls){if $0 {selected=true}}
            if tls {
                TextField(tr("TLS-имя DNS-сервера"),text:$tlsName).textInputAutocapitalization(.never).autocorrectionDisabled().textFieldStyle(.roundedBorder)
                TextField(tr("Порт DoT"),text:$port).keyboardType(.numberPad).textFieldStyle(.roundedBorder)
                Text(tr("Сертификат проверяется по TLS-имени. Соединение открывается по указанному IP без DNS-запроса на VPS. При ошибке DoT обычный DNS не включается. Нужен обновлённый агент.")).font(.footnote)
            }
            Button(tr("Сохранить")) {
                do {
                    var policy=DnsPolicy();policy.resolver=resolver.trimmingCharacters(in:.whitespacesAndNewlines);policy.domains=selected || tls ? "selected" : "system"
                    policy.tls=tls ? .init(server_name:tlsName.trimmingCharacters(in:.whitespacesAndNewlines),port:Int(port) ?? 0) : nil
                    try controller.setDns(policy);error=""
                }catch{self.error=error.localizedDescription}
            }.buttonStyle(MobileButtonStyle(palette: palette))
            Text(tr("Изменения — при следующем подключении.")).font(.footnote)
            if !error.isEmpty {Text(tr(error)).foregroundColor(.red).font(.footnote)}
        }.disabled(!controller.canEditServer).onAppear {
            let dns=controller.settings.dns ?? DnsPolicy();resolver=dns.resolver;selected=dns.domains=="selected";tls=dns.tls != nil
            tlsName=dns.tls?.server_name ?? names[dns.resolver] ?? "";port=String(dns.tls?.port ?? 853)
        }
    }
}
