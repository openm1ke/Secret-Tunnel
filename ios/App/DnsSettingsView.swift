import SwiftUI

struct DnsSettingsView: View {
    @EnvironmentObject private var controller:TunnelController
    @State private var resolver="1.1.1.1"
    @State private var selected=false
    @State private var tls=false
    @State private var tlsName="one.one.one.one"
    @State private var port="853"
    @State private var error=""
    private let names=["1.1.1.1":"one.one.one.one","9.9.9.9":"dns.quad9.net","8.8.8.8":"dns.google"]
    var body: some View {
        VStack(alignment:.leading,spacing:12) {
            Text(tr("DNS через туннель")).font(.headline)
            TextField(tr("Адрес DNS"),text:$resolver).keyboardType(.decimalPad).textFieldStyle(.roundedBorder)
                .onChange(of:resolver){if let name=names[$0]{tlsName=name}}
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
            }.frame(minHeight:48)
            Text(tr("Изменения — при следующем подключении.")).font(.footnote)
            if !error.isEmpty {Text(tr(error)).foregroundColor(.red).font(.footnote)}
        }.disabled(!controller.canEditServer).onAppear {
            let dns=controller.settings.dns ?? DnsPolicy();resolver=dns.resolver;selected=dns.domains=="selected";tls=dns.tls != nil
            tlsName=dns.tls?.server_name ?? names[dns.resolver] ?? "";port=String(dns.tls?.port ?? 853)
        }
    }
}
