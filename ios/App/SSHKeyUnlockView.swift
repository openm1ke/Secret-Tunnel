import SwiftUI

struct SSHKeyUnlockView: View {
    let path:String
    @State private var encrypted=false
    @State private var unlocked=false
    @State private var phrase=""
    @State private var error=""
    @State private var working=false
    var body: some View {
        VStack(alignment:.leading,spacing:10) {
            if encrypted {
                Text(tr("Парольная фраза ключа")).font(.headline)
                if unlocked {Text(tr("Ключ разблокирован до перезапуска приложения"))}
                else {SecureField(tr("Парольная фраза ключа"),text:$phrase).textContentType(.password).textFieldStyle(.roundedBorder)}
                Button(unlocked ? tr("Забыть разблокировку") : tr("Разблокировать ключ")) { Task{await action()} }
                    .disabled(working || (!unlocked && phrase.isEmpty)).frame(minHeight:48)
                Text(tr("Фраза действует до остановки туннеля или закрытия приложения. Исходный ключ остаётся зашифрованным; фраза не сохраняется в настройках.")).font(.footnote)
            }
            if !error.isEmpty {Text(tr(error)).foregroundColor(.red).font(.footnote)}
        }.task(id:path){await refresh()}.onDisappear{phrase=""}
    }
    private func refresh() async {
        let path=path
        let value=jsonObject(await Task.detached{RustCore.keyState(path)}.value)
        encrypted=value["encrypted"] as? Bool ?? false;unlocked=value["unlocked"] as? Bool ?? false
    }
    private func action() async {
        working=true;error="";defer{working=false}
        let path=path;let value=phrase;phrase="";let forgetting=unlocked
        let result=await Task.detached { () -> String in
            do {if forgetting {try SSHKeyAccess.forget(path:path)} else {_=try SSHKeyAccess.unlock(path:path,phrase:value)};return ""}
            catch{return error.localizedDescription}
        }.value
        error=result;await refresh()
    }
}

struct SSHRouteKeysView:View {
    let settings:TunnelSettings
    private var paths:[String] {
        guard let config=try? settings.rustConfig(keyPath:Shared.keyURL.path) else{return []}
        return SSHKeyAccess.paths(config:config)
    }
    private func name(_ path:String)->String {
        guard let config=try? settings.rustConfig(keyPath:Shared.keyURL.path) else{return tr("Приватный ключ SSH")}
        let value=jsonObject(config)
        if value["key_path"] as? String==path {return tr("Основной сервер")}
        return (value["ssh_jumps"] as? [[String:Any]])?.first(where:{$0["key_path"] as? String==path})?["name"] as? String ?? tr("Промежуточный сервер")
    }
    var body:some View {
        ForEach(paths,id:\.self) {path in
            VStack(alignment:.leading,spacing:8) {Text(name(path)).font(.subheadline);SSHKeyUnlockView(path:path).id(path)}
        }
    }
}
